//! Global shortcuts in the protocol's canonical form ("ctrl+alt+end": lower case, modifiers in
//! the order ctrl, alt, shift, win, then one key). Parsing reuses the platform crate's
//! `KeyCombo`, the same parser the host registers shortcuts with.

use std::str::FromStr;

use aeris_host::{HotkeyAction, HotkeyMap};
use aeris_platform::KeyCombo;

const MAX_COMBO_CHARS: usize = 64;

/// Defaults from docs/ui-bridge.md §5.
pub fn default_hotkeys() -> HotkeyMap {
    HotkeyMap::from([
        (HotkeyAction::ToggleAssistant, "ctrl+alt+space".to_string()),
        (HotkeyAction::PushToTalk, "ctrl+alt+v".to_string()),
        (HotkeyAction::Pause, "ctrl+alt+p".to_string()),
        (HotkeyAction::EmergencyStop, "ctrl+alt+end".to_string()),
    ])
}

/// `^[a-z0-9]+(\+[a-z0-9]+)*$`
pub fn is_canonical_format(combo: &str) -> bool {
    !combo.is_empty()
        && combo.split('+').all(|part| {
            !part.is_empty()
                && part
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        })
}

/// Canonical form of a user-written shortcut. A global shortcut needs at least one modifier and
/// exactly one other key.
pub fn canonical_combo(raw: &str) -> Result<String, String> {
    if raw.chars().count() > MAX_COMBO_CHARS {
        return Err(format!(
            "a shortcut has at most {MAX_COMBO_CHARS} characters"
        ));
    }
    let combo = KeyCombo::from_str(raw).map_err(|e| e.to_string())?;
    if combo.modifiers.is_empty() {
        return Err("a shortcut needs at least one modifier (ctrl, alt, shift or win)".into());
    }
    if combo.key.is_none() {
        return Err("a shortcut needs one key besides its modifiers".into());
    }
    let canonical = combo.to_string();
    if is_canonical_format(&canonical) {
        Ok(canonical)
    } else {
        Err(format!("'{canonical}' is not in the protocol key format"))
    }
}

/// Every action has a valid shortcut and no two actions share one. Returns the canonical map.
pub fn validate_hotkeys(map: &HotkeyMap) -> Result<HotkeyMap, String> {
    let mut validated = HotkeyMap::new();
    for action in HotkeyAction::ALL {
        let raw = map
            .get(&action)
            .ok_or_else(|| format!("the {} shortcut is missing", action.name()))?;
        let combo = canonical_combo(raw).map_err(|e| format!("{}: {e}", action.name()))?;
        if let Some((other, _)) = validated.iter().find(|(_, existing)| **existing == combo) {
            return Err(format!(
                "{} and {} cannot share the shortcut {combo}",
                other.name(),
                action.name()
            ));
        }
        validated.insert(action, combo);
    }
    Ok(validated)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_canonical_and_complete() {
        let defaults = default_hotkeys();
        assert_eq!(defaults.len(), HotkeyAction::ALL.len());
        assert_eq!(validate_hotkeys(&defaults).unwrap(), defaults);
        for combo in defaults.values() {
            assert!(is_canonical_format(combo), "{combo}");
            assert_eq!(&canonical_combo(combo).unwrap(), combo);
        }
    }

    #[test]
    fn user_written_shortcuts_become_canonical() {
        let cases = [
            ("Ctrl + Alt + V", "ctrl+alt+v"),
            ("shift+ctrl+a", "ctrl+shift+a"),
            ("cmd+shift+k", "shift+win+k"),
            ("control+option+del", "ctrl+alt+delete"),
            ("ALT+F4", "alt+f4"),
            ("ctrl+alt+spacebar", "ctrl+alt+space"),
            ("win+ctrl+1", "ctrl+win+1"),
        ];
        for (raw, expected) in cases {
            assert_eq!(canonical_combo(raw).unwrap(), expected, "{raw}");
        }
    }

    #[test]
    fn rejects_incomplete_or_unknown_shortcuts() {
        for raw in [
            "",
            "a",
            "end",
            "ctrl+alt",
            "ctrl+a+b",
            "ctrl+nosuchkey",
            "ctrl+f25",
        ] {
            assert!(canonical_combo(raw).is_err(), "{raw:?}");
        }
        let long = format!("ctrl+{}", "a".repeat(MAX_COMBO_CHARS));
        assert!(canonical_combo(&long).is_err());
    }

    #[test]
    fn canonical_format_matches_the_protocol_pattern() {
        for ok in ["ctrl+alt+end", "a", "f12", "ctrl+1"] {
            assert!(is_canonical_format(ok), "{ok}");
        }
        for bad in ["", "Ctrl+a", "ctrl++a", "ctrl+", "+a", "ctrl a", "ctrl+á"] {
            assert!(!is_canonical_format(bad), "{bad:?}");
        }
    }

    #[test]
    fn a_map_needs_every_action_once() {
        let mut missing = default_hotkeys();
        missing.remove(&HotkeyAction::Pause);
        assert!(validate_hotkeys(&missing).unwrap_err().contains("pause"));

        let mut shared = default_hotkeys();
        shared.insert(HotkeyAction::Pause, "Ctrl+Alt+End".into());
        let error = validate_hotkeys(&shared).unwrap_err();
        assert!(error.contains("ctrl+alt+end"), "{error}");

        let mut messy = default_hotkeys();
        messy.insert(HotkeyAction::PushToTalk, "Alt + Ctrl + B".into());
        let validated = validate_hotkeys(&messy).unwrap();
        assert_eq!(
            validated.get(&HotkeyAction::PushToTalk).map(String::as_str),
            Some("ctrl+alt+b")
        );
    }
}
