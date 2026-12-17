//! Virtual-key codes for protocol keys (documented Win32 VK values). Portable so it is unit-tested
//! everywhere; only the Windows adapter uses it.

use aeris_platform::{Key, Modifier, NamedKey};

/// (virtual key, needs the extended-key flag)
pub fn vk_for_modifier(m: Modifier) -> (u16, bool) {
    match m {
        Modifier::Ctrl => (0x11, false),
        Modifier::Alt => (0x12, false),
        Modifier::Shift => (0x10, false),
        Modifier::Win => (0x5B, true),
    }
}

pub fn vk_for_key(key: Key) -> (u16, bool) {
    match key {
        Key::Char(c) if c.is_ascii_lowercase() => (c.to_ascii_uppercase() as u16, false),
        Key::Char(c) => (c as u16, false), // digits: VK '0'..'9' equal their ASCII codes
        Key::F(n) => (0x6F + u16::from(n), false),
        Key::Named(k) => match k {
            NamedKey::Enter => (0x0D, false),
            NamedKey::Tab => (0x09, false),
            NamedKey::Esc => (0x1B, false),
            NamedKey::Space => (0x20, false),
            NamedKey::Backspace => (0x08, false),
            NamedKey::Delete => (0x2E, true),
            NamedKey::Insert => (0x2D, true),
            NamedKey::Home => (0x24, true),
            NamedKey::End => (0x23, true),
            NamedKey::PageUp => (0x21, true),
            NamedKey::PageDown => (0x22, true),
            NamedKey::Up => (0x26, true),
            NamedKey::Down => (0x28, true),
            NamedKey::Left => (0x25, true),
            NamedKey::Right => (0x27, true),
            NamedKey::CapsLock => (0x14, false),
            NamedKey::PrintScreen => (0x2C, true),
            NamedKey::Menu => (0x5D, true),
            NamedKey::Plus | NamedKey::Equal => (0xBB, false),
            NamedKey::Minus => (0xBD, false),
            NamedKey::Comma => (0xBC, false),
            NamedKey::Period => (0xBE, false),
            NamedKey::Slash => (0xBF, false),
            NamedKey::Backslash => (0xDC, false),
            NamedKey::Semicolon => (0xBA, false),
            NamedKey::Quote => (0xDE, false),
            NamedKey::BracketLeft => (0xDB, false),
            NamedKey::BracketRight => (0xDD, false),
            NamedKey::Backquote => (0xC0, false),
            NamedKey::VolumeUp => (0xAF, true),
            NamedKey::VolumeDown => (0xAE, true),
            NamedKey::VolumeMute => (0xAD, true),
            NamedKey::MediaPlayPause => (0xB3, true),
            NamedKey::MediaNext => (0xB0, true),
            NamedKey::MediaPrev => (0xB1, true),
        },
    }
}

/// Name of a held virtual key, for the `released` list of a user interrupt.
pub fn vk_name(vk: u16) -> String {
    match vk {
        0x10 | 0xA0 | 0xA1 => "shift".into(),
        0x11 | 0xA2 | 0xA3 => "ctrl".into(),
        0x12 | 0xA4 | 0xA5 => "alt".into(),
        0x5B | 0x5C => "win".into(),
        0x41..=0x5A => ((vk as u8) as char).to_ascii_lowercase().to_string(),
        0x30..=0x39 => ((vk as u8) as char).to_string(),
        0x70..=0x87 => format!("f{}", vk - 0x6F),
        other => format!("vk{other:#04x}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_letters_digits_and_function_keys() {
        assert_eq!(vk_for_key(Key::Char('s')), (0x53, false));
        assert_eq!(vk_for_key(Key::Char('7')), (0x37, false));
        assert_eq!(vk_for_key(Key::F(1)), (0x70, false));
        assert_eq!(vk_for_key(Key::F(24)), (0x87, false));
        assert_eq!(vk_for_key(Key::Named(NamedKey::Right)), (0x27, true));
        assert_eq!(vk_for_modifier(Modifier::Win), (0x5B, true));
    }

    #[test]
    fn names_held_keys() {
        assert_eq!(vk_name(0x11), "ctrl");
        assert_eq!(vk_name(0x53), "s");
        assert_eq!(vk_name(0x72), "f3");
        assert_eq!(vk_name(0x0D), "vk0x0d");
    }

    #[test]
    fn every_named_key_has_a_code() {
        for key in NamedKey::ALL {
            assert_ne!(vk_for_key(Key::Named(*key)).0, 0);
        }
    }
}
