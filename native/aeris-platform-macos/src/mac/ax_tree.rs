//! Accessibility snapshots (the window's element tree, bounded), probes of single elements and
//! the focused element. Runs on the AX worker. Password fields are flagged and their values never
//! read; elements outside the window or a scroll view's clip are left out with their subtree.

use aeris_platform::{ElementProbe, ErrorKind, PlatformError, TreeLimits};
use aeris_protocol::{Rect, UiElement};
use objc2_application_services::{AXError, AXUIElement};
use objc2_core_foundation::{CFArray, CFRetained, CFString, CFType};

use super::ax::{
    Element, Node, Snapshot, State, application, ax_error, attr, attr_element, attr_elements,
    attrs, boolean, names_array, number, point, rect_of, size, string, window_number,
};
use super::{display, windows};
use crate::coords::window_id;
use crate::roles::{
    actions_for, engine_role, is_secure, non_empty, reads_value, toggle_state, truncate_chars,
    value_is_state,
};

const NAME_MAX: usize = 200;
const ID_MAX: usize = 128;
const VALUE_MAX: usize = 200;
/// Children read per element at most (huge tables are cut, not walked).
const CHILDREN_MAX: usize = 400;

/// Attributes read for every element, in one message.
const ATTRS: [&str; 12] = [
    "AXRole",
    "AXSubrole",
    "AXTitle",
    "AXDescription",
    "AXIdentifier",
    "AXPosition",
    "AXSize",
    "AXEnabled",
    "AXFocused",
    "AXSelected",
    "AXExpanded",
    "AXPlaceholderValue",
];
const ROLE: usize = 0;
const SUBROLE: usize = 1;
const TITLE: usize = 2;
const DESCRIPTION: usize = 3;
const IDENTIFIER: usize = 4;
const POSITION: usize = 5;
const SIZE: usize = 6;
const ENABLED: usize = 7;
const FOCUSED: usize = 8;
const SELECTED: usize = 9;
const EXPANDED: usize = 10;
const PLACEHOLDER: usize = 11;

/// What Aeris knows about one element (the same reading for snapshots and probes, so a probe
/// compares like with like).
pub(crate) struct Described {
    pub ax_role: String,
    pub role: &'static str,
    pub name: Option<String>,
    pub value: Option<String>,
    pub automation_id: Option<String>,
    pub class_name: Option<String>,
    pub rect: Rect,
    pub enabled: bool,
    pub focused: bool,
    pub password: bool,
    pub checked: Option<bool>,
    pub expanded: Option<bool>,
    pub selected: Option<bool>,
}

fn value_text(value: Option<&CFRetained<CFType>>) -> Option<String> {
    string(value).or_else(|| {
        number(value).map(|n| {
            if n.fract() == 0.0 && n.abs() < 1e15 {
                format!("{}", n as i64)
            } else {
                format!("{n}")
            }
        })
    })
}

pub(crate) fn describe(el: &AXUIElement, names: &CFArray<CFString>) -> Result<Described, AXError> {
    let values = attrs(el, names)?;
    let get = |i: usize| values.get(i).and_then(Option::as_ref);
    let ax_role = string(get(ROLE)).unwrap_or_default();
    if ax_role.is_empty() {
        // An element without a role is gone or broken; treat it as gone.
        return Err(AXError::InvalidUIElement);
    }
    let subrole = string(get(SUBROLE));
    let password = is_secure(&ax_role, subrole.as_deref());
    let raw_value = if !password && reads_value(&ax_role) {
        attr(el, "AXValue")?
    } else {
        None
    };
    let state = value_is_state(&ax_role)
        .then(|| toggle_state(number(raw_value.as_ref()).map(|n| n.round() as i64)))
        .flatten();
    let value = if password || value_is_state(&ax_role) {
        None
    } else {
        non_empty(value_text(raw_value.as_ref()), VALUE_MAX)
    };
    let name = non_empty(string(get(TITLE)), NAME_MAX)
        .or_else(|| non_empty(string(get(DESCRIPTION)), NAME_MAX))
        .or_else(|| {
            (ax_role == "AXStaticText" || ax_role == "AXHeading")
                .then(|| value.clone())
                .flatten()
        })
        .or_else(|| non_empty(string(get(PLACEHOLDER)), NAME_MAX));
    let role = engine_role(&ax_role, subrole.as_deref());
    let expanded = boolean(get(EXPANDED)).or_else(|| {
        (ax_role == "AXDisclosureTriangle")
            .then_some(state)
            .flatten()
    });
    Ok(Described {
        role,
        name,
        value: value.map(|v| truncate_chars(&v, VALUE_MAX)),
        automation_id: non_empty(string(get(IDENTIFIER)), ID_MAX),
        class_name: Some(match &subrole {
            Some(sub) => format!("{ax_role}/{sub}"),
            None => ax_role.clone(),
        }),
        rect: rect_of(point(get(POSITION)), size(get(SIZE))),
        enabled: boolean(get(ENABLED)).unwrap_or(true),
        focused: boolean(get(FOCUSED)).unwrap_or(false),
        password,
        checked: (ax_role != "AXDisclosureTriangle").then_some(state).flatten(),
        expanded,
        selected: boolean(get(SELECTED)),
        ax_role,
    })
}

pub(crate) fn attr_names() -> CFRetained<CFArray<CFString>> {
    names_array(&ATTRS)
}

/// The AX window with this Quartz window number (number lookup, else the frame).
pub(crate) fn find_window(pid: u32, number: u32) -> Result<Element, PlatformError> {
    let app = application(pid)
        .ok_or_else(|| PlatformError::not_found(format!("{} has no app", window_id(number))))?;
    let candidates = attr_elements(&app, "AXWindows", 64);
    if let Some(found) = candidates
        .iter()
        .find(|w| window_number(w) == Some(number))
    {
        return Ok(found.clone());
    }
    let target = windows::by_number(number).map(|w| w.bounds);
    target
        .and_then(|bounds| {
            candidates
                .into_iter()
                .find(|w| same_frame(super::ax::frame(w), bounds))
        })
        .ok_or_else(|| {
            PlatformError::not_found(format!(
                "{} is not reachable through accessibility",
                window_id(number)
            ))
        })
}

fn same_frame(a: Rect, b: Rect) -> bool {
    (a.x - b.x).abs() <= 1.0
        && (a.y - b.y).abs() <= 1.0
        && (a.w - b.w).abs() <= 1.0
        && (a.h - b.h).abs() <= 1.0
}

/// Window to snapshot: the one asked for, else the focused window of the frontmost app.
fn target_window(number: Option<u32>) -> Result<(Element, Option<u32>), PlatformError> {
    if let Some(number) = number {
        let owner = windows::by_number(number)
            .ok_or_else(|| PlatformError::not_found(format!("{} is gone", window_id(number))))?;
        return Ok((find_window(owner.pid, number)?, Some(number)));
    }
    let (pid, _) = windows::frontmost_app()
        .ok_or_else(|| PlatformError::not_found("no app is in the foreground"))?;
    let app = application(pid).ok_or_else(|| PlatformError::not_found("no foreground app"))?;
    let window = attr_element(&app, "AXFocusedWindow")
        .or_else(|| attr_element(&app, "AXMainWindow"))
        .ok_or_else(|| PlatformError::not_found("no window is in the foreground"))?;
    let number = window_number(&window);
    Ok((window, number))
}

pub(crate) struct SnapshotOut {
    pub snapshot_id: String,
    pub window_number: Option<u32>,
    pub elements: Vec<UiElement>,
    pub truncated: bool,
    pub password_fields: u32,
}

struct Walk {
    names: CFRetained<CFArray<CFString>>,
    max_nodes: usize,
    max_depth: u32,
    elements: Vec<UiElement>,
    nodes: Vec<Node>,
    password_fields: u32,
}

impl Walk {
    fn visit(&mut self, el: &Element, depth: u32, clip: Rect) -> Result<Option<Rect>, AXError> {
        let d = describe(el, &self.names)?;
        let visible = !d.rect.is_empty() && d.rect.intersect(&clip).is_some();
        if depth > 0 && !visible {
            return Ok(None); // off-screen or clipped away, with its subtree
        }
        if d.password {
            self.password_fields += 1;
        }
        let id = format!("e{}", self.elements.len());
        self.elements.push(UiElement {
            id,
            role: d.role.to_string(),
            name: d.name,
            value: d.value,
            automation_id: d.automation_id,
            class_name: d.class_name,
            rect: d.rect,
            enabled: d.enabled,
            focused: Some(d.focused),
            password: Some(d.password),
            checked: d.checked,
            expanded: d.expanded,
            selected: d.selected,
            actions: actions_for(d.role, &d.ax_role),
            depth: Some(depth.min(64)),
        });
        let clip = if d.ax_role == "AXScrollArea" || depth == 0 {
            d.rect.intersect(&clip).unwrap_or(d.rect)
        } else {
            clip
        };
        self.nodes.push(Node {
            element: el.clone(),
            ax_role: d.ax_role,
            password: d.password,
        });
        Ok(Some(clip))
    }
}

pub(crate) fn snapshot(
    state: &mut State,
    number: Option<u32>,
    limits: TreeLimits,
) -> Result<SnapshotOut, PlatformError> {
    let (root, window_number) = target_window(number)?;
    let screen = display::active()?
        .iter()
        .map(|d| d.bounds)
        .reduce(|a, b| union(a, b))
        .unwrap_or_default();
    let mut walk = Walk {
        names: attr_names(),
        max_nodes: limits.max_nodes.clamp(10, 2000) as usize,
        max_depth: limits.max_depth.clamp(1, 64),
        elements: Vec::new(),
        nodes: Vec::new(),
        password_fields: 0,
    };
    let mut stack: Vec<(Element, u32, Rect)> = vec![(root, 0, screen)];
    let mut truncated = false;
    while let Some((el, depth, clip)) = stack.pop() {
        if walk.elements.len() >= walk.max_nodes {
            truncated = true;
            break;
        }
        let child_clip = match walk.visit(&el, depth, clip) {
            Ok(Some(c)) => c,
            Ok(None) => continue,
            Err(e) if depth == 0 => return Err(ax_error(e, "reading the window")),
            Err(_) => continue, // a child vanished while walking: skip it
        };
        if depth >= walk.max_depth {
            truncated |= !attr_elements(&el, "AXChildren", 1).is_empty();
            continue;
        }
        let room = walk.max_nodes.saturating_sub(walk.elements.len());
        let children = attr_elements(&el, "AXChildren", room.min(CHILDREN_MAX).max(1));
        for child in children.into_iter().rev() {
            stack.push((child, depth + 1, child_clip));
        }
    }
    let snapshot_id = state.ids.next_id();
    state.snapshots.insert(
        snapshot_id.clone(),
        Snapshot {
            window_number,
            nodes: walk.nodes,
        },
    );
    Ok(SnapshotOut {
        snapshot_id,
        window_number,
        elements: walk.elements,
        truncated,
        password_fields: walk.password_fields,
    })
}

fn union(a: Rect, b: Rect) -> Rect {
    let x = a.x.min(b.x);
    let y = a.y.min(b.y);
    let right = (a.x + a.w).max(b.x + b.w);
    let bottom = (a.y + a.h).max(b.y + b.h);
    Rect::new(x, y, right - x, bottom - y)
}

/// A snapshot element, or why it can no longer be used.
pub(crate) fn node<'a>(
    state: &'a State,
    snapshot_id: &str,
    element_id: &str,
) -> Result<(&'a Node, Option<u32>), PlatformError> {
    let snap = state.snapshots.get(snapshot_id).ok_or_else(|| {
        PlatformError::new(ErrorKind::Stale, format!("snapshot {snapshot_id} expired"))
    })?;
    let index: usize = element_id
        .strip_prefix('e')
        .and_then(|n| n.parse().ok())
        .ok_or_else(|| {
            PlatformError::not_found(format!("{element_id} is not in snapshot {snapshot_id}"))
        })?;
    let node = snap.nodes.get(index).ok_or_else(|| {
        PlatformError::not_found(format!("{element_id} is not in snapshot {snapshot_id}"))
    })?;
    Ok((node, snap.window_number))
}

fn offscreen(rect: Rect) -> bool {
    rect.is_empty()
        || display::active()
            .map(|ds| ds.iter().all(|d| rect.intersect(&d.bounds).is_none()))
            .unwrap_or(true)
}

fn probe_of(d: Described, window_number: Option<u32>) -> ElementProbe {
    ElementProbe {
        role: d.role.to_string(),
        name: d.name,
        automation_id: d.automation_id,
        offscreen: offscreen(d.rect),
        rect: d.rect,
        enabled: d.enabled,
        password: d.password,
        window_id: window_number.map(window_id),
    }
}

pub(crate) fn probe(
    state: &State,
    snapshot_id: &str,
    element_id: &str,
) -> Result<ElementProbe, PlatformError> {
    let (node, window_number) = node(state, snapshot_id, element_id)?;
    let d = describe(&node.element, &attr_names()).map_err(|e| match e {
        AXError::InvalidUIElement => PlatformError::new(
            ErrorKind::Stale,
            format!("{element_id} of {snapshot_id} is no longer known"),
        ),
        other => ax_error(other, "reading the element"),
    })?;
    Ok(probe_of(d, window_number))
}

pub(crate) fn focused(state: &State) -> Result<Option<ElementProbe>, PlatformError> {
    let Some(el) = attr_element(&state.system, "AXFocusedUIElement") else {
        return Ok(None);
    };
    let Ok(d) = describe(&el, &attr_names()) else {
        return Ok(None);
    };
    let window_number = attr_element(&el, "AXWindow").and_then(|w| window_number(&w));
    Ok(Some(probe_of(d, window_number)))
}
