//! Browsers left behind by a Horadric that was killed.
//!
//! A Horadric ended from the task manager, or one that hung and was
//! killed, leaves its WebView2 browser running on the profile, and the
//! next start's environment joined that half dead browser and waited on
//! it. So before the browser starts, the browser processes on this
//! profile whose Horadric is gone are given a moment to exit and then
//! ended, with their helpers.
//!
//! Every Horadric on the machine, dev instances too, shares the profile
//! (see `web::profile`), and a second Horadric joins the browser the
//! first one started. A browser is only ended when no live Horadric
//! started it and no other program's window holds one of its pages, so
//! the browser of a Horadric still running is never touched.

use std::ffi::c_void;
use std::path::Path;
use std::time::{Duration, Instant};

use windows::core::BOOL;
use windows::Win32::Foundation::{CloseHandle, FILETIME, HANDLE, HWND, LPARAM, WAIT_OBJECT_0};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Threading::{
    GetCurrentProcessId, GetProcessTimes, OpenProcess, TerminateProcess, WaitForSingleObject,
    PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumChildWindows, EnumWindows, GetWindowThreadProcessId,
};

/// How long a browser left behind gets to exit by itself before it is
/// ended: one whose Horadric was killed a moment ago may be on its way.
const GRACE: Duration = Duration::from_millis(1500);

/// The profile folder a WebView2 browser process was started on, from its
/// command line. None for anything else: another program, or a helper of
/// a browser (a renderer, the GPU process), which goes with its browser.
pub fn profile_of(command_line: &str) -> Option<String> {
    if !command_line.contains("--embedded-browser-webview") || command_line.contains(" --type=") {
        return None;
    }
    let (_, rest) = command_line.split_once("--user-data-dir=")?;
    let dir = match rest.strip_prefix('"') {
        Some(quoted) => quoted.split('"').next()?,
        None => rest.split_whitespace().next()?,
    };
    (!dir.is_empty()).then(|| dir.to_string())
}

/// Whether the folder `dir` is `folder` or inside it, compared as Windows
/// compares paths: letter case and the kind of slash do not matter.
pub fn within(dir: &str, folder: &str) -> bool {
    let plain = |p: &str| p.replace('/', "\\").trim_end_matches('\\').to_lowercase();
    let (dir, folder) = (plain(dir), plain(folder));
    !folder.is_empty()
        && (dir == folder
            || dir
                .strip_prefix(&folder)
                .is_some_and(|rest| rest.starts_with('\\')))
}

/// A process as the snapshot shows it.
struct Process {
    pid: u32,
    parent: u32,
    exe: String,
}

/// Ends the browsers on the profile in `folder` that their Horadric left
/// behind. Blocks for up to [`GRACE`] when it finds one, so it runs off
/// the UI thread.
pub fn end(folder: &Path) {
    let folder = folder.to_string_lossy().into_owned();
    let all = processes();
    let me = unsafe { GetCurrentProcessId() };
    let horadric = std::env::current_exe()
        .ok()
        .and_then(|p| Some(p.file_name()?.to_string_lossy().to_lowercase()))
        .unwrap_or_else(|| "horadric.exe".into());
    let mut left = Vec::new();
    for p in all
        .iter()
        .filter(|p| p.exe.eq_ignore_ascii_case("msedgewebview2.exe"))
    {
        if p.parent == me {
            continue;
        }
        let Some(started) = born(p.pid) else {
            continue;
        };
        let ours = command_line(p.pid)
            .and_then(|c| profile_of(&c))
            .is_some_and(|dir| within(&dir, &folder));
        if !ours {
            continue;
        }
        // A parent id can be another process's by now, so the parent
        // counts only when it started before its browser.
        let owner_alive = all.iter().any(|q| {
            q.pid == p.parent && q.exe.to_lowercase() == horadric && born_before(q.pid, started)
        });
        if owner_alive {
            continue;
        }
        let mut tree = vec![p.pid];
        tree.extend(
            all.iter()
                .filter(|q| q.parent == p.pid && born(q.pid).is_some_and(|b| b >= started))
                .map(|q| q.pid),
        );
        if shown_elsewhere(&tree) {
            continue;
        }
        left.push(tree);
    }
    if left.is_empty() {
        return;
    }
    let until = Instant::now() + GRACE;
    for tree in left {
        // The browser first: its helpers usually go with it.
        for (n, pid) in tree.iter().enumerate() {
            let Ok(h) =
                (unsafe { OpenProcess(PROCESS_SYNCHRONIZE | PROCESS_TERMINATE, false, *pid) })
            else {
                continue;
            };
            let wait = until.saturating_duration_since(Instant::now()).as_millis() as u32;
            if unsafe { WaitForSingleObject(h, wait) } != WAIT_OBJECT_0 {
                let _ = unsafe { TerminateProcess(h, 1) };
                if n == 0 {
                    eprintln!(
                        "horadric: ended browser {pid}, left behind by a Horadric that is gone"
                    );
                }
            }
            let _ = unsafe { CloseHandle(h) };
        }
    }
}

/// Every process running, by the snapshot Windows takes.
fn processes() -> Vec<Process> {
    let mut found = Vec::new();
    let Ok(snap) = (unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }) else {
        return found;
    };
    let mut entry = PROCESSENTRY32W {
        dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    let mut more = unsafe { Process32FirstW(snap, &mut entry) }.is_ok();
    while more {
        let len = entry
            .szExeFile
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(entry.szExeFile.len());
        found.push(Process {
            pid: entry.th32ProcessID,
            parent: entry.th32ParentProcessID,
            exe: String::from_utf16_lossy(&entry.szExeFile[..len]),
        });
        more = unsafe { Process32NextW(snap, &mut entry) }.is_ok();
    }
    let _ = unsafe { CloseHandle(snap) };
    found
}

/// When the process `pid` started, in Windows' file time, None when it
/// is gone or will not say.
fn born(pid: u32) -> Option<u64> {
    let h = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?;
    let mut t = [FILETIME::default(); 4];
    let [created, exited, kernel, user] = &mut t;
    let ok = unsafe { GetProcessTimes(h, created, exited, kernel, user) }.is_ok();
    let _ = unsafe { CloseHandle(h) };
    ok.then(|| (u64::from(created.dwHighDateTime) << 32) | u64::from(created.dwLowDateTime))
}

/// Whether the process `pid` runs and started no later than `than`.
fn born_before(pid: u32, than: u64) -> bool {
    born(pid).is_some_and(|b| b <= than)
}

#[link(name = "ntdll")]
extern "system" {
    /// Class 60 is the command line, which this answers for a handle with
    /// no more than the right to query, where reading the process's
    /// memory would want more.
    fn NtQueryInformationProcess(
        process: HANDLE,
        class: u32,
        info: *mut c_void,
        size: u32,
        returned: *mut u32,
    ) -> i32;
}

/// The command line the process `pid` was started with.
fn command_line(pid: u32) -> Option<String> {
    let h = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?;
    // A counted string's header, then its text, in `u64`s so the header's
    // pointer is aligned.
    let mut buf = vec![0u64; 8200];
    let bytes = std::mem::size_of_val(buf.as_slice());
    let mut returned = 0u32;
    let status = unsafe {
        NtQueryInformationProcess(h, 60, buf.as_mut_ptr().cast(), bytes as u32, &mut returned)
    };
    let _ = unsafe { CloseHandle(h) };
    if status < 0 {
        return None;
    }
    #[repr(C)]
    struct Counted {
        bytes: u16,
        room: u16,
        text: *const u16,
    }
    let start = buf.as_ptr() as usize;
    // SAFETY: the call succeeded, so the buffer starts with the header.
    let header = unsafe { &*(buf.as_ptr() as *const Counted) };
    let (at, len) = (header.text as usize, header.bytes as usize);
    // The text is in the buffer handed over, or it is not read.
    if at < start + std::mem::size_of::<Counted>() || at + len > start + bytes {
        return None;
    }
    // SAFETY: checked above to lie within `buf`, which is alive.
    let units = unsafe { std::slice::from_raw_parts(header.text, len / 2) };
    Some(String::from_utf16_lossy(units))
}

/// Whether a window of another program holds a window of one of the
/// processes `tree`: a page of that browser on some Horadric's pane or
/// park window, which a browser left behind never has, since its windows
/// went with the windows of the Horadric that died.
fn shown_elsewhere(tree: &[u32]) -> bool {
    struct Look<'a> {
        tree: &'a [u32],
        found: bool,
    }
    fn owner(w: HWND) -> u32 {
        let mut pid = 0u32;
        unsafe { GetWindowThreadProcessId(w, Some(&mut pid)) };
        pid
    }
    unsafe extern "system" fn child(w: HWND, look: LPARAM) -> BOOL {
        // SAFETY: `look` is the `Look` below, alive for the whole walk.
        let look = unsafe { &mut *(look.0 as *mut Look) };
        if look.tree.contains(&owner(w)) {
            look.found = true;
            return BOOL(0);
        }
        BOOL(1)
    }
    unsafe extern "system" fn top(w: HWND, look: LPARAM) -> BOOL {
        // SAFETY: as in `child`.
        let found = {
            let look = unsafe { &*(look.0 as *const Look) };
            if look.tree.contains(&owner(w)) {
                return BOOL(1);
            }
            look.found
        };
        if found {
            return BOOL(0);
        }
        let _ = unsafe { EnumChildWindows(Some(w), Some(child), look) };
        let look = unsafe { &*(look.0 as *const Look) };
        BOOL((!look.found) as i32)
    }
    let mut look = Look { tree, found: false };
    let _ = unsafe { EnumWindows(Some(top), LPARAM(&mut look as *mut Look as isize)) };
    look.found
}

#[cfg(test)]
mod tests {
    use super::*;

    const BROWSER: &str = r#""C:\Program Files (x86)\Microsoft\EdgeWebView\Application\159.0.4402.55\msedgewebview2.exe" --embedded-browser-webview=1 --webview-exe-name=horadric.exe --user-data-dir="C:\Users\Ann Ø\AppData\Local\Horadric\web\EBWebView" --noerrdialogs --mojo-named-platform-channel-pipe=54408.22280.49"#;

    #[test]
    fn a_webview2_browser_tells_its_profile_and_its_helpers_do_not() {
        assert_eq!(
            profile_of(BROWSER).as_deref(),
            Some(r"C:\Users\Ann Ø\AppData\Local\Horadric\web\EBWebView")
        );
        let renderer = format!("{BROWSER} --type=renderer");
        assert_eq!(profile_of(&renderer), None);
        // Unquoted, as a path with no spaces may come.
        assert_eq!(
            profile_of(
                r"msedgewebview2.exe --embedded-browser-webview=1 --user-data-dir=C:\x\web\EBWebView --noerrdialogs"
            )
            .as_deref(),
            Some(r"C:\x\web\EBWebView")
        );
        // Edge itself, or another program's browser with no profile named.
        assert_eq!(profile_of(r#"msedge.exe --user-data-dir="C:\x\web""#), None);
        assert_eq!(
            profile_of("msedgewebview2.exe --embedded-browser-webview=1"),
            None
        );
        assert_eq!(
            profile_of(r#"msedgewebview2.exe --embedded-browser-webview=1 --user-data-dir="""#),
            None
        );
    }

    #[test]
    fn a_profile_is_ours_only_inside_our_folder() {
        let ours = r"C:\Users\Ann Ø\AppData\Local\Horadric\web";
        assert!(within(
            r"C:\Users\Ann Ø\AppData\Local\Horadric\web\EBWebView",
            ours
        ));
        assert!(within(r"c:/users/ann ø/appdata/local/horadric/WEB/", ours));
        assert!(within(ours, &format!("{ours}\\")));
        // A folder whose name only starts the same is another's.
        assert!(!within(
            r"C:\Users\Ann Ø\AppData\Local\Horadric\web-old\EBWebView",
            ours
        ));
        assert!(!within(
            r"C:\Users\Ann Ø\AppData\Local\Other\EBWebView",
            ours
        ));
        assert!(!within(r"C:\anything", ""));
    }
}
