//! Real input through Quartz events (pointer, buttons, wheel, keys, Unicode text, media keys).
//! Every event carries Aeris's tag in its source user data so the takeover tap can tell it from
//! the person's input; nothing is posted without the Accessibility permission.

use std::collections::BTreeSet;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use aeris_platform::{KeyCombo, PlatformError};
use aeris_protocol::{MouseButton, Point, ScrollDirection};
use objc2_app_kit::{NSEvent, NSEventModifierFlags, NSEventType};
use objc2_core_foundation::{CFRetained, CGPoint};
use objc2_core_graphics::{
    CGEvent, CGEventField, CGEventFlags, CGEventSource, CGEventSourceStateID, CGEventTapLocation,
    CGEventType, CGMouseButton, CGScrollEventUnit,
};
use objc2_foundation::NSPoint;

use super::perm::require_input_posting;
use crate::input_rules::{ClickCounter, TextPiece, text_pieces, wheel_lines};
use crate::keymap::{
    KVK_RETURN, KVK_TAB, KVK_UNICODE_CARRIER, MacKey, key_name, mac_key, modifier_flag,
    modifier_keycode,
};

/// Source user data of Aeris's injected events ("AE15" + version nibble, as on Windows).
pub const INJECT_TAG: usize = 0xAE15_0001;

/// Characters typed between short pauses (keeps apps' event queues happy).
const TEXT_CHUNK: usize = 24;
const TEXT_PAUSE: Duration = Duration::from_millis(4);
const KEY_HOLD: Duration = Duration::from_millis(15);
/// `NX_SUBTYPE_AUX_CONTROL_BUTTONS`: media and volume keys.
const AUX_CONTROL_BUTTONS: i16 = 8;

#[derive(Default)]
struct Held {
    keys: BTreeSet<u16>,
    buttons: BTreeSet<u8>,
    clicks: ClickCounter,
}

#[derive(Default)]
pub(crate) struct Injector {
    held: Mutex<Held>,
}

fn tag() -> i64 {
    INJECT_TAG as i64
}

fn source() -> Result<CFRetained<CGEventSource>, PlatformError> {
    let source = CGEventSource::new(CGEventSourceStateID::HIDSystemState)
        .ok_or_else(|| PlatformError::os("macOS could not create an input source"))?;
    CGEventSource::set_user_data(Some(&source), tag());
    // Never hold back the person's own input after Aeris posts (takeover must stay instant).
    CGEventSource::set_local_events_suppression_interval(Some(&source), 0.0);
    Ok(source)
}

fn post(event: &CGEvent) {
    CGEvent::set_integer_value_field(Some(event), CGEventField::EventSourceUserData, tag());
    CGEvent::post(CGEventTapLocation::HIDEventTap, Some(event));
}

fn created(event: Option<CFRetained<CGEvent>>) -> Result<CFRetained<CGEvent>, PlatformError> {
    event.ok_or_else(|| PlatformError::os("macOS could not create an input event"))
}

/// Current pointer position in global points.
pub(crate) fn cursor() -> Result<Point, PlatformError> {
    let event = created(CGEvent::new(None))?;
    let p = CGEvent::location(Some(&event));
    Ok(Point { x: p.x, y: p.y })
}

fn button_code(button: MouseButton) -> u8 {
    match button {
        MouseButton::Left => 0,
        MouseButton::Right => 1,
        MouseButton::Middle => 2,
    }
}

fn button_name(code: u8) -> &'static str {
    match code {
        0 => "mouse_left",
        1 => "mouse_right",
        _ => "mouse_middle",
    }
}

fn cg_button(code: u8) -> CGMouseButton {
    match code {
        0 => CGMouseButton::Left,
        1 => CGMouseButton::Right,
        _ => CGMouseButton::Center,
    }
}

fn button_event_type(code: u8, down: bool) -> CGEventType {
    match (code, down) {
        (0, true) => CGEventType::LeftMouseDown,
        (0, false) => CGEventType::LeftMouseUp,
        (1, true) => CGEventType::RightMouseDown,
        (1, false) => CGEventType::RightMouseUp,
        (_, true) => CGEventType::OtherMouseDown,
        (_, false) => CGEventType::OtherMouseUp,
    }
}

fn drag_type(code: u8) -> CGEventType {
    match code {
        0 => CGEventType::LeftMouseDragged,
        1 => CGEventType::RightMouseDragged,
        _ => CGEventType::OtherMouseDragged,
    }
}

fn key_event(
    source: &CGEventSource,
    code: u16,
    down: bool,
    flags: u64,
) -> Result<CFRetained<CGEvent>, PlatformError> {
    let event = created(CGEvent::new_keyboard_event(Some(source), code, down))?;
    CGEvent::set_flags(Some(&event), CGEventFlags::from_bits_retain(flags));
    Ok(event)
}

fn tap_key(source: &CGEventSource, code: u16) -> Result<(), PlatformError> {
    post(&*key_event(source, code, true, 0)?);
    post(&*key_event(source, code, false, 0)?);
    Ok(())
}

fn type_char(source: &CGEventSource, units: &[u16]) -> Result<(), PlatformError> {
    for down in [true, false] {
        let event = key_event(source, KVK_UNICODE_CARRIER, down, 0)?;
        // SAFETY: `units` holds `units.len()` UTF-16 code units for the duration of the call.
        unsafe {
            CGEvent::keyboard_set_unicode_string(Some(&event), units.len() as _, units.as_ptr())
        };
        post(&event);
    }
    Ok(())
}

/// A media or volume key, as the keyboard sends it: a system-defined event.
fn system_key(code: i32) -> Result<(), PlatformError> {
    for down in [true, false] {
        let state: isize = if down { 0xA } else { 0xB };
        let data1 = ((code as isize) << 16) | (state << 8);
        let flags = NSEventModifierFlags::from_bits_retain((state as usize) << 8);
        let event = NSEvent::otherEventWithType_location_modifierFlags_timestamp_windowNumber_context_subtype_data1_data2(
            NSEventType::SystemDefined,
            NSPoint::new(0.0, 0.0),
            flags,
            0.0,
            0,
            None,
            AUX_CONTROL_BUTTONS,
            data1,
            -1,
        )
        .ok_or_else(|| PlatformError::os("macOS could not create a media key event"))?;
        let cg = event
            .CGEvent()
            .ok_or_else(|| PlatformError::os("macOS could not create a media key event"))?;
        post(&cg);
    }
    Ok(())
}

fn double_click_interval() -> Duration {
    let seconds = NSEvent::doubleClickInterval();
    if seconds.is_finite() && seconds > 0.0 && seconds < 5.0 {
        Duration::from_secs_f64(seconds)
    } else {
        Duration::from_millis(500)
    }
}

impl Injector {
    fn lock(&self) -> std::sync::MutexGuard<'_, Held> {
        self.held
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub(crate) fn move_pointer(&self, p: Point) -> Result<(), PlatformError> {
        require_input_posting()?;
        if !p.x.is_finite() || !p.y.is_finite() {
            return Err(PlatformError::os("invalid pointer position"));
        }
        let held = self.lock().buttons.iter().next().copied();
        let source = source()?;
        let (kind, button) = match held {
            Some(code) => (drag_type(code), cg_button(code)),
            None => (CGEventType::MouseMoved, CGMouseButton::Left),
        };
        let event = created(CGEvent::new_mouse_event(
            Some(&source),
            kind,
            CGPoint::new(p.x, p.y),
            button,
        ))?;
        post(&event);
        Ok(())
    }

    pub(crate) fn button(&self, button: MouseButton, down: bool) -> Result<(), PlatformError> {
        require_input_posting()?;
        let code = button_code(button);
        let at = cursor()?;
        let count = {
            let mut held = self.lock();
            if down {
                held.clicks
                    .press(code, (at.x, at.y), Instant::now(), double_click_interval())
            } else {
                held.clicks.current(code)
            }
        };
        let source = source()?;
        let event = created(CGEvent::new_mouse_event(
            Some(&source),
            button_event_type(code, down),
            CGPoint::new(at.x, at.y),
            cg_button(code),
        ))?;
        CGEvent::set_integer_value_field(Some(&event), CGEventField::MouseEventClickState, count);
        post(&event);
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
        require_input_posting()?;
        let (vertical, horizontal) = wheel_lines(direction, clicks);
        let source = source()?;
        let event = created(CGEvent::new_scroll_wheel_event2(
            Some(&source),
            CGScrollEventUnit::Line,
            2,
            vertical,
            horizontal,
            0,
        ))?;
        post(&event);
        Ok(())
    }

    pub(crate) fn key(&self, combo: &KeyCombo) -> Result<(), PlatformError> {
        require_input_posting()?;
        let main = match combo.key {
            Some(key) => Some(mac_key(key).ok_or_else(|| {
                PlatformError::unsupported(format!("{} has no key on macOS", key.name()))
            })?),
            None => None,
        };
        if let Some(MacKey::System(code)) = main {
            if !combo.modifiers.is_empty() {
                return Err(PlatformError::unsupported(
                    "media and volume keys take no modifiers on macOS",
                ));
            }
            return system_key(code);
        }
        let source = source()?;
        let mods: Vec<(u16, u64)> = combo
            .modifiers
            .iter()
            .map(|m| (modifier_keycode(*m), modifier_flag(*m)))
            .collect();
        let main = match main {
            Some(MacKey::Code { code, flags }) => Some((code, flags)),
            _ => None,
        };
        {
            let mut held = self.lock();
            held.keys.extend(mods.iter().map(|(code, _)| *code));
            held.keys.extend(main.iter().map(|(code, _)| *code));
        }
        let pressed = self.press_combo(&source, &mods, main);
        let released = self.release_combo(&source, &mods, main);
        if released.is_ok() {
            let mut held = self.lock();
            for (code, _) in mods.iter().chain(main.iter()) {
                held.keys.remove(code);
            }
        }
        pressed.and(released)
    }

    fn press_combo(
        &self,
        source: &CGEventSource,
        mods: &[(u16, u64)],
        main: Option<(u16, u64)>,
    ) -> Result<(), PlatformError> {
        let mut flags = 0u64;
        for (code, flag) in mods {
            flags |= flag;
            post(&*key_event(source, *code, true, flags)?);
        }
        if let Some((code, extra)) = main {
            post(&*key_event(source, code, true, flags | extra)?);
        }
        std::thread::sleep(KEY_HOLD);
        Ok(())
    }

    fn release_combo(
        &self,
        source: &CGEventSource,
        mods: &[(u16, u64)],
        main: Option<(u16, u64)>,
    ) -> Result<(), PlatformError> {
        let mut flags = mods.iter().fold(0u64, |acc, (_, f)| acc | f);
        if let Some((code, extra)) = main {
            post(&*key_event(source, code, false, flags | extra)?);
        }
        for (code, flag) in mods.iter().rev() {
            flags &= !flag;
            post(&*key_event(source, *code, false, flags)?);
        }
        Ok(())
    }

    /// Type Unicode text. Newlines and tabs become Return and Tab presses.
    pub(crate) fn type_text(&self, text: &str) -> Result<(), PlatformError> {
        require_input_posting()?;
        let source = source()?;
        for (i, piece) in text_pieces(text).iter().enumerate() {
            match piece {
                TextPiece::Enter => tap_key(&source, KVK_RETURN)?,
                TextPiece::Tab => tap_key(&source, KVK_TAB)?,
                TextPiece::Char { units, len } => {
                    type_char(&source, units.get(..*len).unwrap_or(units))?;
                }
            }
            if (i + 1) % TEXT_CHUNK == 0 {
                std::thread::sleep(TEXT_PAUSE);
            }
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
        if let Ok(source) = source() {
            for code in &keys {
                if let Ok(event) = key_event(&source, *code, false, 0) {
                    post(&event);
                }
            }
            let at = cursor().unwrap_or_default();
            for code in &buttons {
                if let Some(event) = CGEvent::new_mouse_event(
                    Some(&source),
                    button_event_type(*code, false),
                    CGPoint::new(at.x, at.y),
                    cg_button(*code),
                ) {
                    post(&event);
                }
            }
        }
        keys.iter()
            .map(|code| key_name(*code))
            .chain(buttons.iter().map(|b| button_name(*b).to_string()))
            .collect()
    }
}
