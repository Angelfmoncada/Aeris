//! Which command starts the engine sidecar (`aeris-engine serve`): an explicit override, the
//! packaged sidecar next to the app, or (debug builds only) the engine checkout run with uv.

use std::path::{Path, PathBuf};

use aeris_host::EngineLaunch;

pub const PROGRAM_ENV: &str = "AERIS_ENGINE_PROGRAM";
pub const ARGS_ENV: &str = "AERIS_ENGINE_ARGS";
pub const MOCK_ENV: &str = "AERIS_ENGINE_MOCK";

/// Development and test overrides read from the environment.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Overrides {
    /// Replaces the engine program (arguments default to `serve`).
    pub program: Option<String>,
    /// Replaces the arguments (split on whitespace).
    pub args: Option<String>,
    /// Adds `--mock` (scripted engine without model providers).
    pub mock: bool,
}

impl Overrides {
    /// Reads the overrides. Release builds honour only `AERIS_ENGINE_MOCK`: a change to the
    /// user's environment must not be able to swap the program (or its arguments) that receives
    /// the host's handshake secret.
    pub fn from_env() -> Self {
        let non_empty = |name| std::env::var(name).ok().filter(|v| !v.trim().is_empty());
        let (program, args) = (non_empty(PROGRAM_ENV), non_empty(ARGS_ENV));
        let mock = std::env::var(MOCK_ENV).is_ok_and(|v| v.trim() == "1");
        if cfg!(debug_assertions) {
            return Self {
                program,
                args,
                mock,
            };
        }
        if program.is_some() || args.is_some() {
            tracing::warn!("{PROGRAM_ENV} and {ARGS_ENV} are ignored in release builds");
        }
        Self {
            program: None,
            args: None,
            mock,
        }
    }

    pub fn any(&self) -> bool {
        self.program.is_some() || self.args.is_some() || self.mock
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EngineSource {
    Override,
    Sidecar,
    DevCheckout,
}

impl EngineSource {
    pub fn describe(self) -> &'static str {
        match self {
            Self::Override => "program from AERIS_ENGINE_PROGRAM",
            Self::Sidecar => "packaged sidecar",
            Self::DevCheckout => "development checkout (uv)",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Resolution {
    Found {
        launch: EngineLaunch,
        source: EngineSource,
    },
    Missing(String),
}

/// Where to look; injectable for tests.
#[derive(Debug)]
pub struct Search<'a> {
    pub exe_dir: Option<&'a Path>,
    pub dev_engine_dir: Option<&'a Path>,
    pub overrides: &'a Overrides,
}

pub fn sidecar_name() -> &'static str {
    if cfg!(windows) {
        "aeris-engine.exe"
    } else {
        "aeris-engine"
    }
}

fn serve() -> Vec<String> {
    vec!["serve".to_string()]
}

fn launch(program: PathBuf, args: Vec<String>, cwd: Option<PathBuf>) -> EngineLaunch {
    EngineLaunch {
        program,
        args,
        cwd,
        env: Vec::new(),
    }
}

pub fn resolve(search: &Search<'_>) -> Resolution {
    let sidecar = search
        .exe_dir
        .map(|dir| dir.join(sidecar_name()))
        .filter(|path| path.is_file());
    let checkout = search
        .dev_engine_dir
        .filter(|dir| dir.join("pyproject.toml").is_file());
    let found = if let Some(program) = &search.overrides.program {
        (
            launch(PathBuf::from(program), serve(), None),
            EngineSource::Override,
        )
    } else if let Some(path) = sidecar {
        (launch(path, serve(), None), EngineSource::Sidecar)
    } else if let Some(dir) = checkout {
        let args = ["run", "--offline", "--no-sync", "aeris-engine", "serve"]
            .map(String::from)
            .to_vec();
        (
            launch(PathBuf::from("uv"), args, Some(dir.to_path_buf())),
            EngineSource::DevCheckout,
        )
    } else {
        return Resolution::Missing(missing_message(search));
    };
    let (base, source) = found;
    let args = match &search.overrides.args {
        Some(raw) => raw.split_whitespace().map(String::from).collect(),
        None => base.args.clone(),
    };
    let args = if search.overrides.mock && !args.iter().any(|a| a == "--mock") {
        [args, vec!["--mock".to_string()]].concat()
    } else {
        args
    };
    Resolution::Found {
        launch: EngineLaunch { args, ..base },
        source,
    }
}

fn missing_message(search: &Search<'_>) -> String {
    let mut message = format!(
        "the Aeris engine was not found: expected {} next to the application",
        sidecar_name()
    );
    if let Some(dir) = search.dev_engine_dir {
        message.push_str(&format!(
            " or an engine checkout with pyproject.toml at {}",
            dir.display()
        ));
    }
    message
}

/// The engine checkout of this repository; only debug builds look for it.
pub fn dev_engine_dir() -> Option<PathBuf> {
    cfg!(debug_assertions).then(|| {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("engine")
    })
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::sync::atomic::{AtomicU32, Ordering};

    use super::*;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new() -> Self {
            static NEXT: AtomicU32 = AtomicU32::new(0);
            let path = std::env::temp_dir().join(format!(
                "aeris-desktop-engine-test-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::SeqCst)
            ));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn found(resolution: Resolution) -> (EngineLaunch, EngineSource) {
        match resolution {
            Resolution::Found { launch, source } => (launch, source),
            Resolution::Missing(message) => panic!("unexpected: {message}"),
        }
    }

    #[test]
    fn the_packaged_sidecar_comes_first() {
        let exe = TempDir::new();
        let checkout = TempDir::new();
        fs::write(exe.0.join(sidecar_name()), b"").unwrap();
        fs::write(checkout.0.join("pyproject.toml"), b"").unwrap();
        let overrides = Overrides::default();
        let (launch, source) = found(resolve(&Search {
            exe_dir: Some(&exe.0),
            dev_engine_dir: Some(&checkout.0),
            overrides: &overrides,
        }));
        assert_eq!(source, EngineSource::Sidecar);
        assert_eq!(launch.program, exe.0.join(sidecar_name()));
        assert_eq!(launch.args, vec!["serve"]);
        assert_eq!(launch.cwd, None);
    }

    #[test]
    fn the_checkout_runs_through_uv_offline() {
        let exe = TempDir::new();
        let checkout = TempDir::new();
        fs::write(checkout.0.join("pyproject.toml"), b"").unwrap();
        let overrides = Overrides {
            mock: true,
            ..Overrides::default()
        };
        let (launch, source) = found(resolve(&Search {
            exe_dir: Some(&exe.0),
            dev_engine_dir: Some(&checkout.0),
            overrides: &overrides,
        }));
        assert_eq!(source, EngineSource::DevCheckout);
        assert_eq!(launch.program, PathBuf::from("uv"));
        assert_eq!(
            launch.args,
            vec![
                "run",
                "--offline",
                "--no-sync",
                "aeris-engine",
                "serve",
                "--mock"
            ]
        );
        assert_eq!(launch.cwd.as_deref(), Some(checkout.0.as_path()));
    }

    #[test]
    fn overrides_replace_program_and_arguments() {
        let overrides = Overrides {
            program: Some("C:/tools/engine.exe".into()),
            args: Some("  serve   --host-token stdin --mock ".into()),
            mock: true,
        };
        let (launch, source) = found(resolve(&Search {
            exe_dir: None,
            dev_engine_dir: None,
            overrides: &overrides,
        }));
        assert_eq!(source, EngineSource::Override);
        assert_eq!(launch.program, PathBuf::from("C:/tools/engine.exe"));
        assert_eq!(
            launch.args,
            vec!["serve", "--host-token", "stdin", "--mock"],
            "--mock is not added twice"
        );
        assert!(overrides.any());
        assert!(!Overrides::default().any());
    }

    #[test]
    fn nothing_found_is_reported_clearly() {
        let empty = TempDir::new();
        let overrides = Overrides::default();
        let resolution = resolve(&Search {
            exe_dir: Some(&empty.0),
            dev_engine_dir: Some(&empty.0),
            overrides: &overrides,
        });
        let Resolution::Missing(message) = resolution else {
            panic!("expected Missing");
        };
        assert!(message.contains(sidecar_name()));
        assert!(message.contains("pyproject.toml"));
    }

    #[test]
    fn only_debug_builds_look_for_the_checkout() {
        assert_eq!(dev_engine_dir().is_some(), cfg!(debug_assertions));
    }
}
