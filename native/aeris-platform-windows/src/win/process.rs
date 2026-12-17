//! Process identity and integrity level (UIPI): Aeris never sends input to a process that runs
//! at a higher integrity level, and treats an unknown level as higher (fail closed).

use windows::Win32::Foundation::{CloseHandle, FILETIME, HANDLE};
use windows::Win32::Security::{
    GetSidSubAuthority, GetSidSubAuthorityCount, GetTokenInformation, TOKEN_MANDATORY_LABEL,
    TOKEN_QUERY, TokenIntegrityLevel,
};
use windows::Win32::System::Threading::{
    GetCurrentProcess, GetProcessTimes, OpenProcess, OpenProcessToken, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows_core::PWSTR;

#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct ProcessInfo {
    /// Lower-case file name, e.g. "notepad.exe".
    pub name: String,
    pub exe_path: Option<String>,
    /// Creation time (FILETIME ticks) to tell reused process ids apart.
    pub start: Option<String>,
    /// Mandatory integrity RID (0x2000 medium, 0x3000 high, 0x4000 system).
    pub integrity: Option<u32>,
}

struct OwnedHandle(HANDLE);

impl Drop for OwnedHandle {
    fn drop(&mut self) {
        // SAFETY: we own this handle and close it once.
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

fn integrity_of(process: HANDLE) -> Option<u32> {
    let mut token = HANDLE::default();
    // SAFETY: `process` is a valid handle with query rights; `token` receives a new handle.
    unsafe { OpenProcessToken(process, TOKEN_QUERY, &mut token) }.ok()?;
    let token = OwnedHandle(token);
    let mut len = 0u32;
    // SAFETY: size query with no buffer; failure is expected and only `len` is used.
    let _ = unsafe { GetTokenInformation(token.0, TokenIntegrityLevel, None, 0, &mut len) };
    if len == 0 || len > 4096 {
        return None;
    }
    // u64 storage keeps the buffer aligned for TOKEN_MANDATORY_LABEL.
    let mut buf = vec![0u64; (len as usize).div_ceil(8)];
    // SAFETY: `buf` has at least `len` bytes and suitable alignment.
    unsafe {
        GetTokenInformation(
            token.0,
            TokenIntegrityLevel,
            Some(buf.as_mut_ptr().cast()),
            len,
            &mut len,
        )
    }
    .ok()?;
    // SAFETY: the buffer now holds a TOKEN_MANDATORY_LABEL whose SID points inside `buf`.
    unsafe {
        let label = &*(buf.as_ptr() as *const TOKEN_MANDATORY_LABEL);
        let sid = label.Label.Sid;
        let count = *GetSidSubAuthorityCount(sid);
        if count == 0 {
            return None;
        }
        Some(*GetSidSubAuthority(sid, u32::from(count) - 1))
    }
}

/// Integrity level of this process (Aeris).
pub(crate) fn own_integrity() -> Option<u32> {
    // SAFETY: the pseudo handle of the current process needs no closing.
    integrity_of(unsafe { GetCurrentProcess() })
}

pub(crate) fn process_info(pid: u32) -> ProcessInfo {
    // SAFETY: plain query; failure (protected/system processes) yields an empty identity.
    let Ok(handle) = (unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }) else {
        return ProcessInfo::default();
    };
    let handle = OwnedHandle(handle);
    let mut buf = vec![0u16; 1024];
    let mut size = buf.len() as u32;
    // SAFETY: `buf` has `size` u16 slots.
    let path = unsafe {
        QueryFullProcessImageNameW(
            handle.0,
            PROCESS_NAME_WIN32,
            PWSTR(buf.as_mut_ptr()),
            &mut size,
        )
    }
    .ok()
    .map(|()| String::from_utf16_lossy(&buf[..size as usize]));
    let name = path
        .as_deref()
        .and_then(|p| p.rsplit('\\').next())
        .map(str::to_lowercase)
        .unwrap_or_default();
    let (mut created, mut exited, mut kernel, mut user) = (
        FILETIME::default(),
        FILETIME::default(),
        FILETIME::default(),
        FILETIME::default(),
    );
    // SAFETY: valid handle and out pointers.
    let start =
        unsafe { GetProcessTimes(handle.0, &mut created, &mut exited, &mut kernel, &mut user) }
            .ok()
            .map(|()| {
                ((u64::from(created.dwHighDateTime) << 32) | u64::from(created.dwLowDateTime))
                    .to_string()
            });
    ProcessInfo {
        name,
        exe_path: path,
        start,
        integrity: integrity_of(handle.0),
    }
}

/// `Some(true)` when the target runs above Aeris's integrity level, `None` when unknown.
pub(crate) fn is_elevated(target: Option<u32>, own: Option<u32>) -> Option<bool> {
    match (target, own) {
        (Some(t), Some(o)) => Some(t > o),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_this_process() {
        // SAFETY: trivial query of the current process id.
        let pid = unsafe { windows::Win32::System::Threading::GetCurrentProcessId() };
        let info = process_info(pid);
        assert!(info.name.ends_with(".exe"), "{info:?}");
        assert!(info.start.is_some());
        assert_eq!(info.integrity, own_integrity());
        assert!(info.integrity.is_some());
        assert_eq!(is_elevated(info.integrity, own_integrity()), Some(false));
        assert_eq!(is_elevated(None, own_integrity()), None);
    }

    #[test]
    fn unknown_process_has_empty_identity() {
        assert_eq!(process_info(0xFFFF_FFF0).name, "");
    }
}
