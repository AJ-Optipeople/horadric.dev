//! Runs a short program with a deadline. A git that waits on a dead
//! drive, a lock or a credential helper never exits, and neither would
//! whoever waits for it.

use std::io::{self, Read};
use std::process::{Child, Command, Output, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

/// How long a killed program gets to be gone. One stuck in the kernel
/// goes only once its call returns, which nobody should wait for.
const REAP_FOR: Duration = Duration::from_millis(500);

/// What `cmd` printed and how it exited, or TimedOut when that took
/// longer than `limit`. It and all it started are ended then.
///
/// Starting a program in a folder that does not answer blocks before there
/// is anything to end, so a caller that cannot wait asks from a thread.
pub fn output(cmd: &mut Command, limit: Duration) -> io::Result<Output> {
    let deadline = Instant::now() + limit;
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let tree = Tree::of(&child);
    // Both at once: a full pipe nobody reads stops the program.
    let out = child.stdout.take().map(drain);
    let err = child.stderr.take().map(drain);
    match finish(&mut child, out, err, deadline) {
        Ok(done) => Ok(done),
        Err(e) => {
            tree.end();
            let _ = child.kill();
            let _ = exit_by(&mut child, Instant::now() + REAP_FOR);
            Err(e)
        }
    }
}

fn finish(
    child: &mut Child,
    out: Option<Receiver<Vec<u8>>>,
    err: Option<Receiver<Vec<u8>>>,
    deadline: Instant,
) -> io::Result<Output> {
    let stdout = read_by(out, deadline)?;
    let stderr = read_by(err, deadline)?;
    Ok(Output {
        status: exit_by(child, deadline)?,
        stdout,
        stderr,
    })
}

/// Reads a pipe to its end on a thread, which is left behind when
/// something keeps the pipe open past the deadline.
fn drain(mut pipe: impl Read + Send + 'static) -> Receiver<Vec<u8>> {
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let mut all = Vec::new();
        let _ = pipe.read_to_end(&mut all);
        let _ = tx.send(all);
    });
    rx
}

fn read_by(pipe: Option<Receiver<Vec<u8>>>, deadline: Instant) -> io::Result<Vec<u8>> {
    let Some(pipe) = pipe else {
        return Ok(Vec::new());
    };
    match pipe.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
        Ok(all) => Ok(all),
        Err(RecvTimeoutError::Timeout) => Err(io::ErrorKind::TimedOut.into()),
        Err(RecvTimeoutError::Disconnected) => Err(io::ErrorKind::BrokenPipe.into()),
    }
}

fn exit_by(child: &mut Child, deadline: Instant) -> io::Result<std::process::ExitStatus> {
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(status);
        }
        if Instant::now() >= deadline {
            return Err(io::ErrorKind::TimedOut.into());
        }
        thread::sleep(Duration::from_millis(2));
    }
}

/// The program and all it starts. Git for Windows' `git.exe` is a wrapper
/// around the real one, which would live on with the pipes open when only
/// the wrapper is killed.
#[cfg(windows)]
struct Tree(Option<std::os::windows::io::OwnedHandle>);

#[cfg(windows)]
impl Tree {
    fn of(child: &Child) -> Tree {
        use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
        use windows::Win32::Foundation::HANDLE;
        use windows::Win32::System::JobObjects::{AssignProcessToJobObject, CreateJobObjectW};
        Tree(unsafe {
            CreateJobObjectW(None, None).ok().and_then(|job| {
                let job = OwnedHandle::from_raw_handle(job.0);
                AssignProcessToJobObject(
                    HANDLE(job.as_raw_handle()),
                    HANDLE(child.as_raw_handle()),
                )
                .ok()?;
                Some(job)
            })
        })
    }

    fn end(&self) {
        use std::os::windows::io::AsRawHandle;
        use windows::Win32::Foundation::HANDLE;
        use windows::Win32::System::JobObjects::TerminateJobObject;
        if let Some(job) = &self.0 {
            unsafe {
                let _ = TerminateJobObject(HANDLE(job.as_raw_handle()), 1);
            }
        }
    }
}

#[cfg(not(windows))]
struct Tree;

#[cfg(not(windows))]
impl Tree {
    fn of(_: &Child) -> Tree {
        Tree
    }

    fn end(&self) {}
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use std::os::windows::process::CommandExt;

    fn cmd(line: &str) -> Command {
        let mut c = Command::new("cmd");
        // Raw, as cmd has quoting rules of its own.
        c.raw_arg(format!("/d /c {line}"));
        horadric_hooks::no_window(&mut c);
        c
    }

    #[test]
    fn quick_ends_a_child_that_never_exits_and_what_it_started() {
        let file = std::env::temp_dir().join(format!("horadric-quick-{}", std::process::id()));
        // ping is cmd's child: it holds stderr's pipe and the file.
        let line = format!("ping -n 120 127.0.0.1 > \"{}\"", file.display());
        let began = Instant::now();
        let got = output(&mut cmd(&line), Duration::from_millis(700));
        assert_eq!(
            got.map(|_| ()).map_err(|e| e.kind()),
            Err(io::ErrorKind::TimedOut)
        );
        assert!(began.elapsed() < Duration::from_secs(5));
        // Windows deletes the file only once nothing holds it any more.
        let gone = (0..100).any(|_| {
            thread::sleep(Duration::from_millis(20));
            std::fs::remove_file(&file).is_ok()
        });
        assert!(gone, "the grandchild lives on");
    }

    #[test]
    fn quick_drains_more_than_a_pipe_holds() {
        let line = "for /L %i in (1,1,4000) do @(echo 0123456789012345678901234567890123456789& \
                    echo 0123456789012345678901234567890123456789 1>&2)";
        let got = output(&mut cmd(line), Duration::from_secs(60)).unwrap();
        assert!(got.status.success());
        assert!(got.stdout.len() > 150_000 && got.stderr.len() > 150_000);
    }

    #[test]
    fn quick_says_how_the_program_exited() {
        let got = output(&mut cmd("exit 3"), Duration::from_secs(30)).unwrap();
        assert_eq!(got.status.code(), Some(3));
    }
}
