//! `horadric watch`: starts the app again when it crashes.
//!
//! Each app starts one beside it, detached and windowless. It waits for the
//! app to end. Quit, a reload and an update all leave the app's message
//! loop and return from `run`, and the app writes its pid to `ended` in the
//! state folder then, so the watcher leaves those be. The exit code cannot
//! tell: a clean quit has been seen to end with 0x87A, after `main` was
//! done. An app that ended without writing it (an access violation, an
//! abort, a kill) crashed, and the watcher starts it again, which attaches
//! to the session hosts that ran on, as after a reload. It then watches that app, so one watcher
//! sees a run of crashes through and its restarts can be counted.
//!
//! The session hosts outlive the app too, but they are one per session and
//! there may be none, so the app's own watcher is the one place that always
//! exists exactly when there is an app to bring back.
//!
//! It never loops: at most [`BACKOFF`]`.len()` restarts in [`WINDOW`], each
//! later than the one before, counted from `restart.log` on disk, so a
//! restarted app that runs a moment and crashes again counts against the
//! same limit. Past it the watcher gives up for good, says so in the log,
//! the next start's toast and a message box, and leaves. A named mutex
//! keeps it to one watcher per instance.

use std::fs;
use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// How long restarts are remembered for the crash loop guard.
const WINDOW: u64 = 10 * 60;
/// The wait before each restart within [`WINDOW`]: the first after 2
/// seconds, the third after 30, and none after that.
const BACKOFF: [u64; 3] = [2, 10, 30];
/// Set by the watcher on the app it starts, so that app does not start a
/// watcher of its own: this one is already watching it.
pub const WATCHED_ENV: &str = "HORADRIC_WATCHED";
/// How long a new watcher waits for the one before it to leave. A reload's
/// old app writes `ended` and its watcher leaves at once, but the new app
/// may be up first.
const HANDOVER_WAIT: Duration = Duration::from_secs(60);
/// The log keeps this many lines, so it never grows without end.
const LOG_LINES: usize = 200;
/// Where an app that ends on purpose leaves its pid.
const ENDED: &str = "ended";

/// What the watcher does once the app it watches has ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Next {
    /// The app ended on purpose.
    Leave,
    /// It crashed: start it again after this wait.
    Restart(Duration),
    /// It crashed too often lately.
    GiveUp,
}

/// Exit codes that mean the app was meant to end even without `ended`. 0
/// is a clean end; 1 is what Task Manager's End task and a rolled back
/// reload's kill leave, and a restart there would fight `swap` putting the
/// old build back; Ctrl+C is someone stopping `horadric app` in a terminal.
fn deliberate(code: u32) -> bool {
    const CONTROL_C_EXIT: u32 = 0xC000_013A;
    matches!(code, 0 | 1 | CONTROL_C_EXIT)
}

/// Whether `ended`, as read from the file, was written by app `pid`.
fn ended_by(ended: &str, pid: u32) -> bool {
    ended.trim().parse::<u32>() == Ok(pid)
}

/// What to do once app `pid` ended with `code`, `recent` restarts after
/// [`WINDOW`] began and with `ended` read from the file.
fn next(code: u32, ended: bool, recent: usize) -> Next {
    if ended || deliberate(code) {
        Next::Leave
    } else if let Some(&secs) = BACKOFF.get(recent) {
        Next::Restart(Duration::from_secs(secs))
    } else {
        Next::GiveUp
    }
}

/// How many restarts `log` records in the [`WINDOW`] before `now`. Lines
/// are `<unix seconds> <text>`, and only a restart's text starts with
/// `restarted`.
fn recent_restarts(log: &str, now: u64) -> usize {
    log.lines()
        .filter_map(|line| line.split_once(' '))
        .filter(|(_, text)| text.starts_with("restarted"))
        .filter_map(|(secs, _)| secs.parse::<u64>().ok())
        .filter(|&t| t <= now && now - t < WINDOW)
        .count()
}

/// An exit code as the log and the toast say it.
fn describe(code: u32) -> String {
    let what = match code {
        0xC000_0005 => " (access violation)",
        0xC000_00FD => " (stack overflow)",
        0xC000_0409 => " (aborted)",
        0xC000_0374 => " (heap corruption)",
        0xFFFF_FFFF => " (killed)",
        _ => "",
    };
    format!("exit code 0x{code:08X}{what}")
}

/// The last [`LOG_LINES`] lines of `log` with `line` after them.
fn appended(log: &str, line: &str) -> String {
    let lines: Vec<&str> = log.lines().chain([line]).collect();
    let keep = &lines[lines.len().saturating_sub(LOG_LINES)..];
    let mut out = keep.join("\n");
    out.push('\n');
    out
}

fn log_path() -> PathBuf {
    horadric_hooks::state_dir()
        .unwrap_or_default()
        .join("restart.log")
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn ended_path() -> PathBuf {
    horadric_hooks::state_dir().unwrap_or_default().join(ENDED)
}

/// Says this app ended on purpose, for its watcher. Called once `run` has
/// returned, whatever it returned: an error there is one a restart would
/// only repeat.
pub fn ended() {
    let _ = fs::write(ended_path(), std::process::id().to_string());
}

fn log(text: &str) {
    let path = log_path();
    if let Some(dir) = path.parent() {
        let _ = fs::create_dir_all(dir);
    }
    let old = fs::read_to_string(&path).unwrap_or_default();
    let _ = fs::write(&path, appended(&old, &format!("{} {text}", now())));
}

/// Starts a watcher for this app, unless one started this app and watches
/// it already. Not fatal: without it the app runs as it always did.
pub fn start() {
    if std::env::var_os(WATCHED_ENV).is_some() {
        // Gone before the app starts anything, so no session, host or
        // reload's `swap` inherits it and goes unwatched after.
        std::env::remove_var(WATCHED_ENV);
        return;
    }
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let pid = std::process::id().to_string();
    let started = crate::detach(horadric_hooks::no_window(
        std::process::Command::new(exe).args(["watch", "--pid", &pid]),
    ))
    .stdin(std::process::Stdio::null())
    .stdout(std::process::Stdio::null())
    .stderr(std::process::Stdio::null())
    .spawn();
    if let Err(e) = started {
        eprintln!("horadric: no watcher, a crash will not restart Horadric: {e}");
    }
}

/// `horadric watch --pid N`, started by the app with its own pid.
pub fn run(args: &[String]) -> Result<(), String> {
    let pid = match args {
        [flag, pid] if flag == "--pid" => pid.parse::<u32>().map_err(|e| e.to_string())?,
        _ => return Err("usage: horadric watch --pid N".into()),
    };
    let Some(only) = win::Only::take(HANDOVER_WAIT) else {
        log(&format!(
            "another watcher kept watching, pid {pid} goes unwatched"
        ));
        return Ok(());
    };
    let Some(mut app) = win::Process::open(pid) else {
        return Ok(());
    };
    let mut pid = pid;
    loop {
        let code = app.wait();
        let ended = ended_by(&fs::read_to_string(ended_path()).unwrap_or_default(), pid);
        let recent = recent_restarts(&fs::read_to_string(log_path()).unwrap_or_default(), now());
        let delay = match next(code, ended, recent) {
            Next::Leave => return Ok(()),
            Next::Restart(delay) => delay,
            Next::GiveUp => {
                // A Horadric started by hand while the message waits gets
                // a watcher of its own.
                drop(only);
                give_up(code, recent);
                return Ok(());
            }
        };
        if win::shutting_down() {
            return Ok(());
        }
        std::thread::sleep(delay);
        // Windows may have begun to log off during the wait, or someone
        // started Horadric by hand: either way it is not ours to start.
        if win::shutting_down() {
            return Ok(());
        }
        if crate::running() {
            log(&format!(
                "not restarted after {}: another Horadric already runs",
                describe(code)
            ));
            return Ok(());
        }
        (app, pid) = match restart() {
            Ok(started) => started,
            Err(e) => {
                log(&format!("restart after {} failed: {e}", describe(code)));
                return Ok(());
            }
        };
        log(&format!(
            "restarted after {}, waited {}s, restart {} of {} in {} minutes",
            describe(code),
            delay.as_secs(),
            recent + 1,
            BACKOFF.len(),
            WINDOW / 60
        ));
        horadric_ui::crashlog::note(&format!(
            "{} Horadric stopped with {} and was started again by itself.",
            horadric_ui::crashlog::stamp(),
            describe(code)
        ));
    }
}

/// Starts the app the way the launcher does, marked as watched by this
/// watcher.
fn restart() -> Result<(win::Process, u32), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let child = crate::detach(horadric_hooks::no_window(
        std::process::Command::new(&exe).arg("app"),
    ))
    .env(WATCHED_ENV, std::process::id().to_string())
    .stdin(std::process::Stdio::null())
    .stdout(std::process::Stdio::null())
    .stderr(std::process::Stdio::null())
    .spawn()
    .map_err(|e| format!("could not start {}: {e}", exe.display()))?;
    let app = win::Process::open(child.id()).ok_or("it ended at once")?;
    Ok((app, child.id()))
}

fn give_up(code: u32, recent: usize) {
    let text = format!(
        "Horadric stopped with {} and was not started again: it had already been \
         restarted {recent} times in the last {} minutes. Start it from the Start menu \
         when you are ready. The log is in {}.",
        describe(code),
        WINDOW / 60,
        log_path().display()
    );
    log(&format!(
        "gave up after {}: {recent} restarts in {} minutes",
        describe(code),
        WINDOW / 60
    ));
    horadric_ui::crashlog::note(&format!("{} {text}", horadric_ui::crashlog::stamp()));
    win::tell(&text);
}

mod win {
    use std::time::Duration;

    use windows::core::{w, HSTRING};
    use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_ABANDONED, WAIT_OBJECT_0};
    use windows::Win32::System::Threading::{
        CreateMutexW, GetExitCodeProcess, OpenProcess, ReleaseMutex, WaitForSingleObject, INFINITE,
        PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        GetSystemMetrics, MessageBoxW, MB_ICONWARNING, MB_OK, MB_SETFOREGROUND, MB_TOPMOST,
        SM_SHUTTINGDOWN,
    };

    /// This instance's watcher mutex, held while this is its watcher.
    pub struct Only(HANDLE);

    impl Only {
        /// Waits up to `wait` for any watcher before this one to leave.
        pub fn take(wait: Duration) -> Option<Only> {
            let name = HSTRING::from(format!(
                "Local\\horadric-watch-{}",
                horadric_hooks::instance()
            ));
            // SAFETY: plain calls; the handle is closed in Drop, or here.
            unsafe {
                let handle = CreateMutexW(None, false, &name).ok()?;
                let got = WaitForSingleObject(handle, wait.as_millis() as u32);
                // Abandoned is a watcher that was killed: the mutex is ours.
                if got == WAIT_OBJECT_0 || got == WAIT_ABANDONED {
                    Some(Only(handle))
                } else {
                    let _ = CloseHandle(handle);
                    None
                }
            }
        }
    }

    impl Drop for Only {
        fn drop(&mut self) {
            // SAFETY: the handle is this value's and owned by this thread.
            unsafe {
                let _ = ReleaseMutex(self.0);
                let _ = CloseHandle(self.0);
            }
        }
    }

    pub struct Process(HANDLE);

    impl Process {
        /// None for a process that is already gone.
        pub fn open(pid: u32) -> Option<Process> {
            // SAFETY: plain call; the handle is closed in Drop.
            unsafe {
                OpenProcess(
                    PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION,
                    false,
                    pid,
                )
                .ok()
                .map(Process)
            }
        }

        /// Waits for it to end and gives its exit code.
        pub fn wait(&mut self) -> u32 {
            let mut code = 0u32;
            // SAFETY: the handle is open for both rights used here.
            unsafe {
                WaitForSingleObject(self.0, INFINITE);
                // Unread counts as a clean end: never a restart on a guess.
                if GetExitCodeProcess(self.0, &mut code).is_err() {
                    return 0;
                }
            }
            code
        }
    }

    impl Drop for Process {
        fn drop(&mut self) {
            // SAFETY: the handle is this value's.
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }

    /// Windows is logging off or shutting down, which ends the app too.
    pub fn shutting_down() -> bool {
        // SAFETY: plain call.
        unsafe { GetSystemMetrics(SM_SHUTTINGDOWN) != 0 }
    }

    pub fn tell(text: &str) {
        // SAFETY: plain call with owned strings.
        unsafe {
            MessageBoxW(
                None,
                &HSTRING::from(text),
                w!("Horadric"),
                MB_OK | MB_ICONWARNING | MB_SETFOREGROUND | MB_TOPMOST,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_clean_end_is_left_alone() {
        assert_eq!(next(0, false, 0), Next::Leave);
        assert_eq!(next(1, false, 0), Next::Leave);
        assert_eq!(next(0xC000_013A, false, 0), Next::Leave);
        assert_eq!(next(0, false, 9), Next::Leave);
        // A quit's exit code is not always 0: `ended` says it.
        assert_eq!(next(0x87A, true, 0), Next::Leave);
        assert_eq!(next(0x87A, true, 9), Next::Leave);
    }

    #[test]
    fn ended_counts_only_for_the_app_that_wrote_it() {
        assert!(ended_by("4242", 4242));
        assert!(ended_by("4242\n", 4242));
        assert!(!ended_by("4241", 4242));
        assert!(!ended_by("", 4242));
        assert!(!ended_by("junk", 4242));
    }

    #[test]
    fn a_crash_is_restarted_slower_each_time_then_given_up() {
        let crash = 0xC000_0005;
        assert_eq!(next(crash, false, 0), Next::Restart(Duration::from_secs(2)));
        assert_eq!(
            next(crash, false, 1),
            Next::Restart(Duration::from_secs(10))
        );
        assert_eq!(
            next(crash, false, 2),
            Next::Restart(Duration::from_secs(30))
        );
        assert_eq!(next(crash, false, 3), Next::GiveUp);
        assert_eq!(next(0xFFFF_FFFF, false, 7), Next::GiveUp);
    }

    #[test]
    fn only_restarts_within_the_window_count() {
        let now = 10_000;
        let log = format!(
            "{} restarted after exit code 0xC0000005\n\
             {} restarted after exit code 0xFFFFFFFF\n\
             {} gave up after exit code 0xFFFFFFFF\n\
             {} restart after exit code 0x1 failed: x\n\
             torn line\n\
             {} restarted after exit code 0xC0000409\n\
             {} restarted in the future\n",
            now - WINDOW,
            now - WINDOW + 1,
            now - 5,
            now - 4,
            now,
            now + 60,
        );
        assert_eq!(recent_restarts(&log, now), 2);
        assert_eq!(recent_restarts("", now), 0);
    }

    #[test]
    fn exit_codes_read_as_hex_with_a_name_when_known() {
        assert_eq!(
            describe(0xC000_0005),
            "exit code 0xC0000005 (access violation)"
        );
        assert_eq!(describe(0xFFFF_FFFF), "exit code 0xFFFFFFFF (killed)");
        assert_eq!(describe(3), "exit code 0x00000003");
    }

    #[test]
    fn the_log_keeps_its_newest_lines() {
        assert_eq!(appended("", "a"), "a\n");
        assert_eq!(appended("a\nb\n", "c"), "a\nb\nc\n");
        let long: String = (0..LOG_LINES).map(|i| format!("{i}\n")).collect();
        let out = appended(&long, "new");
        assert_eq!(out.lines().count(), LOG_LINES);
        assert_eq!(out.lines().next(), Some("1"));
        assert_eq!(out.lines().last(), Some("new"));
    }
}
