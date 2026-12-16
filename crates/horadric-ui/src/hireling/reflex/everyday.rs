//! The everyday reflexes, the app's side (docs/plan/skydive.md, step 10):
//! a web page, a search, a program from the Start menu, a key or chord,
//! and the window and browser commands, done on the reflexes' one thread
//! so sentences said in a row act in the order said. The grammar and
//! every rule of what may be opened or started are pure, in
//! `horadric_core::reflex::everyday`.
//!
//! Three ways an act goes, by what it touches:
//!
//! - Into the window in front (a key, a chord, "next tab", going to an
//!   address in the browser in front): through the takeover engine as the
//!   talker, like the click reflexes, so the app's approval, the touch and
//!   the stops hold, and what the app would ask is given back.
//! - A page or a program: handed to the shell, after the allow rule
//!   (`may_open`, `may_start`). A page goes to the default browser, a
//!   program by its Start menu entry. Nothing said is ever a path or an
//!   argument: the browser is read from the registry, the program from
//!   the Start menu.
//! - Windows itself (the volume, the desktop, a screenshot, minimizing):
//!   keys no program reads, or the window's own show state.

use std::ffi::c_void;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use horadric_core::hireling_trace as trace;
use horadric_core::reflex::everyday::{self as ev, Command, Deed, Fresh, StartApp, Starts};
use horadric_core::reflex::{Command as Click, Refused, Win};
use serde_json::json;
use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Foundation::{ERROR_SUCCESS, HWND};
use windows::Win32::System::Com::{
    CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE,
};
use windows::Win32::System::Registry::{
    RegGetValueW, HKEY, HKEY_CLASSES_ROOT, HKEY_CURRENT_USER, RRF_RT_REG_SZ,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS,
    KEYEVENTF_KEYUP, VIRTUAL_KEY,
};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, ShowWindow, ASFW_ANY, SHOW_WINDOW_CMD, SW_MAXIMIZE, SW_MINIMIZE,
    SW_SHOWNORMAL,
};

use super::{
    finish, give_back, lock, may_go_alone, program_of, send, shown_name, switch_to, title_of,
    windows, with, Done, Work, TOLD,
};
use crate::orb::{self, OrbState};
use crate::reflex_engine::{self, WOULD_ASK};

/// One sentence for the reflexes' thread.
pub(super) struct Job {
    pub(super) text: String,
    command: Command,
    turn: String,
    /// The talker and its key, for what goes through the engine. A page
    /// or a program needs neither.
    talker: Option<(String, String)>,
    /// The window in front when the sentence came, 0 for none the
    /// reflexes may touch.
    hwnd: isize,
    program: String,
    title: String,
    /// The human's stops when it was taken on, for what the engine does
    /// not do ([`may_go_alone`]).
    stops: u64,
}

/// Takes `text` on when it says one of the everyday commands. None when
/// it says none, for the click reflexes' grammar, and Some(None) when it
/// says one that can not be done now, for the talker.
pub(super) fn try_everyday(text: &str, turn: &str) -> Option<Option<Done>> {
    let command = ev::parse(text)?;
    let miss = |why: &str| {
        trace::mark(turn, "reflex.miss", None, why);
        Some(None)
    };
    // Off in the tray, the Hireling has no hands, the shell's included:
    // the talker says so.
    if crate::takeover_mode::mode() == horadric_core::takeover_programs::Mode::Off {
        return miss("takeover off");
    }
    // The window the human means, as for the click reflexes.
    let h = crate::companion::front::human_front().unwrap_or_default();
    let mut hwnd = h.0 as isize;
    // A window the reflexes may not act in is no window for them: a page
    // or a program still opens, a key is the talker's.
    if h.is_invalid()
        || crate::companion::front::never_read(hwnd)
        || crate::app::takeover::above_me(hwnd)
        || orb::owns(h)
    {
        hwnd = 0;
    }
    let talker =
        with(|s| s.talker.clone()).and_then(|t| crate::vault::run::key_of(&t).map(|k| (t, k)));
    if into_front(&command) && (hwnd == 0 || talker.is_none() || reflex_engine::engine().is_none())
    {
        return miss(if hwnd == 0 {
            "no window to act in"
        } else {
            "no talker"
        });
    }
    let what = ev::said_as(&command);
    let job = Job {
        text: text.to_string(),
        command,
        turn: turn.to_string(),
        talker,
        hwnd,
        program: if hwnd == 0 {
            String::new()
        } else {
            program_of(hwnd)
        },
        title: if hwnd == 0 {
            String::new()
        } else {
            title_of(hwnd)
        },
        stops: super::super::stops_now(),
    };
    if !send(Work::Everyday(job)) {
        return miss("no reflex thread");
    }
    orb::set_state(OrbState::Acting);
    orb::set_line(&what);
    Some(Some(Done { what }))
}

/// Whether `c` always acts in the window in front.
fn into_front(c: &Command) -> bool {
    match c {
        Command::Press(_) => true,
        Command::Window(d) => d.keys().is_some() || matches!(d, Deed::Minimize | Deed::Maximize),
        _ => false,
    }
}

/// The program "open X" names, when the click reflexes found nothing
/// called X in the window in front, or X there is a file Explorer would
/// run: then X is a program of the Start menu, or nothing a reflex does.
pub(super) fn program_said(c: &Click, why: Option<&Refused>) -> Option<String> {
    let Click::Open(t) = c else { return None };
    if t.role.is_some() || t.whole.is_some() || t.names.len() != 1 {
        return None;
    }
    match why {
        None | Some(Refused::NoTarget) => Some(t.names[0].clone()),
        _ => None,
    }
}

/// Reads the Start menu ahead of the first program asked for.
pub(super) fn warm() {
    let _ = thread::Builder::new()
        .name("hireling-start-menu".into())
        .spawn(|| {
            apps(STALE);
        });
}

/// What a reflex did, told to the talker and shown on the orb.
fn done(turn: &str, line: String) {
    trace::mark(turn, "reflex.done", None, "");
    let told = format!("done by reflex: {line}");
    lock(&TOLD).push(told);
    let mut said = line;
    if let Some(c) = said.get_mut(0..1) {
        c.make_ascii_uppercase();
    }
    finish(turn, said);
}

/// What a reflex tried and could not do: told, not given back, since part
/// of it may have happened.
fn failed(turn: &str, what: &str, e: &str) {
    trace::mark(turn, "reflex.done", None, "failed");
    lock(&TOLD).push(format!("a reflex tried and failed: {what}: {e}"));
    finish(turn, format!("That did not work: {e}"));
}

fn missed(job: &Job, why: &str) {
    trace::mark(&job.turn, "reflex.miss", None, why);
    give_back(&job.text);
}

pub(super) fn run(job: Job) {
    let turn = job.turn.clone();
    match job.command.clone() {
        Command::Site { url, fresh, go } => {
            let front = ev::browser_of(&job.program);
            if go && front.is_some() && job.hwnd != 0 {
                return navigate(&job, &url);
            }
            trace::mark(&turn, "reflex.match", None, "site");
            open_page(&job, &url, fresh, &ev::shown_url(&url));
        }
        Command::Search { query, web } => {
            if !web && ev::browser_of(&job.program).is_none() {
                // "search for X" in Outlook is a search of the mail.
                return missed(&job, "search not in a browser");
            }
            trace::mark(&turn, "reflex.match", None, "search");
            let url = ev::search_url(&query);
            open_page(
                &job,
                &url,
                Fresh::Usual,
                &format!("a web search for {query:?}"),
            );
        }
        Command::Launch(name) => start_program(&job.text, &turn, &name, job.stops),
        Command::Press(keys) => press(&job, &keys, &format!("pressed {keys}")),
        Command::Window(d) => match d.keys() {
            Some(keys) => press(&job, keys, d.said()),
            None => on_windows(&job, d),
        },
    }
}

/// Keys pressed in the window in front through the engine. The engine
/// and the app judge their risk by the human's `hireling_ask` setting as
/// for any Hireling call, and what the app would ask is given back, so
/// nothing is judged twice here.
fn press(job: &Job, keys: &str, said: &str) {
    let turn = job.turn.as_str();
    let (Some(engine), Some((talker, key))) = (reflex_engine::engine(), &job.talker) else {
        return missed(job, "no engine");
    };
    trace::mark(turn, "reflex.match", None, "keys");
    let args = json!({
        "window": job.hwnd.to_string(),
        "key": keys,
        "reason": format!("By reflex: you said {:?}", job.text),
    });
    let program = shown_name(&job.program);
    match (engine.act)(talker, key, "takeover_press", &args) {
        Ok(_) => done(turn, format!("{said} in {program}")),
        Err(e) if e.contains(WOULD_ASK) => {
            trace::mark(turn, "reflex.done", None, "would ask");
            give_back(&job.text);
        }
        Err(e) => failed(turn, &format!("{said} in {program}"), &e),
    }
}

/// Goes to `url` in the browser in front: its address bar, the address,
/// Enter. Through the engine, as keys and typing in that window are.
fn navigate(job: &Job, url: &str) {
    let turn = job.turn.as_str();
    let (Some(engine), Some((talker, key))) = (reflex_engine::engine(), &job.talker) else {
        trace::mark(turn, "reflex.match", None, "site");
        return open_page(job, url, Fresh::Usual, &ev::shown_url(url));
    };
    trace::mark(turn, "reflex.match", None, "navigate");
    let window = job.hwnd.to_string();
    let reason = format!("By reflex: you said {:?}", job.text);
    let browser = ev::browser_name(&job.program);
    let shown = ev::shown_url(url);
    // Ctrl+L is the address bar in every browser of the family list.
    let focus = json!({ "window": window, "key": "ctrl+l", "reason": reason });
    match (engine.act)(talker, key, "takeover_press", &focus) {
        Ok(_) => {}
        Err(e) if e.contains(WOULD_ASK) => {
            trace::mark(turn, "reflex.done", None, "would ask");
            return give_back(&job.text);
        }
        Err(e) => return failed(turn, &format!("go to {shown} in {browser}"), &e),
    }
    let bar = (engine.read)(job.hwnd).ok().and_then(|items| {
        items
            .into_iter()
            .find(|i| i.focused && matches!(i.control.as_str(), "Edit" | "ComboBox"))
    });
    let Some(bar) = bar else {
        // The address bar did not take the keyboard: the page is opened
        // as any other instead, which is still where the human asked.
        let _ = (engine.act)(
            talker,
            key,
            "takeover_press",
            &json!({ "window": window, "key": "escape", "reason": reason }),
        );
        return open_page(job, url, Fresh::Usual, &shown);
    };
    let typed = json!({
        "window": window,
        "ref": bar.key,
        "text": url,
        "submit": true,
        "reason": reason,
    });
    match (engine.act)(talker, key, "takeover_type", &typed) {
        Ok(_) => done(
            turn,
            format!("went to {shown} in {browser}, the browser in front"),
        ),
        Err(e) if e.contains(WOULD_ASK) => {
            trace::mark(turn, "reflex.done", None, "would ask");
            give_back(&job.text);
        }
        Err(e) => failed(turn, &format!("go to {shown} in {browser}"), &e),
    }
}

/// Opens `url` in the default browser: in a new window when asked and
/// the browser takes one by its command line, else as it opens any link.
fn open_page(job: &Job, url: &str, fresh: Fresh, shown: &str) {
    let turn = job.turn.as_str();
    if !ev::may_open(url) {
        return missed(job, "not a web address");
    }
    if !may_go_alone(turn, job.stops, &format!("open {shown}")) {
        return;
    }
    let browser = default_browser();
    let named = browser.as_deref().map(ev::browser_name);
    let in_browser = named.map_or("the default browser".to_string(), |n| {
        format!("{n}, the default browser")
    });
    if fresh == Fresh::Window {
        if let Some((exe, kind)) = browser
            .as_deref()
            .and_then(|e| ev::browser_of(e).map(|k| (e, k)))
        {
            let args = horadric_core::desk_apps::arguments(&ev::new_window_args(kind, url));
            return match shell_open(exe, Some(&args)) {
                Ok(()) => done(
                    turn,
                    format!("opened {shown} in a new window of {in_browser}"),
                ),
                Err(e) => failed(turn, &format!("open {shown}"), &e),
            };
        }
    }
    let how = match fresh {
        Fresh::Window => {
            " (a new window was not possible by its command line, so as it opens links)"
        }
        Fresh::Tab => " (as it opens links, a new tab)",
        Fresh::Usual => "",
    };
    match shell_open(url, None) {
        Ok(()) => done(turn, format!("opened {shown} in {in_browser}{how}")),
        Err(e) => failed(turn, &format!("open {shown}"), &e),
    }
}

/// The default browser's program, from the registry's choice for https.
fn default_browser() -> Option<String> {
    let progid = reg_text(
        HKEY_CURRENT_USER,
        r"Software\Microsoft\Windows\Shell\Associations\UrlAssociations\https\UserChoice",
        Some("ProgId"),
    )?;
    let command = reg_text(
        HKEY_CLASSES_ROOT,
        &format!(r"{progid}\shell\open\command"),
        None,
    )?;
    ev::exe_of_command(&command)
}

fn reg_text(hive: HKEY, key: &str, value: Option<&str>) -> Option<String> {
    let key = HSTRING::from(key);
    let value = value.map(HSTRING::from);
    let mut buf = [0u16; 2048];
    let mut size = std::mem::size_of_val(&buf) as u32;
    // SAFETY: the names outlive the call, and the buffer goes with its
    // size in bytes.
    let read = unsafe {
        RegGetValueW(
            hive,
            &key,
            value
                .as_ref()
                .map_or(PCWSTR::null(), |v| PCWSTR(v.as_ptr())),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    if read != ERROR_SUCCESS {
        return None;
    }
    let end = buf.iter().position(|c| *c == 0).unwrap_or(buf.len());
    let text = String::from_utf16_lossy(&buf[..end]);
    (!text.trim().is_empty()).then(|| text.trim().to_string())
}

/// Hands `file` to the shell to open, with `params` when it is a program,
/// on a thread of its own in a single threaded apartment, which the
/// shell's handlers want. The program it starts may come to the front.
fn shell_open(file: &str, params: Option<&str>) -> Result<(), String> {
    let file = file.to_string();
    let params = params.map(str::to_string);
    thread::spawn(move || {
        // SAFETY: paired with the CoUninitialize below on this thread.
        let joined =
            unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) };
        // SAFETY: plain calls; the strings outlive them.
        let code = unsafe {
            let _ = AllowSetForegroundWindow(ASFW_ANY);
            let params = params.as_deref().map(HSTRING::from);
            ShellExecuteW(
                None,
                w!("open"),
                &HSTRING::from(file.as_str()),
                params
                    .as_ref()
                    .map_or(PCWSTR::null(), |p| PCWSTR(p.as_ptr())),
                PCWSTR::null(),
                SW_SHOWNORMAL,
            )
        };
        if joined.is_ok() {
            // SAFETY: pairs the CoInitializeEx that succeeded.
            unsafe { CoUninitialize() };
        }
        // Above 32 is success, by ShellExecute's old contract.
        if code.0 as isize > 32 {
            Ok(())
        } else {
            Err(format!(
                "Windows would not open it (code {})",
                code.0 as isize
            ))
        }
    })
    .join()
    .unwrap_or_else(|_| Err("opening it failed".into()))
}

/// The Start menu as last read, and when.
static APPS: Mutex<Option<(Instant, Arc<Vec<StartApp>>)>> = Mutex::new(None);

/// The Start menu is read again after this long, so a program installed
/// since is found.
const STALE: Duration = Duration::from_secs(600);

/// A name not found is looked for again in a fresh read, once the last
/// read is this old.
const RECHECK: Duration = Duration::from_secs(30);

/// The Start menu, read again when the last read is older than `stale`.
fn apps(stale: Duration) -> Arc<Vec<StartApp>> {
    if let Some((at, list)) = lock(&APPS).as_ref() {
        if at.elapsed() < stale {
            return list.clone();
        }
    }
    let Some(engine) = reflex_engine::engine() else {
        return Arc::new(Vec::new());
    };
    let list = Arc::new((engine.apps)());
    *lock(&APPS) = Some((Instant::now(), list.clone()));
    list
}

/// Starts the program the Start menu calls `name`, or brings it to the
/// front when it runs already. On the reflexes' thread.
pub(super) fn start_program(text: &str, turn: &str, name: &str, stops: u64) {
    let give = |why: &str| {
        trace::mark(turn, "reflex.miss", None, why);
        give_back(text);
    };
    let wins = windows();
    let shown: Vec<Win> = wins.iter().map(|(_, w)| w.clone()).collect();
    if let Some(i) = ev::running(name, None, &shown) {
        return bring(turn, wins[i].0, &shown[i], stops);
    }
    let mut list = apps(STALE);
    let mut found = ev::find_app(name, &list);
    if found == Err(Refused::NoTarget) {
        list = apps(RECHECK);
        found = ev::find_app(name, &list);
    }
    let app = match found {
        Ok(i) => &list[i],
        Err(why) => return give(&format!("program {}", why.why())),
    };
    if !ev::may_start(app) {
        return give("program not allowed");
    }
    if let Some(i) = ev::running(name, Some(app), &shown) {
        return bring(turn, wins[i].0, &shown[i], stops);
    }
    trace::mark(turn, "reflex.match", None, "start");
    if !may_go_alone(turn, stops, &format!("start {}", app.name)) {
        return;
    }
    let file = match &app.how {
        Starts::Folder(id) => format!(r"shell:AppsFolder\{id}"),
        Starts::Exe(path) => path.clone(),
    };
    match shell_open(&file, None) {
        Ok(()) => done(turn, format!("started {} from the Start menu", app.name)),
        Err(e) => failed(turn, &format!("start {}", app.name), &e),
    }
}

fn bring(turn: &str, id: isize, w: &Win, stops: u64) {
    trace::mark(turn, "reflex.match", None, "front");
    let program = shown_name(&w.exe);
    if !may_go_alone(turn, stops, &format!("bring {program} to the front")) {
        return;
    }
    match switch_to(id) {
        Ok(()) => done(
            turn,
            format!(
                "brought {program} ({:?}) to the front, as it runs already",
                w.title
            ),
        ),
        Err(e) => failed(turn, &format!("bring {program} to the front"), &e),
    }
}

/// The deeds done on Windows itself, not in a program.
fn on_windows(job: &Job, d: Deed) {
    let turn = job.turn.as_str();
    trace::mark(turn, "reflex.match", None, "windows");
    let shown = |cmd: SHOW_WINDOW_CMD| {
        // SAFETY: a plain call; Windows checks the handle.
        unsafe {
            let _ = ShowWindow(HWND(job.hwnd as *mut c_void), cmd);
        }
    };
    const VOLUME_UP: u16 = 0xaf;
    const VOLUME_DOWN: u16 = 0xae;
    const VOLUME_MUTE: u16 = 0xad;
    const WIN: u16 = 0x5b;
    const PRINT: u16 = 0x2c;
    // Five steps of two percent: one is too little to hear.
    const STEPS: usize = 5;
    if !may_go_alone(turn, job.stops, d.said()) {
        return;
    }
    match d {
        Deed::Minimize | Deed::Maximize => {
            if job.hwnd == 0 {
                return missed(job, "no window to act in");
            }
            shown(if d == Deed::Minimize {
                SW_MINIMIZE
            } else {
                SW_MAXIMIZE
            });
            return done(turn, format!("{} ({:?})", d.said(), job.title));
        }
        Deed::ShowDesktop => keys(&[WIN, b'D' as u16]),
        Deed::VolumeUp => (0..STEPS).for_each(|_| keys(&[VOLUME_UP])),
        Deed::VolumeDown => (0..STEPS).for_each(|_| keys(&[VOLUME_DOWN])),
        Deed::Mute => keys(&[VOLUME_MUTE]),
        Deed::Screenshot => keys(&[WIN, PRINT]),
        _ => return missed(job, "not a Windows deed"),
    }
    done(turn, d.said().to_string());
}

/// Presses `vks` together on Windows itself, once the human's own
/// modifiers are up: under a held Ctrl, Win+D is another desktop.
fn keys(vks: &[u16]) {
    let held = [0x11u16, 0x12, 0x10, 0x5b, 0x5c];
    let began = Instant::now();
    // SAFETY: a plain call.
    let down = |vk: u16| unsafe { GetAsyncKeyState(i32::from(vk)) < 0 };
    while held.iter().any(|&k| down(k)) && began.elapsed() < Duration::from_secs(2) {
        thread::sleep(Duration::from_millis(20));
    }
    let key = |vk: u16, up: bool| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(vk),
                wScan: 0,
                dwFlags: if up {
                    KEYEVENTF_KEYUP
                } else {
                    KEYBD_EVENT_FLAGS(0)
                },
                time: 0,
                dwExtraInfo: 0,
            },
        },
    };
    let inputs: Vec<INPUT> = vks
        .iter()
        .map(|&vk| key(vk, false))
        .chain(vks.iter().rev().map(|&vk| key(vk, true)))
        .collect();
    // SAFETY: the inputs outlive the call and go with their size.
    unsafe {
        SendInput(&inputs, std::mem::size_of::<INPUT>() as i32);
    }
}
