//! Global hotkeys through Carbon's `RegisterEventHotKey` (needs no privacy permission). Carbon
//! registers and delivers on the main thread's event loop; presses are forwarded to the event
//! thread, which calls the sink.

use std::ffi::c_void;
use std::sync::{Mutex, mpsc};
use std::time::Duration;

use aeris_platform::{DesktopEvent, KeyCombo, PlatformError};

use super::events::Command;
use super::main_thread::on_main;
use crate::keymap::{MacKey, carbon_modifiers, mac_key};

const REGISTER_TIMEOUT: Duration = Duration::from_secs(5);
/// Hotkey signature of Aeris ('AERS'), so other handlers' hotkeys are left alone.
const SIGNATURE: u32 = u32::from_be_bytes(*b"AERS");
/// kEventClassKeyboard ('keyb') / kEventHotKeyPressed.
const EVENT_CLASS_KEYBOARD: u32 = u32::from_be_bytes(*b"keyb");
const EVENT_HOTKEY_PRESSED: u32 = 5;
/// kEventParamDirectObject ('----') / typeEventHotKeyID ('hkid').
const PARAM_DIRECT_OBJECT: u32 = u32::from_be_bytes(*b"----");
const TYPE_EVENT_HOTKEY_ID: u32 = u32::from_be_bytes(*b"hkid");
const NO_ERR: OsStatus = 0;
const EVENT_NOT_HANDLED: OsStatus = -9874;
const HOTKEY_EXISTS: OsStatus = -9878;

type OsStatus = i32;
type EventTargetRef = *mut c_void;
type EventHandlerRef = *mut c_void;
type EventHandlerCallRef = *mut c_void;
type EventHotKeyRef = *mut c_void;
type EventRef = *mut c_void;
type EventHandlerProc =
    unsafe extern "C" fn(EventHandlerCallRef, EventRef, *mut c_void) -> OsStatus;

#[repr(C)]
#[derive(Clone, Copy)]
struct EventTypeSpec {
    event_class: u32,
    event_kind: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct EventHotKeyId {
    signature: u32,
    id: u32,
}

// Carbon (HIToolbox) declarations, from CarbonEvents.h; ItemCount and ByteCount are
// `unsigned long`.
#[link(name = "Carbon", kind = "framework")]
unsafe extern "C" {
    fn GetApplicationEventTarget() -> EventTargetRef;
    fn InstallEventHandler(
        target: EventTargetRef,
        handler: EventHandlerProc,
        num_types: usize,
        list: *const EventTypeSpec,
        user_data: *mut c_void,
        out_ref: *mut EventHandlerRef,
    ) -> OsStatus;
    fn RegisterEventHotKey(
        key_code: u32,
        modifiers: u32,
        id: EventHotKeyId,
        target: EventTargetRef,
        options: u32,
        out_ref: *mut EventHotKeyRef,
    ) -> OsStatus;
    fn UnregisterEventHotKey(hotkey: EventHotKeyRef) -> OsStatus;
    fn GetEventParameter(
        event: EventRef,
        name: u32,
        desired_type: u32,
        actual_type: *mut u32,
        buffer_size: usize,
        actual_size: *mut usize,
        data: *mut c_void,
    ) -> OsStatus;
}

/// Where presses go (the event thread).
static FORWARD: Mutex<Option<mpsc::Sender<Command>>> = Mutex::new(None);

/// Main-thread state: whether the handler is installed and the registered hotkeys (as
/// addresses, so the state can live in a static).
#[derive(Default)]
struct Registered {
    handler: bool,
    hotkeys: Vec<usize>,
}

static REGISTERED: Mutex<Registered> = Mutex::new(Registered {
    handler: false,
    hotkeys: Vec::new(),
});

unsafe extern "C" fn on_hotkey(
    _call: EventHandlerCallRef,
    event: EventRef,
    _user_data: *mut c_void,
) -> OsStatus {
    let mut id = EventHotKeyId::default();
    // SAFETY: reading the hotkey id parameter of a hotkey event into a buffer of its size.
    let status = unsafe {
        GetEventParameter(
            event,
            PARAM_DIRECT_OBJECT,
            TYPE_EVENT_HOTKEY_ID,
            std::ptr::null_mut(),
            std::mem::size_of::<EventHotKeyId>(),
            std::ptr::null_mut(),
            (&raw mut id).cast::<c_void>(),
        )
    };
    if status != NO_ERR || id.signature != SIGNATURE {
        return EVENT_NOT_HANDLED; // someone else's hotkey
    }
    if let Ok(forward) = FORWARD.lock()
        && let Some(tx) = forward.as_ref()
    {
        let _ = tx.send(Command::Emit(DesktopEvent::Hotkey(id.id)));
    }
    NO_ERR
}

struct Wanted {
    id: u32,
    code: u32,
    modifiers: u32,
    label: String,
}

fn install_handler(state: &mut Registered) -> Result<(), PlatformError> {
    if state.handler {
        return Ok(());
    }
    let spec = EventTypeSpec {
        event_class: EVENT_CLASS_KEYBOARD,
        event_kind: EVENT_HOTKEY_PRESSED,
    };
    let mut handler: EventHandlerRef = std::ptr::null_mut();
    // SAFETY: on the main thread; one event type spec; `on_hotkey` matches EventHandlerProcPtr
    // and is never removed (it lives as long as the process).
    let status = unsafe {
        InstallEventHandler(
            GetApplicationEventTarget(),
            on_hotkey,
            1,
            &spec,
            std::ptr::null_mut(),
            &mut handler,
        )
    };
    if status != NO_ERR {
        return Err(PlatformError::os(format!(
            "macOS refused the hotkey handler (error {status})"
        )));
    }
    state.handler = true;
    Ok(())
}

fn register_on_main(wanted: Vec<Wanted>) -> Vec<(u32, PlatformError)> {
    let mut state = REGISTERED
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    for hotkey in state.hotkeys.drain(..) {
        // SAFETY: a hotkey registered below in an earlier call, unregistered once.
        let _ = unsafe { UnregisterEventHotKey(hotkey as EventHotKeyRef) };
    }
    if let Err(e) = install_handler(&mut state) {
        return wanted.into_iter().map(|w| (w.id, e.clone())).collect();
    }
    let mut failures = Vec::new();
    for w in wanted {
        let mut hotkey: EventHotKeyRef = std::ptr::null_mut();
        let id = EventHotKeyId {
            signature: SIGNATURE,
            id: w.id,
        };
        // SAFETY: on the main thread, with the application target and a valid out pointer.
        let status = unsafe {
            RegisterEventHotKey(
                w.code,
                w.modifiers,
                id,
                GetApplicationEventTarget(),
                0,
                &mut hotkey,
            )
        };
        match status {
            NO_ERR if !hotkey.is_null() => state.hotkeys.push(hotkey as usize),
            HOTKEY_EXISTS => failures.push((
                w.id,
                PlatformError::unsupported(format!("{} is taken: another app uses it", w.label)),
            )),
            other => failures.push((
                w.id,
                PlatformError::unsupported(format!(
                    "{} could not be registered (macOS error {other})",
                    w.label
                )),
            )),
        }
    }
    failures
}

/// Replace Aeris's hotkeys with `hotkeys`; returns the ones that could not be registered.
pub(crate) fn register(
    hotkeys: &[(u32, KeyCombo)],
    forward: Option<mpsc::Sender<Command>>,
) -> Vec<(u32, PlatformError)> {
    if let Ok(mut slot) = FORWARD.lock() {
        *slot = forward;
    }
    let mut failures = Vec::new();
    let mut wanted = Vec::new();
    for (id, combo) in hotkeys {
        match combo.key.map(mac_key) {
            None => failures.push((
                *id,
                PlatformError::unsupported("a hotkey needs a non-modifier key"),
            )),
            Some(Some(MacKey::Code { code, .. })) => wanted.push(Wanted {
                id: *id,
                code: u32::from(code),
                modifiers: carbon_modifiers(&combo.modifiers),
                label: combo.to_string(),
            }),
            Some(_) => failures.push((
                *id,
                PlatformError::unsupported(format!("{combo} cannot be a hotkey on macOS")),
            )),
        }
    }
    let ids: Vec<u32> = wanted.iter().map(|w| w.id).collect();
    match on_main(REGISTER_TIMEOUT, move |_mtm| register_on_main(wanted)) {
        Ok(errors) => failures.extend(errors),
        Err(e) => failures.extend(ids.into_iter().map(|id| (id, e.clone()))),
    }
    failures
}
