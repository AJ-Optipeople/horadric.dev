//! The Hireling's reflexes, the app's side (docs/plan/skydive.md, step
//! 10): a plain command is done without the talker, in well under a
//! second.
//!
//! [`try_reflex`] is asked first by [`super::say`] for every sentence. On
//! the thread that draws it does only what is quick: the grammar
//! (`horadric_core::reflex::parse`), whose session the act would be (the
//! talker's), and whether the program in front may be acted in at all:
//! not elevated, not the orb and not one the companion never reads. The
//! talker is granted any other program at its first call, as the human's
//! command is the approval, so a reflex needs no grant before it.
//! What passes goes to the reflexes' own thread, which reads the window's
//! elements, picks the one target (`reflex::decide`) and acts. That
//! thread waits on the program and on the app's approval, which this
//! thread answers, so nothing here ever waits on it.
//!
//! How the act is routed: through the takeover engine itself, handed in
//! by the binary ([`crate::reflex_engine`]), as the talker's session with
//! the talker's key, so the app's approval (`takeover_call`) judges it
//! as it judges the talker's own calls: the same grants, the risk check,
//! the touch and the double Esc, the cube's snap. The one
//! difference is that a reflex's call never puts a question: what the app
//! would ask it refuses ([`crate::reflex_engine::WOULD_ASK`]), and the
//! sentence goes to the talker, which asks. Unless the `hireling_ask`
//! setting is Always, a risky target passes the reflex's own check
//! (`reflex::decide_with`) and the app judges the call: under the floor,
//! the default since 2026-12-20, what the human's sentence commanded
//! goes, so "click Send" is a reflex too; only one match still counts.
//!
//! A sentence the reflex can not take goes back through
//! [`super::heard`] and so to [`super::say`] again, marked so it is not
//! tried twice. What a reflex did is told to the talker in its next turn
//! ([`take_told`]), so its picture of the screen stays right, and shown
//! on the orb once the app is woken ([`tend`]).

use std::ffi::c_void;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use horadric_core::hireling_risk::Ask;
use horadric_core::hireling_trace as trace;
use horadric_core::reflex::{self as rx, Act, Command, Dir, Element, Front, Win};
use horadric_core::tree_diff::Item;
use serde_json::json;
use windows::core::{BOOL, PWSTR};
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetWindow, GetWindowLongW, GetWindowTextW, GetWindowThreadProcessId, IsIconic,
    IsWindowVisible, SetForegroundWindow, ShowWindow, GWL_EXSTYLE, GW_OWNER, SW_RESTORE,
    WS_EX_TOOLWINDOW,
};

use super::super::ghost::{self, Aim, Numbered};
use super::with;
use crate::orb::{self, OrbState};
use crate::reflex_engine::{self, WOULD_ASK};

mod everyday;

/// A sentence a reflex took on. What comes of it reaches the orb by
/// [`tend`] and the talker by [`take_told`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Done {
    /// The command as understood, for the orb: "click reply".
    pub what: String,
}

/// One sentence for the reflexes' thread.
struct Job {
    text: String,
    command: Command,
    turn: String,
    talker: String,
    key: String,
    hwnd: isize,
    program: String,
    title: String,
    /// The `hireling_ask` setting may not ask before a risky target: the
    /// app judges the call by it as it judges the talker's.
    risky_goes: bool,
    /// The human's stops when it was taken on ([`super::stops_now`]).
    stops: u64,
}

/// The sentence a reflex last gave back, so [`super::say`] sends it to
/// the talker instead of trying it again.
static MISSED: Mutex<Option<String>> = Mutex::new(None);

/// What the talker is told in its next turn.
static TOLD: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// What the orb is to show of a finished reflex, once the app is woken.
static OUT: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// What the reflexes' thread is handed. One thread for both grammars, so
/// two sentences said in a row act in the order said.
enum Work {
    Reflex(Job),
    Everyday(everyday::Job),
    Number(NumberJob),
}

/// A number the human said while the numbers were up, for the reflexes'
/// thread: a click on what the number stood beside.
struct NumberJob {
    text: String,
    turn: String,
    talker: String,
    key: String,
    n: u32,
    hwnd: isize,
    aim: Aim,
    name: String,
}

static JOBS: OnceLock<Mutex<Sender<Work>>> = OnceLock::new();

/// Hands `work` to the reflexes' thread, started at the first. False when
/// the thread is gone.
fn send(work: Work) -> bool {
    let jobs = JOBS.get_or_init(|| Mutex::new(start()));
    IN_FLIGHT.fetch_add(1, Ordering::AcqRel);
    *lock(&SENT_AT) = Some(Instant::now());
    if lock(jobs).send(work).is_err() {
        IN_FLIGHT.fetch_sub(1, Ordering::AcqRel);
        return false;
    }
    true
}

/// Sentences the reflexes' thread has and has not finished or given back:
/// the stops stay in while one may still act.
static IN_FLIGHT: AtomicUsize = AtomicUsize::new(0);

/// When the last sentence went to the reflexes' thread.
static SENT_AT: Mutex<Option<Instant>> = Mutex::new(None);

/// A reflex still at it this long after its sentence hangs on a program
/// that does not answer: the talker no longer waits on it.
const HUNG: Duration = Duration::from_secs(30);

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Takes `text` on as a reflex, or None for the talker. On the thread
/// that draws, from [`super::say`], with `turn` the sentence's trace
/// turn. Returns at once: the act is the reflexes' thread's.
pub(super) fn try_reflex(text: &str, turn: &str) -> Option<Done> {
    // Each way out says why in the trace, so a sentence the talker took
    // shows whether a reflex could have.
    let miss = |why: &str| -> Option<Done> {
        trace::mark(turn, "reflex.miss", None, why);
        None
    };
    {
        let mut missed = lock(&MISSED);
        if missed.as_deref() == Some(text) {
            *missed = None;
            return miss("given back");
        }
    }
    // A number said while the numbers are up is one of them. Asked before
    // the everyday grammar, which reads "press 7" as a key, and only then:
    // with no numbers up "click 7" is the button called 7.
    if let Some(n) = rx::point::number(text) {
        match ghost::numbered(n) {
            Numbered::NotUp => {}
            Numbered::Missing => {
                trace::mark(turn, "reflex.match", None, "no such number");
                // They may say another.
                ghost::numbers_wait();
                trace::end_current(turn);
                orb::set_state(OrbState::Idle);
                orb::set_line(&rx::point::no_such_number(n));
                return Some(Done {
                    what: format!("number {n}"),
                });
            }
            Numbered::Is { hwnd, aim, name } => {
                let Some(talker) = with(|s| s.talker.clone()) else {
                    return miss("no talker");
                };
                let Some(key) = crate::vault::run::key_of(&talker) else {
                    return miss("no key");
                };
                if reflex_engine::engine().is_none() {
                    return miss("no engine");
                }
                let what = number_said(n, &name);
                let job = NumberJob {
                    text: text.to_string(),
                    turn: turn.to_string(),
                    talker,
                    key,
                    n,
                    hwnd,
                    aim,
                    name,
                };
                if !send(Work::Number(job)) {
                    return miss("no reflex thread");
                }
                trace::mark(turn, "reflex.match", None, "number");
                orb::set_state(OrbState::Acting);
                orb::set_line(&what);
                return Some(Done { what });
            }
        }
    }
    if let Some(taken) = everyday::try_everyday(text, turn) {
        return taken;
    }
    let Some(command) = rx::parse(text) else {
        return miss("no grammar");
    };
    if command == Command::Stop {
        trace::mark(turn, "reflex.match", None, "stop");
        // The stops' own way: every queued action refused, the turn ended.
        // Into the stops' memory first, so typing under way stops between
        // its pieces as for Esc twice: a typed "stop" passes no hook.
        crate::hireling_touch::stop_now();
        super::interrupt();
        trace::mark(turn, "reflex.done", None, "stop");
        trace::end_current(turn);
        return Some(Done {
            what: "stop".into(),
        });
    }
    if command == Command::Numbers(false) {
        // Nothing of any program is touched: the numbers are Horadric's.
        trace::mark(turn, "reflex.match", None, "numbers off");
        ghost::unshow();
        lock(&TOLD).push(rx::told(&Act::Numbers(false), &[], &[], ""));
        trace::mark(turn, "reflex.done", None, "numbers off");
        trace::end_current(turn);
        orb::set_state(OrbState::Idle);
        orb::set_line("Numbers hidden.");
        return Some(Done {
            what: said_as(&command),
        });
    }
    let Some(talker) = with(|s| s.talker.clone()) else {
        return miss("no talker");
    };
    let Some(key) = crate::vault::run::key_of(&talker) else {
        return miss("no key");
    };
    if reflex_engine::engine().is_none() {
        return miss("no engine");
    }
    // The window the human means: under the orb when typing to it took the
    // front, the same one the talker's sentence tells of.
    let Some(h) = crate::companion::front::human_front() else {
        return miss("no window in front");
    };
    let hwnd = h.0 as isize;
    if crate::companion::front::never_read(hwnd) {
        return miss("never read");
    }
    if super::super::takeover::above_me(hwnd) {
        return miss("elevated");
    }
    if orb::owns(h) {
        return miss("the orb in front");
    }
    let program = program_of(hwnd);
    let what = said_as(&command);
    let job = Job {
        text: text.to_string(),
        command,
        turn: turn.to_string(),
        talker,
        key,
        hwnd,
        program,
        title: title_of(hwnd),
        risky_goes: super::ask_setting() != Ask::Always,
        stops: super::stops_now(),
    };
    if !send(Work::Reflex(job)) {
        return miss("no reflex thread");
    }
    orb::set_state(OrbState::Acting);
    orb::set_line(&what);
    Some(Done { what })
}

/// The lines the talker is told at the head of its next turn, taken.
pub(super) fn take_told() -> Vec<String> {
    std::mem::take(&mut *lock(&TOLD))
}

/// A line taken for a prompt that did not go: told with the next one.
pub(super) fn tell_again(line: String) {
    lock(&TOLD).push(line);
}

/// Whether a reflex may still act: taken on and not yet finished, unless
/// it hangs (see [`HUNG`]), which must not hold every later sentence.
pub(super) fn busy() -> bool {
    IN_FLIGHT.load(Ordering::Acquire) > 0 && lock(&SENT_AT).is_some_and(|at| at.elapsed() < HUNG)
}

/// Shows on the orb what the reflexes finished. On the thread that draws,
/// once per wake.
pub(super) fn tend() {
    for line in std::mem::take(&mut *lock(&OUT)) {
        orb::set_state(OrbState::Idle);
        orb::set_line(&line);
    }
}

/// The command in a few words, for the orb.
fn said_as(c: &Command) -> String {
    match c {
        Command::Click(t) => format!("click {}", t.whole.as_ref().unwrap_or(&t.names[0])),
        Command::Open(t) => format!("open {}", t.whole.as_ref().unwrap_or(&t.names[0])),
        Command::Next => "next".into(),
        Command::Previous => "previous".into(),
        Command::Scroll(Dir::Down) => "scroll down".into(),
        Command::Scroll(Dir::Up) => "scroll up".into(),
        Command::Type(_) => "type".into(),
        Command::Back => "go back".into(),
        Command::Close => "close".into(),
        Command::SwitchTo(w) => format!("switch to {w}"),
        Command::Stop => "stop".into(),
        Command::Point(t) => format!("where is {}", t.whole.as_ref().unwrap_or(&t.names[0])),
        Command::Show(t) => format!("show {}", t.whole.as_ref().unwrap_or(&t.names[0])),
        Command::Numbers(true) => "show numbers".into(),
        Command::Numbers(false) => "hide numbers".into(),
    }
}

/// A number as the orb says it: "7: Save".
fn number_said(n: u32, name: &str) -> String {
    match name.trim() {
        "" => format!("click {n}"),
        name => format!("click {n}: {name}"),
    }
}

/// The click a number leads to, as the engine is asked for it: by the
/// element's ref, or at a point for what only the window's picture
/// showed, which the engine and the app judge as a click on nothing
/// named.
fn number_click(hwnd: isize, aim: &Aim, reason: &str) -> serde_json::Value {
    let window = hwnd.to_string();
    match aim {
        Aim::Ref(r) => json!({ "window": window, "ref": r, "reason": reason }),
        Aim::At(x, y) => json!({ "window": window, "at": [x, y], "reason": reason }),
    }
}

/// Whether the engine's `error` says the ref a number held names nothing
/// any more: the window drew itself again since the numbers went up.
fn number_gone(error: &str) -> bool {
    error.contains("names nothing")
}

fn run_number(job: NumberJob) {
    let Some(engine) = reflex_engine::engine() else {
        return give_back(&job.text);
    };
    let turn = job.turn.as_str();
    let n = job.n;
    let reason = format!("By reflex: you said {:?}, number {n} on screen", job.text);
    let args = number_click(job.hwnd, &job.aim, &reason);
    let program = shown_name(&program_of(job.hwnd));
    let what = format!("number {n} ({}) in {program}", job.name.trim());
    match (engine.act)(&job.talker, &job.key, "takeover_click", &args) {
        Ok(_) => {
            trace::mark(turn, "reflex.done", None, "number");
            lock(&TOLD).push(format!("done by reflex: clicked {what}"));
            finish(turn, format!("Clicked {n}."));
        }
        // The app would have asked: the talker asks instead, and is told
        // what the number was, which only the screen said.
        Err(e) if e.contains(WOULD_ASK) => {
            trace::mark(turn, "reflex.done", None, "would ask");
            let aim = match &job.aim {
                Aim::Ref(r) => format!("ref {r}"),
                Aim::At(x, y) => format!("screen point {x},{y}, with no ref"),
            };
            lock(&TOLD).push(format!(
                "numbers were on screen and the human said {n}, which stood beside {} \
                 ({aim}) in window {} of {program}; no reflex clicked it",
                job.name.trim(),
                job.hwnd
            ));
            give_back(&job.text);
        }
        Err(e) if number_gone(&e) => {
            trace::mark(turn, "reflex.done", None, "number gone");
            lock(&TOLD).push(format!(
                "a reflex did not click {what}: the window changed since the numbers went up"
            ));
            finish(turn, "That number is not on screen any more.".into());
        }
        Err(e) => {
            trace::mark(turn, "reflex.done", None, "failed");
            lock(&TOLD).push(format!(
                "a reflex tried and failed: click {what}: {e}"
            ));
            finish(turn, format!("That did not work: {e}"));
        }
    }
}

/// Starts the reflexes' thread, which keeps the engine's read of the
/// window between the match and the act.
fn start() -> Sender<Work> {
    let (tx, rx) = mpsc::channel::<Work>();
    everyday::warm();
    let _ = thread::Builder::new()
        .name("hireling-reflex".into())
        .spawn(move || {
            for work in rx {
                let text = match &work {
                    Work::Reflex(job) => job.text.clone(),
                    Work::Everyday(job) => job.text.clone(),
                    Work::Number(job) => job.text.clone(),
                };
                let ran = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| match work {
                    Work::Reflex(job) => run(job),
                    Work::Everyday(job) => everyday::run(job),
                    Work::Number(job) => run_number(job),
                }));
                if ran.is_err() {
                    give_back(&text);
                }
            }
        });
    tx
}

/// Gives a sentence back to the talker: the reflex did nothing with it.
fn give_back(text: &str) {
    *lock(&MISSED) = Some(text.to_string());
    one_done();
    super::heard(text.to_string());
}

/// Sentence `turn` is over, done or failed, with `line` for the orb.
fn finish(turn: &str, line: String) {
    trace::end_current(turn);
    lock(&OUT).push(line);
    one_done();
    crate::app::wake();
}

/// Whether an act the engine does not make may go now, for a sentence
/// taken on at `stops`: a page or a program handed to the shell, a window
/// brought forward, a key to Windows itself. The engine's own acts look at
/// the stops and the tray's switch before every input; these would not, so
/// they look here, right before. When not, the sentence ends as not done
/// (`what`, as "open YouTube"), said on the orb and told the talker.
pub(super) fn may_go_alone(turn: &str, stops: u64, what: &str) -> bool {
    let Some(why) = super::halted_since(stops) else {
        return true;
    };
    trace::mark(turn, "reflex.done", None, "halted");
    lock(&TOLD).push(format!("a reflex did not {what}: {why}"));
    finish(turn, format!("Not done: {why}."));
    false
}

/// A sentence the reflexes' thread had is over. Never below none, so a
/// panic after its end can not leave the count stuck high.
fn one_done() {
    let _ = IN_FLIGHT.fetch_update(Ordering::AcqRel, Ordering::Acquire, |n| {
        Some(n.saturating_sub(1))
    });
}

fn element_of(i: &Item) -> Element {
    Element {
        name: i.name.clone(),
        role: i.control.clone(),
        ref_id: Some(i.key.clone()),
        enabled: i.enabled,
        on_screen: !i.state.iter().any(|s| s == "offscreen"),
    }
}

fn run(job: Job) {
    let Some(engine) = reflex_engine::engine() else {
        return give_back(&job.text);
    };
    let turn = job.turn.as_str();
    let wins = match job.command {
        Command::SwitchTo(_) => windows(),
        _ => Vec::new(),
    };
    let (items, front) = match job.command {
        // The numbers come of the engine's own lean read.
        Command::SwitchTo(_) | Command::Numbers(_) => (Vec::new(), Front::default()),
        _ => match (engine.read)(job.hwnd) {
            Ok(items) => {
                let focus = items.iter().find(|i| i.focused);
                let front = Front {
                    title: job.title.clone(),
                    elements: items.iter().map(element_of).collect(),
                    focus_role: focus.map(|f| f.control.clone()).unwrap_or_default(),
                    focus_name: focus.map(|f| f.name.clone()).unwrap_or_default(),
                };
                (items, front)
            }
            Err(_) => {
                trace::mark(turn, "reflex.miss", None, "not read");
                return give_back(&job.text);
            }
        },
    };
    let shown: Vec<Win> = wins.iter().map(|(_, w)| w.clone()).collect();
    let act = match rx::decide_with(&job.command, &front, &shown, job.risky_goes) {
        Ok(a) => a,
        Err(why) => {
            // "open Notepad" with nothing called Notepad in front.
            if let Some(name) = everyday::program_said(&job.command, Some(&why)) {
                return everyday::start_program(&job.text, turn, &name, job.stops);
            }
            trace::mark(
                turn,
                "reflex.miss",
                Some(front.elements.len() as u64),
                &why.why(),
            );
            return give_back(&job.text);
        }
    };
    if matches!(act, Act::Click { double: true, .. }) && runs_what_it_opens(&job.program) {
        // A desktop icon called Spotify is the Start menu's Spotify, which
        // is started by the allow rule rather than by what the icon runs.
        if let Some(name) = everyday::program_said(&job.command, None) {
            return everyday::start_program(&job.text, turn, &name, job.stops);
        }
        trace::mark(turn, "reflex.miss", None, "opens in a shell");
        return give_back(&job.text);
    }
    let window = job.hwnd.to_string();
    let reason = format!("By reflex: you said {:?}", job.text);
    let call = match &act {
        Act::Click { element, double } => Some((
            "takeover_click",
            json!({ "window": window, "ref": items[*element].key, "double": double, "reason": reason }),
        )),
        Act::Scroll(d) => {
            let key = if *d == Dir::Down {
                "pagedown"
            } else {
                "pageup"
            };
            Some((
                "takeover_press",
                json!({ "window": window, "key": key, "reason": reason }),
            ))
        }
        Act::Type(t) => match items.iter().find(|i| i.focused) {
            Some(f) => Some((
                "takeover_type",
                json!({ "window": window, "ref": f.key, "text": t, "reason": reason }),
            )),
            None => {
                trace::mark(turn, "reflex.miss", None, "no focused field");
                return give_back(&job.text);
            }
        },
        Act::Keys(k) => Some((
            "takeover_press",
            json!({ "window": window, "key": k, "reason": reason }),
        )),
        Act::Switch(_) | Act::Stop | Act::Numbers(false) => None,
        Act::Numbers(true) => Some((
            "takeover_numbers",
            json!({ "window": window, "reason": reason }),
        )),
        Act::Point { element } => Some((
            "takeover_point",
            json!({ "window": window, "ref": items[*element].key, "reason": reason }),
        )),
    };
    trace::mark(
        turn,
        "reflex.match",
        Some(front.elements.len() as u64),
        act_word(&act),
    );
    let program = shown_name(&job.program);
    if let Act::Switch(i) = &act {
        if !may_go_alone(
            turn,
            job.stops,
            &format!("bring {:?} to the front", wins[*i].1.title),
        ) {
            return;
        }
    }
    let done = match (&act, call) {
        (Act::Switch(i), _) => switch_to(wins[*i].0).map(|()| String::new()),
        (_, Some((tool, args))) => (engine.act)(&job.talker, &job.key, tool, &args),
        (_, None) => Ok(String::new()),
    };
    match done {
        Ok(engine_said) => {
            trace::mark(turn, "reflex.done", None, act_word(&act));
            let line = rx::told(&act, &front.elements, &shown, &program);
            // What each number stands beside, so the talker can follow a
            // sentence about them that is no bare number.
            lock(&TOLD).push(match act {
                Act::Numbers(true) => format!("{line}:\n{engine_said}"),
                _ => line.clone(),
            });
            let said = match &act {
                Act::Numbers(true) => "Say a number to click it.".to_string(),
                Act::Point { element } => format!("Here: {}", items[*element].name.trim()),
                _ => {
                    let shown_line = line.strip_prefix("done by reflex: ").unwrap_or(&line);
                    let mut said = shown_line.to_string();
                    if let Some(c) = said.get_mut(0..1) {
                        c.make_ascii_uppercase();
                    }
                    said
                }
            };
            finish(turn, said);
        }
        // The app would have asked: the talker asks instead.
        Err(e) if e.contains(WOULD_ASK) => {
            trace::mark(turn, "reflex.done", None, "would ask");
            give_back(&job.text);
        }
        Err(e) => {
            // Not given back: a stop, a touch or a program that changed
            // under it may be why, and the talker must not just do it
            // again. It hears what happened instead.
            trace::mark(turn, "reflex.done", None, "failed");
            let what = rx::told(&act, &front.elements, &shown, &program);
            let what = what.strip_prefix("done by reflex: ").unwrap_or(&what);
            lock(&TOLD).push(format!("a reflex tried and failed: {what}: {e}"));
            finish(turn, format!("That did not work: {e}"));
        }
    }
}

fn act_word(a: &Act) -> &'static str {
    match a {
        Act::Click { double: false, .. } => "click",
        Act::Click { double: true, .. } => "open",
        Act::Scroll(_) => "scroll",
        Act::Type(_) => "type",
        Act::Keys(_) => "keys",
        Act::Switch(_) => "switch",
        Act::Stop => "stop",
        Act::Point { .. } => "point",
        Act::Numbers(true) => "numbers",
        Act::Numbers(false) => "numbers off",
    }
}

/// Whether a double click in program `file` may run a program: Explorer
/// (the desktop too) hides the extension `decide` would refuse by, so
/// "open setup" there may start setup.exe. The talker opens it instead.
fn runs_what_it_opens(file: &str) -> bool {
    let name = file.rsplit(['\\', '/']).next().unwrap_or(file);
    name.eq_ignore_ascii_case("explorer.exe")
}

/// A program's name as the human says it: "Outlook" for OUTLOOK.EXE.
fn shown_name(file: &str) -> String {
    let stem = file.rsplit(['\\', '/']).next().unwrap_or(file);
    let stem = stem
        .len()
        .checked_sub(4)
        .filter(|&cut| stem[cut..].eq_ignore_ascii_case(".exe"))
        .map_or(stem, |cut| &stem[..cut]);
    let mut out = stem.to_lowercase();
    if let Some(c) = out.get_mut(0..1) {
        c.make_ascii_uppercase();
    }
    out
}

fn title_of(hwnd: isize) -> String {
    let mut buf = [0u16; 512];
    // SAFETY: the buffer outlives the call.
    let n = unsafe { GetWindowTextW(HWND(hwnd as *mut c_void), &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

/// The file name of the program that owns window `hwnd`, empty when
/// Windows will not tell.
fn program_of(hwnd: isize) -> String {
    let mut pid = 0u32;
    // SAFETY: plain calls; the handle is closed before returning.
    unsafe {
        GetWindowThreadProcessId(HWND(hwnd as *mut c_void), Some(&mut pid));
        let Ok(p) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return String::new();
        };
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let ok =
            QueryFullProcessImageNameW(p, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len);
        let _ = CloseHandle(p);
        if ok.is_err() {
            return String::new();
        }
        let path = String::from_utf16_lossy(&buf[..len as usize]);
        path.rsplit('\\').next().unwrap_or(&path).to_string()
    }
}

/// The top level windows a human would switch to, with their handles:
/// shown, not cloaked, not a tool window or an owned one, with a title,
/// and none the companion never reads or that runs as administrator.
fn windows() -> Vec<(isize, Win)> {
    unsafe extern "system" fn each(h: HWND, l: LPARAM) -> BOOL {
        // SAFETY: `l` is the Vec handed to EnumWindows below, alive for
        // the whole enumeration.
        let found = unsafe { &mut *(l.0 as *mut Vec<isize>) };
        found.push(h.0 as isize);
        BOOL(1)
    }
    let mut all: Vec<isize> = Vec::new();
    // SAFETY: the callback only pushes to `all`, which outlives the call.
    let _ = unsafe { EnumWindows(Some(each), LPARAM(&mut all as *mut Vec<isize> as isize)) };
    all.into_iter()
        .filter(|&id| {
            let h = HWND(id as *mut c_void);
            let mut cloaked = 0u32;
            // SAFETY: plain calls; `cloaked` is the size asked for.
            unsafe {
                let tool = GetWindowLongW(h, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW.0 != 0;
                let owned = GetWindow(h, GW_OWNER).is_ok_and(|o| !o.is_invalid());
                let _ = DwmGetWindowAttribute(
                    h,
                    DWMWA_CLOAKED,
                    &mut cloaked as *mut u32 as *mut c_void,
                    4,
                );
                IsWindowVisible(h).as_bool() && !tool && !owned && cloaked == 0
            }
        })
        .filter(|&id| {
            !crate::companion::front::never_read(id) && !super::super::takeover::above_me(id)
        })
        .filter_map(|id| {
            let title = title_of(id);
            let exe = program_of(id);
            (!title.trim().is_empty() && !exe.is_empty()).then_some((id, Win { title, exe }))
        })
        .collect()
}

/// Brings window `id` to the front. Not an input into any program, so not
/// the engine's: the window the human named comes up, as a click on its
/// taskbar button would bring it.
fn switch_to(id: isize) -> Result<(), String> {
    let h = HWND(id as *mut c_void);
    // SAFETY: plain calls.
    unsafe {
        if IsIconic(h).as_bool() {
            let _ = ShowWindow(h, SW_RESTORE);
        }
        if SetForegroundWindow(h).as_bool() {
            Ok(())
        } else {
            Err("Windows did not bring the window to the front".into())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn program_names_as_said() {
        assert_eq!(shown_name("OUTLOOK.EXE"), "Outlook");
        assert_eq!(shown_name("C:\\Program Files\\x\\notepad.exe"), "Notepad");
        assert_eq!(shown_name("olk"), "Olk");
        assert_eq!(shown_name(""), "");
    }

    #[test]
    fn an_item_opened_in_explorer_is_the_talkers() {
        assert!(runs_what_it_opens("explorer.exe"));
        assert!(runs_what_it_opens(r"C:\Windows\EXPLORER.EXE"));
        assert!(!runs_what_it_opens("olk.exe"));
        assert!(!runs_what_it_opens(""));
    }

    #[test]
    fn the_orb_says_what_was_heard() {
        let c = rx::parse("click the reply button").unwrap();
        assert_eq!(said_as(&c), "click reply button");
        let c = rx::parse("klik på svar").unwrap();
        assert_eq!(said_as(&c), "click svar");
        let c = rx::parse("rul ned").unwrap();
        assert_eq!(said_as(&c), "scroll down");
    }

    #[test]
    fn a_number_clicks_by_ref_or_at_a_bare_point() {
        let by_ref = number_click(42, &Aim::Ref("e4k2".into()), "why");
        assert_eq!(by_ref["window"], "42");
        assert_eq!(by_ref["ref"], "e4k2");
        assert!(by_ref.get("at").is_none());
        let at = number_click(42, &Aim::At(300, 120), "why");
        assert_eq!(at["at"], json!([300, 120]));
        // No ref and no name: the engine takes it as a click on nothing named.
        assert!(at.get("ref").is_none() && at.get("name").is_none());
        assert_eq!(number_said(7, " Save "), "click 7: Save");
        assert_eq!(number_said(7, ""), "click 7");
        assert!(number_gone("e4k2 names nothing in \"Mail\" now: the element it named is gone"));
        assert!(!number_gone("stopped by the human"));
    }

    #[test]
    fn items_become_elements() {
        let i = Item {
            key: "e4k2".into(),
            control: "Button".into(),
            name: "Reply".into(),
            value: None,
            automation_id: String::new(),
            enabled: true,
            state: vec!["offscreen".into()],
            focused: false,
            list: String::new(),
            list_rows: None,
        };
        let e = element_of(&i);
        assert_eq!(e.ref_id.as_deref(), Some("e4k2"));
        assert!(!e.on_screen);
        assert_eq!(e.role, "Button");
    }
}
