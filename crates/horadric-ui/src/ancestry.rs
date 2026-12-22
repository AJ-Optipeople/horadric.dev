//! Whose `horadric mcp` this is, by the programs that started it.
//!
//! A command the Hireling runs in its shell inherits its environment, its
//! session's id and key with it. A `claude` started there, and the server
//! that one starts, would speak to the app as the Hireling without being
//! it. The environment can not tell them apart, but the ancestry can: the
//! session's own server is started by the claude.exe its host started, with
//! nothing in between.

use std::collections::HashMap;

use windows::Win32::Foundation::{CloseHandle, FILETIME};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Threading::{
    GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
};

/// A process as the snapshot has it: its parent's id and its file name.
type Row = (u32, String);

/// Takes the Hireling's identity out of this process when it is not the
/// server its session's own claude.exe started. Called first thing, while
/// the process has one thread. Any other session's server is left as it is,
/// and so is one whose ancestry can not be read.
pub fn shed_borrowed_hireling() {
    use horadric_core::hireling_stops as stops;
    let mark = std::env::var(stops::HIRELING_ENV).ok();
    if !stops::is_hireling(mark.as_deref()) {
        return;
    }
    let Some(rows) = processes() else {
        return;
    };
    if own_server(&climb(&rows, born, std::process::id())) {
        return;
    }
    for name in [
        stops::HIRELING_ENV,
        horadric_hooks::SESSION_ENV,
        horadric_hooks::SECRET_KEY_ENV,
    ] {
        std::env::remove_var(name);
    }
}

/// Whether `chain`, the names of a server's ancestors with the nearest
/// first, is that of a session's own server: claude.exe, and Horadric right
/// above it (a session host, or `horadric setup`).
fn own_server(chain: &[String]) -> bool {
    let name = |i: usize| chain.get(i).map(|n| n.to_lowercase()).unwrap_or_default();
    name(0) == "claude.exe" && name(1).starts_with("horadric")
}

/// The names of the ancestors of process `of`, the nearest first. Windows
/// gives a dead parent's id to a new process, so one born after its child
/// is none, and ends the climb.
fn climb(rows: &HashMap<u32, Row>, born: impl Fn(u32) -> Option<u64>, of: u32) -> Vec<String> {
    let mut chain = Vec::new();
    let mut at = of;
    while let Some((parent, _)) = rows.get(&at) {
        let Some((_, name)) = rows.get(parent) else {
            break;
        };
        let younger = matches!((born(*parent), born(at)), (Some(p), Some(c)) if p > c);
        // The idle process is its own parent.
        if younger || *parent == at || chain.len() > 32 {
            break;
        }
        chain.push(name.clone());
        at = *parent;
    }
    chain
}

fn processes() -> Option<HashMap<u32, Row>> {
    let mut rows = HashMap::new();
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0).ok()?;
        let mut e = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut more = Process32FirstW(snap, &mut e).is_ok();
        while more {
            let end = e.szExeFile.iter().position(|&c| c == 0).unwrap_or(0);
            let name = String::from_utf16_lossy(&e.szExeFile[..end]);
            rows.insert(e.th32ProcessID, (e.th32ParentProcessID, name));
            more = Process32NextW(snap, &mut e).is_ok();
        }
        let _ = CloseHandle(snap);
    }
    (!rows.is_empty()).then_some(rows)
}

/// When process `pid` began, None when Windows will not say.
fn born(pid: u32) -> Option<u64> {
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut t = [FILETIME::default(); 4];
        let [created, exited, kernel, user] = &mut t;
        let read = GetProcessTimes(h, created, exited, kernel, user).is_ok();
        let _ = CloseHandle(h);
        read.then(|| u64::from(t[0].dwHighDateTime) << 32 | u64::from(t[0].dwLowDateTime))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(list: &[(u32, u32, &str)]) -> HashMap<u32, Row> {
        (list.iter())
            .map(|&(id, parent, name)| (id, (parent, name.to_string())))
            .collect()
    }

    #[test]
    fn only_the_server_of_the_sessions_own_claude_keeps_its_identity() {
        let all = rows(&[
            (1, 0, "horadric.exe"),
            (2, 1, "horadric-host-1-2.exe"),
            (3, 2, "claude.exe"),
            (4, 3, "horadric-host-1-2.exe"),
            (5, 3, "bash.exe"),
            (6, 5, "claude.exe"),
            (7, 6, "horadric-host-1-2.exe"),
            (8, 5, "horadric.exe"),
        ]);
        let own = |id| own_server(&climb(&all, |p| Some(u64::from(p)), id));
        assert!(own(4));
        // Of a claude started in the session's shell, and with none at all.
        assert!(!own(7));
        assert!(!own(8));
    }

    #[test]
    fn a_parent_younger_than_its_child_is_no_parent() {
        let all = rows(&[
            (9, 0, "horadric-host-1-2.exe"),
            (3, 9, "claude.exe"),
            (4, 3, "x"),
        ]);
        let climbed = |born: fn(u32) -> Option<u64>| climb(&all, born, 4);
        assert_eq!(climbed(|p| Some(u64::from(p % 9))).len(), 2);
        // The host's id went to a process begun after claude.exe.
        assert_eq!(climbed(|p| Some(u64::from(p == 9) * 9 + 1)), ["claude.exe"]);
        // Not told, the parent counts.
        assert_eq!(climbed(|_| None).len(), 2);
    }
}
