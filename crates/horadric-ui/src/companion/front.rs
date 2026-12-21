//! The window in front, as the Hireling's next sentence carries it
//! (docs/plan/skydive.md, step 8): what can be acted on in it, as a diff
//! of what the talker last saw there, so "click Reply" is one call and no
//! snapshot.
//!
//! The read is the engine's own (`takeover/ride.rs` in the `horadric`
//! crate, which hands it in with [`set_reader`] when the app starts), so
//! its refs are the ones the engine acts by: both make them from the
//! element's runtime id (`tree_diff::ref_of`), with no table between the
//! two processes.
//!
//! The read is on demand, once per sentence, and nothing stays connected
//! between sentences. A UI Automation client that stays connected switches
//! on the accessibility mode of Edge, Chrome and every Electron program,
//! which is known to slow them (docs/plan/companion.md, step 0), so none
//! is kept here.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{mpsc, OnceLock};
use std::thread;
use std::time::Duration;

use horadric_core::hireling_trace::mark_here;
use horadric_core::takeover_programs::is_horadric;
use horadric_core::tree_diff::{self, Item, Layer, Seen};
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
use windows::Win32::UI::WindowsAndMessaging::{
    GetAncestor, GetClassNameW, GetForegroundWindow, GetWindow, GetWindowLongW, IsWindowVisible,
    GA_ROOT, GWL_EXSTYLE, GW_HWNDNEXT, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
};

use super::{never, watch};

/// The companion's fence for screen text, for the engine to put over the
/// screen text in its tool results: one text for both, so they can not
/// drift.
pub const FRAMING: &str = super::takeover::FRAMING;

/// What reads a window's actionable elements, by its handle.
pub type Reader = fn(isize) -> Result<Vec<Item>, String>;

static READER: OnceLock<Reader> = OnceLock::new();

/// How long a sentence waits for the read. A program that does not
/// answer in this costs the sentence its screen, not its speed.
const WAIT: Duration = Duration::from_millis(1_500);

/// Reads still running past [`WAIT`]; past this many no more are started,
/// so a hung program does not gather threads sentence after sentence.
static STUCK: AtomicUsize = AtomicUsize::new(0);
const STUCK_MOST: usize = 2;

/// The most lines a diff holds, and the most bytes of what is told,
/// before the window is told whole and cut.
const MOST_LINES: usize = 40;
const MOST_BYTES: usize = 6_000;

/// Hands in the engine's read. Called once, when the app starts.
pub fn set_reader(read: Reader) {
    let _ = READER.set(read);
}

/// Whether the companion never reads window `hwnd`: a password manager, a
/// private browser window, one the human listed, or a packaged app not
/// known yet (which might be one of those). Horadric's own windows are
/// read like any other's.
pub fn never_read(hwnd: isize) -> bool {
    let h = HWND(hwnd as *mut _);
    let (_, program) = watch::program_of(h);
    let title = watch::title_of(h);
    watch::unresolved(&program) || never::never(&program, &title)
}

/// The most windows looked at under the one in front for the human's.
const UNDER_MOST: usize = 64;

/// The window the human was using: the one in front, or, when Horadric's
/// orb, a question or a plate took the front, the first window under it
/// that is not one of those nor floating (`tree_diff::human_window`). The
/// sentence is about what the human was looking at, never the orb, and a
/// reflex acts in the same window, so the two never differ.
pub(crate) fn human_front() -> Option<HWND> {
    // SAFETY: plain calls on window handles, which may die meanwhile and
    // then only answer nothing.
    unsafe {
        let h = GetForegroundWindow();
        if h.is_invalid() {
            return None;
        }
        let root = GetAncestor(h, GA_ROOT);
        let front = if root.is_invalid() { h } else { root };
        // The usual case, decided on the window in front alone: the walk
        // below reads every window's program, which a reflex on the
        // drawing thread should not wait for.
        let mut buf = [0u16; 128];
        let n = GetClassNameW(front, &mut buf);
        let class = String::from_utf16_lossy(&buf[..n.max(0) as usize]);
        if !tree_diff::HORADRIC_POPUPS.contains(&class.as_str()) {
            return Some(front);
        }
        let mut hs = vec![front];
        let mut at = front;
        while hs.len() < UNDER_MOST {
            match GetWindow(at, GW_HWNDNEXT) {
                Ok(next) if !next.is_invalid() => at = next,
                _ => break,
            }
            let mut cloaked = 0u32;
            let _ = DwmGetWindowAttribute(at, DWMWA_CLOAKED, &mut cloaked as *mut u32 as *mut _, 4);
            if IsWindowVisible(at).as_bool() && cloaked == 0 {
                hs.push(at);
            }
        }
        let seen: Vec<(String, bool, u32)> = hs
            .iter()
            .map(|&h| {
                let mut buf = [0u16; 128];
                let n = GetClassNameW(h, &mut buf);
                let class = String::from_utf16_lossy(&buf[..n.max(0) as usize]);
                let (_, program) = watch::program_of(h);
                let ex = GetWindowLongW(h, GWL_EXSTYLE) as u32;
                (class, is_horadric(&program), ex)
            })
            .collect();
        let layers: Vec<Layer> = seen
            .iter()
            .map(|(class, horadric, ex)| Layer {
                class,
                horadric: *horadric,
                topmost: ex & WS_EX_TOPMOST.0 != 0,
                tool: ex & WS_EX_TOOLWINDOW.0 != 0,
            })
            .collect();
        tree_diff::human_window(&layers).map(|i| hs[i])
    }
}

/// The state of the window the human was using ([`human_front`]) for the
/// Hireling's next sentence, fenced, to go after the human's words. `seen` is what this talker was told of
/// each window before; keep one per talker session and pass it each time.
/// `may_read` says whether the session may look at a program, by its
/// process id and file name (its grants). None when there is nothing to
/// tell: no window, one not granted, no reader, or a read that did not
/// come in time. The list of what the companion never watches does not
/// count here (decided 2026-12-21): the Hireling sees what the human sees.
/// Only a password manager is not told unasked with every sentence, so no
/// saved password goes along with words about something else; the Hireling
/// can still look at one and act in it when that is the task.
pub fn front_state(seen: &mut Seen, may_read: impl Fn(u32, &str) -> bool) -> Option<String> {
    let h = human_front()?;
    let id = h.0 as isize;
    let (pid, program) = watch::program_of(h);
    if never::keeps_passwords(&program) {
        return None;
    }
    if !may_read(pid, &program) {
        return None;
    }
    let read = *READER.get()?;
    if STUCK.load(Ordering::Acquire) >= STUCK_MOST {
        return None;
    }
    mark_here("ride.front.start", None, "");
    let (tx, rx) = mpsc::channel();
    STUCK.fetch_add(1, Ordering::AcqRel);
    let spawned = thread::Builder::new()
        .name("hireling-front".into())
        .spawn(move || {
            let _ = tx.send(read(id));
            STUCK.fetch_sub(1, Ordering::AcqRel);
        });
    if spawned.is_err() {
        STUCK.fetch_sub(1, Ordering::AcqRel);
        return None;
    }
    let items = match rx.recv_timeout(WAIT) {
        Ok(Ok(items)) => items,
        _ => {
            mark_here("ride.front.end", None, "not read");
            return None;
        }
    };
    let n = items.len();
    let (told, lines) = tree_diff::tell(seen, id, items, MOST_LINES, MOST_BYTES);
    let title = watch::title_of(h);
    let out =
        format!("{FRAMING}\n\nThe window the human is in: {title:?} id={id} ({program}). {told}");
    mark_here(
        "ride.front.end",
        Some(out.len() as u64),
        &format!("bytes, {n} elements, {lines} lines"),
    );
    Some(out)
}
