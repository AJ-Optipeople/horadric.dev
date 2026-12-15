//! The engine's half of the Hireling's stops (docs/plan/skydive.md, step
//! 3): a look at the human's touch right before every `SendInput`, and no
//! programs that run as administrator.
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
//! keeps its glide, which the held Esc stops.

use std::cell::Cell;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

use horadric_core::hireling_stops::{self as stops, Flag, Refusal, WORDS};
use horadric_core::hireling_trace::{self as trace, mark_here};
use serde_json::Value;
use windows::core::HSTRING;
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::Memory::{
    MapViewOfFile, OpenFileMappingW, UnmapViewOfFile, FILE_MAP_READ, MEMORY_MAPPED_VIEW_ADDRESS,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_MOVE, MOUSEEVENTF_VIRTUALDESK,
};
use windows::Win32::UI::WindowsAndMessaging::SetCursorPos;

use super::{absolute, foreground, integrity, mouse, reach, send, Integrity, Reach, BLOCKED};

/// The app said this session is the Hireling's, in an answer to
/// `desktop.allow`. Kept for the process, since a session never stops
/// being one.
static TOLD: AtomicBool = AtomicBool::new(false);

/// When the app said yes to the action under way, on the trace's clock.
static GO_AHEAD: AtomicU64 = AtomicU64::new(0);

thread_local! {
    /// Why the last send of this action was refused, for its result. On
    /// the thread that sends, which is the one that reports.
    static REFUSED: Cell<Option<&'static str>> = const { Cell::new(None) };
}

/// Whether this is the Hireling's session: `HORADRIC_HIRELING=1` in this
/// process, or the app's word.
pub(super) fn hireling() -> bool {
    static ENV: OnceLock<bool> = OnceLock::new();
    *ENV.get_or_init(|| stops::is_hireling(std::env::var(stops::HIRELING_ENV).ok().as_deref()))
        || TOLD.load(Ordering::Acquire)
}

/// Takes the app's answer to an operate action: the yes is when this
/// action's input may begin, and a touch from then on stops it. The app
/// may say when it decided (`at`), which closes the gap of the answer's
/// way here as well.
pub(super) fn heard(answer: &Value) {
    if answer["hireling"] == true {
        TOLD.store(true, Ordering::Release);
    }
    if answer["allowed"] == true {
        let at = answer["at"].as_u64().unwrap_or_else(trace::now);
        GO_AHEAD.store(at, Ordering::Release);
        REFUSED.set(None);
    }
}

/// Whether `send` may go on, asked right before every `SendInput`. Always
/// for any session but the Hireling's.
pub(super) fn may_send() -> bool {
    if !hireling() {
        return true;
    }
    let mut verdict = check();
    // The app may have started again since its memory was found, with
    // memory of its own.
    if verdict == Err(Refusal::DeadHook) && open().is_some() {
        verdict = check();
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
    let go_ahead = GO_AHEAD.load(Ordering::Acquire);
    match stops::may_send(Some(f), go_ahead, f.beat) {
        Err(r @ (Refusal::Touched | Refusal::Stopped)) => Some(r.says()),
        _ => None,
    }
}

fn check() -> Result<(), Refusal> {
    stops::may_send(read(), GO_AHEAD.load(Ordering::Acquire), trace::now())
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

/// What a Hireling session hears of a window whose program runs above it.
/// The elevated helper installs no hook of its own, and a hook in a
/// process that is not elevated most likely sees no input while an
/// elevated window is in front, so there the touch and the double Esc may
/// both be blind. The Hireling neither looks nor operates there.
pub(super) fn refuse_walled(walled: Option<&str>) -> Option<String> {
    let why = walled.filter(|_| hireling())?;
    Some(format!(
        "The Hireling does not work in programs that run as administrator, nor in ones Windows \
         will not say how they run: there it could not tell the human's touch or Esc from its \
         own input, so nothing was read or sent ({why}). An ordinary Horadric session can work \
         there, with the glide."
    ))
}

/// Why nothing may be sent while the window in front runs as
/// administrator, for the same reason as [`refuse_walled`].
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
    let name = HSTRING::from(stops::flag_name(horadric_hooks::dev()));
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
