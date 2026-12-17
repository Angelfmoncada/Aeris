//! Real mouse and keyboard through SendInput (control mode only). Every injected event carries
//! [`INJECT_TAG`] so the takeover hooks can tell Aeris's input from the user's. Anything Aeris
//! presses is tracked so it can always be released.

use std::collections::BTreeSet;
use std::sync::Mutex;

use aeris_platform::geometry::to_absolute_input;
use aeris_platform::{KeyCombo, PlatformError};
use aeris_protocol::{MouseButton, Point, Rect, ScrollDirection};
use windows::Win32::Foundation::POINT;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBD_EVENT_FLAGS, KEYBDINPUT,
    KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, KEYEVENTF_UNICODE, MAPVK_VK_TO_VSC, MOUSE_EVENT_FLAGS,
    MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_HWHEEL, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP,
    MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP, MOUSEEVENTF_MOVE, MOUSEEVENTF_RIGHTDOWN,
    MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_VIRTUALDESK, MOUSEEVENTF_WHEEL, MOUSEINPUT, MapVirtualKeyW,
    SendInput, VIRTUAL_KEY,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetCursorPos, GetSystemMetrics, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN,
    SM_YVIRTUALSCREEN, SetCursorPos,
};

use super::util::DpiScope;
use crate::keymap::{vk_for_key, vk_for_modifier, vk_name};

/// dwExtraInfo marker of Aeris's injected input ("AE15" + version nibble).
pub const INJECT_TAG: usize = 0xAE15_0001;

const WHEEL_DELTA: i32 = 120;
/// How long the takeover hook treats a move to the corrected position as Aeris's own.
const CORRECTION_WINDOW: std::time::Duration = std::time::Duration::from_millis(250);

/// Final-pixel corrections (SetCursorPos) carry no injection flag or tag: the takeover hook
/// recognizes them by position and time instead.
static EXPECTED_MOVE: Mutex<Option<(i32, i32, std::time::Instant)>> = Mutex::new(None);

#[cfg(test)]
pub(crate) fn expected_move_for_tests()
-> std::sync::LockResult<std::sync::MutexGuard<'static, Option<(i32, i32, std::time::Instant)>>> {
    EXPECTED_MOVE.lock()
}

pub(crate) fn is_expected_move(p: (i32, i32)) -> bool {
    EXPECTED_MOVE
        .lock()
        .ok()
        .and_then(|m| *m)
        .is_some_and(|(x, y, at)| (x, y) == p && at.elapsed() <= CORRECTION_WINDOW)
}
const TEXT_CHUNK: usize = 48;

#[derive(Debug, Default)]
struct Held {
    keys: BTreeSet<u16>,
    buttons: BTreeSet<u8>,
}

#[derive(Debug, Default)]
pub(crate) struct Injector {
    held: Mutex<Held>,
}

fn button_code(button: MouseButton) -> u8 {
    match button {
        MouseButton::Left => 0,
        MouseButton::Right => 1,
        MouseButton::Middle => 2,
    }
}

fn button_flags(code: u8, down: bool) -> MOUSE_EVENT_FLAGS {
    match (code, down) {
        (0, true) => MOUSEEVENTF_LEFTDOWN,
        (0, false) => MOUSEEVENTF_LEFTUP,
        (1, true) => MOUSEEVENTF_RIGHTDOWN,
        (1, false) => MOUSEEVENTF_RIGHTUP,
        (_, true) => MOUSEEVENTF_MIDDLEDOWN,
        (_, false) => MOUSEEVENTF_MIDDLEUP,
    }
}

fn button_name(code: u8) -> &'static str {
    match code {
        0 => "mouse_left",
        1 => "mouse_right",
        _ => "mouse_middle",
    }
}

fn mouse(dx: i32, dy: i32, data: i32, flags: MOUSE_EVENT_FLAGS) -> INPUT {
    INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx,
                dy,
                mouseData: data as u32,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: INJECT_TAG,
            },
        },
    }
}

fn key_event(vk: u16, scan: u16, flags: KEYBD_EVENT_FLAGS) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(vk),
                wScan: scan,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: INJECT_TAG,
            },
        },
    }
}

fn vk_event(vk: u16, extended: bool, up: bool) -> INPUT {
    // SAFETY: pure table lookup.
    let scan = unsafe { MapVirtualKeyW(u32::from(vk), MAPVK_VK_TO_VSC) } as u16;
    let mut flags = KEYBD_EVENT_FLAGS(0);
    if extended {
        flags |= KEYEVENTF_EXTENDEDKEY;
    }
    if up {
        flags |= KEYEVENTF_KEYUP;
    }
    key_event(vk, scan, flags)
}

fn send(inputs: &[INPUT]) -> Result<(), PlatformError> {
    if inputs.is_empty() {
        return Ok(());
    }
    // SAFETY: `inputs` is a valid slice of initialized INPUT structures.
    let sent = unsafe { SendInput(inputs, std::mem::size_of::<INPUT>() as i32) };
    if sent as usize != inputs.len() {
        return Err(PlatformError::os(format!(
            "Windows accepted {sent} of {} input events (input may be blocked by a secure desktop or UIPI)",
            inputs.len()
        )));
    }
    Ok(())
}

fn virtual_desktop() -> Rect {
    // SAFETY: plain metric queries.
    unsafe {
        Rect::new(
            f64::from(GetSystemMetrics(SM_XVIRTUALSCREEN)),
            f64::from(GetSystemMetrics(SM_YVIRTUALSCREEN)),
            f64::from(GetSystemMetrics(SM_CXVIRTUALSCREEN)),
            f64::from(GetSystemMetrics(SM_CYVIRTUALSCREEN)),
        )
    }
}

pub(crate) fn cursor() -> Result<Point, PlatformError> {
    let _dpi = DpiScope::per_monitor();
    let mut p = POINT::default();
    // SAFETY: valid out pointer.
    unsafe { GetCursorPos(&mut p) }
        .map_err(|e| PlatformError::os(format!("GetCursorPos: {}", e.message())))?;
    Ok(Point {
        x: f64::from(p.x),
        y: f64::from(p.y),
    })
}

impl Injector {
    fn lock(&self) -> std::sync::MutexGuard<'_, Held> {
        self.held
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub(crate) fn move_pointer(&self, p: Point) -> Result<(), PlatformError> {
        let _dpi = DpiScope::per_monitor();
        let (ax, ay) = to_absolute_input(p, virtual_desktop());
        send(&[mouse(
            ax,
            ay,
            0,
            MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
        )])?;
        // Absolute coordinates are quantized to 1/65536 of the desktop: correct the last pixel.
        let (tx, ty) = (p.x.round() as i32, p.y.round() as i32);
        let now = cursor()?;
        if (now.x as i32 - tx).abs() > 0 || (now.y as i32 - ty).abs() > 0 {
            if let Ok(mut expected) = EXPECTED_MOVE.lock() {
                *expected = Some((tx, ty, std::time::Instant::now()));
            }
            // SAFETY: plain cursor positioning in physical pixels (per-monitor-aware thread).
            unsafe { SetCursorPos(tx, ty) }
                .map_err(|e| PlatformError::os(format!("SetCursorPos: {}", e.message())))?;
        }
        Ok(())
    }

    pub(crate) fn button(&self, button: MouseButton, down: bool) -> Result<(), PlatformError> {
        let code = button_code(button);
        send(&[mouse(0, 0, 0, button_flags(code, down))])?;
        let mut held = self.lock();
        if down {
            held.buttons.insert(code);
        } else {
            held.buttons.remove(&code);
        }
        Ok(())
    }

    pub(crate) fn wheel(
        &self,
        direction: ScrollDirection,
        clicks: u32,
    ) -> Result<(), PlatformError> {
        let amount = WHEEL_DELTA * clicks.min(30) as i32;
        let event = match direction {
            ScrollDirection::Up => mouse(0, 0, amount, MOUSEEVENTF_WHEEL),
            ScrollDirection::Down => mouse(0, 0, -amount, MOUSEEVENTF_WHEEL),
            ScrollDirection::Right => mouse(0, 0, amount, MOUSEEVENTF_HWHEEL),
            ScrollDirection::Left => mouse(0, 0, -amount, MOUSEEVENTF_HWHEEL),
        };
        send(&[event])
    }

    pub(crate) fn key(&self, combo: &KeyCombo) -> Result<(), PlatformError> {
        let mods: Vec<(u16, bool)> = combo
            .modifiers
            .iter()
            .map(|m| vk_for_modifier(*m))
            .collect();
        let main = combo.key.map(vk_for_key);
        let mut down: Vec<INPUT> = mods
            .iter()
            .map(|(vk, ext)| vk_event(*vk, *ext, false))
            .collect();
        let mut up: Vec<INPUT> = Vec::new();
        if let Some((vk, ext)) = main {
            down.push(vk_event(vk, ext, false));
            up.push(vk_event(vk, ext, true));
        }
        up.extend(mods.iter().rev().map(|(vk, ext)| vk_event(*vk, *ext, true)));
        {
            let mut held = self.lock();
            held.keys.extend(mods.iter().map(|(vk, _)| *vk));
            if let Some((vk, _)) = main {
                held.keys.insert(vk);
            }
        }
        let pressed = send(&down);
        std::thread::sleep(std::time::Duration::from_millis(15));
        let released = send(&up);
        if released.is_ok() {
            let mut held = self.lock();
            for (vk, _) in mods.iter().chain(main.iter()) {
                held.keys.remove(vk);
            }
        }
        pressed.and(released)
    }

    /// Type Unicode text. Newlines and tabs become Enter and Tab presses.
    pub(crate) fn type_text(&self, text: &str) -> Result<(), PlatformError> {
        let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
        let mut batch: Vec<INPUT> = Vec::with_capacity(TEXT_CHUNK * 2);
        let mut units = 0;
        let flush = |batch: &mut Vec<INPUT>| -> Result<(), PlatformError> {
            let result = send(batch);
            batch.clear();
            std::thread::sleep(std::time::Duration::from_millis(4));
            result
        };
        for ch in normalized.chars() {
            match ch {
                '\n' | '\t' => {
                    let vk = if ch == '\n' { 0x0D } else { 0x09 };
                    batch.push(vk_event(vk, false, false));
                    batch.push(vk_event(vk, false, true));
                    units += 1;
                }
                _ => {
                    let mut buf = [0u16; 2];
                    for unit in ch.encode_utf16(&mut buf).iter() {
                        batch.push(key_event(0, *unit, KEYEVENTF_UNICODE));
                        batch.push(key_event(0, *unit, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP));
                        units += 1;
                    }
                }
            }
            if units >= TEXT_CHUNK {
                flush(&mut batch)?;
                units = 0;
            }
        }
        if !batch.is_empty() {
            flush(&mut batch)?;
        }
        Ok(())
    }

    /// Release everything Aeris holds down; returns what was released.
    pub(crate) fn release_all(&self) -> Vec<String> {
        let (keys, buttons) = {
            let mut held = self.lock();
            (
                std::mem::take(&mut held.keys),
                std::mem::take(&mut held.buttons),
            )
        };
        let mut events: Vec<INPUT> = keys
            .iter()
            .map(|vk| vk_event(*vk, *vk == 0x5B, true))
            .collect();
        events.extend(
            buttons
                .iter()
                .map(|b| mouse(0, 0, 0, button_flags(*b, false))),
        );
        let _ = send(&events);
        keys.iter()
            .map(|vk| vk_name(*vk))
            .chain(buttons.iter().map(|b| button_name(*b).to_string()))
            .collect()
    }
}
