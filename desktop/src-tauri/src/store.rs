//! Preferences and consent persisted as JSON in the app's config directory. Files are written
//! atomically (temporary file, flush, rename) and an unreadable file is set aside, never
//! silently overwritten.

use std::ffi::OsString;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use aeris_host::Consent;
use serde_json::Value;

use crate::config::DesktopConfig;
use crate::error::BridgeError;
use crate::locks::lock;

#[derive(Debug)]
pub enum ReadError {
    Io(io::Error),
    Invalid(String),
}

#[derive(Debug, Clone)]
pub struct JsonFile {
    path: PathBuf,
}

impl JsonFile {
    pub fn new(path: PathBuf) -> Self {
        Self { path }
    }

    pub fn name(&self) -> String {
        self.path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default()
    }

    /// `Ok(None)` when the file does not exist yet.
    pub fn read(&self) -> Result<Option<Value>, ReadError> {
        match fs::read(&self.path) {
            Ok(bytes) => serde_json::from_slice(&bytes)
                .map(Some)
                .map_err(|e| ReadError::Invalid(e.to_string())),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(ReadError::Io(e)),
        }
    }

    pub fn write(&self, value: &Value) -> io::Result<()> {
        if let Some(dir) = self.path.parent() {
            fs::create_dir_all(dir)?;
        }
        let mut bytes = serde_json::to_vec_pretty(value).map_err(io::Error::other)?;
        bytes.push(b'\n');
        let temporary = self.sibling("tmp");
        let written =
            write_synced(&temporary, &bytes).and_then(|()| fs::rename(&temporary, &self.path));
        if written.is_err() {
            let _ = fs::remove_file(&temporary);
        }
        written
    }

    /// Moves an unusable file out of the way (`<name>.invalid`) so it can still be inspected.
    pub fn set_aside(&self) -> io::Result<String> {
        let target = self.sibling("invalid");
        fs::rename(&self.path, &target)?;
        Ok(target
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default())
    }

    fn sibling(&self, suffix: &str) -> PathBuf {
        let mut name: OsString = self
            .path
            .file_name()
            .map(OsString::from)
            .unwrap_or_default();
        name.push(".");
        name.push(suffix);
        self.path.with_file_name(name)
    }
}

fn write_synced(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut file = fs::File::create(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}

/// A loaded value and, when the stored one could not be used, why (shown to the user).
#[derive(Debug)]
pub struct Loaded<T> {
    pub value: T,
    pub problem: Option<String>,
}

fn load<T: Default>(
    file: &JsonFile,
    what: &str,
    parse: impl FnOnce(&Value) -> Result<T, String>,
) -> Loaded<T> {
    let reason = match file.read() {
        Ok(None) => {
            return Loaded {
                value: T::default(),
                problem: None,
            };
        }
        Ok(Some(stored)) => match parse(&stored) {
            Ok(value) => {
                return Loaded {
                    value,
                    problem: None,
                };
            }
            Err(reason) => reason,
        },
        Err(ReadError::Invalid(reason)) => reason,
        Err(ReadError::Io(e)) => {
            return Loaded {
                value: T::default(),
                problem: Some(format!(
                    "could not read the saved {what} ({}): {e}",
                    file.name()
                )),
            };
        }
    };
    let kept = match file.set_aside() {
        Ok(name) => format!("the old file was kept as {name}"),
        Err(e) => format!("the old file could not be set aside: {e}"),
    };
    Loaded {
        value: T::default(),
        problem: Some(format!(
            "the saved {what} were invalid and were reset to the defaults ({reason}); {kept}"
        )),
    }
}

pub fn load_config(file: &JsonFile) -> Loaded<DesktopConfig> {
    load(file, "settings", DesktopConfig::from_stored)
}

pub fn load_consent(file: &JsonFile) -> Loaded<Consent> {
    load(file, "permissions", |stored| {
        serde_json::from_value::<Consent>(stored.clone()).map_err(|e| e.to_string())
    })
}

/// A settings change: the values before and after it.
#[derive(Debug, Clone)]
pub struct ConfigChange {
    pub previous: DesktopConfig,
    pub current: DesktopConfig,
}

#[derive(Debug)]
pub struct ConfigStore {
    file: JsonFile,
    current: Mutex<DesktopConfig>,
}

impl ConfigStore {
    pub fn new(file: JsonFile, initial: DesktopConfig) -> Self {
        Self {
            file,
            current: Mutex::new(initial),
        }
    }

    pub fn get(&self) -> DesktopConfig {
        lock(&self.current).clone()
    }

    /// Computes, saves and then adopts a new config. On any error nothing changes: memory and
    /// file never diverge.
    pub fn update(
        &self,
        change: impl FnOnce(&DesktopConfig) -> Result<DesktopConfig, String>,
    ) -> Result<ConfigChange, BridgeError> {
        let mut current = lock(&self.current);
        let next = change(&current).map_err(BridgeError::invalid_params)?;
        if next != *current {
            let value =
                serde_json::to_value(&next).map_err(|e| BridgeError::internal(e.to_string()))?;
            self.file
                .write(&value)
                .map_err(|e| BridgeError::internal(format!("could not save the settings: {e}")))?;
        }
        let previous = std::mem::replace(&mut *current, next.clone());
        Ok(ConfigChange {
            previous,
            current: next,
        })
    }
}

#[derive(Debug)]
pub struct ConsentStore {
    file: JsonFile,
    current: Mutex<Consent>,
}

impl ConsentStore {
    pub fn new(file: JsonFile, initial: Consent) -> Self {
        Self {
            file,
            current: Mutex::new(initial),
        }
    }

    pub fn get(&self) -> Consent {
        *lock(&self.current)
    }

    /// Saves and adopts the user's choice; on a write error nothing changes.
    pub fn save(&self, consent: Consent) -> Result<(), BridgeError> {
        let mut current = lock(&self.current);
        let value =
            serde_json::to_value(consent).map_err(|e| BridgeError::internal(e.to_string()))?;
        self.file
            .write(&value)
            .map_err(|e| BridgeError::internal(format!("could not save the permissions: {e}")))?;
        *current = consent;
        Ok(())
    }

    /// Adopts a choice for this session only (used when a revocation could not be saved: the
    /// revocation still applies).
    pub fn set_for_session(&self, consent: Consent) {
        *lock(&self.current) = consent;
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU32, Ordering};

    use serde_json::json;

    use super::*;
    use crate::config::Theme;
    use crate::error::BridgeErrorCode;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new() -> Self {
            static NEXT: AtomicU32 = AtomicU32::new(0);
            let unique = format!(
                "aeris-desktop-test-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::SeqCst)
            );
            let path = std::env::temp_dir().join(unique);
            let _ = fs::remove_dir_all(&path);
            Self(path)
        }

        fn file(&self, name: &str) -> JsonFile {
            JsonFile::new(self.0.join(name))
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn writes_atomically_and_reads_back() {
        let dir = TempDir::new();
        let file = dir.file("a.json");
        assert!(matches!(file.read(), Ok(None)));
        file.write(&json!({"x": 1})).unwrap();
        file.write(&json!({"x": 2})).unwrap();
        assert_eq!(file.read().unwrap(), Some(json!({"x": 2})));
        let names: Vec<String> = fs::read_dir(&dir.0)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            names,
            vec!["a.json".to_string()],
            "no temporary file is left"
        );
    }

    #[test]
    fn missing_files_load_defaults_without_a_problem() {
        let dir = TempDir::new();
        let config = load_config(&dir.file("desktop-config.json"));
        assert_eq!(config.value, DesktopConfig::default());
        assert!(config.problem.is_none());
        let consent = load_consent(&dir.file("consent.json"));
        assert_eq!(consent.value, Consent::default());
        assert!(consent.problem.is_none());
    }

    #[test]
    fn invalid_files_are_set_aside_and_reset() {
        let dir = TempDir::new();
        fs::create_dir_all(&dir.0).unwrap();
        fs::write(dir.0.join("desktop-config.json"), b"{not json").unwrap();
        let config = load_config(&dir.file("desktop-config.json"));
        assert_eq!(config.value, DesktopConfig::default());
        assert!(
            config
                .problem
                .unwrap()
                .contains("desktop-config.json.invalid")
        );
        assert!(dir.0.join("desktop-config.json.invalid").is_file());
        assert!(!dir.0.join("desktop-config.json").exists());

        fs::write(dir.0.join("consent.json"), br#"{"screen": "yes"}"#).unwrap();
        let consent = load_consent(&dir.file("consent.json"));
        assert_eq!(
            consent.value,
            Consent::default(),
            "fails closed: nothing allowed"
        );
        assert!(consent.problem.is_some());
    }

    #[test]
    fn an_old_settings_file_loads_without_resetting() {
        let dir = TempDir::new();
        fs::create_dir_all(&dir.0).unwrap();
        let old = br#"{
  "theme": "dark",
  "language": "auto",
  "onboarding_done": true,
  "default_mode": "guide",
  "hotkeys": {"emergency_stop": "ctrl+alt+end", "pause": "ctrl+alt+p",
              "push_to_talk": "ctrl+alt+v", "toggle_assistant": "ctrl+alt+space"},
  "capture_target": {"kind": "auto"}
}
"#;
        fs::write(dir.0.join("desktop-config.json"), old).unwrap();
        let loaded = load_config(&dir.file("desktop-config.json"));
        assert!(loaded.problem.is_none(), "{:?}", loaded.problem);
        assert_eq!(loaded.value.microphone, None);
        assert_eq!(loaded.value.speaker, None);
        assert_eq!(loaded.value.theme, Theme::Dark);
        assert!(loaded.value.onboarding_done);
        assert!(
            !dir.0.join("desktop-config.json.invalid").exists(),
            "the old file is not set aside"
        );

        let store = ConfigStore::new(dir.file("desktop-config.json"), loaded.value);
        store
            .update(|current| crate::config::apply_patch(current, &json!({"microphone": "mic-1"})))
            .unwrap();
        let saved = dir.file("desktop-config.json").read().unwrap().unwrap();
        assert_eq!(saved["microphone"], json!("mic-1"));
        assert_eq!(saved["speaker"], Value::Null, "saved as null, not left out");
    }

    #[test]
    fn config_updates_persist_and_report_both_values() {
        let dir = TempDir::new();
        let file = dir.file("desktop-config.json");
        let store = ConfigStore::new(file.clone(), DesktopConfig::default());
        let change = store
            .update(|current| crate::config::apply_patch(current, &json!({"theme": "dark"})))
            .unwrap();
        assert_eq!(change.previous.theme, Theme::System);
        assert_eq!(change.current.theme, Theme::Dark);
        assert_eq!(store.get().theme, Theme::Dark);
        let reloaded = load_config(&file);
        assert_eq!(reloaded.value.theme, Theme::Dark);

        let refused = store
            .update(|current| crate::config::apply_patch(current, &json!({"theme": "neon"})))
            .unwrap_err();
        assert_eq!(refused.code, BridgeErrorCode::InvalidParams);
        assert_eq!(store.get().theme, Theme::Dark);
        assert_eq!(load_config(&file).value.theme, Theme::Dark);
    }

    #[test]
    fn consent_is_saved_and_reloaded() {
        let dir = TempDir::new();
        let file = dir.file("consent.json");
        let store = ConsentStore::new(file.clone(), Consent::default());
        let allowed = Consent {
            screen: true,
            microphone: false,
        };
        store.save(allowed).unwrap();
        assert_eq!(store.get(), allowed);
        assert_eq!(load_consent(&file).value, allowed);
    }
}
