//! `hireling_cli`: any `horadric` command run for the Hireling, by this
//! same program, in the folder of the project it is about. The command is
//! run as the human would run it in a terminal of their own, so it carries
//! no session: one that asks for a session's right to do something would
//! refuse the Hireling what the human may do.
//!
//! The answer comes within the time the caller waits. A command that takes
//! longer goes on, and one that ends Horadric, and the Hireling's turn with
//! it, is answered before it starts.

use std::io::Read;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use horadric_hooks::listener::Reply;
use serde_json::json;

use super::super::{outside_from, with_app, App};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// How long a call may take before it is answered all the same: the app's
/// listener gives up on one at 90 seconds.
const ANSWER_WITHIN: Duration = Duration::from_secs(75);

/// How long the Hireling has to say so before a command that ends it runs.
const LAST_WORDS: Duration = Duration::from_secs(8);

/// How long the output is waited for once the command is over: a program
/// it started may hold the pipe open for as long as it lives.
const DRAIN: Duration = Duration::from_millis(500);

/// How much of a command's output is answered.
const SAID_CHARS: usize = 6000;

/// Whether `args` may end Horadric, or the session the Hireling runs in.
fn ends_us(args: &[String]) -> bool {
    matches!(
        args.first().map(String::as_str),
        Some("reload" | "swap" | "install" | "uninstall")
    )
}

/// Answers `reply` with `text` when nothing else has in [`ANSWER_WITHIN`].
/// The first answer is the one heard.
pub(super) fn answer_in_time(reply: &Reply, text: &'static str) {
    let reply = reply.clone();
    std::thread::spawn(move || {
        std::thread::sleep(ANSWER_WITHIN);
        reply.send(json!({ "text": text }));
    });
}

impl App {
    /// `hireling_cli`: runs `horadric` with `args` in `project`, else the
    /// project on the stage.
    pub(super) fn hireling_cli(&mut self, args: Vec<String>, project: &str, reply: Reply) {
        let place = match project.is_empty() {
            false => self
                .hireling_project(project)
                .map(|(name, dir, _)| Some((name, dir))),
            true => Ok((self.hireling_staged()).map(|s| (s.project, PathBuf::from(s.dir)))),
        };
        match place {
            Ok(place) => run(args, place, self.notify.0 as isize, reply),
            Err(e) => reply.send(json!({ "error": e })),
        }
    }
}

/// `horadric reload`, answered before it runs as any command that ends
/// the Hireling is.
pub(super) fn reload(reply: Reply) {
    let Some(notify) = with_app(|a| a.notify.0 as isize) else {
        return reply.send(json!({ "error": "Horadric is busy, try again." }));
    };
    run(vec!["reload".into()], None, notify, reply);
}

fn run(mut args: Vec<String>, place: Option<(String, PathBuf)>, notify: isize, reply: Reply) {
    // The command as it is typed holds the program too.
    if args
        .first()
        .is_some_and(|a| a.eq_ignore_ascii_case("horadric"))
    {
        args.remove(0);
    }
    if args.is_empty() {
        let why = "Say the command in args, such as [\"quest\", \"list\"]; [\"help\"] lists them.";
        return reply.send(json!({ "error": why }));
    }
    let exe = match std::env::current_exe() {
        Ok(e) => e,
        Err(e) => return reply.send(json!({ "error": e.to_string() })),
    };
    let (name, dir) = match place {
        Some((name, dir)) if dir.is_dir() => (Some(name), dir),
        _ => (None, exe.parent().unwrap_or(Path::new(".")).to_path_buf()),
    };
    let mut command = Command::new(&exe);
    command
        .args(&args)
        .current_dir(dir)
        .env_remove(horadric_hooks::SESSION_ENV)
        .env_remove(horadric_hooks::SECRET_KEY_ENV)
        // No model weighs a quest first: the human waits for the answer.
        .env("HORADRIC_SCOPE_MODEL", "0")
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::null());
    std::thread::spawn(move || {
        if ends_us(&args) {
            reply.send(json!({ "text": format!(
                "It runs in {} seconds. It may start Horadric again and end your turn, so say \
                 what you have to say now.",
                LAST_WORDS.as_secs()
            ) }));
            std::thread::sleep(LAST_WORDS);
            // Started from the app's thread, which knows whether the human
            // stopped it in those seconds.
            outside_from(notify, move || {
                if super::paused() {
                    return;
                }
                if let Err(e) = command.stdout(Stdio::null()).stderr(Stdio::null()).spawn() {
                    eprintln!("horadric: the Hireling's command did not start: {e}");
                }
            });
            return;
        }
        reply.send(match finish(command, ANSWER_WITHIN) {
            Ok((ok, said)) => {
                let place = name.map_or(String::new(), |n| format!("In {n}: "));
                let text = format!("{place}{}", ended(ok, &said));
                match ok {
                    Some(false) => json!({ "error": text }),
                    _ => json!({ "text": text }),
                }
            }
            Err(e) => json!({ "error": format!("The command did not start: {e}") }),
        });
    });
}

/// The words for how a command went: `ok` is None for one still at it.
fn ended(ok: Option<bool>, said: &str) -> String {
    let said = said.trim();
    let mut out: String = said.chars().take(SAID_CHARS).collect();
    if out.len() < said.len() {
        out.push_str("\n(cut here)");
    }
    match (ok, out.is_empty()) {
        (Some(true), true) => "Done, it said nothing.".into(),
        (Some(false), true) => "It failed and said nothing.".into(),
        (None, true) => "Still running, and nothing said yet.".into(),
        (None, false) => format!("Still running. So far:\n{out}"),
        (Some(_), false) => out,
    }
}

/// Runs `command` and gives whether it went well and what it said. Past
/// `within` it is left to go on, with what it said so far.
fn finish(mut command: Command, within: Duration) -> std::io::Result<(Option<bool>, String)> {
    let mut child = command
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let said = Arc::new(Mutex::new(Vec::new()));
    // Read to the end whatever is answered: a full pipe would hold it up.
    let readers = [
        child.stdout.take().map(|r| drain(r, &said)),
        child.stderr.take().map(|r| drain(r, &said)),
    ];
    let started = Instant::now();
    let ok = loop {
        match child.try_wait()? {
            Some(status) => break Some(status.success()),
            None if started.elapsed() >= within => break None,
            None => std::thread::sleep(Duration::from_millis(20)),
        }
    };
    let over = Instant::now();
    while ok.is_some()
        && over.elapsed() < DRAIN
        && readers.iter().flatten().any(|r| !r.is_finished())
    {
        std::thread::sleep(Duration::from_millis(5));
    }
    let said = said
        .lock()
        .map(|s| String::from_utf8_lossy(&s).into_owned());
    Ok((ok, said.unwrap_or_default()))
}

fn drain(
    mut from: impl Read + Send + 'static,
    to: &Arc<Mutex<Vec<u8>>>,
) -> std::thread::JoinHandle<()> {
    let to = Arc::clone(to);
    std::thread::spawn(move || {
        let mut part = [0u8; 4096];
        while let Ok(n @ 1..) = from.read(&mut part) {
            if let Ok(mut to) = to.lock() {
                // Past what an answer holds it is only read, not kept.
                if to.len() < SAID_CHARS * 4 {
                    to.extend_from_slice(&part[..n]);
                }
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cmd(line: &str) -> Command {
        let mut c = Command::new("cmd");
        c.args(["/c", line]).creation_flags(CREATE_NO_WINDOW);
        c
    }

    #[test]
    fn a_command_gives_its_output_and_how_it_ended() {
        let (ok, said) = finish(cmd("echo out& echo err 1>&2"), ANSWER_WITHIN).unwrap();
        assert_eq!(ok, Some(true));
        assert!(said.contains("out") && said.contains("err"));
        let (ok, _) = finish(cmd("exit 3"), ANSWER_WITHIN).unwrap();
        assert_eq!(ok, Some(false));
    }

    #[test]
    fn a_long_command_is_answered_while_it_goes_on() {
        let slow = cmd("echo begun& ping -n 4 127.0.0.1 >nul");
        let (ok, said) = finish(slow, Duration::from_millis(800)).unwrap();
        assert_eq!(ok, None);
        assert!(ended(ok, &said).starts_with("Still running. So far:\nbegun"));
    }

    #[test]
    fn what_ends_horadric_is_answered_first() {
        let args = |a: &str| a.split(' ').map(str::to_string).collect::<Vec<_>>();
        assert!(ends_us(&args("reload --now")) && ends_us(&args("uninstall")));
        assert!(!ends_us(&args("quest list")) && !ends_us(&[]));
    }
}
