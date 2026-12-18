//! Tray icon (Windows) / menu bar item (macOS, template icon): open Aeris, show or hide the
//! assistant, pause the current task, emergency stop and quit. Labels follow the UI language.

use std::sync::Arc;

use serde_json::json;
use tauri::menu::{IsMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager, Wry};

use crate::app_windows;
use crate::config::Language;
use crate::events::MAIN;
use crate::i18n::{self, TrayLabels, UiLang};
use crate::lifecycle;
use crate::locks::lock;
use crate::state::{self, Shell};
use crate::warnings::Warning;

const TRAY_ID: &str = "aeris";
const OPEN: &str = "aeris.open";
const TOGGLE_ASSISTANT: &str = "aeris.assistant";
const PAUSE: &str = "aeris.pause";
const STOP: &str = "aeris.stop";
const QUIT: &str = "aeris.quit";

/// Menu item calls wait for the UI thread, which also takes the tray lock (menu events), so
/// they are made on clones of the items after the lock is released.
#[derive(Clone)]
struct Items {
    open: MenuItem<Wry>,
    assistant: MenuItem<Wry>,
    pause: MenuItem<Wry>,
    stop: MenuItem<Wry>,
    quit: MenuItem<Wry>,
}

pub struct TrayHandles {
    items: Items,
    /// Kept so the icon lives as long as the shell.
    _icon: TrayIcon<Wry>,
    /// The task "Pause task" acts on.
    pause_target: Option<String>,
}

pub fn create(app: &AppHandle, lang: UiLang) -> tauri::Result<TrayHandles> {
    let labels = i18n::tray_labels(lang);
    let open = MenuItem::with_id(app, OPEN, labels.open, true, None::<&str>)?;
    let assistant = MenuItem::with_id(app, TOGGLE_ASSISTANT, labels.assistant, true, None::<&str>)?;
    let pause = MenuItem::with_id(app, PAUSE, labels.pause, false, None::<&str>)?;
    let stop = MenuItem::with_id(app, STOP, labels.stop, true, None::<&str>)?;
    let quit = MenuItem::with_id(app, QUIT, labels.quit, true, None::<&str>)?;
    let first_separator = PredefinedMenuItem::separator(app)?;
    let second_separator = PredefinedMenuItem::separator(app)?;
    let items: [&dyn IsMenuItem<Wry>; 7] = [
        &open,
        &assistant,
        &first_separator,
        &pause,
        &stop,
        &second_separator,
        &quit,
    ];
    let menu = Menu::with_items(app, &items)?;
    let builder = TrayIconBuilder::with_id(TRAY_ID)
        .menu(&menu)
        .tooltip("Aeris")
        .on_menu_event(on_menu_event)
        .on_tray_icon_event(on_tray_icon_event);
    #[cfg(target_os = "macos")]
    let builder = builder.icon_templated(tauri::include_image!("icons/tray-template.png"));
    #[cfg(not(target_os = "macos"))]
    let builder = builder
        .icon(tauri::include_image!("icons/32x32.png"))
        .show_menu_on_left_click(false);
    let icon = builder.build(app)?;
    Ok(TrayHandles {
        items: Items {
            open,
            assistant,
            pause,
            stop,
            quit,
        },
        _icon: icon,
        pause_target: None,
    })
}

fn set_labels(items: &Items, labels: TrayLabels) -> tauri::Result<()> {
    items.open.set_text(labels.open)?;
    items.assistant.set_text(labels.assistant)?;
    items.pause.set_text(labels.pause)?;
    items.stop.set_text(labels.stop)?;
    items.quit.set_text(labels.quit)
}

/// The UI language changed. Not to be called on the UI thread.
pub fn relabel(shell: &Shell, language: Language) {
    let labels = i18n::tray_labels(i18n::current(language));
    let items = lock(&shell.tray)
        .as_ref()
        .map(|handles| handles.items.clone());
    if let Some(items) = items
        && let Err(error) = set_labels(&items, labels)
    {
        tracing::warn!("could not relabel the tray menu: {error}");
    }
}

/// "Pause task" is enabled while a task can be paused. Not to be called on the UI thread.
pub fn set_pausable(shell: &Shell, task_id: Option<String>) {
    let enable = task_id.is_some();
    let pause = {
        let mut tray = lock(&shell.tray);
        match tray.as_mut() {
            Some(handles) if handles.pause_target != task_id => {
                handles.pause_target = task_id;
                handles.items.pause.clone()
            }
            _ => return,
        }
    };
    if let Err(error) = pause.set_enabled(enable) {
        tracing::warn!("could not update the tray menu: {error}");
    }
}

fn shell_of(app: &AppHandle) -> Option<Arc<Shell>> {
    app.try_state::<Arc<Shell>>()
        .map(|state| Arc::clone(state.inner()))
}

fn on_menu_event(app: &AppHandle, event: MenuEvent) {
    match event.id().as_ref() {
        OPEN => open_main(app),
        TOGGLE_ASSISTANT => {
            if let Err(error) = app_windows::toggle_assistant(app) {
                tracing::warn!("could not toggle the assistant: {error}");
            }
        }
        PAUSE => pause_current_task(app),
        STOP => emergency_stop(app),
        QUIT => lifecycle::request_quit(app),
        _ => {}
    }
}

fn on_tray_icon_event(tray: &TrayIcon<Wry>, event: TrayIconEvent) {
    // On macOS a click opens the menu; elsewhere a left click opens Aeris.
    if cfg!(target_os = "macos") {
        return;
    }
    if let TrayIconEvent::Click {
        button: MouseButton::Left,
        button_state: MouseButtonState::Up,
        ..
    } = event
    {
        open_main(tray.app_handle());
    }
}

fn open_main(app: &AppHandle) {
    if let Err(error) = app_windows::show(app, MAIN, true) {
        tracing::warn!("could not open the main window: {error}");
    }
}

fn pause_current_task(app: &AppHandle) {
    let Some(shell) = shell_of(app) else {
        return;
    };
    let Some(task_id) = lock(&shell.tray)
        .as_ref()
        .and_then(|handles| handles.pause_target.clone())
    else {
        return;
    };
    tauri::async_runtime::spawn(async move {
        if let Err(error) = shell
            .call("task.pause", json!({ "task_id": task_id }))
            .await
        {
            shell.warn(Warning::new("pause_failed", error.message), false);
        }
    });
}

fn emergency_stop(app: &AppHandle) {
    match shell_of(app).and_then(|shell| shell.host.get()) {
        Some(host) => host.emergency_stop(),
        None => tracing::info!(
            "emergency stop: {}; nothing is running",
            state::HOST_NOT_RUNNING
        ),
    }
}
