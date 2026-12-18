//! Quitting: the host (and the engine) shut down before the process exits.

use std::sync::Arc;
use std::time::Duration;

use tauri::{AppHandle, Manager, RunEvent};

use crate::host_link;
use crate::state::Shell;

const SHUTDOWN_LIMIT: Duration = Duration::from_secs(15);

/// Shuts the host down, then exits. Later calls do nothing.
pub fn request_quit(app: &AppHandle) {
    let Some(shell) = app
        .try_state::<Arc<Shell>>()
        .map(|state| Arc::clone(state.inner()))
    else {
        app.exit(0);
        return;
    };
    if !shell.begin_quit() {
        return;
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        if tokio::time::timeout(SHUTDOWN_LIMIT, host_link::shutdown(&shell))
            .await
            .is_err()
        {
            tracing::warn!("the Aeris host did not stop in time");
        }
        app.exit(0);
    });
}

pub fn on_run_event(app: &AppHandle, event: RunEvent) {
    if let RunEvent::ExitRequested { code, api, .. } = event {
        match code {
            // Every window closed (they normally only hide): keep running in the tray.
            None => api.prevent_exit(),
            // An exit requested elsewhere: stop the host first unless that already happened.
            Some(_) => {
                let must_shut_down = app
                    .try_state::<Arc<Shell>>()
                    .is_some_and(|shell| !shell.is_quitting() && shell.host.is_linked());
                if must_shut_down {
                    api.prevent_exit();
                    request_quit(app);
                }
            }
        }
    }
}
