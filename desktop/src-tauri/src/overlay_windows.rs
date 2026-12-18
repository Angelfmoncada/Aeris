//! Overlay windows, one per monitor (`overlay-<n>`): transparent, always on top, click-through,
//! never focusable and excluded from capture.
//!
//! They are created visible but "parked" as a 1×1 px window at their monitor's origin, expanded
//! to the whole monitor while an indication (`ui.point`) is pending, and parked again on
//! `ui.clear` or when the longest pending indication expires. Moving and resizing never
//! activate a window, whereas showing a hidden one would (the windowing layer shows with
//! SW_SHOW on Windows), so overlays are never hidden and can never take the keyboard focus.

use std::collections::{BTreeSet, HashMap};
use std::time::{Duration, Instant};

use aeris_protocol::UiPoint;
use serde_json::Value;
use tauri::{
    AppHandle, Manager, Monitor, PhysicalPosition, PhysicalSize, WebviewUrl, WebviewWindow,
    WebviewWindowBuilder,
};

use crate::bridge::{self, UiEvent, UiSender};
use crate::events::{self, MethodPayload, OVERLAY};
use crate::locks::lock;
use crate::overlay::{self, HideSchedule, MonitorGeometry};
use crate::state::Shell;

const PARKED: PhysicalSize<u32> = PhysicalSize {
    width: 1,
    height: 1,
};

#[derive(Debug, Default)]
pub struct OverlayState {
    monitors: Vec<MonitorGeometry>,
    schedules: HashMap<usize, HideSchedule>,
    expanded: BTreeSet<usize>,
}

fn geometry(monitor: &Monitor) -> MonitorGeometry {
    MonitorGeometry {
        x: monitor.position().x,
        y: monitor.position().y,
        width: monitor.size().width,
        height: monitor.size().height,
        scale: monitor.scale_factor(),
    }
}

fn build(app: &AppHandle, label: &str) -> tauri::Result<WebviewWindow> {
    let window = WebviewWindowBuilder::new(app, label, WebviewUrl::App("overlay.html".into()))
        .title("Aeris")
        .inner_size(1.0, 1.0)
        .decorations(false)
        .transparent(true)
        .shadow(false)
        .resizable(false)
        .maximizable(false)
        .minimizable(false)
        .closable(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .visible_on_all_workspaces(true)
        .focusable(false)
        .focused(false)
        .visible(true)
        .content_protected(true)
        .build()?;
    window.set_ignore_cursor_events(true)?;
    Ok(window)
}

fn place(window: &WebviewWindow, monitor: &MonitorGeometry, expanded: bool) -> tauri::Result<()> {
    window.set_position(PhysicalPosition::new(monitor.x, monitor.y))?;
    window.set_size(if expanded {
        PhysicalSize::new(monitor.width, monitor.height)
    } else {
        PARKED
    })
}

/// Makes the overlay windows match the monitors. Returns the labels of windows created now.
pub fn sync(app: &AppHandle, shell: &Shell) -> tauri::Result<Vec<String>> {
    let monitors: Vec<MonitorGeometry> = app.available_monitors()?.iter().map(geometry).collect();
    let mut state = lock(&shell.overlays);
    let mut created = Vec::new();
    for (index, monitor) in monitors.iter().enumerate() {
        let label = overlay::label(index);
        match app.get_webview_window(&label) {
            None => {
                let window = build(app, &label)?;
                place(&window, monitor, false)?;
                created.push(label);
            }
            Some(window) if state.monitors.get(index) != Some(monitor) => {
                place(&window, monitor, state.expanded.contains(&index))?;
            }
            Some(_) => {}
        }
    }
    for (label, window) in app.webview_windows() {
        if let Some(index) = overlay::index_of(&label)
            && index >= monitors.len()
        {
            window.destroy()?;
            state.schedules.remove(&index);
            state.expanded.remove(&index);
        }
    }
    state.monitors = monitors;
    Ok(created)
}

/// `ui.point`: expands the overlay of the monitor the indication belongs to and forwards it
/// there. Returns the labels of overlays created for new monitors.
pub fn point(app: &AppHandle, shell: &Shell, params: &Value) -> Result<Vec<String>, String> {
    let indication: UiPoint =
        serde_json::from_value(params.clone()).map_err(|e| format!("invalid ui.point: {e}"))?;
    let anchor = overlay::anchor(&indication)
        .ok_or_else(|| "ui.point has neither a usable point nor a rectangle".to_string())?;
    let created = sync(app, shell).map_err(|e| e.to_string())?;
    let (label, index, generation, delay) = {
        let mut state = lock(&shell.overlays);
        let index = overlay::route(
            &state.monitors,
            anchor,
            indication.rect,
            overlay::POINT_SPACE,
        )
        .ok_or_else(|| "no monitor is available".to_string())?;
        let monitor = *state
            .monitors
            .get(index)
            .ok_or_else(|| "the monitor list changed".to_string())?;
        let label = overlay::label(index);
        let window = app
            .get_webview_window(&label)
            .ok_or_else(|| format!("{label} does not exist"))?;
        if !state.expanded.contains(&index) {
            place(&window, &monitor, true).map_err(|e| e.to_string())?;
            state.expanded.insert(index);
        }
        let (generation, delay) = state
            .schedules
            .entry(index)
            .or_default()
            .extend(Instant::now(), overlay::clamp_ttl(indication.ttl_ms));
        (label, index, generation, delay)
    };
    events::emit_to_label(
        app,
        &label,
        OVERLAY,
        MethodPayload {
            method: "ui.point",
            params,
        },
    );
    schedule_expiry(&shell.events, index, generation, delay);
    Ok(created)
}

/// `ui.clear`: every overlay drops its indications and is parked.
pub fn clear(app: &AppHandle, shell: &Shell, params: &Value) {
    events::emit_overlays(
        app,
        OVERLAY,
        MethodPayload {
            method: "ui.clear",
            params,
        },
    );
    let (expanded, monitors) = {
        let mut state = lock(&shell.overlays);
        state.schedules.values_mut().for_each(HideSchedule::clear);
        (std::mem::take(&mut state.expanded), state.monitors.clone())
    };
    for index in expanded {
        park(app, &monitors, index);
    }
}

/// A hide timer fired: park the overlay if nothing newer is pending.
pub fn expire(app: &AppHandle, shell: &Shell, index: usize, generation: u64) {
    let monitors = {
        let mut state = lock(&shell.overlays);
        let due = state
            .schedules
            .get_mut(&index)
            .is_some_and(|schedule| schedule.expire(generation, Instant::now()));
        if !(due && state.expanded.remove(&index)) {
            return;
        }
        state.monitors.clone()
    };
    park(app, &monitors, index);
}

fn park(app: &AppHandle, monitors: &[MonitorGeometry], index: usize) {
    let window = app.get_webview_window(&overlay::label(index));
    if let (Some(window), Some(monitor)) = (window, monitors.get(index))
        && let Err(error) = place(&window, monitor, false)
    {
        tracing::debug!("could not park overlay {index}: {error}");
    }
}

fn schedule_expiry(events: &UiSender, index: usize, generation: u64, delay: Duration) {
    let events = events.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(delay).await;
        bridge::send(&events, UiEvent::OverlayExpired { index, generation });
    });
}
