//! UI Automation on a dedicated MTA thread. Element handles of recent snapshots stay on that
//! thread; callers get plain data. A hung provider (an app that stops responding) only costs a
//! timeout: the worker is replaced and later calls go to a fresh one.

use std::collections::HashMap;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use aeris_platform::store::{IdGen, Recent};
use aeris_platform::{ElementProbe, ErrorKind, PlatformError, TreeLimits};
use aeris_protocol::{ActVia, ElementAction, ScrollDirection, UiElement};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize,
};
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::WindowsAndMessaging::{GetClassNameW, PostMessageW, WM_CHAR};
use windows_core::{AgileReference, BSTR, Interface};

use super::util::{DpiScope, hwnd_id, now_ms, rect_from};
use super::variant::Variant;
use crate::roles::{is_classic_edit_class, role_for_control_type, truncate_chars};

const CALL_TIMEOUT: Duration = Duration::from_secs(12);
const INVOKE_WAIT: Duration = Duration::from_millis(1500);
const KEEP_SNAPSHOTS: usize = 8;

const CACHED_PROPERTIES: [UIA_PROPERTY_ID; 22] = [
    UIA_NamePropertyId,
    UIA_ControlTypePropertyId,
    UIA_AutomationIdPropertyId,
    UIA_ClassNamePropertyId,
    UIA_BoundingRectanglePropertyId,
    UIA_IsEnabledPropertyId,
    UIA_HasKeyboardFocusPropertyId,
    UIA_IsPasswordPropertyId,
    UIA_IsOffscreenPropertyId,
    UIA_IsKeyboardFocusablePropertyId,
    UIA_NativeWindowHandlePropertyId,
    UIA_IsInvokePatternAvailablePropertyId,
    UIA_IsTogglePatternAvailablePropertyId,
    UIA_IsSelectionItemPatternAvailablePropertyId,
    UIA_IsExpandCollapsePatternAvailablePropertyId,
    UIA_IsValuePatternAvailablePropertyId,
    UIA_IsScrollPatternAvailablePropertyId,
    UIA_ToggleToggleStatePropertyId,
    UIA_ExpandCollapseExpandCollapseStatePropertyId,
    UIA_SelectionItemIsSelectedPropertyId,
    UIA_ValueValuePropertyId,
    UIA_ValueIsReadOnlyPropertyId,
];

/// Element operation with owned data (jobs cross threads).
#[derive(Debug, Clone)]
pub(crate) enum Op {
    Invoke,
    Toggle,
    Select,
    Expand,
    Collapse,
    Focus,
    SetValue(String),
    Scroll(ScrollDirection, u32),
    TypeText(String),
}

pub(crate) struct SnapshotOut {
    pub snapshot_id: String,
    pub captured_ms: f64,
    pub elements: Vec<UiElement>,
    pub truncated: bool,
    pub password_fields: u32,
}

struct Snap {
    window: isize,
    elements: HashMap<String, IUIAutomationElement>,
}

struct State {
    automation: IUIAutomation,
    cache: IUIAutomationCacheRequest,
    walker: IUIAutomationTreeWalker,
    snaps: Recent<Snap>,
    ids: IdGen,
}

type Job = Box<dyn FnOnce(&mut State) + Send>;

struct Worker {
    tx: mpsc::Sender<Job>,
}

fn uia_error(context: &str, e: &windows_core::Error) -> PlatformError {
    if e.code().0 as u32 == UIA_E_ELEMENTNOTAVAILABLE {
        return PlatformError::new(ErrorKind::Stale, format!("{context}: the element is gone"));
    }
    PlatformError::os(format!("{context}: {}", e.message()))
}

impl State {
    fn new() -> Result<Self, PlatformError> {
        // SAFETY: COM is initialized (MTA) on this thread by the caller.
        let automation: IUIAutomation = unsafe {
            CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)
                .or_else(|_| CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER))
        }
        .map_err(|e| uia_error("UI Automation", &e))?;
        if let Ok(a2) = automation.cast::<IUIAutomation2>() {
            // SAFETY: plain setters; providers that hang no longer block us forever.
            unsafe {
                let _ = a2.SetConnectionTimeout(2_000);
                let _ = a2.SetTransactionTimeout(6_000);
            }
        }
        // SAFETY: building a cache request with documented property ids.
        let (cache, walker) = unsafe {
            let cache = automation
                .CreateCacheRequest()
                .map_err(|e| uia_error("cache request", &e))?;
            for p in CACHED_PROPERTIES {
                cache
                    .AddProperty(p)
                    .map_err(|e| uia_error("cache property", &e))?;
            }
            cache
                .SetTreeScope(TreeScope_Subtree)
                .map_err(|e| uia_error("cache scope", &e))?;
            let view = automation
                .ControlViewCondition()
                .map_err(|e| uia_error("control view", &e))?;
            cache
                .SetTreeFilter(&view)
                .map_err(|e| uia_error("cache filter", &e))?;
            let walker = automation
                .ControlViewWalker()
                .map_err(|e| uia_error("walker", &e))?;
            (cache, walker)
        };
        Ok(Self {
            automation,
            cache,
            walker,
            snaps: Recent::new(KEEP_SNAPSHOTS),
            ids: IdGen::new('s', 9),
        })
    }
}

fn spawn_worker() -> Result<Arc<Worker>, PlatformError> {
    let (tx, rx) = mpsc::channel::<Job>();
    let (ready_tx, ready_rx) = mpsc::channel::<Result<(), PlatformError>>();
    std::thread::Builder::new()
        .name("aeris-uia".into())
        .spawn(move || {
            let _dpi = DpiScope::per_monitor();
            // SAFETY: initializes COM for this thread; balanced by CoUninitialize below.
            let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
            if hr.is_err() {
                let _ = ready_tx.send(Err(PlatformError::os(format!(
                    "COM init: {}",
                    hr.message()
                ))));
                return;
            }
            match State::new() {
                Ok(mut state) => {
                    let _ = ready_tx.send(Ok(()));
                    while let Ok(job) = rx.recv() {
                        job(&mut state);
                    }
                    drop(state);
                }
                Err(e) => {
                    let _ = ready_tx.send(Err(e));
                }
            }
            // SAFETY: every COM object of this thread was dropped above.
            unsafe { CoUninitialize() };
        })
        .map_err(|e| PlatformError::os(format!("UIA thread: {e}")))?;
    ready_rx
        .recv_timeout(Duration::from_secs(10))
        .map_err(|_| PlatformError::os("UIA thread did not start"))??;
    Ok(Arc::new(Worker { tx }))
}

pub(crate) struct Uia {
    worker: Mutex<Arc<Worker>>,
}

impl Uia {
    pub(crate) fn start() -> Result<Self, PlatformError> {
        Ok(Self {
            worker: Mutex::new(spawn_worker()?),
        })
    }

    fn call<R: Send + 'static>(
        &self,
        f: impl FnOnce(&mut State) -> Result<R, PlatformError> + Send + 'static,
    ) -> Result<R, PlatformError> {
        let worker = self
            .worker
            .lock()
            .map_err(|_| PlatformError::os("UIA state poisoned"))?
            .clone();
        let (tx, rx) = mpsc::channel();
        worker
            .tx
            .send(Box::new(move |state| {
                let _ = tx.send(f(state));
            }))
            .map_err(|_| PlatformError::os("UIA worker stopped"))?;
        match rx.recv_timeout(CALL_TIMEOUT) {
            Ok(result) => result,
            Err(kind) => {
                // Replace a hung (or dead) worker; the old thread finishes whenever the app answers.
                tracing::warn!("UI Automation did not answer in time; starting a new worker");
                if let (Ok(mut slot), Ok(fresh)) = (self.worker.lock(), spawn_worker())
                    && Arc::ptr_eq(&slot, &worker)
                {
                    *slot = fresh;
                }
                Err(match kind {
                    RecvTimeoutError::Timeout => PlatformError::new(
                        ErrorKind::Timeout,
                        "the app's accessibility interface did not respond",
                    ),
                    RecvTimeoutError::Disconnected => PlatformError::os("UIA worker failed"),
                })
            }
        }
    }

    pub(crate) fn snapshot(
        &self,
        hwnd: HWND,
        limits: TreeLimits,
    ) -> Result<SnapshotOut, PlatformError> {
        let raw = hwnd.0 as isize;
        self.call(move |state| snapshot(state, raw, limits))
    }

    pub(crate) fn probe(
        &self,
        snapshot_id: &str,
        element_id: &str,
    ) -> Result<ElementProbe, PlatformError> {
        let (s, e) = (snapshot_id.to_string(), element_id.to_string());
        self.call(move |state| {
            let snap = state.snaps.get(&s).ok_or_else(|| {
                PlatformError::new(ErrorKind::Stale, format!("snapshot {s} expired"))
            })?;
            let el = snap
                .elements
                .get(&e)
                .ok_or_else(|| PlatformError::not_found(format!("{e} is not in snapshot {s}")))?;
            let mut probe = live_probe(el)?;
            probe.window_id = Some(hwnd_id(HWND(snap.window as *mut core::ffi::c_void)));
            Ok(probe)
        })
    }

    pub(crate) fn focused(&self) -> Result<Option<ElementProbe>, PlatformError> {
        self.call(|state| {
            // SAFETY: plain UIA query.
            match unsafe { state.automation.GetFocusedElement() } {
                Ok(el) => live_probe(&el).map(Some),
                Err(_) => Ok(None),
            }
        })
    }

    pub(crate) fn op(
        &self,
        snapshot_id: &str,
        element_id: &str,
        op: Op,
    ) -> Result<ActVia, PlatformError> {
        let (s, e) = (snapshot_id.to_string(), element_id.to_string());
        self.call(move |state| {
            let el = state
                .snaps
                .get(&s)
                .and_then(|snap| snap.elements.get(&e))
                .cloned()
                .ok_or_else(|| {
                    PlatformError::new(ErrorKind::Stale, format!("{e} of {s} is no longer known"))
                })?;
            run_op(state, &el, op)
        })
    }
}

// ------------------------------------------------------------------------- reading elements

struct Cached {
    control_type: i32,
    name: Option<String>,
    automation_id: Option<String>,
    class_name: Option<String>,
    rect: aeris_protocol::Rect,
    enabled: bool,
    focused: bool,
    password: bool,
    offscreen: bool,
    focusable: bool,
    invoke: bool,
    toggle: bool,
    selection_item: bool,
    expand_collapse: bool,
    value: bool,
    scroll: bool,
    toggle_state: Option<i32>,
    expand_state: Option<i32>,
    selected: Option<bool>,
    value_text: Option<String>,
    read_only: Option<bool>,
}

fn non_empty(b: windows_core::Result<BSTR>, max: usize) -> Option<String> {
    b.ok()
        .map(|s| truncate_chars(String::from_utf16_lossy(&s).trim(), max))
        .filter(|s| !s.is_empty())
}

fn cached_value(el: &IUIAutomationElement, id: UIA_PROPERTY_ID) -> Option<Variant> {
    // SAFETY: reading a property included in the cache request.
    unsafe { el.GetCachedPropertyValue(id) }.ok().map(Variant)
}

fn read_cached(el: &IUIAutomationElement) -> Option<Cached> {
    let flag = |id| {
        cached_value(el, id)
            .and_then(|v| v.as_bool())
            .unwrap_or(false)
    };
    // SAFETY: cached reads on an element built with our cache request (no cross-process calls).
    unsafe {
        let control_type = el.CachedControlType().ok()?.0;
        let password = el.CachedIsPassword().map(|b| b.as_bool()).unwrap_or(false);
        let value = flag(UIA_IsValuePatternAvailablePropertyId);
        let toggle = flag(UIA_IsTogglePatternAvailablePropertyId);
        let expand_collapse = flag(UIA_IsExpandCollapsePatternAvailablePropertyId);
        let selection_item = flag(UIA_IsSelectionItemPatternAvailablePropertyId);
        Some(Cached {
            control_type,
            name: non_empty(el.CachedName(), 200),
            automation_id: non_empty(el.CachedAutomationId(), 128),
            class_name: non_empty(el.CachedClassName(), 128),
            rect: el
                .CachedBoundingRectangle()
                .map(rect_from)
                .unwrap_or_default(),
            enabled: el.CachedIsEnabled().map(|b| b.as_bool()).unwrap_or(false),
            focused: el
                .CachedHasKeyboardFocus()
                .map(|b| b.as_bool())
                .unwrap_or(false),
            password,
            offscreen: el.CachedIsOffscreen().map(|b| b.as_bool()).unwrap_or(false),
            focusable: el
                .CachedIsKeyboardFocusable()
                .map(|b| b.as_bool())
                .unwrap_or(false),
            invoke: flag(UIA_IsInvokePatternAvailablePropertyId),
            toggle,
            selection_item,
            expand_collapse,
            value,
            scroll: flag(UIA_IsScrollPatternAvailablePropertyId),
            toggle_state: if toggle {
                cached_value(el, UIA_ToggleToggleStatePropertyId).and_then(|v| v.as_i32())
            } else {
                None
            },
            expand_state: if expand_collapse {
                cached_value(el, UIA_ExpandCollapseExpandCollapseStatePropertyId)
                    .and_then(|v| v.as_i32())
            } else {
                None
            },
            selected: if selection_item {
                cached_value(el, UIA_SelectionItemIsSelectedPropertyId).and_then(|v| v.as_bool())
            } else {
                None
            },
            // Password values are never read, not even into memory.
            value_text: if value && !password {
                cached_value(el, UIA_ValueValuePropertyId)
                    .and_then(|v| v.as_string())
                    .map(|s| truncate_chars(&s, 200))
            } else {
                None
            },
            read_only: if value {
                cached_value(el, UIA_ValueIsReadOnlyPropertyId).and_then(|v| v.as_bool())
            } else {
                None
            },
        })
    }
}

fn to_element(id: String, c: &Cached, depth: u32) -> UiElement {
    let mut actions = Vec::new();
    if c.invoke {
        actions.push(ElementAction::Invoke);
    }
    if c.toggle {
        actions.push(ElementAction::Toggle);
    }
    if c.selection_item {
        actions.push(ElementAction::Select);
    }
    if c.expand_collapse {
        match c.expand_state {
            Some(1) => actions.push(ElementAction::Collapse),
            Some(3) => {}
            Some(0) => actions.push(ElementAction::Expand),
            _ => actions.extend([ElementAction::Expand, ElementAction::Collapse]),
        }
    }
    if c.value && c.read_only == Some(false) && !c.password {
        actions.push(ElementAction::SetValue);
    }
    if c.scroll {
        actions.push(ElementAction::Scroll);
    }
    if c.focusable {
        actions.push(ElementAction::Focus);
    }
    UiElement {
        id,
        role: role_for_control_type(c.control_type).to_string(),
        name: c.name.clone(),
        value: if c.password {
            None
        } else {
            c.value_text.clone()
        },
        automation_id: c.automation_id.clone(),
        class_name: c.class_name.clone(),
        rect: c.rect,
        enabled: c.enabled,
        focused: c.focused.then_some(true),
        password: c.password.then_some(true),
        checked: c.toggle_state.and_then(|s| match s {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        }),
        expanded: c.expand_state.and_then(|s| match s {
            0 => Some(false),
            1 | 2 => Some(true),
            _ => None,
        }),
        selected: c.selected,
        actions,
        depth: Some(depth.min(64)),
    }
}

fn snapshot(
    state: &mut State,
    window: isize,
    limits: TreeLimits,
) -> Result<SnapshotOut, PlatformError> {
    let hwnd = HWND(window as *mut core::ffi::c_void);
    // SAFETY: UIA calls on a window handle; failures map to errors.
    let root = unsafe { state.automation.ElementFromHandle(hwnd) }
        .map_err(|e| uia_error("window element", &e))?;
    // SAFETY: one cross-process call that fetches the whole (filtered) subtree with our properties.
    let root = unsafe { root.BuildUpdatedCache(&state.cache) }
        .map_err(|e| uia_error("element tree", &e))?;
    let max_nodes = limits.max_nodes.clamp(10, 2000) as usize;
    let max_depth = limits.max_depth.clamp(1, 64);
    let mut elements = Vec::new();
    let mut handles = HashMap::new();
    let mut password_fields = 0;
    let mut truncated = false;
    let mut stack: Vec<(IUIAutomationElement, u32)> = vec![(root, 0)];
    while let Some((el, depth)) = stack.pop() {
        if elements.len() >= max_nodes {
            truncated = true;
            break;
        }
        let Some(cached) = read_cached(&el) else {
            continue;
        };
        if depth > 0 && (cached.offscreen || cached.rect.is_empty()) {
            continue; // invisible: neither it nor its subtree can be acted on
        }
        if cached.password {
            password_fields += 1;
        }
        let id = format!("e{}", elements.len() + 1);
        elements.push(to_element(id.clone(), &cached, depth));
        handles.insert(id, el.clone());
        if depth + 1 > max_depth {
            continue;
        }
        // SAFETY: cached children of an element built with a subtree cache request.
        if let Ok(children) = unsafe { el.GetCachedChildren() } {
            // SAFETY: reading a valid element array.
            let n = unsafe { children.Length() }.unwrap_or(0);
            for i in (0..n).rev() {
                // SAFETY: index within bounds.
                if let Ok(child) = unsafe { children.GetElement(i) } {
                    stack.push((child, depth + 1));
                }
            }
        }
    }
    let snapshot_id = state.ids.next_id();
    state.snaps.insert(
        snapshot_id.clone(),
        Snap {
            window,
            elements: handles,
        },
    );
    Ok(SnapshotOut {
        snapshot_id,
        captured_ms: now_ms(),
        elements,
        truncated,
        password_fields,
    })
}

fn live_probe(el: &IUIAutomationElement) -> Result<ElementProbe, PlatformError> {
    let gone = |e: windows_core::Error| uia_error("element", &e);
    // SAFETY: live UIA property reads; an element that disappeared returns an error.
    unsafe {
        Ok(ElementProbe {
            role: role_for_control_type(el.CurrentControlType().map_err(gone)?.0).to_string(),
            name: non_empty(el.CurrentName(), 200),
            automation_id: non_empty(el.CurrentAutomationId(), 128),
            rect: el.CurrentBoundingRectangle().map(rect_from).map_err(gone)?,
            enabled: el.CurrentIsEnabled().map(|b| b.as_bool()).unwrap_or(false),
            password: el.CurrentIsPassword().map(|b| b.as_bool()).unwrap_or(false),
            offscreen: el.CurrentIsOffscreen().map(|b| b.as_bool()).unwrap_or(true),
            window_id: el
                .CurrentNativeWindowHandle()
                .ok()
                .filter(|h| !h.is_invalid())
                .map(hwnd_id),
        })
    }
}

// ------------------------------------------------------------------------- acting on elements

fn pattern<T: Interface>(
    el: &IUIAutomationElement,
    id: UIA_PATTERN_ID,
    what: &str,
) -> Result<T, PlatformError> {
    // SAFETY: pattern query on a live element.
    unsafe { el.GetCurrentPatternAs::<T>(id) }
        .map_err(|_| PlatformError::unsupported(format!("the element does not support {what}")))
}

/// Invoke without letting a modal dialog (Invoke returns only when it closes) block the worker.
fn invoke_detached(p: IUIAutomationInvokePattern) -> Result<(), PlatformError> {
    let agile = AgileReference::new(&p).map_err(|e| uia_error("invoke", &e))?;
    let (tx, rx) = mpsc::channel();
    std::thread::Builder::new()
        .name("aeris-uia-invoke".into())
        .spawn(move || {
            // SAFETY: COM init for this short-lived thread, balanced below.
            let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
            {
                let result = agile.resolve().and_then(|p| {
                    // SAFETY: invoking the pattern resolved in this apartment.
                    unsafe { p.Invoke() }
                });
                let _ = tx.send(result.map_err(|e| uia_error("invoke", &e)));
                drop(agile);
            }
            if hr.is_ok() {
                // SAFETY: all COM objects of this thread are dropped.
                unsafe { CoUninitialize() };
            }
        })
        .map_err(|e| PlatformError::os(format!("invoke thread: {e}")))?;
    match rx.recv_timeout(INVOKE_WAIT) {
        Ok(result) => result,
        Err(RecvTimeoutError::Timeout) => Ok(()), // still running: it opened modal UI
        Err(RecvTimeoutError::Disconnected) => Err(PlatformError::os("invoke failed")),
    }
}

fn scroll_amounts(direction: ScrollDirection) -> (ScrollAmount, ScrollAmount) {
    match direction {
        ScrollDirection::Up => (ScrollAmount_NoAmount, ScrollAmount_SmallDecrement),
        ScrollDirection::Down => (ScrollAmount_NoAmount, ScrollAmount_SmallIncrement),
        ScrollDirection::Left => (ScrollAmount_SmallDecrement, ScrollAmount_NoAmount),
        ScrollDirection::Right => (ScrollAmount_SmallIncrement, ScrollAmount_NoAmount),
    }
}

fn scroll(
    state: &State,
    el: &IUIAutomationElement,
    direction: ScrollDirection,
    amount: u32,
) -> Result<ActVia, PlatformError> {
    let mut current = el.clone();
    for _ in 0..8 {
        if let Ok(p) =
            pattern::<IUIAutomationScrollPattern>(&current, UIA_ScrollPatternId, "scrolling")
        {
            let (h, v) = scroll_amounts(direction);
            for _ in 0..amount.clamp(1, 30) {
                // SAFETY: scrolling a live element; stops at the first error (end of content).
                if unsafe { p.Scroll(h, v) }.is_err() {
                    break;
                }
            }
            return Ok(ActVia::UiaScroll);
        }
        // SAFETY: walking up the control view.
        match unsafe { state.walker.GetParentElement(&current) } {
            Ok(parent) => current = parent,
            Err(_) => break,
        }
    }
    Err(PlatformError::unsupported(
        "nothing scrollable here supports background scrolling",
    ))
}

fn class_of(hwnd: HWND) -> String {
    let mut buf = [0u16; 128];
    // SAFETY: valid output buffer.
    let n = unsafe { GetClassNameW(hwnd, &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

/// Type into a control without the real keyboard: WM_CHAR for classic edit windows, otherwise an
/// append through the Value pattern for short single-line fields. Anything else needs Control.
fn type_background(el: &IUIAutomationElement, text: &str) -> Result<ActVia, PlatformError> {
    // SAFETY: live UIA reads.
    let (hwnd, control_type) = unsafe {
        (
            el.CurrentNativeWindowHandle().unwrap_or_default(),
            el.CurrentControlType().map(|c| c.0).unwrap_or(0),
        )
    };
    if !hwnd.is_invalid() && is_classic_edit_class(&class_of(hwnd)) {
        let normalized = text.replace("\r\n", "\n");
        for unit in normalized.encode_utf16() {
            let unit = if unit == u16::from(b'\n') {
                u16::from(b'\r')
            } else {
                unit
            };
            // SAFETY: posting characters to a classic edit control's own window.
            unsafe { PostMessageW(Some(hwnd), WM_CHAR, WPARAM(usize::from(unit)), LPARAM(1)) }
                .map_err(|e| PlatformError::os(format!("WM_CHAR: {}", e.message())))?;
        }
        return Ok(ActVia::WindowApi);
    }
    if control_type == UIA_EditControlTypeId.0 && !text.contains('\n') {
        let p: IUIAutomationValuePattern = pattern(el, UIA_ValuePatternId, "text input")?;
        // SAFETY: live reads/writes on the value pattern.
        unsafe {
            if p.CurrentIsReadOnly().map(|b| b.as_bool()).unwrap_or(true) {
                return Err(PlatformError::new(
                    ErrorKind::Disabled,
                    "the field is read-only",
                ));
            }
            let current = p
                .CurrentValue()
                .map(|b| String::from_utf16_lossy(&b))
                .unwrap_or_default();
            if current.chars().count() <= 2000 {
                p.SetValue(&BSTR::from(format!("{current}{text}")))
                    .map_err(|e| uia_error("set value", &e))?;
                return Ok(ActVia::UiaValue);
            }
        }
    }
    Err(PlatformError::unsupported(
        "this control only accepts typing from the real keyboard",
    ))
}

fn run_op(state: &State, el: &IUIAutomationElement, op: Op) -> Result<ActVia, PlatformError> {
    if matches!(op, Op::SetValue(_) | Op::TypeText(_)) {
        // SAFETY: live property read on an element of this apartment.
        let password = unsafe { el.CurrentIsPassword() }
            .map(|b| b.as_bool())
            .unwrap_or(true);
        if password {
            // Checked here too, whatever the caller already verified: never fill password fields.
            return Err(PlatformError::new(
                ErrorKind::PasswordField,
                "Aeris never types into password fields",
            ));
        }
    }
    // SAFETY (whole function): UIA pattern calls on a live element from the worker's apartment.
    unsafe {
        match op {
            Op::Invoke => {
                invoke_detached(pattern(el, UIA_InvokePatternId, "invoke")?)?;
                Ok(ActVia::UiaInvoke)
            }
            Op::Toggle => {
                pattern::<IUIAutomationTogglePattern>(el, UIA_TogglePatternId, "toggle")?
                    .Toggle()
                    .map_err(|e| uia_error("toggle", &e))?;
                Ok(ActVia::UiaToggle)
            }
            Op::Select => {
                pattern::<IUIAutomationSelectionItemPattern>(
                    el,
                    UIA_SelectionItemPatternId,
                    "select",
                )?
                .Select()
                .map_err(|e| uia_error("select", &e))?;
                Ok(ActVia::UiaSelect)
            }
            Op::Expand => {
                pattern::<IUIAutomationExpandCollapsePattern>(
                    el,
                    UIA_ExpandCollapsePatternId,
                    "expand",
                )?
                .Expand()
                .map_err(|e| uia_error("expand", &e))?;
                Ok(ActVia::UiaExpand)
            }
            Op::Collapse => {
                pattern::<IUIAutomationExpandCollapsePattern>(
                    el,
                    UIA_ExpandCollapsePatternId,
                    "collapse",
                )?
                .Collapse()
                .map_err(|e| uia_error("collapse", &e))?;
                Ok(ActVia::UiaCollapse)
            }
            Op::Focus => {
                el.SetFocus().map_err(|e| uia_error("focus", &e))?;
                Ok(ActVia::UiaFocus)
            }
            Op::SetValue(text) => {
                let p: IUIAutomationValuePattern = pattern(el, UIA_ValuePatternId, "set_value")?;
                if p.CurrentIsReadOnly().map(|b| b.as_bool()).unwrap_or(true) {
                    return Err(PlatformError::new(
                        ErrorKind::Disabled,
                        "the field is read-only",
                    ));
                }
                p.SetValue(&BSTR::from(text.as_str()))
                    .map_err(|e| uia_error("set value", &e))?;
                Ok(ActVia::UiaValue)
            }
            Op::Scroll(direction, amount) => scroll(state, el, direction, amount),
            Op::TypeText(text) => type_background(el, &text),
        }
    }
}
