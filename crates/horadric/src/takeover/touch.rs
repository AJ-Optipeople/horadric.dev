//! The engine's half of the Hireling's stops (docs/plan/skydive.md, step
//! 3): a look at the human's touch right before every `SendInput`, and
//! programs that run as administrator only behind the `hireling_elevated`
//! setting, through the elevated helper and its own hooks.
//!
//! The app's hooks tell the human's input from sent input; this process
//! can not, since all it has is `GetAsyncKeyState`. And after the app says
//! yes the engine still brings the window forward and reads its target
//! again before it sends, so a touch in that gap would be seen by nobody.
//! So the app keeps the times in named shared memory, and [`may_send`]
//! reads them in `send`: a read of memory costs no call and no round trip,
//! where a question to the app is milliseconds and leaves the same gap
//! again.
//!
//! None of this applies to any session but the Hireling's: every other
//! keeps its glide, which the held Esc stops. Windows asking for
//! administrator rights is the one exception: no session sends input while
//! it does ([`uac_up`]).
//!
//! In the elevated helper this runs too, and there the helper's own hooks
//! (`takeover_helper/hooks.rs`) must also say nothing happened since the
//! yes: the app's memory can be written by any program of the user, so in
//! an elevated process it may only ever refuse more.

use std::cell::Cell;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

use horadric_core::hireling_stops::{self as stops, Flag, Refusal, WORDS};
use horadric_core::hireling_trace::mark_here;
use serde_json::Value;
use windows::core::HSTRING;
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::Memory::{
    MapViewOfFile, OpenFileMappingW, UnmapViewOfFile, FILE_MAP_READ, MEMORY_MAPPED_VIEW_ADDRESS,
};
use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
use windows::Win32::System::StationsAndDesktops::{
    CloseDesktop, GetThreadDesktop, GetUserObjectInformationW, OpenInputDesktop,
    DESKTOP_CONTROL_FLAGS, DESKTOP_READOBJECTS, HDESK, UOI_NAME,
};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_MOVE, MOUSEEVENTF_VIRTUALDESK,
};
use windows::Win32::UI::WindowsAndMessaging::{GetClassNameW, SetCursorPos};

use crate::takeover_helper::hooks;

use super::{absolute, foreground, integrity, mouse, reach, send, Integrity, Reach, BLOCKED};

/// The app said this session is the Hireling's, in an answer to
/// `desktop.allow`. Kept for the process, since a session never stops
/// being one.
static TOLD: AtomicBool = AtomicBool::new(false);

/// When the app said yes to the action under way, on the stops' clock
/// ([`clock`]).
static GO_AHEAD: AtomicU64 = AtomicU64::new(0);

/// In the elevated helper: when the app's yes reached it, on its own
/// clock, which the session it came through can not move.
static RECEIVED: AtomicU64 = AtomicU64::new(0);

thread_local! {
    /// Why the last send of this action was refused, for its result. On
    /// the thread that sends, which is the one that reports.
    static REFUSED: Cell<Option<&'static str>> = const { Cell::new(None) };
    /// This thread runs the Hireling's reflexes in the app's process,
    /// which has no `HORADRIC_HIRELING` of its own.
    static REFLEX: Cell<bool> = const { Cell::new(false) };
}

/// Whether this is the Hireling's session: `HORADRIC_HIRELING=1` in this
/// process, a reflex's thread, or the app's word. Every Hireling rule of
/// the engine asks this one, so none can be on while another is off.
pub(crate) fn hireling() -> bool {
    static ENV: OnceLock<bool> = OnceLock::new();
    *ENV.get_or_init(|| stops::is_hireling(std::env::var(stops::HIRELING_ENV).ok().as_deref()))
        || REFLEX.get()
        || TOLD.load(Ordering::Acquire)
}

/// Whether this thread runs one of the Hireling's reflexes, in the app's
/// own process.
pub(crate) fn in_reflex() -> bool {
    REFLEX.get()
}

/// Runs `f` as the Hireling, on this thread: for its reflexes, whose
/// engine runs in the app's process.
pub(crate) fn as_reflex<T>(f: impl FnOnce() -> T) -> T {
    struct Reset(bool);
    impl Drop for Reset {
        fn drop(&mut self) {
            REFLEX.set(self.0);
        }
    }
    let _reset = Reset(REFLEX.replace(true));
    f()
}

/// For a click that sends no input but works the program all the same (a
/// list expanded, a box ticked, a row picked through UI Automation): the
/// same look at the stops and the window in front as a send, but not at
/// the human's touch. A touch hands the mouse and the keyboard back to
/// the human, and such a click takes neither, so they go on working
/// while it is done (`stops::without_input`). Esc twice, the talk chord,
/// Windows asking for administrator rights and a locked PC still stop it
/// here, a spoken stop and takeover turned off in the app before this.
pub(super) fn may_act() -> Result<(), String> {
    may_do(stops::Unsent::Click)
}

/// For a value set through UI Automation. No input is sent, so `send`
/// never looks, yet a touch holds it back as it holds typed keys: it
/// overwrites a field the human may be typing in (`stops::spared_by_touch`).
pub(super) fn may_set() -> Result<(), String> {
    may_do(stops::Unsent::Value)
}

fn may_do(what: stops::Unsent) -> Result<(), String> {
    if may(!stops::spared_by_touch(what)) {
        return Ok(());
    }
    // Taken, so `explain` does not say it a second time.
    Err(format!(
        "nothing was done: {}",
        REFUSED.take().unwrap_or("the Hireling may not act now")
    ))
}

/// Takes the app's word that this session is the Hireling's, from any of
/// its answers. The app knows by the folder the session started in, so
/// its word holds even when `HORADRIC_HIRELING` never reached this
/// process: without it the app would take this for the Hireling (no glide)
/// while the engine skipped every one of the Hireling's checks.
pub(crate) fn told(answer: &Value) {
    // A reflex's thread is the Hireling's already, and the flag is the
    // whole process's: in the app's process it would make every other
    // use of the engine there the Hireling's too.
    if answer["hireling"] == true && !REFLEX.get() {
        TOLD.store(true, Ordering::Release);
    }
}

/// Takes the app's answer to an operate action: the yes is when this
/// action's input may begin, and a touch from then on stops it. The app
/// says when it decided (`at`), which closes the gap of the answer's way
/// here as well.
pub(super) fn heard(answer: &Value) {
    told(answer);
    if answer["allowed"] == true {
        let at = answer["at"].as_u64().unwrap_or_else(clock);
        GO_AHEAD.store(at, Ordering::Release);
        REFUSED.set(None);
        // The helper's hooks count from when it had the yes. Hooks that
        // would not go in leave their beat out, and every send refuses.
        if hooks::is_helper() && hireling() {
            RECEIVED.store(clock(), Ordering::Release);
            hooks::watch();
        }
    }
}

/// Whether `send` may go on, asked right before every `SendInput`. Always
/// for any session but the Hireling's.
pub(super) fn may_send() -> bool {
    may(true)
}

/// Whether an action may go on now: one the human's touch holds back as
/// `input` is held (a send, a value set), or one it does not.
fn may(input: bool) -> bool {
    if let Some(why) = uac_up() {
        mark_here("input.refused", None, "uac");
        REFUSED.set(Some(why));
        return false;
    }
    if !hireling() {
        return true;
    }
    let mut verdict = check(input);
    // The app may have started again since its memory was found, with
    // memory of its own.
    if verdict == Err(Refusal::DeadHook) && open().is_some() {
        verdict = check(input);
    }
    let why = match verdict {
        Ok(()) => match elevated_in_front() {
            None => return true,
            Some(why) => why,
        },
        Err(r) => refused(r),
    };
    REFUSED.set(Some(why));
    false
}

/// Why the human stopped the Hireling since the app's last yes, if they
/// touched the mouse or keyboard, pressed Esc twice or the talk chord: for
/// `takeover_do` to drop the rest of a script between actions, before the
/// next is even asked about. None for any other session, and when the
/// memory can not be read (then `send` refuses anyway).
pub(super) fn stopped() -> Option<&'static str> {
    if !hireling() {
        return None;
    }
    let f = read()?;
    stops::stopped_since(&f, GO_AHEAD.load(Ordering::Acquire)).map(Refusal::says)
}

fn check(input: bool) -> Result<(), Refusal> {
    let go_ahead = GO_AHEAD.load(Ordering::Acquire);
    if hooks::is_helper() {
        let received = RECEIVED.load(Ordering::Acquire);
        let (own, app) = (hooks::own(), read());
        return match input {
            true => stops::helper_may_send(&own, app, go_ahead, received, clock()),
            false => stops::helper_may_act(&own, app, go_ahead, received, clock()),
        };
    }
    let verdict = stops::may_send(read(), go_ahead, clock());
    if input {
        return verdict;
    }
    if verdict == Err(Refusal::Touched) {
        // Counted, so how often the human worked on through an action
        // can be told from the trace.
        mark_here("input.spared", None, "touched");
    }
    stops::without_input(verdict)
}

/// Why no input may be sent while Windows asks for administrator rights,
/// for any session: on the secure desktop the input desktop is Windows'
/// own, and with that turned off its question is a window of
/// `consent.exe` in front. That question is the human's alone, so it is
/// never clicked or typed in, and the session is told to say so.
fn uac_up() -> Option<&'static str> {
    let mine = unsafe { GetThreadDesktop(GetCurrentThreadId()) }
        .ok()
        .and_then(desktop_name);
    let input = unsafe { OpenInputDesktop(DESKTOP_CONTROL_FLAGS(0), false, DESKTOP_READOBJECTS) }
        .ok()
        .and_then(|d| {
            let name = desktop_name(d);
            let _ = unsafe { CloseDesktop(d) };
            name
        });
    if !stops::input_desktop_ours(input.as_deref(), mine.as_deref()) {
        return Some(stops::UAC_PROMPT);
    }
    let (id, pid) = foreground()?;
    let mut buf = [0u16; 128];
    let n = unsafe { GetClassNameW(super::hwnd(id), &mut buf) };
    let class = String::from_utf16_lossy(&buf[..n.max(0) as usize]);
    let (_, path) = super::exe_of(pid);
    stops::consent_window(&class, &path).then_some(stops::UAC_PROMPT)
}

/// A desktop's name, as Windows keeps it.
fn desktop_name(d: HDESK) -> Option<String> {
    let mut buf = [0u16; 64];
    let mut needed = 0u32;
    unsafe {
        GetUserObjectInformationW(
            HANDLE(d.0),
            UOI_NAME,
            Some(buf.as_mut_ptr().cast()),
            (buf.len() * 2) as u32,
            Some(&mut needed),
        )
        .ok()?;
    }
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    Some(String::from_utf16_lossy(&buf[..end]))
}

/// Now on the stops' clock, the one the app stamps the memory with:
/// `QueryPerformanceCounter`, one counter for the whole machine that
/// never goes back, where the wall clock does when Windows sets it.
pub(crate) fn clock() -> u64 {
    static PER_SECOND: OnceLock<i64> = OnceLock::new();
    let per_second = *PER_SECOND.get_or_init(|| {
        let mut f = 0;
        let _ = unsafe { QueryPerformanceFrequency(&mut f) };
        f
    });
    let mut ticks = 0;
    let _ = unsafe { QueryPerformanceCounter(&mut ticks) };
    stops::ticks_us(ticks, per_second)
}

fn refused(r: Refusal) -> &'static str {
    mark_here("input.refused", None, r.word());
    r.says()
}

/// Puts the pointer back after a click. For the Hireling a `SendInput`
/// move, which the app's hook surely sees as sent, where whether it sees
/// a `SetCursorPos` as sent is not leaned on. It goes through `send`, so
/// after a touch the pointer is left where the human has it.
pub(super) fn put_back(x: i32, y: i32, desk: [i32; 4]) {
    if !hireling() {
        let _ = unsafe { SetCursorPos(x, y) };
        return;
    }
    let (ax, ay) = absolute(x, y, desk);
    let at = MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK | MOUSEEVENTF_MOVE;
    send(&[mouse(ax, ay, at)]);
}

/// The result of an action, with a refusal of its input said plainly: a
/// failed send otherwise reads as Windows having blocked it.
pub(super) fn explain<T>(result: Result<T, String>) -> Result<T, String> {
    let why = REFUSED.take();
    match (result, why) {
        (Err(no), Some(why)) if no.contains(BLOCKED) => Err(no.replace(BLOCKED, why)),
        (Err(no), Some(why)) => Err(format!("{no} ({why})")),
        (result, _) => result,
    }
}

/// What a Hireling session hears of a window whose program runs above it,
/// unless the human turned on `hireling_elevated`. A hook in a process
/// that is not elevated most likely sees no input while an elevated window
/// is in front, so there the app's touch and double Esc may both be
/// blind; the elevated helper's own hooks are what stop the Hireling
/// there, and they are used only once the human has tried them and turned
/// the setting on. The app refuses the same by its own copy of it.
pub(super) fn refuse_walled(walled: Option<&str>) -> Option<String> {
    let why = walled.filter(|_| hireling() && !elevated_allowed())?;
    // Short and plain: the talker says it aloud as it is.
    Some(format!(
        "That program runs as administrator (or Windows will not say how it runs), which the \
         Hireling does not work in unless the human turns on \"Work in programs running as \
         administrator\" in Settings, Hireling. Nothing was read or sent ({why})."
    ))
}

/// Whether the `hireling_elevated` setting is on in the app's state file,
/// read again at most every two seconds. The file is the user's to write,
/// so this is no wall: it only spares the call a trip, and the app's own
/// copy and the helper's hooks decide.
fn elevated_allowed() -> bool {
    static READ: Mutex<Option<(std::time::Instant, bool)>> = Mutex::new(None);
    let Ok(mut read) = READ.lock() else {
        return false;
    };
    if let Some((at, on)) = *read {
        if at.elapsed() < std::time::Duration::from_secs(2) {
            return on;
        }
    }
    let on = horadric_hooks::state_dir()
        .and_then(|dir| std::fs::read(dir.join("state.json")).ok())
        .is_some_and(|state| stops::elevated_on(&state));
    *read = Some((std::time::Instant::now(), on));
    on
}

/// Why nothing may be sent while the window in front runs as
/// administrator, for the same reason as [`refuse_walled`]. In the
/// elevated helper such a window is no higher than the helper, so this
/// never refuses there: its own hooks hear the human.
fn elevated_in_front() -> Option<&'static str> {
    static ME: OnceLock<Integrity> = OnceLock::new();
    let (_, pid) = foreground()?;
    let me = *ME.get_or_init(|| integrity(None));
    if reach(me, integrity(Some(pid))) == Reach::Open {
        return None;
    }
    mark_here("input.refused", None, "elevated_front");
    Some(
        "a program that runs as administrator is in front, where the Hireling can not tell the \
         human's touch from its own input, so nothing was sent",
    )
}

/// The memory's words as they are now, None when the app has none.
fn read() -> Option<Flag> {
    let mut view = VIEW.lock().ok()?;
    if view.is_none() {
        *view = map();
    }
    let at = view.as_ref()?.at as *const AtomicU64;
    let mut w = [0u64; WORDS];
    for (i, word) in w.iter_mut().enumerate() {
        // The view is at least WORDS words, page aligned, and stays mapped
        // while the lock is held; the app writes each word whole.
        *word = unsafe { (*at.add(i)).load(Ordering::Acquire) };
    }
    Some(Flag::from_words(w))
}

/// The app's memory, mapped read only.
struct View {
    mapping: isize,
    at: usize,
}

impl Drop for View {
    fn drop(&mut self) {
        unsafe {
            let _ = UnmapViewOfFile(MEMORY_MAPPED_VIEW_ADDRESS {
                Value: self.at as *mut _,
            });
            let _ = CloseHandle(HANDLE(self.mapping as *mut _));
        }
    }
}

static VIEW: Mutex<Option<View>> = Mutex::new(None);

/// Opens the app's memory afresh, in place of what was open. Some when it
/// was there to open.
fn open() -> Option<()> {
    let fresh = map()?;
    *VIEW.lock().ok()? = Some(fresh);
    Some(())
}

/// Maps the app's memory, read only.
fn map() -> Option<View> {
    let name = HSTRING::from(stops::flag_name(horadric_hooks::dev() || hooks::dev()));
    unsafe {
        let mapping = OpenFileMappingW(FILE_MAP_READ.0, false, &name).ok()?;
        let at = MapViewOfFile(mapping, FILE_MAP_READ, 0, 0, stops::SIZE).Value;
        if at.is_null() {
            let _ = CloseHandle(mapping);
            return None;
        }
        Some(View {
            mapping: mapping.0 as isize,
            at: at as usize,
        })
    }
}
