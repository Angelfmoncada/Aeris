//! Running AppKit and Carbon work on the main thread. The Aeris desktop app runs the main event
//! loop, so work queued there runs promptly; when nothing services the main queue the caller gets
//! a timeout instead of hanging.

use std::sync::mpsc;
use std::time::Duration;

use aeris_platform::{ErrorKind, PlatformError};
use dispatch2::DispatchQueue;
use objc2::MainThreadMarker;

/// Run `work` on the main thread and wait for its answer.
pub(crate) fn on_main<R, F>(timeout: Duration, work: F) -> Result<R, PlatformError>
where
    R: Send + 'static,
    F: FnOnce(MainThreadMarker) -> R + Send + 'static,
{
    if let Some(mtm) = MainThreadMarker::new() {
        return Ok(work(mtm));
    }
    let (tx, rx) = mpsc::sync_channel(1);
    DispatchQueue::main().exec_async(move || {
        if let Some(mtm) = MainThreadMarker::new() {
            let _ = tx.send(work(mtm));
        }
    });
    rx.recv_timeout(timeout).map_err(|_| {
        PlatformError::new(
            ErrorKind::Timeout,
            "the macOS main thread did not answer (is the app's event loop running?)",
        )
    })
}
