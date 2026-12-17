//! Opening apps and links the way the Start menu and the Run box do. A name is resolved to an
//! installed program first (App Paths, then the PATH directories, never the current directory),
//! then to a Start-menu app (desktop or packaged). Paths, links and arguments are refused, so a
//! name can never carry a command line.

use std::sync::{Mutex, mpsc};
use std::time::{Duration, Instant};

use aeris_platform::apps::best_match;
use aeris_platform::{ErrorKind, PlatformError};
use windows::Win32::Foundation::{CloseHandle, ERROR_SUCCESS};
use windows::Win32::Storage::FileSystem::SearchPathW;
use windows::Win32::System::Com::{
    COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx, CoTaskMemFree, CoUninitialize,
};
use windows::Win32::System::Registry::{
    HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW,
};
use windows::Win32::System::Threading::GetProcessId;
use windows::Win32::UI::Shell::{
    BHID_EnumItems, IEnumShellItems, IShellItem, SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC,
    SEE_MASK_NOCLOSEPROCESS, SHCreateItemFromParsingName, SHELLEXECUTEINFOW, SIGDN,
    SIGDN_NORMALDISPLAY, SIGDN_PARENTRELATIVEPARSING, ShellExecuteExW,
};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows_core::{PCWSTR, w};

use super::util::{from_wide, wide};

const SHELL_TIMEOUT: Duration = Duration::from_secs(20);
const APPS_TTL: Duration = Duration::from_secs(120);
const MAX_APPS: usize = 4000;

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct AppEntry {
    pub name: String,
    /// Parsing name inside shell:AppsFolder (an AppUserModelID or a known-folder path).
    pub id: String,
}

#[derive(Default)]
pub(crate) struct Launcher {
    apps: Mutex<Option<(Instant, Vec<AppEntry>)>>,
}

fn launch_error(message: impl Into<String>) -> PlatformError {
    PlatformError::new(ErrorKind::LaunchFailed, message)
}

/// The name as the engine sent it, if it is a name at all.
fn check_app_name(name: &str) -> Result<&str, PlatformError> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 200 || name.chars().any(char::is_control) {
        return Err(launch_error("invalid app name"));
    }
    if name.contains(['\\', '/', ':', '"', '<', '>', '|', '*', '?', '%', '^', '&']) {
        return Err(launch_error(
            "open_app takes an app name, not a path, a link or a command line",
        ));
    }
    Ok(name)
}

/// A plain program name ("notepad", "WINWORD.EXE" -> "WINWORD"): letters, digits, _ + - only.
fn command_name(name: &str) -> Option<&str> {
    let base = match name.len().checked_sub(4) {
        Some(cut) if name.is_char_boundary(cut) && name[cut..].eq_ignore_ascii_case(".exe") => {
            &name[..cut]
        }
        _ => name,
    };
    let valid = !base.is_empty()
        && base.len() <= 64
        && base
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '+' | '-'));
    valid.then_some(base)
}

fn check_url(url: &str) -> Result<&str, PlatformError> {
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

/// `C:\...` (not UNC, not relative).
fn is_drive_path(path: &str) -> bool {
    let b = path.as_bytes();
    b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b[2] == b'\\' || b[2] == b'/')
}

fn is_local_exe(path: &str) -> bool {
    is_drive_path(path)
        && path.len() > 4
        && path.is_char_boundary(path.len() - 4)
        && path[path.len() - 4..].eq_ignore_ascii_case(".exe")
        && std::path::Path::new(path).is_file()
}

fn parent_dir(path: &str) -> Option<String> {
    std::path::Path::new(path)
        .parent()
        .map(|p| p.to_string_lossy().into_owned())
        .filter(|p| is_drive_path(p))
}

/// Program registered under App Paths (how the Run box finds chrome, winword, excel...).
fn app_path(base: &str) -> Option<String> {
    let key = wide(&format!(
        "Software\\Microsoft\\Windows\\CurrentVersion\\App Paths\\{base}.exe"
    ));
    for root in [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE] {
        let mut buf = vec![0u16; 1024];
        let mut size = (buf.len() * 2) as u32;
        // SAFETY: `buf` holds `size` bytes; the default value is read as a string (variables expanded).
        let status = unsafe {
            RegGetValueW(
                root,
                PCWSTR(key.as_ptr()),
                PCWSTR::null(),
                RRF_RT_REG_SZ,
                None,
                Some(buf.as_mut_ptr().cast()),
                Some(&mut size),
            )
        };
        if status == ERROR_SUCCESS {
            let path = from_wide(&buf).trim().trim_matches('"').to_string();
            if is_local_exe(&path) {
                return Some(path);
            }
        }
    }
    None
}

/// `<base>.exe` in the absolute PATH directories only: the current directory is never searched.
fn search_path(base: &str) -> Option<String> {
    let path = std::env::var("PATH").ok()?;
    let dirs: Vec<&str> = path
        .split(';')
        .map(|d| d.trim().trim_matches('"'))
        .filter(|d| is_drive_path(d))
        .collect();
    if dirs.is_empty() {
        return None;
    }
    let (dirs, name) = (wide(&dirs.join(";")), wide(base));
    let mut buf = vec![0u16; 1024];
    // SAFETY: explicit search path and file name, NUL-terminated; `buf` receives the result.
    let n = unsafe {
        SearchPathW(
            PCWSTR(dirs.as_ptr()),
            PCWSTR(name.as_ptr()),
            w!(".exe"),
            Some(&mut buf),
            None,
        )
    };
    if n == 0 || n as usize >= buf.len() {
        return None;
    }
    let found = from_wide(&buf);
    is_local_exe(&found).then_some(found)
}

fn display_name(item: &IShellItem, kind: SIGDN) -> Option<String> {
    // SAFETY: the shell allocates the string; it is copied, then freed here.
    unsafe {
        let raw = item.GetDisplayName(kind).ok()?;
        let text = raw.to_string().ok();
        CoTaskMemFree(Some(raw.0 as *const core::ffi::c_void));
        text.filter(|t| !t.trim().is_empty())
    }
}

/// Every app of the Start menu (desktop and packaged), as the shell lists them.
fn enumerate_apps() -> Result<Vec<AppEntry>, PlatformError> {
    // SAFETY: shell item calls on an STA thread; every object is dropped before returning.
    unsafe {
        let folder: IShellItem = SHCreateItemFromParsingName(w!("shell:AppsFolder"), None)
            .map_err(|e| launch_error(format!("apps folder: {}", e.message())))?;
        let items: IEnumShellItems = folder
            .BindToHandler(None, &BHID_EnumItems)
            .map_err(|e| launch_error(format!("apps folder: {}", e.message())))?;
        let mut out = Vec::new();
        while out.len() < MAX_APPS {
            let mut batch: [Option<IShellItem>; 1] = [None];
            let mut fetched = 0u32;
            if items.Next(&mut batch, Some(&mut fetched)).is_err() || fetched == 0 {
                break;
            }
            let Some(item) = batch[0].take() else { break };
            let (Some(name), Some(id)) = (
                display_name(&item, SIGDN_NORMALDISPLAY),
                display_name(&item, SIGDN_PARENTRELATIVEPARSING),
            ) else {
                continue;
            };
            if !id.contains("://") {
                out.push(AppEntry { name, id }); // web shortcuts go through open_url instead
            }
        }
        Ok(out)
    }
}

/// ShellExecuteEx with the "open" verb and no arguments; returns the process id when the shell
/// started a process it can name (packaged apps are activated without one).
fn shell_execute(target: &str, directory: Option<&str>) -> Result<Option<u32>, PlatformError> {
    let (file, verb) = (wide(target), wide("open"));
    let dir = directory.map(wide);
    let mut info = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_FLAG_NO_UI | SEE_MASK_NOASYNC,
        lpVerb: PCWSTR(verb.as_ptr()),
        lpFile: PCWSTR(file.as_ptr()),
        lpDirectory: dir.as_ref().map_or(PCWSTR::null(), |d| PCWSTR(d.as_ptr())),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    // SAFETY: every string in `info` is NUL-terminated and outlives the call.
    unsafe { ShellExecuteExW(&mut info) }
        .map_err(|e| launch_error(format!("Windows could not open it: {}", e.message())))?;
    if info.hProcess.is_invalid() {
        return Ok(None);
    }
    // SAFETY: the shell gave us this process handle (SEE_MASK_NOCLOSEPROCESS); we close it once.
    let pid = unsafe {
        let pid = GetProcessId(info.hProcess);
        let _ = CloseHandle(info.hProcess);
        pid
    };
    Ok((pid != 0).then_some(pid))
}

/// Run shell work on a fresh single-threaded apartment, as the shell expects, with a deadline.
fn on_shell_thread<R: Send + 'static>(
    job: impl FnOnce() -> Result<R, PlatformError> + Send + 'static,
) -> Result<R, PlatformError> {
    let (tx, rx) = mpsc::channel();
    std::thread::Builder::new()
        .name("aeris-shell".into())
        .spawn(move || {
            // SAFETY: COM for this short-lived thread, balanced below.
            let hr =
                unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) };
            let _ = tx.send(job());
            if hr.is_ok() {
                // SAFETY: the job dropped every COM object it created.
                unsafe { CoUninitialize() };
            }
        })
        .map_err(|e| PlatformError::os(format!("shell thread: {e}")))?;
    rx.recv_timeout(SHELL_TIMEOUT).map_err(|_| {
        PlatformError::new(
            ErrorKind::Timeout,
            "Windows did not finish opening it in time",
        )
    })?
}

impl Launcher {
    fn installed_apps(&self) -> Result<Vec<AppEntry>, PlatformError> {
        if let Ok(cache) = self.apps.lock()
            && let Some((at, apps)) = cache.as_ref()
            && at.elapsed() < APPS_TTL
        {
            return Ok(apps.clone());
        }
        let apps = on_shell_thread(enumerate_apps)?;
        if let Ok(mut cache) = self.apps.lock() {
            *cache = Some((Instant::now(), apps.clone()));
        }
        Ok(apps)
    }

    pub(crate) fn open_app(&self, name: &str) -> Result<Option<u32>, PlatformError> {
        let name = check_app_name(name)?;
        if let Some(path) =
            command_name(name).and_then(|base| app_path(base).or_else(|| search_path(base)))
        {
            let dir = parent_dir(&path);
            return on_shell_thread(move || shell_execute(&path, dir.as_deref()));
        }
        let apps = self.installed_apps()?;
        let entry = best_match(&apps, |a| a.name.as_str(), name)
            .ok_or_else(|| launch_error(format!("no installed app is called '{name}'")))?;
        let target = format!("shell:AppsFolder\\{}", entry.id);
        on_shell_thread(move || shell_execute(&target, None))
    }

    pub(crate) fn open_url(&self, url: &str) -> Result<(), PlatformError> {
        let url = check_url(url)?.to_string();
        on_shell_thread(move || shell_execute(&url, None).map(|_| ()))
    }

    /// Start-menu apps (cached for a short while).
    #[cfg(test)]
    pub(crate) fn apps(&self) -> Result<Vec<AppEntry>, PlatformError> {
        self.installed_apps()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn app_names_cannot_carry_paths_links_or_commands() {
        assert_eq!(check_app_name("  Google Chrome "), Ok("Google Chrome"));
        for bad in [
            "",
            "C:\\Windows\\System32\\cmd.exe",
            "\\\\server\\share\\x.exe",
            "..\\x",
            "https://example.com",
            "ms-settings:",
            "cmd /c del *",
            "calc & notepad",
            "%COMSPEC%",
            "a\u{7}b",
        ] {
            assert!(check_app_name(bad).is_err(), "{bad:?} must be refused");
        }
    }

    #[test]
    fn command_names() {
        assert_eq!(command_name("notepad"), Some("notepad"));
        assert_eq!(command_name("WINWORD.EXE"), Some("WINWORD"));
        assert_eq!(command_name("notepad++"), Some("notepad++"));
        assert_eq!(command_name("Google Chrome"), None);
        assert_eq!(command_name("setup.bat"), None);
        assert_eq!(command_name(".exe"), None);
        assert_eq!(command_name("calculadora"), Some("calculadora"));
    }

    #[test]
    fn urls() {
        assert!(check_url("https://example.com/a?b=c").is_ok());
        assert!(check_url("mailto:someone@example.com").is_ok());
        for bad in [
            "file:///C:/x.exe",
            "javascript:alert(1)",
            "https://a b",
            "ms-settings:",
            "\"https://x\"",
        ] {
            assert!(check_url(bad).is_err(), "{bad:?} must be refused");
        }
    }

    #[test]
    fn only_drive_paths_count() {
        assert!(is_drive_path("C:\\Windows"));
        assert!(!is_drive_path("\\\\server\\share"));
        assert!(!is_drive_path("relative\\dir"));
        assert!(!is_drive_path("."));
    }

    #[test]
    fn finds_system_programs_without_the_current_directory() {
        let notepad = search_path("notepad").expect("notepad.exe is on the PATH");
        assert!(
            notepad.to_ascii_lowercase().ends_with("\\notepad.exe"),
            "{notepad}"
        );
        assert_eq!(search_path("definitely-not-an-aeris-program"), None);
    }

    #[test]
    fn lists_start_menu_apps() {
        let apps = Launcher::default().apps().expect("apps folder");
        assert!(apps.len() > 5, "only {} apps", apps.len());
        assert!(
            apps.iter()
                .all(|a| !a.name.is_empty() && !a.id.contains("://"))
        );
    }
}
