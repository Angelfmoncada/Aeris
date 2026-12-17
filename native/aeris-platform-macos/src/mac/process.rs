//! Process identity (executable, start time) and privilege of the owners of windows.

use std::ffi::c_void;
use std::path::Path;

use aeris_protocol::AppIdentity;

fn bsd_info(pid: u32) -> Option<libc::proc_bsdinfo> {
    let pid = i32::try_from(pid).ok()?;
    // SAFETY: `proc_bsdinfo` is plain old data; all-zero is a valid value.
    let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
    let size = i32::try_from(std::mem::size_of::<libc::proc_bsdinfo>()).ok()?;
    // SAFETY: the buffer is a `proc_bsdinfo` of exactly `size` bytes, the documented layout of
    // PROC_PIDTBSDINFO.
    let written = unsafe {
        libc::proc_pidinfo(
            pid,
            libc::PROC_PIDTBSDINFO,
            0,
            (&raw mut info).cast::<c_void>(),
            size,
        )
    };
    (written == size).then_some(info)
}

/// Full path of the process's executable.
pub(crate) fn exe_path(pid: u32) -> Option<String> {
    let pid = i32::try_from(pid).ok()?;
    let mut buf = vec![0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    let len = u32::try_from(buf.len()).ok()?;
    // SAFETY: `buf` is writable for `len` bytes; proc_pidpath writes at most that many.
    let written = unsafe { libc::proc_pidpath(pid, buf.as_mut_ptr().cast::<c_void>(), len) };
    let written = usize::try_from(written).ok().filter(|n| *n > 0)?;
    buf.truncate(written);
    String::from_utf8(buf).ok()
}

/// Lower-case executable file name ("/Applications/Safari.app/Contents/MacOS/Safari" ->
/// "safari"), the form exclusion lists use.
pub(crate) fn process_name(exe: Option<&str>, fallback: &str) -> String {
    exe.and_then(|p| Path::new(p).file_name())
        .and_then(|n| n.to_str())
        .unwrap_or(fallback)
        .trim()
        .to_lowercase()
}

pub(crate) fn identity(pid: u32, owner_name: Option<&str>) -> AppIdentity {
    let exe = exe_path(pid);
    let process_start = bsd_info(pid)
        .map(|info| format!("{}.{:06}", info.pbi_start_tvsec, info.pbi_start_tvusec));
    AppIdentity {
        pid,
        process_start,
        process_name: process_name(exe.as_deref(), owner_name.unwrap_or_default()),
        exe_path: exe,
    }
}

/// `Some(true)` when the process runs as another user (root, system daemons, the window server),
/// `Some(false)` when it runs as the same user as Aeris, `None` when macOS does not say.
pub(crate) fn elevated(pid: u32) -> Option<bool> {
    let info = bsd_info(pid)?;
    // SAFETY: geteuid has no preconditions and cannot fail.
    let own = unsafe { libc::geteuid() };
    Some(info.pbi_uid != own)
}

pub(crate) fn own_pid() -> u32 {
    std::process::id()
}
