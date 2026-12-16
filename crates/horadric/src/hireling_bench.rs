//! `horadric hireling bench`: the engine without a model, timed. Step 0
//! of docs/plan/skydive.md asks for a fixed run of clicks and typings
//! traced stage by stage, and step 5 for the same run before and after its
//! waits are cut. This opens its own Notepad and Calc, drives them through
//! the same takeover engine and the same app questions a session's
//! `horadric mcp` uses, one traced turn per action, and prints the medians
//! (`horadric_core::hireling_bench`).
//!
//! It asks the app as the session it runs in, so it runs in a terminal
//! of a dev instance, where the human approves the two programs once.

use std::path::PathBuf;

use horadric_core::hireling_bench::{self as bench, Run};
use horadric_hooks::state_dir;

const USAGE: &str = "usage: horadric hireling bench [--name NAME] [--repeat N] | \
    horadric hireling bench --compare BEFORE AFTER";

/// The kept runs, in the state folder.
fn kept_dir() -> Result<PathBuf, String> {
    Ok(state_dir()
        .ok_or("there is no state folder")?
        .join("hireling-bench"))
}

fn load(name: &str) -> Result<Run, String> {
    let path = kept_dir()?.join(format!("{name}.json"));
    let text = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))
}

/// The most times the script may be run in one go: step 3's experiment
/// wants 500 actions, 17 runs of 30.
const MOST_REPEATS: usize = 20;

pub fn run(args: &[String]) -> Result<(), String> {
    if let [c, a, b] = args {
        if c == "--compare" {
            print!("{}", bench::compare(&load(a)?, &load(b)?));
            return Ok(());
        }
    }
    let (mut name, mut repeat) = (None, 1);
    let mut rest = args.iter();
    while let Some(flag) = rest.next() {
        let value = rest.next().ok_or(USAGE)?;
        match flag.as_str() {
            "--name" if bench::fit_name(value) => name = Some(value.as_str()),
            "--name" => return Err("a name is letters, digits, - and _, at most 40".into()),
            "--repeat" => {
                repeat = value
                    .parse()
                    .ok()
                    .filter(|n| (1..=MOST_REPEATS).contains(n))
                    .ok_or(format!("--repeat is 1 to {MOST_REPEATS}"))?
            }
            _ => return Err(USAGE.into()),
        }
    }
    drive(name, repeat)
}

#[cfg(not(windows))]
fn drive(_: Option<&str>, _: usize) -> Result<(), String> {
    Err("the bench drives Windows programs".into())
}

#[cfg(windows)]
fn drive(name: Option<&str>, repeat: usize) -> Result<(), String> {
    windows_side::drive(name, repeat)
}

#[cfg(windows)]
mod windows_side {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use std::thread;
    use std::time::{Duration, Instant};

    use horadric_core::hireling_bench::{self as bench, Run, Step};
    use horadric_core::hireling_trace as trace;
    use horadric_hooks::{OWNER_ENV, SESSION_ENV};
    use serde_json::{json, Value};
    use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_ESCAPE};
    use windows::Win32::UI::WindowsAndMessaging::{IsWindow, PostMessageW, WM_CLOSE};

    use super::kept_dir;
    use crate::takeover::{list_windows, Takeover, Window};

    /// What `horadric mcp` gives an action to settle today, so the run
    /// measures what a session gets.
    const SETTLE: Duration = Duration::from_millis(400);

    /// Calc's window is the Store's frame, named in the user's language.
    const CALC_TITLES: [&str; 3] = ["calculator", "lommeregner", "rechner"];

    fn is_notepad(w: &Window) -> bool {
        w.exe.eq_ignore_ascii_case("notepad.exe")
    }

    fn is_calc(w: &Window) -> bool {
        let title = w.title.to_lowercase();
        w.exe.eq_ignore_ascii_case("calculatorapp.exe")
            || (w.exe.eq_ignore_ascii_case("applicationframehost.exe")
                && CALC_TITLES.iter().any(|t| title.contains(t)))
    }

    /// Starts `program` and waits for a window of it that was not there
    /// before, so the run never takes the human's own.
    fn open(program: &str, is: fn(&Window) -> bool, stop: &AtomicBool) -> Result<Window, String> {
        let before: Vec<isize> = list_windows().iter().map(|w| w.hwnd).collect();
        std::process::Command::new(program)
            .spawn()
            .map_err(|e| format!("could not start {program}: {e}"))?;
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(15) && !stop.load(Ordering::Acquire) {
            if let Some(w) = list_windows()
                .into_iter()
                .find(|w| is(w) && !before.contains(&w.hwnd))
            {
                // Let it finish drawing before its controls are read.
                thread::sleep(Duration::from_millis(800));
                return Ok(w);
            }
            thread::sleep(Duration::from_millis(100));
        }
        Err(format!("{program} showed no window of its own within 15 s"))
    }

    /// The windows the run opened, closed whichever way it ends.
    #[derive(Default)]
    struct Opened(Vec<Window>);

    impl Drop for Opened {
        fn drop(&mut self) {
            for w in &self.0 {
                unsafe {
                    let _ = PostMessageW(Some(HWND(w.hwnd as _)), WM_CLOSE, WPARAM(0), LPARAM(0));
                }
            }
            thread::sleep(Duration::from_secs(2));
            for w in &self.0 {
                // A Notepad asking to save is ended. Only a process that is
                // the program itself: Calc's frame is in a host shared with
                // every Store app's window.
                let still = unsafe { IsWindow(Some(HWND(w.hwnd as _))).as_bool() };
                let own = w.exe.eq_ignore_ascii_case("notepad.exe")
                    || w.exe.eq_ignore_ascii_case("calculatorapp.exe");
                if still && own {
                    let _ = std::process::Command::new("taskkill")
                        .args(["/PID", &w.pid.to_string(), "/F"])
                        .output();
                }
            }
        }
    }

    /// Asks the app as `horadric mcp` does (its `traced_ask`), so the app
    /// marks its own stages (the question, the glide) in the action's turn.
    fn ask(port: u16, session: &str, mut body: Value) -> Result<Value, String> {
        let Some(turn) = trace::current() else {
            return crate::mcp::ask_app(port, Some(session), &body);
        };
        let op = body["op"].as_str().unwrap_or_default().to_string();
        if let Some(o) = body.as_object_mut() {
            o.insert("trace".into(), json!(turn));
        }
        trace::mark(&turn, "app.ask", None, &op);
        let answer = crate::mcp::ask_app(port, Some(session), &body);
        let how = if answer.is_ok() {
            op.as_str()
        } else {
            "refused"
        };
        trace::mark(&turn, "app.answer", None, how);
        answer
    }

    fn said(r: &Result<Vec<Value>, String>) -> String {
        match r {
            Ok(content) => content
                .iter()
                .filter_map(|c| c["text"].as_str())
                .collect::<Vec<_>>()
                .join("\n"),
            Err(e) => e.clone(),
        }
    }

    pub fn drive(name: Option<&str>, repeat: usize) -> Result<(), String> {
        if !horadric_hooks::dev() {
            return Err("the bench runs only on a dev instance (HORADRIC_DEV=1)".into());
        }
        let session = std::env::var(SESSION_ENV)
            .ok()
            .filter(|s| !s.is_empty())
            .ok_or(
                "run the bench in a terminal of the dev instance: it asks the app as that \
                 session, as a session's tools do",
            )?;
        let port = std::env::var(OWNER_ENV)
            .ok()
            .and_then(|p| p.parse().ok())
            .unwrap_or_else(horadric_hooks::port);
        if list_windows().iter().any(|w| is_notepad(w) || is_calc(w)) {
            return Err(
                "close Notepad and Calculator first: the bench opens its own and closes them \
                 after, and touches no other window"
                    .into(),
            );
        }
        trace::init("mcp", horadric_hooks::state_dir().as_deref());

        // Esc stops the run between actions; the app's held Esc stops one
        // inside an action, as for any session.
        let stop = Arc::new(AtomicBool::new(false));
        let done = Arc::new(AtomicBool::new(false));
        {
            let (stop, done) = (Arc::clone(&stop), Arc::clone(&done));
            thread::spawn(move || {
                while !done.load(Ordering::Acquire) {
                    if unsafe { GetAsyncKeyState(VK_ESCAPE.0 as i32) } as u16 & 0x8000 != 0 {
                        stop.store(true, Ordering::Release);
                    }
                    thread::sleep(Duration::from_millis(15));
                }
            });
        }
        let result = run_with(name, repeat, port, &session, &stop);
        done.store(true, Ordering::Release);
        result
    }

    fn run_with(
        name: Option<&str>,
        repeat: usize,
        port: u16,
        session: &str,
        stop: &AtomicBool,
    ) -> Result<(), String> {
        let mut opened = Opened::default();
        println!("Opening Notepad and Calc. Esc stops the run.");
        let notepad = open("notepad.exe", is_notepad, stop)?;
        opened.0.push(notepad.clone());
        let calc = open("calc.exe", is_calc, stop)?;
        opened.0.push(calc.clone());

        let mut engine = Takeover::default();
        let mut app = |body: Value| ask(port, session, body);
        let mut call = |engine: &mut Takeover, tool: &str, args: Value| {
            engine.tool(tool, &args, &mut app, SETTLE)
        };

        // Untimed: the human approves each program here, once, and the
        // document's field is found by its id, not its translated name.
        println!("Approve Notepad and Calc when Horadric asks.");
        let reason = "The Hireling bench times the takeover engine.";
        let tree = call(
            &mut engine,
            "takeover_snapshot",
            json!({ "window": notepad.hwnd, "reason": reason }),
        );
        let field = tree
            .as_ref()
            .ok()
            .and_then(|c| c.first())
            .and_then(|c| c["text"].as_str())
            .and_then(bench::field_in)
            .ok_or_else(|| format!("found no document in Notepad: {}", said(&tree)))?;
        let warm = [
            (
                "takeover_type",
                json!({ "window": notepad.hwnd, "name": field, "text": "bench ", "reason": reason }),
            ),
            (
                "takeover_click",
                json!({ "window": calc.hwnd, "name": "clearButton", "reason": reason }),
            ),
        ];
        for (tool, args) in warm {
            if stop.load(Ordering::Acquire) {
                return Err("stopped at Esc".into());
            }
            call(&mut engine, tool, args).map_err(|e| {
                format!("{tool} before the run failed (is Calc in Standard mode?): {e}")
            })?;
        }

        let steps: Vec<Step> = (0..repeat).flat_map(|_| bench::script()).collect();
        let mut done: Vec<(String, bool, String, String)> = Vec::new();
        for (i, step) in steps.iter().enumerate() {
            if stop.load(Ordering::Acquire) {
                println!("Stopped at Esc after {i} actions; nothing kept.");
                return Ok(());
            }
            let (kind, tool, args) = match step {
                Step::Click(id) => (
                    "click",
                    "takeover_click",
                    json!({ "window": calc.hwnd, "name": id, "reason": reason }),
                ),
                Step::Type(text) => (
                    "type",
                    "takeover_type",
                    json!({ "window": notepad.hwnd, "name": field, "text": text, "reason": reason }),
                ),
            };
            let turn = trace::new_turn("bench", trace::now());
            trace::set_current(Some(turn.clone()));
            trace::mark_here("mcp.call", None, tool);
            let start = Instant::now();
            let answer = call(&mut engine, tool, args);
            let text = said(&answer);
            let how = if answer.is_ok() { "" } else { "error" };
            trace::mark_here("mcp.result", Some(text.len() as u64), how);
            trace::set_current(None);
            let ok = answer.is_ok();
            println!(
                "{:>2}/{} {kind:<5} {:>6} ms  {}",
                i + 1,
                steps.len(),
                start.elapsed().as_millis(),
                if ok { "ok" } else { text.as_str() }
            );
            done.push((kind.to_string(), ok, text, turn));
        }

        // Untimed, and keys that are never asked as risky: an empty
        // document is not offered back by Notepad's next start.
        for key in ["Control+A", "Backspace"] {
            if stop.load(Ordering::Acquire) {
                break;
            }
            let _ = call(
                &mut engine,
                "takeover_press",
                json!({ "window": notepad.hwnd, "key": key, "reason": reason }),
            );
        }
        drop(opened);

        // The app writes its marks from its own threads; give the last a
        // moment to land before the file is read.
        thread::sleep(Duration::from_millis(500));
        let path = trace::path(horadric_hooks::state_dir().as_deref()).ok_or("no state folder")?;
        let text =
            std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        let turns = trace::turns(&text, usize::MAX);
        let actions = done
            .iter()
            .filter_map(|(kind, ok, said, id)| {
                let t = turns.iter().find(|t| &t.id == id)?;
                Some(bench::action(kind, *ok, said, t))
            })
            .collect();
        let run = Run {
            name: name.unwrap_or("unnamed").to_string(),
            at: trace::now(),
            actions,
        };
        print!("\n{}", bench::report(&run));
        println!(
            "\nEach action's stages: horadric hireling trace {}",
            steps.len()
        );
        if let Some(name) = name {
            let dir = kept_dir()?;
            std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
            let file = dir.join(format!("{name}.json"));
            let json = serde_json::to_string_pretty(&run).map_err(|e| e.to_string())?;
            std::fs::write(&file, json).map_err(|e| format!("{}: {e}", file.display()))?;
            println!("Kept as {name:?}: horadric hireling bench --compare {name} OTHER");
        }
        Ok(())
    }
}
