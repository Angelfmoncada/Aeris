//! macOS privacy permissions. Aeris never works around them: it checks them and answers
//! `Denied` with what the person has to allow, and the requests only show the system prompt.

use aeris_platform::{ErrorKind, PlatformError};
use objc2_application_services::{
    AXIsProcessTrusted, AXIsProcessTrustedWithOptions, kAXTrustedCheckOptionPrompt,
};
use objc2_core_foundation::{CFBoolean, CFDictionary};
use objc2_core_graphics::{
    CGPreflightListenEventAccess, CGPreflightPostEventAccess, CGPreflightScreenCaptureAccess,
    CGRequestListenEventAccess, CGRequestScreenCaptureAccess,
};

/// What the person has allowed Aeris to do (System Settings > Privacy & Security).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Permissions {
    /// Screen & System Audio Recording: needed to capture the screen and read window titles.
    pub screen_recording: bool,
    /// Accessibility: needed to read and operate apps and to send mouse and keyboard input.
    pub accessibility: bool,
    /// Input Monitoring: needed to notice the person taking over (and so for Control mode).
    pub input_monitoring: bool,
}

pub(crate) fn current() -> Permissions {
    Permissions {
        screen_recording: CGPreflightScreenCaptureAccess(),
        accessibility: accessibility_trusted(),
        input_monitoring: CGPreflightListenEventAccess(),
    }
}

fn accessibility_trusted() -> bool {
    // SAFETY: a plain trust query without arguments.
    unsafe { AXIsProcessTrusted() }
}

pub(crate) fn request_screen_recording() -> bool {
    CGRequestScreenCaptureAccess()
}

pub(crate) fn request_input_monitoring() -> bool {
    CGRequestListenEventAccess()
}

/// Asks macOS to show its Accessibility prompt (if not trusted yet); returns the current state.
pub(crate) fn request_accessibility() -> bool {
    // SAFETY: reading an immutable CFString constant exported by HIServices.
    let key = unsafe { kAXTrustedCheckOptionPrompt };
    let options = CFDictionary::from_slices(&[key], &[CFBoolean::new(true)]);
    // SAFETY: the options dictionary maps the documented prompt key to a CFBoolean.
    unsafe { AXIsProcessTrustedWithOptions(Some(options.as_opaque())) }
}

/// A macOS privacy permission (TCC) that Aeris needs is missing. The message names the
/// permission and where the person turns it on.
fn missing_permission(message: &str) -> PlatformError {
    PlatformError::new(ErrorKind::PermissionDenied, message)
}

pub(crate) fn require_screen_recording() -> Result<(), PlatformError> {
    if CGPreflightScreenCaptureAccess() {
        Ok(())
    } else {
        Err(missing_permission(
            "macOS has not allowed Aeris to record the screen: turn on Aeris in System Settings > \
             Privacy & Security > Screen & System Audio Recording",
        ))
    }
}

pub(crate) fn require_accessibility() -> Result<(), PlatformError> {
    if accessibility_trusted() {
        Ok(())
    } else {
        Err(missing_permission(
            "macOS has not allowed Aeris to use accessibility: turn on Aeris in System Settings > \
             Privacy & Security > Accessibility",
        ))
    }
}

/// Posting mouse and keyboard events (part of the Accessibility permission).
pub(crate) fn require_input_posting() -> Result<(), PlatformError> {
    if CGPreflightPostEventAccess() {
        Ok(())
    } else {
        Err(missing_permission(
            "macOS has not allowed Aeris to control the mouse and keyboard: turn on Aeris in \
             System Settings > Privacy & Security > Accessibility",
        ))
    }
}

pub(crate) fn require_input_monitoring() -> Result<(), PlatformError> {
    if CGPreflightListenEventAccess() {
        Ok(())
    } else {
        Err(missing_permission(
            "macOS has not allowed Aeris to watch the keyboard and mouse, so it cannot notice you \
             taking over: turn on Aeris in System Settings > Privacy & Security > Input Monitoring",
        ))
    }
}
