//! `horadric watch`: starts the app again when it crashes.
//!
//! Each app starts one beside it, detached and windowless. It waits for the
//! app to end. Quit, a reload and an update all leave the app's message
//! loop and return from `run`, and the app writes its pid to `ended` in the
//! state folder then, so the watcher leaves those be. The exit code cannot
//! tell: a clean quit has been seen to end with 0x87A, after `main` was
//! done. An app that ended without writing it (an access violation, an
//! abort, a kill) crashed, and the watcher starts it again, which attaches
//! to the session hosts that ran on, as after a reload. It then watches
//! that app, so one watcher sees a run of crashes through.
//!
//! The session hosts outlive the app too, but they are one per session and
//! there may be none, so the app's own watcher is the one place that always
//! exists exactly when there is an app to bring back.
//!
//! It runs from a copy of the binary in its own folder, as the hosts do,
//! so it never holds `horadric.exe` or `horadric.old.exe` open: `reload`,
//! its rollback, `install` and `uninstall` all move or delete those. While
//! one of them runs it holds `changing`, and the watcher starts nothing.
//!
//! It never loops: at most [`BACKOFF`]`.len()` restarts in [`WINDOW`],
//! each later than the one before. They are counted both in memory and in
//! `restart.log`, the larger count wins, so a restarted app that runs a
//! moment and crashes again counts against the same limit, and a log that
//! cannot be written or a clock set back does not reset it. A restart that
//! cannot be logged is not made. Past the limit the watcher gives up for
//! good, says so in the log, the next start's toast and a message box, and
//! leaves. A named mutex keeps it to one watcher per instance.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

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
/// The log is cut back to its newest [`LOG_LINES`] once it has twice as
/// many, so it never grows without end.
const LOG_LINES: usize = 200;
/// Where an app that ends on purpose leaves its pid.
const ENDED: &str = "ended";
/// Where `swap`, `install` and `uninstall` leave their pid while they
/// change the binaries.
const CHANGING: &str = "changing";
const COPY_PREFIX: &str = "horadric-watch-";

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

/// Whether a file holding a pid, as `ended` and `changing` do, holds `pid`.
fn holds_pid(text: &str, pid: u32) -> bool {
    text.trim().parse::<u32>() == Ok(pid)
}

/// What to do once the app ended with `code`, after `recent` restarts in
/// [`WINDOW`], `ended` saying whether it wrote `ended`.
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
/// `restarted`. One dated after `now` counts: the clock was set back since,
/// and skipping it would reset the count.
fn recent_restarts(log: &str, now: u64) -> usize {
    log.lines()
        .filter_map(|line| line.split_once(' '))
        .filter(|(_, text)| text.starts_with("restarted"))
        .filter_map(|(secs, _)| secs.parse::<u64>().ok())
        .filter(|&t| t.saturating_add(WINDOW) > now)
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

/// The newest [`LOG_LINES`] lines of `log`, or None while it is short
/// enough to leave as it is.
fn trimmed(log: &str) -> Option<String> {
    let lines: Vec<&str> = log.lines().collect();
    if lines.len() <= 2 * LOG_LINES {
        return None;
    }
    let mut out = lines[lines.len() - LOG_LINES..].join("\n");
    out.push('\n');
    Some(out)
}

/// `watch --pid N --exe PATH`: the app to watch and the binary to start it
/// again from, which is not this one, a copy.
fn parse(args: &[String]) -> Result<(u32, PathBuf), String> {
    match args {
        [p, pid, e, exe] if p == "--pid" && e == "--exe" => Ok((
            pid.parse::<u32>().map_err(|e| e.to_string())?,
            PathBuf::from(exe),
        )),
        _ => Err("usage: horadric watch --pid N --exe PATH".into()),
    }
}

/// The copy's file name, the same for the same build and different for
/// any other, as a host binary's is.
fn copy_name(len: u64, modified: u64) -> String {
    format!("{COPY_PREFIX}{len}-{modified}.exe")
}

fn state_file(name: &str) -> PathBuf {
    horadric_hooks::state_dir().unwrap_or_default().join(name)
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Adds a line to `restart.log`, false when it could not. Appended, so a
/// write that fails half way loses no earlier line.
fn log(text: &str) -> bool {
    let path = state_file("restart.log");
    if let Some(dir) = path.parent() {
        let _ = fs::create_dir_all(dir);
    }
    OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .and_then(|mut f| writeln!(f, "{} {text}", now()))
        .is_ok()
}

/// Cuts `restart.log` back by way of a file beside it, so a failure leaves
/// the old one whole.
fn trim_log() {
    let path = state_file("restart.log");
    let Some(short) = fs::read_to_string(&path).ok().and_then(|l| trimmed(&l)) else {
        return;
    };
    let tmp = path.with_extension("log.tmp");
    if fs::write(&tmp, short).is_ok() && fs::rename(&tmp, &path).is_err() {
        let _ = fs::remove_file(&tmp);
    }
}

/// Says this app ended on purpose, for its watcher. Called once `run` has
/// returned, whatever it returned: an error there is one a restart would
/// only repeat.
pub fn ended() {
    let _ = fs::write(state_file(ENDED), std::process::id().to_string());
}

/// Held while the binaries are moved or deleted. Not fatal when it cannot
/// be written: the watcher still checks the binary is there.
pub struct Changing;

impl Changing {
    pub fn hold() -> Changing {
        let path = state_file(CHANGING);
        if let Some(dir) = path.parent() {
            let _ = fs::create_dir_all(dir);
        }
        let _ = fs::write(path, std::process::id().to_string());
        Changing
    }
}

impl Drop for Changing {
    fn drop(&mut self) {
        let path = state_file(CHANGING);
        // A later holder's is left alone.
        if fs::read_to_string(&path).is_ok_and(|t| holds_pid(&t, std::process::id())) {
            let _ = fs::remove_file(path);
        }
    }
}

/// Whether a `swap`, `install` or `uninstall` that is still running holds
/// `changing`. One that died holding it holds nothing.
fn changing() -> bool {
    fs::read_to_string(state_file(CHANGING))
        .ok()
        .and_then(|t| t.trim().parse::<u32>().ok())
        .is_some_and(win::alive)
}

/// A copy of `exe` for the watcher, in `%LOCALAPPDATA%\Horadric\watch`.
/// Copies of other builds no watcher runs from any more are deleted; one
/// still running cannot be, and stays.
fn copy_of(exe: &Path) -> Option<PathBuf> {
    let base = std::env::var_os("LOCALAPPDATA")?;
    let dir = PathBuf::from(base)
        .join(horadric_hooks::state_name())
        .join("watch");
    let meta = fs::metadata(exe).ok()?;
    let modified = meta.modified().ok()?.duration_since(UNIX_EPOCH).ok()?;
    let target = dir.join(copy_name(meta.len(), modified.as_secs()));
    if !target.is_file() {
        fs::create_dir_all(&dir).ok()?;
        let tmp = target.with_extension(format!("{}.tmp", std::process::id()));
        fs::copy(exe, &tmp).ok()?;
        if fs::rename(&tmp, &target).is_err() {
            let _ = fs::remove_file(&tmp);
        }
    }
    for entry in fs::read_dir(&dir).ok()?.flatten() {
        let path = entry.path();
        let file = entry.file_name().to_string_lossy().into_owned();
        if path != target && file.starts_with(COPY_PREFIX) && !file.ends_with(".tmp") {
            let _ = fs::remove_file(&path);
        }
    }
    target.is_file().then_some(target)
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
    // Never from `exe` itself: a watcher holding it open would stop a
    // reload's rollback and `install` from replacing it.
    let Some(copy) = copy_of(&exe) else {
        eprintln!("horadric: no copy for a watcher, a crash will not restart Horadric");
        return;
    };
    let pid = std::process::id().to_string();
    let started = crate::detach(horadric_hooks::no_window(
        std::process::Command::new(copy).args(["watch", "--pid", &pid, "--exe"]),
    ))
    .arg(&exe)
    .stdin(std::process::Stdio::null())
    .stdout(std::process::Stdio::null())
    .stderr(std::process::Stdio::null())
    .spawn();
    if let Err(e) = started {
        eprintln!("horadric: no watcher, a crash will not restart Horadric: {e}");
    }
}

/// `horadric watch --pid N --exe PATH`, started by the app.
pub fn run(args: &[String]) -> Result<(), String> {
    let (mut pid, exe) = parse(args)?;
    let Some(only) = win::Only::take(HANDOVER_WAIT) else {
        log(&format!(
            "another watcher kept watching, pid {pid} goes unwatched"
        ));
        return Ok(());
    };
    let Some(mut app) = win::Process::open(pid) else {
        return Ok(());
    };
    trim_log();
    // Restarts by this watcher, kept here too, so the guard holds when the
    // log cannot be read or the clock is changed.
    let mut made: Vec<Instant> = Vec::new();
    loop {
        let code = app.wait();
        let ended = holds_pid(
            &fs::read_to_string(state_file(ENDED)).unwrap_or_default(),
            pid,
        );
        let logged = recent_restarts(
            &fs::read_to_string(state_file("restart.log")).unwrap_or_default(),
            now(),
        );
        made.retain(|t| t.elapsed() < Duration::from_secs(WINDOW));
        let recent = logged.max(made.len());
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
        if let Some(why) = not_ours(&exe) {
            log(&format!("not restarted after {}: {why}", describe(code)));
            return Ok(());
        }
        let line = format!(
            "restarted after {}, waited {}s, restart {} of {} in {} minutes",
            describe(code),
            delay.as_secs(),
            recent + 1,
            BACKOFF.len(),
            WINDOW / 60
        );
        // Not counted on disk, a restart could be the first of an endless
        // run; one restart fewer is the safe side.
        if !log(&line) {
            drop(only);
            give_up(code, recent);
            return Ok(());
        }
        // Before the start, so the new app's toast has it.
        horadric_ui::crashlog::note(&format!(
            "{} Horadric stopped with {} and was started again by itself.",
            horadric_ui::crashlog::stamp(),
            describe(code)
        ));
        made.push(Instant::now());
        (app, pid) = match restart(&exe) {
            Ok(started) => started,
            Err(e) => {
                log(&format!("restart after {} failed: {e}", describe(code)));
                return Ok(());
            }
        };
    }
}

/// Why the app is not this watcher's to start now, checked right before.
fn not_ours(exe: &Path) -> Option<&'static str> {
    if win::shutting_down() {
        Some("Windows is logging off or shutting down")
    } else if crate::running() {
        Some("another Horadric already runs")
    } else if changing() {
        Some("a reload, install or uninstall is changing the binaries")
    } else if !exe.is_file() {
        Some("the binary is gone, uninstalled or moved")
    } else {
        None
    }
}

/// Starts the app the way the launcher does, marked as watched by this
/// watcher.
fn restart(exe: &Path) -> Result<(win::Process, u32), String> {
    let child = crate::detach(horadric_hooks::no_window(
        std::process::Command::new(exe).arg("app"),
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
        "Horadric stopped with {} and was not started again: it had been restarted \
         {recent} times in the last {} minutes, or the restart could not be logged. \
         Start it from the Start menu when you are ready. The log is in {}.",
        describe(code),
        WINDOW / 60,
        state_file("restart.log").display()
    );
    log(&format!(
        "gave up after {}: {recent} restarts in {} minutes",
        describe(code),
        WINDOW / 60
    ));
    horadric_ui::crashlog::note(&format!("{} {text}", horadric_ui::crashlog::stamp()));
    // Holds nothing but this watcher's own copy, so the box can wait.
    win::tell(&text);
}

mod win {
    use std::time::Duration;

    use windows::core::{w, HSTRING};
    use windows::Win32::Foundation::{
        CloseHandle, HANDLE, STILL_ACTIVE, WAIT_ABANDONED, WAIT_OBJECT_0,
    };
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

    /// Whether process `pid` still runs.
    pub fn alive(pid: u32) -> bool {
        let Some(p) = Process::open(pid) else {
            return false;
        };
        let mut code = 0u32;
        // SAFETY: the handle is open for querying.
        unsafe { GetExitCodeProcess(p.0, &mut code).is_ok() && code == STILL_ACTIVE.0 as u32 }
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
    fn a_pid_file_counts_only_for_its_own_pid() {
        assert!(holds_pid("4242", 4242));
        assert!(holds_pid("4242\n", 4242));
        assert!(!holds_pid("4241", 4242));
        assert!(!holds_pid("", 4242));
        assert!(!holds_pid("junk", 4242));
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
             {} restarted after exit code 0xC0000409\n",
            now - WINDOW,
            now - WINDOW + 1,
            now - 5,
            now - 4,
            now,
        );
        assert_eq!(recent_restarts(&log, now), 2);
        assert_eq!(recent_restarts("", now), 0);
    }

    #[test]
    fn a_restart_dated_after_now_still_counts() {
        // The clock was set back an hour after three restarts.
        let now = 10_000;
        let log = format!(
            "{t} restarted a\n{t} restarted b\n{t} restarted c\n",
            t = now + 3600
        );
        assert_eq!(recent_restarts(&log, now), 3);
        assert_eq!(
            next(0xC000_0005, false, recent_restarts(&log, now)),
            Next::GiveUp
        );
        assert_eq!(recent_restarts(&format!("{} restarted\n", u64::MAX), 5), 1);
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
    fn the_log_is_cut_back_only_once_long() {
        let short: String = (0..2 * LOG_LINES).map(|i| format!("{i}\n")).collect();
        assert_eq!(trimmed(&short), None);
        let long = format!("{short}new\n");
        let out = trimmed(&long).unwrap();
        assert_eq!(out.lines().count(), LOG_LINES);
        assert_eq!(out.lines().last(), Some("new"));
        assert!(out.ends_with('\n'));
    }

    #[test]
    fn the_watcher_is_told_the_app_and_its_binary() {
        let args = |s: &str| s.split(' ').map(String::from).collect::<Vec<_>>();
        assert_eq!(
            parse(&args("--pid 12 --exe C:/x/horadric.exe")),
            Ok((12, PathBuf::from("C:/x/horadric.exe")))
        );
        assert!(parse(&args("--pid 12")).is_err());
        assert!(parse(&args("--pid x --exe y")).is_err());
    }

    #[test]
    fn a_copy_is_named_for_its_build() {
        assert_eq!(copy_name(10, 20), "horadric-watch-10-20.exe");
        assert_ne!(copy_name(10, 20), copy_name(10, 21));
    }
}
