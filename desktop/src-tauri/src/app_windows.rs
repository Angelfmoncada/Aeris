//! The main and assistant windows: creation, placement, show/hide and their window events.
//! Closing either one only hides it; Aeris keeps running in the tray / menu bar.

use std::sync::Arc;
use std::time::Duration;

use tauri::{
    AppHandle, Manager, Monitor, PhysicalPosition, PhysicalSize, UserAttentionType, WebviewUrl,
    WebviewWindow, WebviewWindowBuilder, Window, WindowEvent,
};

use crate::config::ScreenPosition;
use crate::events::{ASSISTANT, MAIN};
use crate::locks::lock;
use crate::overlay;
use crate::placement::{self, PxRect};
use crate::state::Shell;

const MAIN_SIZE: (f64, f64) = (1100.0, 720.0);
const MAIN_MIN_SIZE: (f64, f64) = (860.0, 560.0);
const ASSISTANT_SIZE: (f64, f64) = (380.0, 132.0);
/// The assistant position is saved once the window has stopped moving for this long.
const SAVE_POSITION_AFTER: Duration = Duration::from_millis(600);

#[derive(Debug, Default)]
pub struct AssistantTracker {
    /// Last physical size and the scale factor it was measured at.
    size: Option<(PhysicalSize<u32>, f64)>,
    moves: u64,
}

pub fn create_main(app: &AppHandle) -> tauri::Result<WebviewWindow> {
    let builder = WebviewWindowBuilder::new(app, MAIN, WebviewUrl::App("index.html".into()))
        .title("Aeris")
        .inner_size(MAIN_SIZE.0, MAIN_SIZE.1)
        .min_inner_size(MAIN_MIN_SIZE.0, MAIN_MIN_SIZE.1)
        .center()
        .visible(true)
        .content_protected(true);
    #[cfg(target_os = "macos")]
    let builder = builder
        .title_bar_style(tauri::TitleBarStyle::Overlay)
        .hidden_title(true);
    #[cfg(not(target_os = "macos"))]
    let builder = builder.decorations(false);
    builder.build()
}

pub fn create_assistant(
    app: &AppHandle,
    shell: &Shell,
    saved: Option<ScreenPosition>,
) -> tauri::Result<WebviewWindow> {
    let window =
        WebviewWindowBuilder::new(app, ASSISTANT, WebviewUrl::App("assistant.html".into()))
            .title("Aeris")
            .inner_size(ASSISTANT_SIZE.0, ASSISTANT_SIZE.1)
            .resizable(false)
            .maximizable(false)
            .minimizable(false)
            .decorations(false)
            .transparent(true)
            .shadow(false)
            .always_on_top(true)
            .skip_taskbar(true)
            .visible_on_all_workspaces(true)
            .focused(false)
            .visible(false)
            .content_protected(true)
            .build()?;
    place_assistant(&window, saved)?;
    let size = window.inner_size()?;
    let scale = window.scale_factor()?;
    lock(&shell.assistant).size = Some((size, scale));
    Ok(window)
}

fn work_area(monitor: &Monitor) -> PxRect {
    let area = monitor.work_area();
    PxRect {
        x: area.position.x,
        y: area.position.y,
        width: area.size.width,
        height: area.size.height,
    }
}

/// The saved position while it is still on a screen, else the bottom-right corner of the
/// primary work area.
fn place_assistant(window: &WebviewWindow, saved: Option<ScreenPosition>) -> tauri::Result<()> {
    let outer = window.outer_size()?;
    let size = (outer.width, outer.height);
    let screens: Vec<PxRect> = window.available_monitors()?.iter().map(work_area).collect();
    let position = match saved {
        Some(saved) if placement::is_on_screen((saved.x, saved.y), size, &screens) => {
            (saved.x, saved.y)
        }
        _ => match window.primary_monitor()? {
            Some(monitor) => placement::default_position(
                work_area(&monitor),
                size,
                placement::margin_px(monitor.scale_factor()),
            ),
            None => return Ok(()),
        },
    };
    window.set_position(PhysicalPosition::new(position.0, position.1))
}

pub fn move_assistant(app: &AppHandle, position: ScreenPosition) -> tauri::Result<()> {
    match app.get_webview_window(ASSISTANT) {
        Some(window) => window.set_position(PhysicalPosition::new(position.x, position.y)),
        None => Ok(()),
    }
}

/// Shows `main` or `assistant`. `focus` only for actions the user just took: bringing a window
/// to the front can make the OS steal the foreground, which must never happen on the engine's
/// initiative.
pub fn show(app: &AppHandle, label: &str, focus: bool) -> tauri::Result<()> {
    let Some(window) = app.get_webview_window(label) else {
        return Ok(());
    };
    if window.is_minimized()? {
        window.unminimize()?;
    }
    window.show()?;
    if focus {
        window.set_focus()?;
    }
    Ok(())
}

/// A second launch of Aeris. Windows lets that new process, not this one, take the foreground,
/// and forcing it would take a synthetic key press (no input is ever injected outside the host).
/// The main window is shown and, if it stays in the background, its taskbar button flashes.
pub fn reveal_main(app: &AppHandle) -> tauri::Result<()> {
    show(app, MAIN, false)?;
    match app.get_webview_window(MAIN) {
        Some(window) if !window.is_focused()? => {
            window.request_user_attention(Some(UserAttentionType::Informational))
        }
        _ => Ok(()),
    }
}

pub fn hide(app: &AppHandle, label: &str) -> tauri::Result<()> {
    match app.get_webview_window(label) {
        Some(window) => window.hide(),
        None => Ok(()),
    }
}

pub fn toggle_assistant(app: &AppHandle) -> tauri::Result<()> {
    let Some(window) = app.get_webview_window(ASSISTANT) else {
        return Ok(());
    };
    if window.is_visible()? {
        window.hide()
    } else {
        window.show()?;
        window.set_focus()
    }
}

pub fn on_window_event(window: &Window, event: &WindowEvent) {
    let label = window.label();
    match event {
        WindowEvent::CloseRequested { api, .. } => {
            if label == MAIN || label == ASSISTANT {
                api.prevent_close();
                if let Err(error) = window.hide() {
                    tracing::warn!("could not hide {label}: {error}");
                }
            } else if overlay::index_of(label).is_some() {
                api.prevent_close();
            }
        }
        WindowEvent::Moved(position) if label == ASSISTANT => assistant_moved(window, *position),
        WindowEvent::Resized(size) if label == ASSISTANT => assistant_resized(window, *size),
        _ => {}
    }
}

fn shell_of(window: &Window) -> Option<Arc<Shell>> {
    window
        .try_state::<Arc<Shell>>()
        .map(|state| Arc::clone(state.inner()))
}

/// Saves where the user left the assistant, once it stops moving and only while it is shown.
fn assistant_moved(window: &Window, position: PhysicalPosition<i32>) {
    let Some(shell) = shell_of(window) else {
        return;
    };
    let generation = {
        let mut tracker = lock(&shell.assistant);
        tracker.moves += 1;
        tracker.moves
    };
    let app = window.app_handle().clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(SAVE_POSITION_AFTER).await;
        if lock(&shell.assistant).moves != generation {
            return;
        }
        let visible = app
            .get_webview_window(ASSISTANT)
            .and_then(|w| w.is_visible().ok())
            .unwrap_or(false);
        if !visible {
            return;
        }
        let saved = Some(ScreenPosition {
            x: position.x,
            y: position.y,
        });
        if let Err(error) = shell
            .config
            .update(|config| config.with_assistant_position(saved))
        {
            tracing::warn!("could not save the assistant position: {error}");
        }
    });
}

/// The UI switches the assistant between its compact and expanded sizes; keep it on screen.
/// Size changes that only follow a DPI change (same logical size) are ignored.
fn assistant_resized(window: &Window, size: PhysicalSize<u32>) {
    let Some(shell) = shell_of(window) else {
        return;
    };
    let Ok(scale) = window.scale_factor() else {
        return;
    };
    let previous = lock(&shell.assistant).size.replace((size, scale));
    let Some((old_size, old_scale)) = previous else {
        return;
    };
    let logical = |pixels: u32, scale: f64| f64::from(pixels) / scale;
    let changed = (logical(size.width, scale) - logical(old_size.width, old_scale)).abs() > 0.5
        || (logical(size.height, scale) - logical(old_size.height, old_scale)).abs() > 0.5;
    if !changed || size.width == 0 || size.height == 0 || old_size.height == 0 {
        return;
    }
    if let Err(error) = reanchor(window, old_size, size) {
        tracing::debug!("could not keep the assistant on screen: {error}");
    }
}

fn reanchor(window: &Window, old: PhysicalSize<u32>, new: PhysicalSize<u32>) -> tauri::Result<()> {
    let Some(monitor) = window.current_monitor()? else {
        return Ok(());
    };
    let position = window.outer_position()?;
    let target = placement::fit_after_resize(
        (position.x, position.y),
        (old.width, old.height),
        (new.width, new.height),
        work_area(&monitor),
        placement::margin_px(monitor.scale_factor()),
    );
    if target != (position.x, position.y) {
        window.set_position(PhysicalPosition::new(target.0, target.1))?;
    }
    Ok(())
}
