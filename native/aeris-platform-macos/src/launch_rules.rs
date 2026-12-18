//! Rules of the launcher: what counts as an app name or an openable link (same rules as on
//! Windows: no paths, links or command lines in a name; only http(s) and mailto links), and where
//! installed apps live. Portable so it is unit-tested everywhere.

use std::path::{Path, PathBuf};

use aeris_platform::{ErrorKind, PlatformError};

/// Upper bound of apps kept in the launcher's list.
pub(crate) const MAX_APPS: usize = 4000;

pub(crate) fn launch_error(message: impl Into<String>) -> PlatformError {
    PlatformError::new(ErrorKind::LaunchFailed, message)
}

/// The name as the engine sent it, if it is a name at all.
pub(crate) fn check_app_name(name: &str) -> Result<&str, PlatformError> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 200 || name.chars().any(char::is_control) {
        return Err(launch_error("invalid app name"));
    }
    if name.contains([
        '\\', '/', ':', '"', '<', '>', '|', '*', '?', '%', '^', '&', '~', '$', '`',
    ]) {
        return Err(launch_error(
            "open_app takes an app name, not a path, a link or a command line",
        ));
    }
    Ok(name)
}

pub(crate) fn check_url(url: &str) -> Result<&str, PlatformError> {
    let lower = url.to_ascii_lowercase();
    let scheme_ok = lower.starts_with("https://")
        || lower.starts_with("http://")
        || lower.starts_with("mailto:");
    if !scheme_ok
        || url.len() > 2048
        || url
            .chars()
            .any(|c| c.is_control() || c.is_whitespace() || c == '"')
    {
        return Err(launch_error("only http(s) and mailto links can be opened"));
    }
    Ok(url)
}

/// A reverse-DNS bundle identifier ("com.apple.Safari").
pub(crate) fn is_bundle_id(name: &str) -> bool {
    let parts: Vec<&str> = name.split('.').collect();
    parts.len() >= 3
        && name.len() <= 155
        && parts.iter().all(|p| {
            !p.is_empty()
                && p.chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        })
}

/// An installed app bundle and the name it is listed under.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AppBundle {
    pub name: String,
    pub path: PathBuf,
}

/// Folders where apps are installed, in search order.
pub(crate) fn app_dirs(home: Option<&Path>) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = [
        "/Applications",
        "/System/Applications",
        "/System/Library/CoreServices/Applications",
    ]
    .iter()
    .map(PathBuf::from)
    .collect();
    if let Some(home) = home {
        dirs.push(home.join("Applications"));
    }
    dirs
}

fn bundle_name(path: &Path) -> Option<String> {
    let file = path.file_name()?.to_str()?;
    let stem = file.strip_suffix(".app")?;
    (!stem.is_empty() && !stem.starts_with('.')).then(|| stem.to_string())
}

/// `.app` bundles inside each folder and one folder level below (Utilities, vendor folders),
/// never inside other bundles. At most `max` bundles.
pub(crate) fn scan_bundles(dirs: &[PathBuf], max: usize) -> Vec<AppBundle> {
    let mut found = Vec::new();
    for dir in dirs {
        let mut nested = Vec::new();
        collect(dir, &mut found, Some(&mut nested), max);
        for sub in nested {
            collect(&sub, &mut found, None, max);
        }
        if found.len() >= max {
            break;
        }
    }
    found.truncate(max);
    found
}

fn collect(
    dir: &Path,
    found: &mut Vec<AppBundle>,
    mut nested: Option<&mut Vec<PathBuf>>,
    max: usize,
) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    paths.sort();
    for path in paths {
        if found.len() >= max {
            return;
        }
        if !path.is_dir() {
            continue;
        }
        if let Some(name) = bundle_name(&path) {
            found.push(AppBundle { name, path });
        } else if let Some(nested) = nested.as_deref_mut() {
            let hidden = path
                .file_name()
                .and_then(|n| n.to_str())
                .is_none_or(|n| n.starts_with('.'));
            if !hidden {
                nested.push(path);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn app_names_cannot_carry_paths_links_or_commands() {
        assert_eq!(check_app_name("  Google Chrome "), Ok("Google Chrome"));
        assert_eq!(check_app_name("Calculadora"), Ok("Calculadora"));
        assert_eq!(check_app_name("com.apple.Safari"), Ok("com.apple.Safari"));
        for bad in [
            "",
            "   ",
            "/Applications/Safari.app",
            "~/Applications/x.app",
            "../x",
            "https://example.com",
            "x-apple.systempreferences:",
            "Safari; rm -rf *",
            "Safari && say hi",
            "$(id)",
            "`id`",
            "a|b",
            "a\u{7}b",
        ] {
            assert!(check_app_name(bad).is_err(), "{bad:?}");
        }
        let long = "a".repeat(201);
        assert!(check_app_name(&long).is_err());
        let err = check_app_name("/bin/sh").err().map(|e| e.kind);
        assert_eq!(err, Some(ErrorKind::LaunchFailed));
    }

    #[test]
    fn only_web_and_mail_links_open() {
        for good in [
            "https://example.com/a?b=c",
            "HTTP://example.com",
            "mailto:someone@example.com",
        ] {
            assert_eq!(check_url(good), Ok(good));
        }
        for bad in [
            "file:///etc/passwd",
            "javascript:alert(1)",
            "https://a b",
            "x-apple.systempreferences:com.apple.preference",
            "\"https://x\"",
            "ftp://example.com",
            "",
        ] {
            assert!(check_url(bad).is_err(), "{bad:?}");
        }
        let long = format!("https://example.com/{}", "a".repeat(2100));
        assert!(check_url(&long).is_err());
    }

    #[test]
    fn recognizes_bundle_identifiers() {
        assert!(is_bundle_id("com.apple.Safari"));
        assert!(is_bundle_id("com.microsoft.VSCode"));
        assert!(!is_bundle_id("Safari"));
        assert!(!is_bundle_id("Safari.app"));
        assert!(!is_bundle_id("com..x"));
        assert!(!is_bundle_id("com.apple.Safari Beta"));
    }

    #[test]
    fn standard_app_folders() {
        let dirs = app_dirs(Some(Path::new("/Users/someone")));
        assert_eq!(dirs[0], PathBuf::from("/Applications"));
        assert!(dirs.contains(&PathBuf::from("/Users/someone/Applications")));
        assert_eq!(app_dirs(None).len(), 3);
    }

    #[test]
    fn scans_bundles_one_level_deep_and_not_inside_bundles() {
        let root = std::env::temp_dir().join(format!("aeris-mac-scan-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for dir in [
            "Foo.app/Contents/MacOS",
            "Bar.app",
            "Utilities/Baz.app",
            "Vendor/Deep/Qux.app",
            "Foo.app/Contents/Helpers/Inner.app",
            ".hidden/Ghost.app",
        ] {
            std::fs::create_dir_all(root.join(dir)).expect("create test dirs");
        }
        std::fs::write(root.join("notes.txt"), b"x").expect("create test file");
        let found = scan_bundles(std::slice::from_ref(&root), 10);
        let names: Vec<&str> = found.iter().map(|b| b.name.as_str()).collect();
        assert_eq!(names, vec!["Bar", "Foo", "Baz"]);
        assert_eq!(scan_bundles(std::slice::from_ref(&root), 1).len(), 1);
        let _ = std::fs::remove_dir_all(&root);
        assert!(scan_bundles(&[root], 10).is_empty());
    }
}
