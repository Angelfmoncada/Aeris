//! macOS key codes for protocol keys: the `kVK_*` virtual key codes of Carbon's `Events.h` (they
//! name positions on the ANSI keyboard; the active layout decides the character), the
//! `CGEventFlags` bits a press carries, Carbon hotkey modifier masks and the `NX_KEYTYPE_*` codes
//! of media keys. Portable so the tables are unit-tested everywhere; only the macOS adapter uses
//! them.

use aeris_platform::{Key, Modifier, NamedKey};

/// `kCGEventFlagMask*` bits (CGEventTypes.h).
pub(crate) const FLAG_CAPS_LOCK: u64 = 0x0001_0000;
pub(crate) const FLAG_SHIFT: u64 = 0x0002_0000;
pub(crate) const FLAG_CONTROL: u64 = 0x0004_0000;
pub(crate) const FLAG_ALTERNATE: u64 = 0x0008_0000;
pub(crate) const FLAG_COMMAND: u64 = 0x0010_0000;
pub(crate) const FLAG_NUMERIC_PAD: u64 = 0x0020_0000;
pub(crate) const FLAG_SECONDARY_FN: u64 = 0x0080_0000;

/// Flags that mean "a modifier key is down" (what a FlagsChanged event reports).
pub(crate) const MODIFIER_FLAGS: u64 =
    FLAG_CAPS_LOCK | FLAG_SHIFT | FLAG_CONTROL | FLAG_ALTERNATE | FLAG_COMMAND | FLAG_SECONDARY_FN;

/// Carbon modifier masks for `RegisterEventHotKey` (Events.h).
pub(crate) const CARBON_CMD: u32 = 0x0100;
pub(crate) const CARBON_SHIFT: u32 = 0x0200;
pub(crate) const CARBON_OPTION: u32 = 0x0800;
pub(crate) const CARBON_CONTROL: u32 = 0x1000;

pub(crate) const KVK_RETURN: u16 = 0x24;
pub(crate) const KVK_TAB: u16 = 0x30;
pub(crate) const KVK_ESCAPE: u16 = 0x35;
/// Carrier key of Unicode typing (the event's Unicode string replaces its character).
pub(crate) const KVK_UNICODE_CARRIER: u16 = 0x00;

const KVK_COMMAND: u16 = 0x37;
const KVK_SHIFT: u16 = 0x38;
const KVK_OPTION: u16 = 0x3A;
const KVK_CONTROL: u16 = 0x3B;

/// `NX_KEYTYPE_*` (IOKit `ev_keymap.h`); next/previous use the codes Apple keyboards send.
const NX_KEYTYPE_SOUND_UP: i32 = 0;
const NX_KEYTYPE_SOUND_DOWN: i32 = 1;
const NX_KEYTYPE_MUTE: i32 = 7;
const NX_KEYTYPE_PLAY: i32 = 16;
const NX_KEYTYPE_FAST: i32 = 19;
const NX_KEYTYPE_REWIND: i32 = 20;

/// kVK_ANSI_A..kVK_ANSI_Z, in alphabetical order.
const LETTERS: [u16; 26] = [
    0x00, 0x0B, 0x08, 0x02, 0x0E, 0x03, 0x05, 0x04, 0x22, 0x26, 0x28, 0x25, 0x2E, 0x2D, 0x1F, 0x23,
    0x0C, 0x0F, 0x01, 0x11, 0x20, 0x09, 0x0D, 0x07, 0x10, 0x06,
];
/// kVK_ANSI_0..kVK_ANSI_9.
const DIGITS: [u16; 10] = [0x1D, 0x12, 0x13, 0x14, 0x15, 0x17, 0x16, 0x1A, 0x1C, 0x19];
/// kVK_F1..kVK_F20 (macOS has no F21-F24).
const F_KEYS: [u16; 20] = [
    0x7A, 0x78, 0x63, 0x76, 0x60, 0x61, 0x62, 0x64, 0x65, 0x6D, 0x67, 0x6F, 0x69, 0x6B, 0x71, 0x6A,
    0x40, 0x4F, 0x50, 0x5A,
];

/// Keys of the navigation cluster and arrows carry these flags when really pressed.
const NAV: u64 = FLAG_SECONDARY_FN;
const ARROW: u64 = FLAG_SECONDARY_FN | FLAG_NUMERIC_PAD;

/// How one protocol key is produced on macOS.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MacKey {
    /// A key of the keyboard and the extra flags a real press of it carries.
    Code { code: u16, flags: u64 },
    /// A media or volume key, posted as a system-defined event (`NX_KEYTYPE_*`).
    System(i32),
}

/// Keys with no macOS equivalent (the adapter answers "unsupported").
#[cfg(test)]
pub(crate) const UNSUPPORTED: [NamedKey; 3] =
    [NamedKey::CapsLock, NamedKey::PrintScreen, NamedKey::Menu];

pub(crate) fn modifier_keycode(m: Modifier) -> u16 {
    match m {
        Modifier::Ctrl => KVK_CONTROL,
        Modifier::Alt => KVK_OPTION,
        Modifier::Shift => KVK_SHIFT,
        Modifier::Win => KVK_COMMAND,
    }
}

pub(crate) fn modifier_flag(m: Modifier) -> u64 {
    match m {
        Modifier::Ctrl => FLAG_CONTROL,
        Modifier::Alt => FLAG_ALTERNATE,
        Modifier::Shift => FLAG_SHIFT,
        Modifier::Win => FLAG_COMMAND,
    }
}

#[cfg(test)]
pub(crate) fn combo_flags(modifiers: &[Modifier]) -> u64 {
    modifiers.iter().fold(0, |acc, m| acc | modifier_flag(*m))
}

pub(crate) fn carbon_modifiers(modifiers: &[Modifier]) -> u32 {
    modifiers.iter().fold(0, |acc, m| {
        acc | match m {
            Modifier::Ctrl => CARBON_CONTROL,
            Modifier::Alt => CARBON_OPTION,
            Modifier::Shift => CARBON_SHIFT,
            Modifier::Win => CARBON_CMD,
        }
    })
}

fn code(code: u16) -> Option<MacKey> {
    Some(MacKey::Code { code, flags: 0 })
}

fn with_flags(code: u16, flags: u64) -> Option<MacKey> {
    Some(MacKey::Code { code, flags })
}

fn char_code(c: char) -> Option<u16> {
    if c.is_ascii_lowercase() {
        LETTERS.get(usize::from(c as u8 - b'a')).copied()
    } else if c.is_ascii_digit() {
        DIGITS.get(usize::from(c as u8 - b'0')).copied()
    } else {
        None
    }
}

fn f_code(n: u8) -> Option<u16> {
    usize::from(n)
        .checked_sub(1)
        .and_then(|i| F_KEYS.get(i))
        .copied()
}

/// The macOS form of a protocol key, or `None` when macOS has no such key.
pub(crate) fn mac_key(key: Key) -> Option<MacKey> {
    match key {
        Key::Char(c) => char_code(c).and_then(code),
        Key::F(n) => f_code(n).and_then(|c| with_flags(c, FLAG_SECONDARY_FN)),
        Key::Named(k) => named_key(k),
    }
}

fn named_key(k: NamedKey) -> Option<MacKey> {
    match k {
        NamedKey::Enter => code(KVK_RETURN),
        NamedKey::Tab => code(KVK_TAB),
        NamedKey::Esc => code(KVK_ESCAPE),
        NamedKey::Space => code(0x31),
        NamedKey::Backspace => code(0x33),
        NamedKey::Delete => with_flags(0x75, NAV),
        // The Help key sits where PC keyboards have Insert (and that is what they send).
        NamedKey::Insert => with_flags(0x72, NAV),
        NamedKey::Home => with_flags(0x73, NAV),
        NamedKey::End => with_flags(0x77, NAV),
        NamedKey::PageUp => with_flags(0x74, NAV),
        NamedKey::PageDown => with_flags(0x79, NAV),
        NamedKey::Up => with_flags(0x7E, ARROW),
        NamedKey::Down => with_flags(0x7D, ARROW),
        NamedKey::Left => with_flags(0x7B, ARROW),
        NamedKey::Right => with_flags(0x7C, ARROW),
        NamedKey::CapsLock | NamedKey::PrintScreen | NamedKey::Menu => None,
        // Like VK_OEM_PLUS on Windows: the key labelled "= +".
        NamedKey::Plus | NamedKey::Equal => code(0x18),
        NamedKey::Minus => code(0x1B),
        NamedKey::Comma => code(0x2B),
        NamedKey::Period => code(0x2F),
        NamedKey::Slash => code(0x2C),
        NamedKey::Backslash => code(0x2A),
        NamedKey::Semicolon => code(0x29),
        NamedKey::Quote => code(0x27),
        NamedKey::BracketLeft => code(0x21),
        NamedKey::BracketRight => code(0x1E),
        NamedKey::Backquote => code(0x32),
        NamedKey::VolumeUp => Some(MacKey::System(NX_KEYTYPE_SOUND_UP)),
        NamedKey::VolumeDown => Some(MacKey::System(NX_KEYTYPE_SOUND_DOWN)),
        NamedKey::VolumeMute => Some(MacKey::System(NX_KEYTYPE_MUTE)),
        NamedKey::MediaPlayPause => Some(MacKey::System(NX_KEYTYPE_PLAY)),
        NamedKey::MediaNext => Some(MacKey::System(NX_KEYTYPE_FAST)),
        NamedKey::MediaPrev => Some(MacKey::System(NX_KEYTYPE_REWIND)),
    }
}

/// Readable name of a key code Aeris was holding (released by `release_all`).
pub(crate) fn key_name(code: u16) -> String {
    if let Some(m) = Modifier::ALL
        .into_iter()
        .find(|m| modifier_keycode(*m) == code)
    {
        return m.name().to_string();
    }
    if let Some(i) = LETTERS.iter().position(|c| *c == code) {
        return char::from(b'a' + i as u8).to_string();
    }
    if let Some(i) = DIGITS.iter().position(|c| *c == code) {
        return char::from(b'0' + i as u8).to_string();
    }
    if let Some(i) = F_KEYS.iter().position(|c| *c == code) {
        return format!("f{}", i + 1);
    }
    NamedKey::ALL
        .iter()
        .find(|k| matches!(named_key(**k), Some(MacKey::Code { code: c, .. }) if c == code))
        .map_or_else(|| format!("key0x{code:02x}"), |k| k.name().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn maps_letters_digits_and_function_keys() {
        assert_eq!(mac_key(Key::Char('a')), code(0x00));
        assert_eq!(mac_key(Key::Char('z')), code(0x06));
        assert_eq!(mac_key(Key::Char('q')), code(0x0C));
        assert_eq!(mac_key(Key::Char('0')), code(0x1D));
        assert_eq!(mac_key(Key::Char('5')), code(0x17));
        assert_eq!(mac_key(Key::F(1)), with_flags(0x7A, FLAG_SECONDARY_FN));
        assert_eq!(mac_key(Key::F(12)), with_flags(0x6F, FLAG_SECONDARY_FN));
        assert_eq!(mac_key(Key::F(20)), with_flags(0x5A, FLAG_SECONDARY_FN));
        assert_eq!(mac_key(Key::F(21)), None);
        assert_eq!(mac_key(Key::F(0)), None);
        assert_eq!(mac_key(Key::Char('A')), None);
    }

    #[test]
    fn letter_and_digit_codes_are_distinct() {
        let all: HashSet<u16> = LETTERS.iter().chain(DIGITS.iter()).copied().collect();
        assert_eq!(all.len(), 36);
        let f: HashSet<u16> = F_KEYS.iter().copied().collect();
        assert_eq!(f.len(), 20);
        assert!(all.is_disjoint(&f));
    }

    #[test]
    fn every_named_key_is_mapped_or_explicitly_unsupported() {
        for k in NamedKey::ALL {
            let mapped = named_key(*k);
            assert_eq!(mapped.is_none(), UNSUPPORTED.contains(k), "{k:?}");
        }
    }

    #[test]
    fn arrows_and_navigation_carry_real_flags() {
        let up = mac_key(Key::Named(NamedKey::Up));
        assert_eq!(up, with_flags(0x7E, FLAG_SECONDARY_FN | FLAG_NUMERIC_PAD));
        let home = mac_key(Key::Named(NamedKey::Home));
        assert_eq!(home, with_flags(0x73, FLAG_SECONDARY_FN));
        assert_eq!(mac_key(Key::Named(NamedKey::Enter)), code(KVK_RETURN));
    }

    #[test]
    fn media_keys_are_system_events() {
        assert_eq!(
            mac_key(Key::Named(NamedKey::VolumeUp)),
            Some(MacKey::System(0))
        );
        assert_eq!(
            mac_key(Key::Named(NamedKey::MediaPlayPause)),
            Some(MacKey::System(16))
        );
    }

    #[test]
    fn modifiers_have_codes_flags_and_carbon_masks() {
        assert_eq!(modifier_keycode(Modifier::Win), 0x37);
        assert_eq!(
            combo_flags(&[Modifier::Ctrl, Modifier::Shift]),
            FLAG_CONTROL | FLAG_SHIFT
        );
        assert_eq!(
            carbon_modifiers(&[Modifier::Alt, Modifier::Win]),
            CARBON_OPTION | CARBON_CMD
        );
        assert_eq!(combo_flags(&[]), 0);
    }

    #[test]
    fn names_held_keys() {
        assert_eq!(key_name(0x37), "win");
        assert_eq!(key_name(0x38), "shift");
        assert_eq!(key_name(0x00), "a");
        assert_eq!(key_name(0x1D), "0");
        assert_eq!(key_name(0x7A), "f1");
        assert_eq!(key_name(KVK_RETURN), "enter");
        assert_eq!(key_name(0x7E), "up");
        assert_eq!(key_name(0x18), "plus");
        assert_eq!(key_name(0x6E), "key0x6e");
    }
}
