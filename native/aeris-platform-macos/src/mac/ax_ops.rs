//! Acting through accessibility: element operations of a snapshot and window commands. Runs on
//! the AX worker. Password fields are refused here too, whatever the caller already checked.

use std::ffi::c_void;
use std::ptr::NonNull;

use aeris_platform::{ErrorKind, PlatformError};
use aeris_protocol::{ActVia, Rect, ScrollDirection, WindowCommand};
use objc2_application_services::{AXError, AXUIElement, AXValue, AXValueType};
use objc2_core_foundation::{CFBoolean, CFNumber, CFString, CFType, CGPoint, CGSize};

use super::ax::{
    Element, State, application, attr, attr_bool, attr_element, attr_string, ax_error, number,
    perform, set, settable, string,
};
use super::ax_tree::{find_window, node};
use crate::roles::{is_secure, is_single_line};

/// Longest current value Aeris appends typed text to.
const APPEND_MAX: usize = 2000;
/// Parents searched for a scroll view.
const SCROLL_PARENTS: usize = 8;
/// Fraction of the content scrolled per unit asked.
const SCROLL_STEP: f64 = 0.05;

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

fn cf_bool(value: bool) -> &'static CFType {
    CFBoolean::new(value)
}

fn password_refusal() -> PlatformError {
    PlatformError::new(
        ErrorKind::PasswordField,
        "Aeris never types into password fields",
    )
}

fn read_only() -> PlatformError {
    PlatformError::new(ErrorKind::Disabled, "the field is read-only")
}

/// Pressing can block until a modal dialog it opened closes: the app then answers late and the
/// press did happen (the Windows adapter treats a slow Invoke the same way).
fn press(el: &AXUIElement, what: &str) -> Result<(), PlatformError> {
    for action in ["AXPress", "AXPick", "AXConfirm"] {
        match perform(el, action) {
            Ok(()) | Err(AXError::CannotComplete) => return Ok(()),
            Err(AXError::ActionUnsupported) => continue,
            Err(e) => return Err(ax_error(e, what)),
        }
    }
    Err(PlatformError::unsupported(format!(
        "the element does not support {what}"
    )))
}

fn set_bool(el: &AXUIElement, name: &str, value: bool, what: &str) -> Result<(), PlatformError> {
    set(el, name, cf_bool(value)).map_err(|e| ax_error(e, what))
}

fn state_value(el: &AXUIElement) -> Option<i64> {
    attr(el, "AXValue")
        .ok()
        .flatten()
        .and_then(|v| number(Some(&v)))
        .map(|n| n.round() as i64)
}

fn expand_or_collapse(el: &AXUIElement, ax_role: &str, open: bool) -> Result<(), PlatformError> {
    let what = if open { "expand" } else { "collapse" };
    for attribute in ["AXDisclosing", "AXExpanded"] {
        if settable(el, attribute) {
            return set_bool(el, attribute, open, what);
        }
    }
    match ax_role {
        "AXDisclosureTriangle" => {
            if state_value(el) != Some(i64::from(open)) {
                press(el, what)?;
            }
            Ok(())
        }
        "AXPopUpButton" | "AXMenuButton" | "AXComboBox" | "AXMenuBarItem" if open => {
            match perform(el, "AXShowMenu") {
                Ok(()) | Err(AXError::CannotComplete) => Ok(()),
                Err(_) => press(el, what),
            }
        }
        "AXMenu" | "AXMenuItem" | "AXMenuBarItem" | "AXPopUpButton" | "AXComboBox" if !open => {
            match perform(el, "AXCancel") {
                Ok(()) | Err(AXError::CannotComplete) => Ok(()),
                Err(e) => Err(ax_error(e, what)),
            }
        }
        _ => Err(PlatformError::unsupported(format!(
            "the element cannot {what}"
        ))),
    }
}

fn set_value(el: &AXUIElement, ax_role: &str, text: &str) -> Result<ActVia, PlatformError> {
    if !settable(el, "AXValue") {
        return Err(read_only());
    }
    let numeric = matches!(ax_role, "AXSlider" | "AXIncrementor" | "AXStepper");
    let result = match text.trim().parse::<f64>() {
        Ok(n) if numeric && n.is_finite() => set(el, "AXValue", &CFNumber::new_f64(n)),
        _ if numeric => {
            return Err(PlatformError::new(
                ErrorKind::Os,
                "this control takes a number",
            ));
        }
        _ => set(el, "AXValue", &CFString::from_str(text)),
    };
    result.map_err(|e| ax_error(e, "set value"))?;
    Ok(ActVia::UiaValue)
}

/// Text typed without the keyboard: appended to a text field's value (short values, and a
/// single line where the field holds one).
fn type_background(el: &AXUIElement, ax_role: &str, text: &str) -> Result<ActVia, PlatformError> {
    let editable = matches!(
        ax_role,
        "AXTextField" | "AXTextArea" | "AXComboBox" | "AXSearchField"
    );
    if editable && !(is_single_line(ax_role) && text.contains(['\n', '\r'])) {
        if !settable(el, "AXValue") {
            return Err(read_only());
        }
        let current = attr_string(el, "AXValue").unwrap_or_default();
        if current.chars().count() <= APPEND_MAX {
            set(
                el,
                "AXValue",
                &CFString::from_str(&format!("{current}{text}")),
            )
            .map_err(|e| ax_error(e, "set value"))?;
            return Ok(ActVia::UiaValue);
        }
    }
    Err(PlatformError::unsupported(
        "this control only accepts typing from the real keyboard",
    ))
}

fn scroll_bar(el: &Element, direction: ScrollDirection) -> Option<Element> {
    let bar = match direction {
        ScrollDirection::Up | ScrollDirection::Down => "AXVerticalScrollBar",
        ScrollDirection::Left | ScrollDirection::Right => "AXHorizontalScrollBar",
    };
    let mut current = el.clone();
    for _ in 0..=SCROLL_PARENTS {
        if let Some(found) = attr_element(&current, bar) {
            return Some(found);
        }
        current = attr_element(&current, "AXParent")?;
    }
    None
}

fn scroll(el: &Element, direction: ScrollDirection, amount: u32) -> Result<ActVia, PlatformError> {
    let bar = scroll_bar(el, direction).ok_or_else(|| {
        PlatformError::unsupported("the element is not inside anything that scrolls")
    })?;
    if !settable(&bar, "AXValue") {
        return Err(PlatformError::unsupported(
            "this view cannot be scrolled through accessibility",
        ));
    }
    let now = attr(&bar, "AXValue")
        .ok()
        .flatten()
        .and_then(|v| number(Some(&v)))
        .unwrap_or(0.0);
    let step = SCROLL_STEP * f64::from(amount.clamp(1, 20));
    let target = match direction {
        ScrollDirection::Up | ScrollDirection::Left => now - step,
        ScrollDirection::Down | ScrollDirection::Right => now + step,
    }
    .clamp(0.0, 1.0);
    set(&bar, "AXValue", &CFNumber::new_f64(target)).map_err(|e| ax_error(e, "scroll"))?;
    Ok(ActVia::UiaScroll)
}

fn focus(el: &AXUIElement, ax_role: &str) -> Result<ActVia, PlatformError> {
    if ax_role == "AXWindow" {
        perform(el, "AXRaise").map_err(|e| ax_error(e, "focus"))?;
    } else if settable(el, "AXFocused") {
        set_bool(el, "AXFocused", true, "focus")?;
    } else {
        return Err(PlatformError::unsupported("the element cannot take focus"));
    }
    Ok(ActVia::UiaFocus)
}

fn live_secure(el: &AXUIElement) -> Result<bool, PlatformError> {
    match attr(el, "AXRole") {
        Ok(role) => {
            let role = string(role.as_ref()).unwrap_or_default();
            let subrole = attr_string(el, "AXSubrole");
            // Unknown elements are treated as password fields (fail closed).
            Ok(role.is_empty() || is_secure(&role, subrole.as_deref()))
        }
        Err(e) => Err(ax_error(e, "reading the element")),
    }
}

pub(crate) fn run(
    state: &State,
    snapshot_id: &str,
    element_id: &str,
    op: Op,
) -> Result<ActVia, PlatformError> {
    let (node, _) = node(state, snapshot_id, element_id)?;
    let el = &node.element;
    if matches!(op, Op::SetValue(_) | Op::TypeText(_)) && (node.password || live_secure(el)?) {
        return Err(password_refusal());
    }
    if attr_bool(el, "AXEnabled") == Some(false) {
        return Err(PlatformError::new(
            ErrorKind::Disabled,
            "the element is disabled",
        ));
    }
    let role = node.ax_role.as_str();
    match op {
        Op::Invoke => press(el, "invoke").map(|()| ActVia::UiaInvoke),
        Op::Toggle => press(el, "toggle").map(|()| ActVia::UiaToggle),
        Op::Select => {
            if settable(el, "AXSelected") {
                set_bool(el, "AXSelected", true, "select")?;
            } else {
                press(el, "select")?;
            }
            Ok(ActVia::UiaSelect)
        }
        Op::Expand => expand_or_collapse(el, role, true).map(|()| ActVia::UiaExpand),
        Op::Collapse => expand_or_collapse(el, role, false).map(|()| ActVia::UiaCollapse),
        Op::Focus => focus(el, role),
        Op::SetValue(text) => set_value(el, role, &text),
        Op::Scroll(direction, amount) => scroll(el, direction, amount),
        Op::TypeText(text) => type_background(el, role, &text),
    }
}

fn ax_value_of<T>(
    kind: AXValueType,
    mut value: T,
) -> Option<objc2_core_foundation::CFRetained<AXValue>> {
    // SAFETY: `value` is a live `T` that matches `kind` (CGPoint or CGSize).
    unsafe { AXValue::new(kind, NonNull::from(&mut value).cast::<c_void>()) }
}

fn set_frame(window: &AXUIElement, frame: Rect) -> Result<(), PlatformError> {
    let position = ax_value_of(AXValueType::CGPoint, CGPoint::new(frame.x, frame.y))
        .ok_or_else(|| PlatformError::os("could not build a position"))?;
    let size = ax_value_of(AXValueType::CGSize, CGSize::new(frame.w, frame.h))
        .ok_or_else(|| PlatformError::os("could not build a size"))?;
    set(window, "AXPosition", &position).map_err(|e| ax_error(e, "move the window"))?;
    set(window, "AXSize", &size).map_err(|e| ax_error(e, "resize the window"))
}

fn press_button(window: &AXUIElement, button: &str, what: &str) -> Result<(), PlatformError> {
    let el = attr_element(window, button)
        .ok_or_else(|| PlatformError::unsupported(format!("the window has no {what} button")))?;
    press(&el, what)
}

/// Bring a window (and its app) to the front.
pub(crate) fn raise(pid: u32, number: u32) -> Result<(), PlatformError> {
    let window = find_window(pid, number)?;
    if attr_bool(&window, "AXMinimized") == Some(true) {
        set_bool(&window, "AXMinimized", false, "restore")?;
    }
    perform(&window, "AXRaise").map_err(|e| ax_error(e, "raise the window"))?;
    let _ = set(&window, "AXMain", cf_bool(true));
    if let Some(app) = application(pid) {
        let _ = set(&app, "AXFrontmost", cf_bool(true));
    }
    Ok(())
}

/// Minimize, maximize (fill the work area), restore (un-minimize, leave full screen) or close.
pub(crate) fn command(
    pid: u32,
    number: u32,
    command: WindowCommand,
    work_area: Option<Rect>,
) -> Result<(), PlatformError> {
    let window = find_window(pid, number)?;
    match command {
        WindowCommand::Minimize => set_bool(&window, "AXMinimized", true, "minimize"),
        WindowCommand::Maximize => {
            if attr_bool(&window, "AXMinimized") == Some(true) {
                set_bool(&window, "AXMinimized", false, "restore")?;
            }
            match work_area {
                Some(area) if !area.is_empty() => set_frame(&window, area),
                _ => press_button(&window, "AXZoomButton", "zoom"),
            }
        }
        WindowCommand::Restore => {
            if attr_bool(&window, "AXMinimized") == Some(true) {
                return set_bool(&window, "AXMinimized", false, "restore");
            }
            if attr_bool(&window, "AXFullScreen") == Some(true) {
                return set_bool(&window, "AXFullScreen", false, "leave full screen");
            }
            Ok(())
        }
        WindowCommand::Close => press_button(&window, "AXCloseButton", "close"),
    }
}

pub(crate) fn is_minimized(pid: u32, number: u32) -> Option<bool> {
    find_window(pid, number)
        .ok()
        .and_then(|w| attr_bool(&w, "AXMinimized"))
}
