//! One thread with a message loop for global hotkeys (RegisterHotKey), display changes (a hidden
//! listener window) and, only while a task runs, low-level input hooks that notice the user
//! taking the mouse or keyboard back. The hooks only
//! look at "is this physical input" and "is it Escape"; nothing typed is stored or reported.

use std::cell::RefCell;
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use aeris_platform::{DesktopEvent, ErrorKind, EventSink, KeyCombo, Modifier, PlatformError};
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, MOD_WIN, RegisterHotKey,
    UnregisterHotKey,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW,
    HHOOK, KBDLLHOOKSTRUCT, LLKHF_INJECTED, LLMHF_INJECTED, MSG, MSLLHOOKSTRUCT, PM_NOREMOVE,
    PeekMessageW, PostThreadMessageW, RegisterClassW, SPI_SETWORKAREA, SetWindowsHookExW,
    TranslateMessage, UnhookWindowsHookEx, WH_KEYBOARD_LL, WH_MOUSE_LL, WM_APP, WM_DISPLAYCHANGE,
    WM_HOTKEY, WM_KEYDOWN, WM_MOUSEMOVE, WM_QUIT, WM_SETTINGCHANGE, WM_SYSKEYDOWN, WNDCLASSW,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_OVERLAPPED,
};
use windows_core::w;

use super::input::{INJECT_TAG, is_expected_move};
use crate::keymap::vk_for_key;

const CMD_ARM: u32 = WM_APP + 1;
const CMD_DISARM: u32 = WM_APP + 2;
const CMD_HOTKEYS: u32 = WM_APP + 3;

const ESC_WINDOW: Duration = Duration::from_millis(600);
const REPORT_EVERY: Duration = Duration::from_millis(250);
/// Physical mouse travel (pixels) that counts as the user taking over (ignores sensor jitter).
const MOUSE_TRAVEL: i32 = 6;
/// Movements further apart than this start a new burst of travel.
const TRAVEL_WINDOW: Duration = Duration::from_millis(300);

type HotkeyReply = mpsc::Sender<Vec<(u32, PlatformError)>>;

#[derive(Default)]
struct Shared {
    sink: Option<EventSink>,
    hotkeys: Vec<(u32, KeyCombo)>,
    reply: Option<HotkeyReply>,
    /// Answers an arm/disarm request: whether the hooks are in the requested state.
    arm_reply: Option<mpsc::Sender<bool>>,
}

fn answer_arm(shared: &Arc<Mutex<Shared>>, ok: bool) {
    let reply = shared.lock().ok().and_then(|mut s| s.arm_reply.take());
    if let Some(reply) = reply {
        let _ = reply.send(ok);
    }
}

struct HookState {
    shared: Arc<Mutex<Shared>>,
    last_escape: Option<Instant>,
    last_report: Option<Instant>,
    /// Last pointer position seen, from any source (Aeris's moves included).
    last_mouse: Option<(i32, i32)>,
    /// Physical travel within the current burst of movement.
    travel: i32,
    last_physical_move: Option<Instant>,
}

thread_local! {
    static HOOK: RefCell<Option<HookState>> = const { RefCell::new(None) };
    static LISTENER: RefCell<Option<Arc<Mutex<Shared>>>> = const { RefCell::new(None) };
}

fn emit(shared: &Arc<Mutex<Shared>>, event: DesktopEvent) {
    let sink = shared.lock().ok().and_then(|s| s.sink.clone());
    if let Some(sink) = sink {
        sink(event);
    }
}

fn report_input(state: &mut HookState, keyboard: bool) {
    let now = Instant::now();
    if state
        .last_report
        .is_none_or(|t| now.duration_since(t) >= REPORT_EVERY)
    {
        state.last_report = Some(now);
        emit(&state.shared, DesktopEvent::UserInput { keyboard });
    }
}

fn on_key(state: &mut HookState, vk: u32, down: bool, injected: bool) {
    if injected || !down {
        return;
    }
    if vk == 0x1B {
        let now = Instant::now();
        if state
            .last_escape
            .is_some_and(|t| now.duration_since(t) <= ESC_WINDOW)
        {
            state.last_escape = None;
            emit(&state.shared, DesktopEvent::EscapeTwice);
        } else {
            state.last_escape = Some(now);
        }
    }
    report_input(state, true);
}

unsafe extern "system" fn keyboard_hook(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 {
        // SAFETY: for WH_KEYBOARD_LL with code >= 0, lparam points to a KBDLLHOOKSTRUCT.
        let info = unsafe { &*(lparam.0 as *const KBDLLHOOKSTRUCT) };
        let injected = info.flags.0 & LLKHF_INJECTED.0 != 0 || info.dwExtraInfo == INJECT_TAG;
        let down = matches!(wparam.0 as u32, WM_KEYDOWN | WM_SYSKEYDOWN);
        HOOK.with(|cell| {
            if let Some(state) = cell.borrow_mut().as_mut() {
                on_key(state, info.vkCode, down, injected);
            }
        });
    }
    // SAFETY: passing the event on unchanged, as every hook must.
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

fn on_mouse(state: &mut HookState, p: (i32, i32), is_move: bool, injected: bool) {
    let previous = state.last_mouse.replace(p);
    if injected || (is_move && is_expected_move(p)) {
        return; // Aeris's own pointer movement (or its final-pixel correction)
    }
    if !is_move {
        report_input(state, false); // buttons and wheel always count
        return;
    }
    let now = Instant::now();
    if state
        .last_physical_move
        .is_none_or(|t| now.duration_since(t) > TRAVEL_WINDOW)
    {
        state.travel = 0; // a new burst: old jitter does not add up
    }
    state.last_physical_move = Some(now);
    if let Some(last) = previous {
        state.travel += (p.0 - last.0).abs() + (p.1 - last.1).abs();
    }
    if state.travel >= MOUSE_TRAVEL {
        state.travel = 0;
        report_input(state, false);
    }
}

unsafe extern "system" fn mouse_hook(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 {
        // SAFETY: for WH_MOUSE_LL with code >= 0, lparam points to an MSLLHOOKSTRUCT.
        let info = unsafe { &*(lparam.0 as *const MSLLHOOKSTRUCT) };
        let injected = info.flags & LLMHF_INJECTED != 0 || info.dwExtraInfo == INJECT_TAG;
        let is_move = wparam.0 as u32 == WM_MOUSEMOVE;
        HOOK.with(|cell| {
            if let Some(state) = cell.borrow_mut().as_mut() {
                on_mouse(state, (info.pt.x, info.pt.y), is_move, injected);
            }
        });
    }
    // SAFETY: passing the event on unchanged.
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

unsafe extern "system" fn listener_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let displays_changed = msg == WM_DISPLAYCHANGE
        || (msg == WM_SETTINGCHANGE && wparam.0 as u32 == SPI_SETWORKAREA.0);
    if displays_changed {
        LISTENER.with(|cell| {
            if let Some(shared) = cell.borrow().as_ref() {
                emit(shared, DesktopEvent::DisplaysChanged);
            }
        });
    }
    // SAFETY: default handling for every message.
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

/// A hidden top-level window: display and work-area changes are only broadcast to top-level
/// windows (message-only windows do not get them). It is never shown or activated.
fn create_listener(shared: &Arc<Mutex<Shared>>) -> Option<HWND> {
    LISTENER.with(|cell| *cell.borrow_mut() = Some(shared.clone()));
    // SAFETY: module handle of this executable, where `listener_proc` lives.
    let module = unsafe { GetModuleHandleW(None) }
        .ok()
        .map(|m| HINSTANCE(m.0))?;
    let class = WNDCLASSW {
        lpfnWndProc: Some(listener_proc),
        hInstance: module,
        lpszClassName: w!("AerisDisplayListener"),
        ..Default::default()
    };
    // SAFETY: registering our class; a second registration fails harmlessly and the class stays.
    unsafe { RegisterClassW(&class) };
    // SAFETY: an invisible tool window on this thread, which runs the message loop.
    unsafe {
        CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            w!("AerisDisplayListener"),
            w!("Aeris display listener"),
            WS_OVERLAPPED,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(module),
            None,
        )
    }
    .ok()
}

fn hotkey_modifiers(combo: &KeyCombo) -> HOT_KEY_MODIFIERS {
    let mut mods = MOD_NOREPEAT;
    for m in &combo.modifiers {
        mods |= match m {
            Modifier::Ctrl => MOD_CONTROL,
            Modifier::Alt => MOD_ALT,
            Modifier::Shift => MOD_SHIFT,
            Modifier::Win => MOD_WIN,
        };
    }
    mods
}

struct Hooks {
    keyboard: HHOOK,
    mouse: HHOOK,
}

fn install(shared: &Arc<Mutex<Shared>>) -> Option<Hooks> {
    // SAFETY: module handle of this executable; LL hook procedures live in it.
    let module = unsafe { GetModuleHandleW(None) }
        .ok()
        .map(|m| HINSTANCE(m.0));
    // SAFETY: valid hook procedures with the required signature; installed on this thread, which
    // runs a message loop as LL hooks require.
    let keyboard =
        unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard_hook), module, 0) }.ok()?;
    // SAFETY: as above.
    let mouse = match unsafe { SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_hook), module, 0) } {
        Ok(h) => h,
        Err(_) => {
            // SAFETY: removing the hook installed just above.
            unsafe {
                let _ = UnhookWindowsHookEx(keyboard);
            }
            return None;
        }
    };
    HOOK.with(|cell| {
        *cell.borrow_mut() = Some(HookState {
            shared: shared.clone(),
            last_escape: None,
            last_report: None,
            last_mouse: None,
            travel: 0,
            last_physical_move: None,
        });
    });
    Some(Hooks { keyboard, mouse })
}

fn uninstall(hooks: Hooks) {
    // SAFETY: removing hooks this thread installed.
    unsafe {
        let _ = UnhookWindowsHookEx(hooks.keyboard);
        let _ = UnhookWindowsHookEx(hooks.mouse);
    }
    HOOK.with(|cell| *cell.borrow_mut() = None);
}

fn register(shared: &Arc<Mutex<Shared>>, registered: &mut Vec<i32>) {
    for id in registered.drain(..) {
        // SAFETY: unregistering ids this thread registered.
        unsafe {
            let _ = UnregisterHotKey(None, id);
        }
    }
    let (wanted, reply) = match shared.lock() {
        Ok(mut s) => (s.hotkeys.clone(), s.reply.take()),
        Err(_) => return,
    };
    let mut failures = Vec::new();
    for (id, combo) in wanted {
        let Some(key) = combo.key else {
            failures.push((
                id,
                PlatformError::unsupported("a hotkey needs a non-modifier key"),
            ));
            continue;
        };
        let (vk, _) = vk_for_key(key);
        // SAFETY: thread hotkey (no window); WM_HOTKEY arrives in this thread's queue.
        match unsafe { RegisterHotKey(None, id as i32, hotkey_modifiers(&combo), u32::from(vk)) } {
            Ok(()) => registered.push(id as i32),
            Err(e) => failures.push((
                id,
                PlatformError::unsupported(format!("{combo} is taken: {}", e.message())),
            )),
        }
    }
    if let Some(reply) = reply {
        let _ = reply.send(failures);
    }
}

pub(crate) struct EventThread {
    thread_id: u32,
    shared: Arc<Mutex<Shared>>,
    /// One request with a reply at a time (arm, hotkeys).
    calls: Mutex<()>,
}

impl EventThread {
    pub(crate) fn start() -> Result<Self, PlatformError> {
        let shared = Arc::new(Mutex::new(Shared::default()));
        let (ready_tx, ready_rx) = mpsc::channel();
        let thread_shared = shared.clone();
        std::thread::Builder::new()
            .name("aeris-events".into())
            .spawn(move || {
                let mut msg = MSG::default();
                // SAFETY: creates this thread's message queue before announcing its id.
                unsafe {
                    let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE);
                }
                let listener = create_listener(&thread_shared);
                // SAFETY: no arguments.
                let _ = ready_tx.send(unsafe { GetCurrentThreadId() });
                let mut hooks: Option<Hooks> = None;
                let mut registered: Vec<i32> = Vec::new();
                // SAFETY: standard message loop on this thread.
                while unsafe { GetMessageW(&mut msg, None, 0, 0) }.as_bool() {
                    match msg.message {
                        WM_HOTKEY => {
                            // lParam: modifiers in the low word, virtual key in the high word.
                            let (modifiers, vk) =
                                (msg.lParam.0 & 0xffff, (msg.lParam.0 >> 16) & 0xffff);
                            tracing::info!(
                                id = msg.wParam.0,
                                modifiers,
                                vk,
                                "global hotkey pressed"
                            );
                            emit(&thread_shared, DesktopEvent::Hotkey(msg.wParam.0 as u32))
                        }
                        CMD_ARM => {
                            if hooks.is_none() {
                                hooks = install(&thread_shared);
                            }
                            if hooks.is_none() {
                                tracing::warn!("low-level input hooks could not be installed");
                            }
                            answer_arm(&thread_shared, hooks.is_some());
                        }
                        CMD_DISARM => {
                            if let Some(h) = hooks.take() {
                                uninstall(h);
                            }
                            answer_arm(&thread_shared, true);
                        }
                        CMD_HOTKEYS => register(&thread_shared, &mut registered),
                        _ => {
                            // SAFETY: dispatching a message retrieved by GetMessageW.
                            unsafe {
                                let _ = TranslateMessage(&msg);
                                DispatchMessageW(&msg);
                            }
                        }
                    }
                }
                if let Some(h) = hooks.take() {
                    uninstall(h);
                }
                for id in registered {
                    // SAFETY: unregistering our own hotkeys on exit.
                    unsafe {
                        let _ = UnregisterHotKey(None, id);
                    }
                }
                if let Some(hwnd) = listener {
                    // SAFETY: destroying the window this thread created.
                    unsafe {
                        let _ = DestroyWindow(hwnd);
                    }
                }
            })
            .map_err(|e| PlatformError::os(format!("event thread: {e}")))?;
        let thread_id = ready_rx
            .recv_timeout(Duration::from_secs(5))
            .map_err(|_| PlatformError::os("event thread did not start"))?;
        Ok(Self {
            thread_id,
            shared,
            calls: Mutex::new(()),
        })
    }

    fn post(&self, message: u32) -> Result<(), PlatformError> {
        // SAFETY: posting a private message to our own thread.
        unsafe { PostThreadMessageW(self.thread_id, message, WPARAM(0), LPARAM(0)) }
            .map_err(|e| PlatformError::os(format!("event thread: {}", e.message())))
    }

    pub(crate) fn set_sink(&self, sink: EventSink) {
        if let Ok(mut s) = self.shared.lock() {
            s.sink = Some(sink);
        }
    }

    /// Install (or remove) the takeover hooks and wait until the thread confirms. An error means
    /// Aeris cannot notice the user taking over, so the host must not act with real input.
    pub(crate) fn arm(&self, armed: bool) -> Result<(), PlatformError> {
        let _call = self.calls.lock().unwrap_or_else(|p| p.into_inner());
        let (tx, rx) = mpsc::channel();
        self.shared
            .lock()
            .map_err(|_| PlatformError::os("event state poisoned"))?
            .arm_reply = Some(tx);
        self.post(if armed { CMD_ARM } else { CMD_DISARM })?;
        match rx.recv_timeout(Duration::from_secs(3)) {
            Ok(true) => Ok(()),
            Ok(false) => Err(PlatformError::os(
                "Windows did not let Aeris watch for the user taking over the mouse and keyboard",
            )),
            Err(_) => Err(PlatformError::new(
                ErrorKind::Timeout,
                "the input monitor did not answer",
            )),
        }
    }

    pub(crate) fn register_hotkeys(
        &self,
        hotkeys: &[(u32, KeyCombo)],
    ) -> Vec<(u32, PlatformError)> {
        let _call = self.calls.lock().unwrap_or_else(|p| p.into_inner());
        let (tx, rx) = mpsc::channel();
        match self.shared.lock() {
            Ok(mut s) => {
                s.hotkeys = hotkeys.to_vec();
                s.reply = Some(tx);
            }
            Err(_) => {
                return hotkeys
                    .iter()
                    .map(|(id, _)| (*id, PlatformError::os("event state poisoned")))
                    .collect();
            }
        }
        if let Err(e) = self.post(CMD_HOTKEYS) {
            return hotkeys.iter().map(|(id, _)| (*id, e.clone())).collect();
        }
        rx.recv_timeout(Duration::from_secs(5)).unwrap_or_else(|_| {
            hotkeys
                .iter()
                .map(|(id, _)| (*id, PlatformError::os("hotkey registration timed out")))
                .collect()
        })
    }
}

impl Drop for EventThread {
    fn drop(&mut self) {
        let _ = self.post(WM_QUIT);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    type Seen = Arc<Mutex<Vec<DesktopEvent>>>;

    fn hook_state() -> (HookState, Seen) {
        let seen: Seen = Arc::new(Mutex::new(Vec::new()));
        let sink_seen = seen.clone();
        let sink: EventSink = Arc::new(move |e| {
            if let Ok(mut v) = sink_seen.lock() {
                v.push(e);
            }
        });
        let shared = Arc::new(Mutex::new(Shared {
            sink: Some(sink),
            ..Default::default()
        }));
        let state = HookState {
            shared,
            last_escape: None,
            last_report: None,
            last_mouse: None,
            travel: 0,
            last_physical_move: None,
        };
        (state, seen)
    }

    fn events(seen: &Seen) -> Vec<DesktopEvent> {
        seen.lock().map(|v| v.clone()).unwrap_or_default()
    }

    #[test]
    fn aeris_pointer_moves_are_not_a_takeover() {
        let (mut s, seen) = hook_state();
        on_mouse(&mut s, (0, 0), true, false);
        on_mouse(&mut s, (900, 700), true, true); // Aeris moved the pointer far away
        on_mouse(&mut s, (901, 700), true, false); // then 1 px of sensor jitter
        assert!(events(&seen).is_empty(), "{:?}", events(&seen));
    }

    #[test]
    fn aeris_cursor_correction_is_recognized() {
        let (mut s, seen) = hook_state();
        on_mouse(&mut s, (0, 0), true, true);
        if let Ok(mut expected) = super::super::input::expected_move_for_tests() {
            *expected = Some((4321, 1234, Instant::now()));
        }
        on_mouse(&mut s, (4321, 1234), true, false); // SetCursorPos carries no injection flag
        assert!(events(&seen).is_empty(), "{:?}", events(&seen));
    }

    #[test]
    fn physical_movement_is_a_takeover() {
        let (mut s, seen) = hook_state();
        on_mouse(&mut s, (100, 100), true, false);
        on_mouse(&mut s, (104, 103), true, false);
        assert_eq!(
            events(&seen),
            vec![DesktopEvent::UserInput { keyboard: false }]
        );
    }

    #[test]
    fn slow_jitter_does_not_add_up() {
        let (mut s, seen) = hook_state();
        on_mouse(&mut s, (10, 10), true, false);
        on_mouse(&mut s, (13, 10), true, false);
        s.last_physical_move = Instant::now().checked_sub(Duration::from_secs(1));
        on_mouse(&mut s, (16, 10), true, false);
        assert!(events(&seen).is_empty(), "{:?}", events(&seen));
    }

    #[test]
    fn clicks_and_keys_always_count() {
        let (mut s, seen) = hook_state();
        on_mouse(&mut s, (1, 1), false, false);
        assert_eq!(
            events(&seen),
            vec![DesktopEvent::UserInput { keyboard: false }]
        );
        let (mut s, seen) = hook_state();
        on_key(&mut s, 0x41, true, false);
        on_key(&mut s, 0x41, false, false); // key up: nothing new
        assert_eq!(
            events(&seen),
            vec![DesktopEvent::UserInput { keyboard: true }]
        );
    }

    #[test]
    fn escape_twice_stops_and_injected_keys_are_ignored() {
        let (mut s, seen) = hook_state();
        on_key(&mut s, 0x1B, true, true); // Aeris's own Escape
        assert!(events(&seen).is_empty());
        on_key(&mut s, 0x1B, true, false);
        on_key(&mut s, 0x1B, true, false);
        let got = events(&seen);
        assert!(got.contains(&DesktopEvent::EscapeTwice), "{got:?}");
        assert!(
            got.contains(&DesktopEvent::UserInput { keyboard: true }),
            "{got:?}"
        );
    }

    #[test]
    fn escapes_far_apart_are_not_a_double_escape() {
        let (mut s, seen) = hook_state();
        on_key(&mut s, 0x1B, true, false);
        s.last_escape = Instant::now().checked_sub(Duration::from_secs(2));
        on_key(&mut s, 0x1B, true, false);
        assert!(!events(&seen).contains(&DesktopEvent::EscapeTwice));
    }
}
