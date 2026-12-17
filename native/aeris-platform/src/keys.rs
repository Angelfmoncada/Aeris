//! Key combinations: the protocol's normalized form ("ctrl+shift+s") and user-written hotkeys
//! ("Ctrl + Alt + Q"). Parsing mirrors the engine's `normalize_keys` so both sides agree.

use std::fmt;
use std::str::FromStr;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Modifier {
    Ctrl,
    Alt,
    Shift,
    /// Windows key on Windows, Command key on macOS.
    Win,
}

impl Modifier {
    /// Canonical order used by the wire format.
    pub const ALL: [Modifier; 4] = [
        Modifier::Ctrl,
        Modifier::Alt,
        Modifier::Shift,
        Modifier::Win,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Modifier::Ctrl => "ctrl",
            Modifier::Alt => "alt",
            Modifier::Shift => "shift",
            Modifier::Win => "win",
        }
    }

    fn from_name(name: &str) -> Option<Self> {
        Modifier::ALL.into_iter().find(|m| m.name() == name)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Key {
    /// ASCII lower-case letter or digit.
    Char(char),
    /// Function key F1..F24.
    F(u8),
    Named(NamedKey),
}

macro_rules! named_keys {
    ($($variant:ident => $name:literal),+ $(,)?) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum NamedKey { $($variant),+ }

        impl NamedKey {
            pub const ALL: &'static [NamedKey] = &[$(NamedKey::$variant),+];

            pub fn name(self) -> &'static str {
                match self { $(NamedKey::$variant => $name),+ }
            }

            fn from_name(name: &str) -> Option<Self> {
                match name { $($name => Some(NamedKey::$variant),)+ _ => None }
            }
        }
    };
}

named_keys! {
    Enter => "enter",
    Tab => "tab",
    Esc => "esc",
    Space => "space",
    Backspace => "backspace",
    Delete => "delete",
    Insert => "insert",
    Home => "home",
    End => "end",
    PageUp => "pageup",
    PageDown => "pagedown",
    Up => "up",
    Down => "down",
    Left => "left",
    Right => "right",
    CapsLock => "capslock",
    PrintScreen => "printscreen",
    Menu => "menu",
    Plus => "plus",
    Minus => "minus",
    Comma => "comma",
    Period => "period",
    Slash => "slash",
    Backslash => "backslash",
    Semicolon => "semicolon",
    Quote => "quote",
    BracketLeft => "bracketleft",
    BracketRight => "bracketright",
    Backquote => "backquote",
    Equal => "equal",
    VolumeUp => "volumeup",
    VolumeDown => "volumedown",
    VolumeMute => "volumemute",
    MediaPlayPause => "mediaplaypause",
    MediaNext => "medianext",
    MediaPrev => "mediaprev",
}

impl Key {
    pub fn name(self) -> String {
        match self {
            Key::Char(c) => c.to_string(),
            Key::F(n) => format!("f{n}"),
            Key::Named(k) => k.name().to_string(),
        }
    }

    fn from_name(name: &str) -> Option<Self> {
        if let Some(k) = NamedKey::from_name(name) {
            return Some(Key::Named(k));
        }
        if let Some(digits) = name.strip_prefix('f')
            && let Ok(n) = digits.parse::<u8>()
            && (1..=24).contains(&n)
            && !digits.starts_with('0')
        {
            return Some(Key::F(n));
        }
        let mut chars = name.chars();
        match (chars.next(), chars.next()) {
            (Some(c), None) if c.is_ascii_lowercase() || c.is_ascii_digit() => Some(Key::Char(c)),
            _ => None,
        }
    }
}

fn alias(part: &str) -> &str {
    match part {
        "control" | "ctl" => "ctrl",
        "cmd" | "command" | "super" | "meta" | "windows" => "win",
        "option" | "opt" => "alt",
        "return" => "enter",
        "escape" => "esc",
        "del" => "delete",
        "ins" => "insert",
        "pgup" | "page_up" => "pageup",
        "pgdn" | "page_down" => "pagedown",
        "arrowup" => "up",
        "arrowdown" => "down",
        "arrowleft" => "left",
        "arrowright" => "right",
        "spacebar" => "space",
        "bksp" | "back" => "backspace",
        "prtsc" => "printscreen",
        "+" => "plus",
        "-" => "minus",
        "," => "comma",
        "." => "period",
        "/" => "slash",
        "\\" => "backslash",
        ";" => "semicolon",
        "'" => "quote",
        "[" => "bracketleft",
        "]" => "bracketright",
        "`" => "backquote",
        "=" => "equal",
        other => other,
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum KeyError {
    #[error("empty key combination")]
    Empty,
    #[error("unknown key '{0}'")]
    Unknown(String),
    #[error("only one non-modifier key per combination")]
    TooManyKeys,
}

/// Modifiers (canonical order, no duplicates) plus at most one other key.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct KeyCombo {
    pub modifiers: Vec<Modifier>,
    pub key: Option<Key>,
}

impl KeyCombo {
    pub fn has(&self, modifier: Modifier) -> bool {
        self.modifiers.contains(&modifier)
    }

    /// Combinations the host never injects whatever the engine asks: the secure attention
    /// sequence belongs to the user (and Windows ignores injected copies anyway).
    pub fn host_denied_reason(&self) -> Option<&'static str> {
        let sas = self.has(Modifier::Ctrl)
            && self.has(Modifier::Alt)
            && matches!(self.key, Some(Key::Named(NamedKey::Delete)));
        sas.then_some("ctrl+alt+delete is reserved for the user")
    }
}

impl FromStr for KeyCombo {
    type Err = KeyError;

    fn from_str(combo: &str) -> Result<Self, Self::Err> {
        let raw: String = combo
            .trim()
            .to_lowercase()
            .chars()
            .filter(|c| *c != ' ')
            .collect();
        if raw.is_empty() {
            return Err(KeyError::Empty);
        }
        let mut parts: Vec<&str> = if raw == "+" {
            vec!["+"]
        } else {
            raw.split('+').filter(|p| !p.is_empty()).collect()
        };
        if raw.ends_with("++") {
            parts.push("+");
        }
        let mut modifiers = Vec::new();
        let mut key: Option<Key> = None;
        for part in parts {
            let name = alias(part);
            if let Some(m) = Modifier::from_name(name) {
                if !modifiers.contains(&m) {
                    modifiers.push(m);
                }
                continue;
            }
            let parsed = Key::from_name(name).ok_or_else(|| KeyError::Unknown(part.to_string()))?;
            match key {
                Some(existing) if existing != parsed => return Err(KeyError::TooManyKeys),
                _ => key = Some(parsed),
            }
        }
        modifiers.sort();
        Ok(KeyCombo { modifiers, key })
    }
}

impl fmt::Display for KeyCombo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut parts: Vec<String> = self
            .modifiers
            .iter()
            .map(|m| m.name().to_string())
            .collect();
        if let Some(key) = self.key {
            parts.push(key.name());
        }
        f.write_str(&parts.join("+"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn norm(s: &str) -> Result<String, KeyError> {
        s.parse::<KeyCombo>().map(|c| c.to_string())
    }

    #[test]
    fn normalizes_like_the_engine() {
        assert_eq!(norm("Ctrl + Shift + S").as_deref(), Ok("ctrl+shift+s"));
        assert_eq!(norm("shift+ctrl+s").as_deref(), Ok("ctrl+shift+s"));
        assert_eq!(norm("cmd+c").as_deref(), Ok("win+c"));
        assert_eq!(norm("Escape").as_deref(), Ok("esc"));
        assert_eq!(norm("ctrl++").as_deref(), Ok("ctrl+plus"));
        assert_eq!(norm("+").as_deref(), Ok("plus"));
        assert_eq!(norm("ctrl+ctrl+a").as_deref(), Ok("ctrl+a"));
        assert_eq!(norm("alt+f4").as_deref(), Ok("alt+f4"));
        assert_eq!(norm("F24").as_deref(), Ok("f24"));
        assert_eq!(norm("win").as_deref(), Ok("win"));
        assert_eq!(norm("ctrl+alt+space").as_deref(), Ok("ctrl+alt+space"));
    }

    #[test]
    fn rejects_unknown_and_multiple_keys() {
        assert_eq!(norm(""), Err(KeyError::Empty));
        assert_eq!(norm("ctrl+hyper"), Err(KeyError::Unknown("hyper".into())));
        assert_eq!(norm("f25"), Err(KeyError::Unknown("f25".into())));
        assert_eq!(norm("f01"), Err(KeyError::Unknown("f01".into())));
        assert_eq!(norm("a+b"), Err(KeyError::TooManyKeys));
        assert_eq!(norm("ñ"), Err(KeyError::Unknown("ñ".into())));
    }

    #[test]
    fn every_named_key_roundtrips() {
        for key in NamedKey::ALL {
            assert_eq!(norm(key.name()).as_deref(), Ok(key.name()));
        }
    }

    #[test]
    fn secure_attention_sequence_is_denied() {
        let sas: KeyCombo = "ctrl+alt+delete".parse().expect("valid");
        assert!(sas.host_denied_reason().is_some());
        let del: KeyCombo = "ctrl+alt+del".parse().expect("valid");
        assert!(del.host_denied_reason().is_some());
        let ok: KeyCombo = "ctrl+delete".parse().expect("valid");
        assert!(ok.host_denied_reason().is_none());
    }
}
