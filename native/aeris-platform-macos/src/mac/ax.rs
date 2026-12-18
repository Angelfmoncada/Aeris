//! Accessibility (AX) access on a worker thread: every request has a deadline, AX elements never
//! leave the thread, and a worker stuck on a hung app is replaced by a fresh one.

use std::ffi::c_void;
use std::ptr::NonNull;
use std::sync::{Mutex, OnceLock, mpsc};
use std::time::Duration;

use aeris_platform::store::{IdGen, Recent};
use aeris_platform::{ErrorKind, PlatformError};
use aeris_protocol::Rect;
use objc2_application_services::{
    AXCopyMultipleAttributeOptions, AXError, AXUIElement, AXValue, AXValueType,
};
use objc2_core_foundation::{CFArray, CFNull, CFRetained, CFString, CFType, CGPoint, CGSize};

use super::cf::{array_items, cfstr};

/// Whole-request deadline (a snapshot is many AX messages).
const CALL_TIMEOUT: Duration = Duration::from_secs(12);
/// Deadline of each single AX message to an app.
const MESSAGING_TIMEOUT: f32 = 2.0;
const KEEP_SNAPSHOTS: usize = 8;

pub(crate) type Element = CFRetained<AXUIElement>;

/// One element of a snapshot, kept on the worker thread.
pub(crate) struct Node {
    pub element: Element,
    pub ax_role: String,
    pub password: bool,
}

pub(crate) struct Snapshot {
    pub window_number: Option<u32>,
    pub nodes: Vec<Node>,
}

pub(crate) struct State {
    pub snapshots: Recent<Snapshot>,
    pub ids: IdGen,
    pub system: Element,
}

type Job = Box<dyn FnOnce(&mut State) + Send>;

pub(crate) struct Ax {
    tx: Mutex<mpsc::Sender<Job>>,
}

fn spawn() -> Result<mpsc::Sender<Job>, PlatformError> {
    let (tx, rx) = mpsc::channel::<Job>();
    std::thread::Builder::new()
        .name("aeris-ax".into())
        .spawn(move || {
            // SAFETY: creating the system-wide element has no preconditions.
            let system = unsafe { AXUIElement::new_system_wide() };
            // SAFETY: on the system-wide element this sets the default deadline of every AX
            // message this process sends.
            let _ = unsafe { system.set_messaging_timeout(MESSAGING_TIMEOUT) };
            let mut state = State {
                snapshots: Recent::new(KEEP_SNAPSHOTS),
                ids: IdGen::new('s', 9),
                system,
            };
            while let Ok(job) = rx.recv() {
                job(&mut state);
            }
        })
        .map_err(|e| PlatformError::os(format!("accessibility thread: {e}")))?;
    Ok(tx)
}

impl Ax {
    pub(crate) fn start() -> Result<Self, PlatformError> {
        Ok(Self {
            tx: Mutex::new(spawn()?),
        })
    }

    /// Run `f` on the worker and wait for its answer (or give up after the deadline).
    pub(crate) fn run<R, F>(&self, f: F) -> Result<R, PlatformError>
    where
        R: Send + 'static,
        F: FnOnce(&mut State) -> Result<R, PlatformError> + Send + 'static,
    {
        let (reply, answer) = mpsc::channel();
        let job: Job = Box::new(move |state| {
            let _ = reply.send(f(state));
        });
        {
            let tx = self
                .tx
                .lock()
                .map_err(|_| PlatformError::os("accessibility state poisoned"))?;
            tx.send(job)
                .map_err(|_| PlatformError::os("accessibility thread stopped"))?;
        }
        match answer.recv_timeout(CALL_TIMEOUT) {
            Ok(result) => result,
            Err(mpsc::RecvTimeoutError::Timeout) => {
                // The worker is stuck on a hung app: leave it behind and start a fresh one.
                tracing::warn!("an app's accessibility interface hung; starting a fresh worker");
                match spawn() {
                    Ok(new_tx) => {
                        if let Ok(mut tx) = self.tx.lock() {
                            *tx = new_tx;
                        }
                    }
                    Err(e) => tracing::error!("could not restart accessibility: {e}"),
                }
                Err(PlatformError::new(
                    ErrorKind::Timeout,
                    "the app's accessibility interface did not respond",
                ))
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                Err(PlatformError::os("accessibility request failed"))
            }
        }
    }
}

/// Error of an AX call, as the host understands it.
pub(crate) fn ax_error(error: AXError, what: &str) -> PlatformError {
    match error {
        AXError::InvalidUIElement => PlatformError::new(
            ErrorKind::Stale,
            format!("{what}: the element no longer exists"),
        ),
        AXError::CannotComplete => PlatformError::new(
            ErrorKind::Timeout,
            format!("{what}: the app did not answer in time"),
        ),
        AXError::APIDisabled => PlatformError::new(
            ErrorKind::PermissionDenied,
            format!(
                "{what}: macOS has not allowed Aeris to use accessibility: turn on Aeris in \
                 System Settings > Privacy & Security > Accessibility"
            ),
        ),
        AXError::AttributeUnsupported | AXError::ActionUnsupported | AXError::NotImplemented => {
            PlatformError::unsupported(format!("{what}: the element does not support it"))
        }
        other => PlatformError::os(format!("{what}: accessibility error {}", other.0)),
    }
}

/// Missing values: unsupported attribute, no value, or a placeholder of either.
fn is_missing(error: AXError) -> bool {
    matches!(
        error,
        AXError::NoValue | AXError::AttributeUnsupported | AXError::Failure
    )
}

fn present(value: CFRetained<CFType>) -> Option<CFRetained<CFType>> {
    if value.downcast_ref::<CFNull>().is_some() {
        return None;
    }
    if let Some(v) = value.downcast_ref::<AXValue>() {
        // SAFETY: reading the type tag of a live AXValue.
        if unsafe { v.r#type() } == AXValueType::AXError {
            return None;
        }
    }
    Some(value)
}

/// One attribute: `Ok(None)` when the element has no such value, `Err` when the element or the
/// app failed.
pub(crate) fn attr(el: &AXUIElement, name: &str) -> Result<Option<CFRetained<CFType>>, AXError> {
    let name = cfstr(name);
    let mut out: *const CFType = std::ptr::null();
    // SAFETY: `out` is a valid out pointer; on success it holds a +1 reference we take over.
    let status = unsafe { el.copy_attribute_value(&name, NonNull::from(&mut out)) };
    match status {
        AXError::Success => Ok(NonNull::new(out.cast_mut())
            // SAFETY: a +1 (copied) reference returned by the Copy call above.
            .map(|p| unsafe { CFRetained::from_raw(p) })
            .and_then(present)),
        e if is_missing(e) => Ok(None),
        e => Err(e),
    }
}

/// Several attributes in one message (missing ones are `None`).
pub(crate) fn attrs(
    el: &AXUIElement,
    names: &CFArray<CFString>,
) -> Result<Vec<Option<CFRetained<CFType>>>, AXError> {
    let mut out: *const CFArray = std::ptr::null();
    // SAFETY: `names` is an array of attribute names and `out` a valid out pointer; on success it
    // holds a +1 array we take over.
    let status = unsafe {
        el.copy_multiple_attribute_values(
            names.as_opaque(),
            AXCopyMultipleAttributeOptions::empty(),
            NonNull::from(&mut out),
        )
    };
    if status != AXError::Success {
        return Err(status);
    }
    let Some(array) = NonNull::new(out.cast_mut()) else {
        return Err(AXError::Failure);
    };
    // SAFETY: a +1 (copied) reference returned by the Copy call above.
    let array: CFRetained<CFArray> = unsafe { CFRetained::from_raw(array) };
    Ok(array_items(&array).into_iter().map(present).collect())
}

pub(crate) fn names_array(names: &[&str]) -> CFRetained<CFArray<CFString>> {
    let strings: Vec<CFRetained<CFString>> = names.iter().map(|n| cfstr(n)).collect();
    CFArray::from_retained_objects(&strings)
}

pub(crate) fn string(value: Option<&CFRetained<CFType>>) -> Option<String> {
    value.and_then(|v| v.downcast_ref::<CFString>().map(|s| s.to_string()))
}

pub(crate) fn boolean(value: Option<&CFRetained<CFType>>) -> Option<bool> {
    value.and_then(|v| super::cf::bool_of(v))
}

pub(crate) fn number(value: Option<&CFRetained<CFType>>) -> Option<f64> {
    value.and_then(|v| super::cf::f64_of(v))
}

fn ax_value<T: Default>(value: &CFType, kind: AXValueType) -> Option<T> {
    let v = value.downcast_ref::<AXValue>()?;
    let mut out = T::default();
    // SAFETY: `out` is a `T` matching `kind` (CGPoint for CGPoint, CGSize for CGSize).
    let ok = unsafe { v.value(kind, NonNull::from(&mut out).cast::<c_void>()) };
    ok.then_some(out)
}

pub(crate) fn point(value: Option<&CFRetained<CFType>>) -> Option<CGPoint> {
    value.and_then(|v| ax_value::<CGPoint>(v, AXValueType::CGPoint))
}

pub(crate) fn size(value: Option<&CFRetained<CFType>>) -> Option<CGSize> {
    value.and_then(|v| ax_value::<CGSize>(v, AXValueType::CGSize))
}

pub(crate) fn rect_of(position: Option<CGPoint>, size: Option<CGSize>) -> Rect {
    match (position, size) {
        (Some(p), Some(s)) => Rect::new(p.x, p.y, s.width, s.height),
        _ => Rect::default(),
    }
}

/// Frame of an element in global points (empty when it has none).
pub(crate) fn frame(el: &AXUIElement) -> Rect {
    let position = attr(el, "AXPosition").ok().flatten();
    let size_value = attr(el, "AXSize").ok().flatten();
    rect_of(point(position.as_ref()), size(size_value.as_ref()))
}

pub(crate) fn attr_string(el: &AXUIElement, name: &str) -> Option<String> {
    attr(el, name).ok().flatten().and_then(|v| string(Some(&v)))
}

pub(crate) fn attr_bool(el: &AXUIElement, name: &str) -> Option<bool> {
    attr(el, name)
        .ok()
        .flatten()
        .and_then(|v| boolean(Some(&v)))
}

pub(crate) fn attr_element(el: &AXUIElement, name: &str) -> Option<Element> {
    attr(el, name)
        .ok()
        .flatten()
        .and_then(|v| v.downcast::<AXUIElement>().ok())
}

/// Up to `max` elements of an array attribute (children, windows).
pub(crate) fn attr_elements(el: &AXUIElement, name: &str, max: usize) -> Vec<Element> {
    let name = cfstr(name);
    let mut out: *const CFArray = std::ptr::null();
    let max = isize::try_from(max).unwrap_or(isize::MAX);
    // SAFETY: `out` is a valid out pointer; on success it holds a +1 array we take over.
    let status = unsafe { el.copy_attribute_values(&name, 0, max, NonNull::from(&mut out)) };
    if status != AXError::Success {
        return Vec::new();
    }
    let Some(array) = NonNull::new(out.cast_mut()) else {
        return Vec::new();
    };
    // SAFETY: a +1 (copied) reference returned by the Copy call above.
    let array: CFRetained<CFArray> = unsafe { CFRetained::from_raw(array) };
    array_items(&array)
        .into_iter()
        .filter_map(|v| v.downcast::<AXUIElement>().ok())
        .collect()
}

pub(crate) fn settable(el: &AXUIElement, name: &str) -> bool {
    let name = cfstr(name);
    let mut out: u8 = 0;
    // SAFETY: `out` is a valid Boolean out pointer.
    let status = unsafe { el.is_attribute_settable(&name, NonNull::from(&mut out)) };
    status == AXError::Success && out != 0
}

pub(crate) fn set(el: &AXUIElement, name: &str, value: &CFType) -> Result<(), AXError> {
    let name = cfstr(name);
    // SAFETY: setting an attribute to a CF value of the type the attribute takes.
    match unsafe { el.set_attribute_value(&name, value) } {
        AXError::Success => Ok(()),
        e => Err(e),
    }
}

pub(crate) fn perform(el: &AXUIElement, action: &str) -> Result<(), AXError> {
    let action = cfstr(action);
    // SAFETY: asking the element to perform a named action.
    match unsafe { el.perform_action(&action) } {
        AXError::Success => Ok(()),
        e => Err(e),
    }
}

pub(crate) fn application(pid: u32) -> Option<Element> {
    let pid = libc::pid_t::try_from(pid).ok()?;
    // SAFETY: creating an application element for a pid has no other preconditions.
    Some(unsafe { AXUIElement::new_application(pid) })
}

type GetWindowFn = unsafe extern "C" fn(*const c_void, *mut u32) -> AXError;

/// `_AXUIElementGetWindow` (HIServices): the Quartz window number of an AX window. Not public
/// API, so it is looked up at run time and callers fall back to matching frames without it.
fn get_window_fn() -> Option<GetWindowFn> {
    static ADDRESS: OnceLock<Option<usize>> = OnceLock::new();
    let address = (*ADDRESS.get_or_init(|| {
        // SAFETY: looking up a symbol by a NUL-terminated name in the loaded images.
        let symbol = unsafe { libc::dlsym(libc::RTLD_DEFAULT, c"_AXUIElementGetWindow".as_ptr()) };
        (!symbol.is_null()).then_some(symbol as usize)
    }))?;
    // SAFETY: the symbol is the C function `AXError _AXUIElementGetWindow(AXUIElementRef,
    // CGWindowID *)`, whose signature this type mirrors.
    Some(unsafe { std::mem::transmute::<usize, GetWindowFn>(address) })
}

pub(crate) fn window_number(window: &AXUIElement) -> Option<u32> {
    let get = get_window_fn()?;
    let mut number: u32 = 0;
    let raw: *const AXUIElement = window;
    // SAFETY: a live AXUIElementRef and a valid out pointer, per the signature above.
    let status = unsafe { get(raw.cast::<c_void>(), &mut number) };
    (status == AXError::Success && number != 0).then_some(number)
}
