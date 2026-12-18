//! The event thread: a listen-only event tap while armed (the person taking over, Escape twice),
//! display layout changes and hotkey delivery. The sink is always called from this thread.

use std::cell::RefCell;
use std::ffi::c_void;
use std::ptr::NonNull;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, mpsc};
use std::time::{Duration, Instant};

use aeris_platform::{DesktopEvent, ErrorKind, EventSink, PlatformError};
use objc2_core_foundation::{
    CFMachPort, CFRetained, CFRunLoop, CFRunLoopSource, kCFRunLoopDefaultMode,
};
use objc2_core_graphics::{
    CGDirectDisplayID, CGDisplayChangeSummaryFlags, CGDisplayRegisterReconfigurationCallback,
    CGError, CGEvent, CGEventField, CGEventTapLocation, CGEventTapOptions, CGEventTapPlacement,
    CGEventTapProxy, CGEventType,
};

use super::display::{Fingerprint, layout_fingerprint};
use super::input::INJECT_TAG;
use super::perm::require_input_monitoring;
use super::process::own_pid;
use crate::keymap::KVK_ESCAPE;
use crate::takeover::{Signal, Takeover};

const ARM_TIMEOUT: Duration = Duration::from_secs(3);
/// Run-loop slice while the tap is installed (commands wait at most this long).
const SLICE_SECONDS: f64 = 0.05;
/// Wait for commands while nothing is installed.
const IDLE_WAIT: Duration = Duration::from_millis(250);
/// Display layout re-read at least this often (the reconfiguration callback speeds it up).
const LAYOUT_EVERY: Duration = Duration::from_secs(2);

pub(crate) enum Command {
    Sink(EventSink),
    Arm(bool, mpsc::SyncSender<Result<(), PlatformError>>),
    Emit(DesktopEvent),
}

static DISPLAYS_DIRTY: AtomicBool = AtomicBool::new(false);

thread_local! {
    static SINK: RefCell<Option<EventSink>> = const { RefCell::new(None) };
    static TAKEOVER: RefCell<Takeover> = RefCell::new(Takeover::default());
    static PORT: RefCell<Option<CFRetained<CFMachPort>>> = const { RefCell::new(None) };
}

fn emit(event: DesktopEvent) {
    let sink = SINK.with(|s| s.try_borrow().ok().and_then(|s| s.clone()));
    if let Some(sink) = sink {
        sink(event);
    }
}

fn mask(types: &[CGEventType]) -> u64 {
    types.iter().fold(0u64, |m, t| m | (1u64 << t.0))
}

fn watched() -> u64 {
    mask(&[
        CGEventType::KeyDown,
        CGEventType::FlagsChanged,
        CGEventType::LeftMouseDown,
        CGEventType::LeftMouseUp,
        CGEventType::RightMouseDown,
        CGEventType::RightMouseUp,
        CGEventType::OtherMouseDown,
        CGEventType::OtherMouseUp,
        CGEventType::MouseMoved,
        CGEventType::LeftMouseDragged,
        CGEventType::RightMouseDragged,
        CGEventType::OtherMouseDragged,
        CGEventType::ScrollWheel,
    ])
}

fn is_injected(event: &CGEvent) -> bool {
    let data = CGEvent::integer_value_field(Some(event), CGEventField::EventSourceUserData);
    let pid = CGEvent::integer_value_field(Some(event), CGEventField::EventSourceUnixProcessID);
    data == INJECT_TAG as i64 || pid == i64::from(own_pid())
}

fn signals_for(kind: CGEventType, event: &CGEvent, takeover: &mut Takeover) -> Vec<Signal> {
    let now = Instant::now();
    let injected = is_injected(event);
    match kind {
        CGEventType::KeyDown => {
            let code =
                CGEvent::integer_value_field(Some(event), CGEventField::KeyboardEventKeycode);
            let repeat =
                CGEvent::integer_value_field(Some(event), CGEventField::KeyboardEventAutorepeat);
            takeover.on_key_down(now, code == i64::from(KVK_ESCAPE), repeat != 0, injected)
        }
        CGEventType::FlagsChanged => {
            takeover.on_flags(now, CGEvent::flags(Some(event)).0, injected)
        }
        _ => {
            let p = CGEvent::location(Some(event));
            let is_move = matches!(
                kind,
                CGEventType::MouseMoved
                    | CGEventType::LeftMouseDragged
                    | CGEventType::RightMouseDragged
                    | CGEventType::OtherMouseDragged
            );
            takeover.on_mouse(now, (p.x, p.y), is_move, injected)
        }
    }
}

fn handle(kind: CGEventType, event: &CGEvent) {
    if kind == CGEventType::TapDisabledByTimeout || kind == CGEventType::TapDisabledByUserInput {
        // macOS switches a slow tap off; switch it back on.
        PORT.with(|p| {
            if let Ok(port) = p.try_borrow()
                && let Some(port) = port.as_ref()
            {
                CGEvent::tap_enable(port, true);
            }
        });
        return;
    }
    let signals = TAKEOVER.with(|t| match t.try_borrow_mut() {
        Ok(mut takeover) => signals_for(kind, event, &mut takeover),
        Err(_) => Vec::new(),
    });
    for signal in signals {
        emit(match signal {
            Signal::UserInput { keyboard } => DesktopEvent::UserInput { keyboard },
            Signal::EscapeTwice => DesktopEvent::EscapeTwice,
        });
    }
}

unsafe extern "C-unwind" fn tap_callback(
    _proxy: CGEventTapProxy,
    kind: CGEventType,
    event: NonNull<CGEvent>,
    _user_info: *mut c_void,
) -> *mut CGEvent {
    // SAFETY: the tap passes a valid event that stays alive for the whole callback.
    let event_ref = unsafe { event.as_ref() };
    handle(kind, event_ref);
    event.as_ptr()
}

unsafe extern "C-unwind" fn display_changed(
    _display: CGDirectDisplayID,
    flags: CGDisplayChangeSummaryFlags,
    _user_info: *mut c_void,
) {
    if !flags.contains(CGDisplayChangeSummaryFlags::BeginConfigurationFlag) {
        DISPLAYS_DIRTY.store(true, Ordering::Relaxed);
    }
}

struct Tap {
    port: CFRetained<CFMachPort>,
    source: CFRetained<CFRunLoopSource>,
}

fn default_mode() -> Option<&'static objc2_core_foundation::CFRunLoopMode> {
    // SAFETY: reading an immutable constant exported by CoreFoundation.
    unsafe { kCFRunLoopDefaultMode }
}

fn install() -> Result<Tap, PlatformError> {
    require_input_monitoring()?;
    // SAFETY: a listen-only session tap; the callback matches CGEventTapCallBack and needs no
    // user data (its state is thread-local to this thread, which owns the run loop).
    let port = unsafe {
        CGEvent::tap_create(
            CGEventTapLocation::SessionEventTap,
            CGEventTapPlacement::HeadInsertEventTap,
            CGEventTapOptions::ListenOnly,
            watched(),
            Some(tap_callback),
            std::ptr::null_mut(),
        )
    }
    .ok_or_else(|| {
        PlatformError::new(
            ErrorKind::PermissionDenied,
            "macOS did not let Aeris watch the keyboard and mouse, so it cannot notice you taking \
             over (check Input Monitoring in System Settings > Privacy & Security)",
        )
    })?;
    let source = CFMachPort::new_run_loop_source(None, Some(&port), 0)
        .ok_or_else(|| PlatformError::os("could not attach the input watcher"))?;
    let run_loop = CFRunLoop::current()
        .ok_or_else(|| PlatformError::os("the event thread has no run loop"))?;
    run_loop.add_source(Some(&source), default_mode());
    CGEvent::tap_enable(&port, true);
    TAKEOVER.with(|t| {
        if let Ok(mut t) = t.try_borrow_mut() {
            *t = Takeover::default();
        }
    });
    PORT.with(|p| {
        if let Ok(mut p) = p.try_borrow_mut() {
            *p = Some(port.clone());
        }
    });
    Ok(Tap { port, source })
}

fn uninstall(tap: Tap) {
    CGEvent::tap_enable(&tap.port, false);
    if let Some(run_loop) = CFRunLoop::current() {
        run_loop.remove_source(Some(&tap.source), default_mode());
    }
    tap.port.invalidate();
    PORT.with(|p| {
        if let Ok(mut p) = p.try_borrow_mut() {
            *p = None;
        }
    });
}

struct Layout {
    last: Option<Fingerprint>,
    checked: Instant,
}

impl Layout {
    fn check(&mut self) {
        let dirty = DISPLAYS_DIRTY.swap(false, Ordering::Relaxed);
        if !dirty && self.checked.elapsed() < LAYOUT_EVERY {
            return;
        }
        self.checked = Instant::now();
        let now = layout_fingerprint();
        if now.is_some() && self.last.is_some() && now != self.last {
            emit(DesktopEvent::DisplaysChanged);
        }
        if now.is_some() {
            self.last = now;
        }
    }
}

fn apply(command: Command, tap: &mut Option<Tap>) {
    match command {
        Command::Sink(sink) => SINK.with(|s| {
            if let Ok(mut s) = s.try_borrow_mut() {
                *s = Some(sink);
            }
        }),
        Command::Emit(event) => emit(event),
        Command::Arm(true, reply) => {
            let result = if tap.is_some() {
                Ok(())
            } else {
                install().map(|t| *tap = Some(t))
            };
            let _ = reply.send(result);
        }
        Command::Arm(false, reply) => {
            if let Some(t) = tap.take() {
                uninstall(t);
            }
            let _ = reply.send(Ok(()));
        }
    }
}

fn run(rx: mpsc::Receiver<Command>) {
    // SAFETY: a plain C callback with no user data, registered once for the process.
    let status = unsafe {
        CGDisplayRegisterReconfigurationCallback(Some(display_changed), std::ptr::null_mut())
    };
    if status != CGError::Success {
        tracing::debug!(
            "display change callback unavailable ({}); polling the layout",
            status.0
        );
    }
    let mut tap: Option<Tap> = None;
    let mut layout = Layout {
        last: layout_fingerprint(),
        checked: Instant::now(),
    };
    loop {
        if tap.is_some() {
            let _ = CFRunLoop::run_in_mode(default_mode(), SLICE_SECONDS, false);
            loop {
                match rx.try_recv() {
                    Ok(command) => apply(command, &mut tap),
                    Err(mpsc::TryRecvError::Empty) => break,
                    Err(mpsc::TryRecvError::Disconnected) => return,
                }
            }
        } else {
            match rx.recv_timeout(IDLE_WAIT) {
                Ok(command) => apply(command, &mut tap),
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => return,
            }
        }
        layout.check();
    }
}

pub(crate) struct EventThread {
    tx: Mutex<mpsc::Sender<Command>>,
}

impl EventThread {
    pub(crate) fn start() -> Result<Self, PlatformError> {
        let (tx, rx) = mpsc::channel();
        std::thread::Builder::new()
            .name("aeris-events".into())
            .spawn(move || run(rx))
            .map_err(|e| PlatformError::os(format!("event thread: {e}")))?;
        Ok(Self { tx: Mutex::new(tx) })
    }

    fn send(&self, command: Command) -> Result<(), PlatformError> {
        self.tx
            .lock()
            .map_err(|_| PlatformError::os("event thread state poisoned"))?
            .send(command)
            .map_err(|_| PlatformError::os("event thread stopped"))
    }

    /// A sender other parts of the adapter (hotkeys) use to deliver events through this thread.
    pub(crate) fn sender(&self) -> Option<mpsc::Sender<Command>> {
        self.tx.lock().ok().map(|tx| tx.clone())
    }

    pub(crate) fn set_sink(&self, sink: EventSink) {
        if let Err(e) = self.send(Command::Sink(sink)) {
            tracing::warn!("event sink not installed: {e}");
        }
    }

    pub(crate) fn arm(&self, armed: bool) -> Result<(), PlatformError> {
        let (reply, answer) = mpsc::sync_channel(1);
        self.send(Command::Arm(armed, reply))?;
        answer.recv_timeout(ARM_TIMEOUT).map_err(|_| {
            PlatformError::new(ErrorKind::Timeout, "the input watcher did not answer")
        })?
    }
}
