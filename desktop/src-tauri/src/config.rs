//! Local UI preferences (`DesktopConfig`, docs/ui-bridge.md §5): defaults, validation and the
//! merging of partial updates sent by the webview.

use aeris_host::{CaptureTarget, HotkeyMap};
use aeris_protocol::Mode;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::error::echo;
use crate::hotkeys;

/// Largest absolute coordinate accepted for the assistant position (physical pixels).
const MAX_COORDINATE: i32 = 100_000;
const MAX_TARGET_ID_CHARS: usize = 64;
/// Longest microphone or speaker id accepted (`AudioDevice::id`, opaque to the shell).
pub const MAX_DEVICE_ID_CHARS: usize = 512;

const KNOWN_KEYS: [&str; 9] = [
    "theme",
    "language",
    "onboarding_done",
    "default_mode",
    "hotkeys",
    "assistant_position",
    "capture_target",
    "microphone",
    "speaker",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Theme {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Language {
    #[default]
    Auto,
    Es,
    En,
}

/// Top-left corner of the assistant window in physical pixels of the virtual screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScreenPosition {
    pub x: i32,
    pub y: i32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DesktopConfig {
    pub theme: Theme,
    pub language: Language,
    pub onboarding_done: bool,
    pub default_mode: Mode,
    pub hotkeys: HotkeyMap,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assistant_position: Option<ScreenPosition>,
    pub capture_target: CaptureTarget,
    /// Microphone chosen in the settings (`AudioDevice::id`); `None` follows the system default.
    /// Files saved before this setting existed load as `None`.
    #[serde(default)]
    pub microphone: Option<String>,
    /// Speaker chosen in the settings (`AudioDevice::id`); `None` follows the system default.
    #[serde(default)]
    pub speaker: Option<String>,
}

impl Default for DesktopConfig {
    fn default() -> Self {
        Self {
            theme: Theme::System,
            language: Language::Auto,
            onboarding_done: false,
            default_mode: Mode::Guide,
            hotkeys: hotkeys::default_hotkeys(),
            assistant_position: None,
            capture_target: CaptureTarget::Auto,
            microphone: None,
            speaker: None,
        }
    }
}

impl DesktopConfig {
    /// Config read from disk: fields missing from the stored document take their defaults.
    pub fn from_stored(stored: &Value) -> Result<Self, String> {
        apply_patch(&Self::default(), stored)
    }

    /// The same config with another saved assistant position.
    pub fn with_assistant_position(
        &self,
        position: Option<ScreenPosition>,
    ) -> Result<Self, String> {
        Self {
            assistant_position: position,
            ..self.clone()
        }
        .validated()
    }

    fn validated(self) -> Result<Self, String> {
        let hotkeys = hotkeys::validate_hotkeys(&self.hotkeys)?;
        if let Some(position) = self.assistant_position
            && (position.x.abs() > MAX_COORDINATE || position.y.abs() > MAX_COORDINATE)
        {
            return Err(format!(
                "assistant_position must be within ±{MAX_COORDINATE} pixels"
            ));
        }
        validate_capture_target(&self.capture_target)?;
        validate_device_id("microphone", self.microphone.as_deref())?;
        validate_device_id("speaker", self.speaker.as_deref())?;
        Ok(Self { hotkeys, ..self })
    }
}

/// The form of a chosen device id: `None` (the system default) or 1 to
/// [`MAX_DEVICE_ID_CHARS`] characters without control characters. Whether the device exists is
/// checked against the host's list when the choice changes (`audio::check_choices`).
fn validate_device_id(setting: &str, id: Option<&str>) -> Result<(), String> {
    let Some(id) = id else {
        return Ok(());
    };
    let length = id.chars().count();
    if length == 0 || length > MAX_DEVICE_ID_CHARS || id.chars().any(char::is_control) {
        Err(format!(
            "{setting} must be null or have 1 to {MAX_DEVICE_ID_CHARS} printable characters"
        ))
    } else {
        Ok(())
    }
}

fn validate_capture_target(target: &CaptureTarget) -> Result<(), String> {
    match target {
        CaptureTarget::Auto => Ok(()),
        CaptureTarget::Display { id } | CaptureTarget::Window { id } => {
            let length = id.chars().count();
            if length == 0 || length > MAX_TARGET_ID_CHARS || id.chars().any(char::is_control) {
                Err(format!(
                    "capture_target.id must have 1 to {MAX_TARGET_ID_CHARS} printable characters"
                ))
            } else {
                Ok(())
            }
        }
    }
}

/// Merges a partial update into `base` and validates the result. Only known keys are accepted;
/// `hotkeys` merges per action; `assistant_position: null` forgets the saved position; any other
/// key replaces its value. `base` is left untouched.
pub fn apply_patch(base: &DesktopConfig, patch: &Value) -> Result<DesktopConfig, String> {
    let Value::Object(changes) = patch else {
        return Err("the settings update must be a JSON object".into());
    };
    let Value::Object(mut merged) = serde_json::to_value(base).map_err(|e| e.to_string())? else {
        return Err("the current settings are not a JSON object".into());
    };
    for (key, value) in changes {
        match key.as_str() {
            "hotkeys" => merge_hotkeys(&mut merged, value)?,
            "assistant_position" if value.is_null() => {
                merged.remove(key);
            }
            known if KNOWN_KEYS.contains(&known) => {
                merged.insert(key.clone(), value.clone());
            }
            unknown => return Err(format!("unknown setting '{}'", echo(unknown))),
        }
    }
    let config: DesktopConfig = serde_json::from_value(Value::Object(merged))
        .map_err(|e| format!("invalid settings: {e}"))?;
    config.validated()
}

fn merge_hotkeys(merged: &mut Map<String, Value>, value: &Value) -> Result<(), String> {
    let Value::Object(changes) = value else {
        return Err("hotkeys must be an object of action -> shortcut".into());
    };
    let mut hotkeys = match merged.remove("hotkeys") {
        Some(Value::Object(current)) => current,
        _ => Map::new(),
    };
    for (action, combo) in changes {
        hotkeys.insert(action.clone(), combo.clone());
    }
    merged.insert("hotkeys".into(), Value::Object(hotkeys));
    Ok(())
}

#[cfg(test)]
mod tests {
    use aeris_host::HotkeyAction;
    use serde_json::json;

    use super::*;

    fn patched(patch: Value) -> Result<DesktopConfig, String> {
        apply_patch(&DesktopConfig::default(), &patch)
    }

    #[test]
    fn defaults_serialize_like_the_contract() {
        assert_eq!(
            serde_json::to_value(DesktopConfig::default()).unwrap(),
            json!({
                "theme": "system",
                "language": "auto",
                "onboarding_done": false,
                "default_mode": "guide",
                "hotkeys": {
                    "emergency_stop": "ctrl+alt+end",
                    "pause": "ctrl+alt+p",
                    "push_to_talk": "ctrl+alt+v",
                    "toggle_assistant": "ctrl+alt+space"
                },
                "capture_target": {"kind": "auto"},
                "microphone": null,
                "speaker": null
            })
        );
    }

    #[test]
    fn files_saved_before_the_device_settings_load_with_the_system_devices() {
        let old = json!({
            "theme": "dark",
            "language": "es",
            "onboarding_done": true,
            "default_mode": "preview",
            "hotkeys": {"pause": "ctrl+shift+p"},
            "assistant_position": {"x": 10, "y": 20},
            "capture_target": {"kind": "display", "id": "d1"}
        });
        let config = DesktopConfig::from_stored(&old).unwrap();
        assert_eq!(config.microphone, None);
        assert_eq!(config.speaker, None);
        assert_eq!(config.theme, Theme::Dark);
        assert_eq!(config.default_mode, Mode::Preview);
        assert_eq!(
            config.capture_target,
            CaptureTarget::Display { id: "d1".into() }
        );
        let direct: DesktopConfig = serde_json::from_value(old).unwrap();
        assert_eq!(
            (direct.microphone, direct.speaker),
            (None, None),
            "the fields also default when deserialized directly"
        );
    }

    #[test]
    fn device_choices_are_set_cleared_and_validated() {
        let chosen = patched(json!({"microphone": "mic-1", "speaker": "spk-2"})).unwrap();
        assert_eq!(chosen.microphone.as_deref(), Some("mic-1"));
        assert_eq!(chosen.speaker.as_deref(), Some("spk-2"));
        let cleared = apply_patch(&chosen, &json!({"microphone": null})).unwrap();
        assert_eq!(
            cleared.microphone, None,
            "null goes back to the system default"
        );
        assert_eq!(cleared.speaker.as_deref(), Some("spk-2"), "untouched");
        let longest = "m".repeat(MAX_DEVICE_ID_CHARS);
        assert!(patched(json!({ "microphone": longest })).is_ok());
        for bad in [
            json!("m".repeat(MAX_DEVICE_ID_CHARS + 1)),
            json!(""),
            json!("mic\u{0}1"),
            json!("mic\n1"),
            json!(42),
            json!({"id": "mic-1"}),
        ] {
            assert!(
                patched(json!({ "microphone": bad.clone() })).is_err(),
                "{bad}"
            );
            assert!(patched(json!({ "speaker": bad.clone() })).is_err(), "{bad}");
        }
        assert!(
            DesktopConfig::from_stored(&json!({"speaker": "x".repeat(600)})).is_err(),
            "a stored file is held to the same rules"
        );
    }

    #[test]
    fn stored_documents_fill_missing_fields_with_defaults() {
        let config = DesktopConfig::from_stored(&json!({"theme": "dark"})).unwrap();
        assert_eq!(config.theme, Theme::Dark);
        assert_eq!(config.hotkeys, hotkeys::default_hotkeys());
        assert_eq!(config.default_mode, Mode::Guide);
        assert!(DesktopConfig::from_stored(&json!([])).is_err());
    }

    #[test]
    fn hotkeys_merge_per_action_and_become_canonical() {
        let config = patched(json!({"hotkeys": {"pause": "Ctrl + Shift + P"}})).unwrap();
        assert_eq!(
            config.hotkeys.get(&HotkeyAction::Pause).map(String::as_str),
            Some("ctrl+shift+p")
        );
        assert_eq!(
            config
                .hotkeys
                .get(&HotkeyAction::EmergencyStop)
                .map(String::as_str),
            Some("ctrl+alt+end")
        );
    }

    #[test]
    fn invalid_hotkeys_are_refused() {
        assert!(patched(json!({"hotkeys": {"pause": "ctrl+alt+end"}})).is_err());
        assert!(patched(json!({"hotkeys": {"pause": "p"}})).is_err());
        assert!(patched(json!({"hotkeys": {"launch_rockets": "ctrl+alt+r"}})).is_err());
        assert!(patched(json!({"hotkeys": "ctrl+alt+r"})).is_err());
    }

    #[test]
    fn the_assistant_position_can_be_set_and_forgotten() {
        let base = patched(json!({"assistant_position": {"x": -1200, "y": 300}})).unwrap();
        assert_eq!(
            base.assistant_position,
            Some(ScreenPosition { x: -1200, y: 300 })
        );
        let cleared = apply_patch(&base, &json!({"assistant_position": null})).unwrap();
        assert_eq!(cleared.assistant_position, None);
        assert_eq!(
            base.assistant_position,
            Some(ScreenPosition { x: -1200, y: 300 }),
            "the base config is not modified"
        );
        assert!(patched(json!({"assistant_position": {"x": 1.5, "y": 2}})).is_err());
        assert!(patched(json!({"assistant_position": {"x": 200000, "y": 2}})).is_err());
        assert!(patched(json!({"assistant_position": {"x": 1, "y": 2, "z": 3}})).is_err());
        assert!(
            base.with_assistant_position(Some(ScreenPosition { x: 0, y: 200_001 }))
                .is_err()
        );
    }

    #[test]
    fn capture_targets_are_validated() {
        let window = patched(json!({"capture_target": {"kind": "window", "id": "w42"}})).unwrap();
        assert_eq!(
            window.capture_target,
            CaptureTarget::Window { id: "w42".into() }
        );
        let display = patched(json!({"capture_target": {"kind": "display", "id": "d1"}})).unwrap();
        assert_eq!(
            display.capture_target,
            CaptureTarget::Display { id: "d1".into() }
        );
        for bad in [
            json!({"kind": "window", "id": ""}),
            json!({"kind": "display", "id": "d\n1"}),
            json!({"kind": "display", "id": "d".repeat(65)}),
            json!({"kind": "region"}),
        ] {
            assert!(patched(json!({"capture_target": bad})).is_err());
        }
    }

    #[test]
    fn other_fields_replace_and_unknown_ones_are_refused() {
        let config = patched(json!({
            "language": "es",
            "onboarding_done": true,
            "default_mode": "background"
        }))
        .unwrap();
        assert_eq!(config.language, Language::Es);
        assert!(config.onboarding_done);
        assert_eq!(config.default_mode, Mode::Background);
        assert!(patched(json!({"default_mode": "autopilot"})).is_err());
        assert!(patched(json!({"theme": "neon"})).is_err());
        assert!(
            patched(json!({"api_key": "x"}))
                .unwrap_err()
                .contains("api_key")
        );
        assert!(patched(json!("theme=dark")).is_err());
    }
}
