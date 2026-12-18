//! Windows adapter of the Aeris host: screen capture (Desktop Duplication and Windows Graphics
//! Capture, with a GDI fallback), UI Automation, real input (SendInput), takeover hooks and
//! global hotkeys, the shell launcher, native speech, and the WASAPI microphone and speaker.
//!
//! The portable tables (control types, virtual keys) build everywhere so their tests run on any
//! machine; everything that calls Windows is compiled on Windows only.
#![cfg_attr(not(windows), allow(dead_code))]

mod keymap;
mod roles;
#[cfg(windows)]
mod win;

#[cfg(windows)]
pub use win::{INJECT_TAG, WindowsDesktop};
