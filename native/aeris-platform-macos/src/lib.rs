//! macOS adapter of the Aeris host (macOS 14+): screen capture (ScreenCaptureKit), the
//! accessibility tree (AX), real input (CGEvent), takeover watching (event tap), global hotkeys,
//! the launcher (NSWorkspace) and native speech (AVSpeechSynthesizer).
//!
//! Coordinates are macOS global points (origin at the top-left corner of the main display, y
//! growing down), the space CGEvent and the window list use. Captures can carry more pixels than
//! points (Retina): the host scales by region, never by image size.
//!
//! The pure logic (role mapping, key codes, coordinates, takeover detection, launch and voice
//! rules) builds everywhere so its tests run on any machine; everything that calls macOS is
//! compiled on macOS only.
#![cfg_attr(not(target_os = "macos"), allow(dead_code))]

mod coords;
mod input_rules;
mod keymap;
mod launch_rules;
mod roles;
mod speech_rules;
mod takeover;

#[cfg(target_os = "macos")]
mod mac;

#[cfg(target_os = "macos")]
pub use mac::{INJECT_TAG, MacDesktop, Permissions};
