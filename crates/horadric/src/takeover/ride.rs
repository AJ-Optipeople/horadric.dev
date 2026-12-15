//! The screen rides along (docs/plan/skydive.md, step 8): for the
//! Hireling, every action's answer carries what changed in the window in
//! front, so the model need not call `takeover_snapshot` before its next
//! click. The engine's other sessions are not changed by any of this.
//!
//! How it holds together:
//!
//! - **Refs are stable.** A ref is made from the element's UI Automation
//!   runtime id (`tree_diff::ref_of`), so the same element has the same ref
//!   in every read of its window, here and in the app. An action by a ref
//!   no read of the window has any more is refused with what to do
//!   instead, never aimed at a look-alike (`Takeover::by_ref`).
//! - **A diff, not the tree.** What the session was told of each window is
//!   kept (`Snap::seen`), and after an action only the actionable elements
//!   added, removed or changed are told, with where the keyboard went.
//!   Past [`RIDE_LINES`] lines or [`RIDE_BYTES`] bytes, or when most of the
//!   window changed, the window is told whole instead, lean and cut.
//! - **Read after the program is quiet.** This runs after the tool's own
//!   answer, which for the Hireling has waited for the watched program to
//!   go quiet (`after_action`).
//! - **Only where the session may look.** The window in front must be of
//!   a program the app let this session into, and not one the companion
//!   never reads (`companion::front::never_read`: password managers,
//!   private windows, the human's own list). One that is not is not read
//!   at all, and not even its title is told.
//! - **On demand only.** Nothing stays connected to a program between
//!   actions. A UI Automation client that stays connected switches on the
//!   accessibility mode of Edge, Chrome and every Electron program (the
//!   new Outlook among them), which is known to slow them
//!   (docs/plan/companion.md, step 0). So a browser is read once after
//!   each action, as `takeover_snapshot` reads it, and no more.
//!
//! # For the Hireling's session worker
//!
//! Each new sentence gets the front window's state from the app side, in
//! one call: `horadric_ui::companion::front::front_state(&mut seen,
//! may_read)`. It returns the text to put after the human's words inside
//! the fence (it starts with the companion's `FRAMING`), or None when
//! there is nothing to tell. Keep one `tree_diff::Seen` per talker session
//! and pass it every time, so a sentence carries a diff of what that
//! talker saw before; start a fresh one with a fresh session. `may_read`
//! is the session's grant check, by process id and program file name.
//! The read itself is this file's [`read_items`], handed to the app by
//! [`register`] when it starts.

use horadric_core::hireling_trace::mark_here;
use horadric_core::tree_diff::{self, Item};
use serde_json::Value;

use super::{info, items_of, out_of_reach, text, Takeover, Window};

/// The most bytes a lean `takeover_snapshot` holds for the Hireling: about
/// two thousand tokens, where a whole tree is up to seventeen thousand.
pub const LEAN_TEXT: usize = 8_000;

/// The most lines of a diff that rides along before the window is told
/// whole instead.
pub const RIDE_LINES: usize = 40;

/// The most bytes of what rides along.
pub const RIDE_BYTES: usize = 6_000;

/// Whether this server serves the Hireling, which the app says when it
/// starts the session, read as the stops read it.
pub fn is_hireling() -> bool {
    use horadric_core::hireling_stops::{is_hireling, HIRELING_ENV};
    static IS: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *IS.get_or_init(|| is_hireling(std::env::var(HIRELING_ENV).ok().as_deref()))
}

/// Whether the tool `name` acts on the screen, so its answer carries
/// what the action changed.
fn acts(name: &str) -> bool {
    let verb = name.split_once('_').map_or(name, |(_, verb)| verb);
    matches!(verb, "click" | "type" | "press" | "do")
}

/// The window in front, as a top level window.
fn front() -> Option<Window> {
    use windows::Win32::UI::WindowsAndMessaging::{GetAncestor, GetForegroundWindow, GA_ROOT};
    // SAFETY: plain calls.
    let h = unsafe { GetForegroundWindow() };
    if h.is_invalid() {
        return None;
    }
    let root = unsafe { GetAncestor(h, GA_ROOT) };
    let h = if root.is_invalid() { h } else { root };
    Some(info(h.0 as isize))
}

/// Reads window `hwnd`'s actionable elements with a takeover of its own,
/// for the app's sentence path ([`register`]). Nothing of it is kept, and
/// its COM is set up on whichever thread calls.
pub fn read_items(hwnd: isize) -> Result<Vec<Item>, String> {
    let w = info(hwnd);
    let mut t = Takeover::default();
    let read = t.read_tree(&w)?;
    Ok(items_of(&read.nodes, &read.refs))
}

/// Hands [`read_items`] to the app, so a sentence's front window is read
/// as the engine reads it and its refs are the engine's.
pub fn register() {
    horadric_ui::companion::front::set_reader(read_items);
}

impl Takeover {
    /// Adds to `out`, the answer of tool `name`, what changed in the
    /// window in front, when this is the Hireling and the tool acted.
    pub fn ride_along(&mut self, name: &str, out: &mut Vec<Value>) {
        if !is_hireling() || self.part || !acts(name) {
            return;
        }
        if let Some(told) = self.front_told() {
            out.push(text(told));
        }
    }

    /// What the session is told of the window in front now, fenced as
    /// seen, or a line saying why it is not read.
    fn front_told(&mut self) -> Option<String> {
        let w = front()?;
        // Not even its title: a window never read leaves nothing.
        if horadric_ui::companion::front::never_read(w.hwnd) {
            self.snap.seen.forget(w.hwnd);
            return Some("The window in front now is one Horadric never reads.".into());
        }
        if !self.granted.contains_key(&w.pid) {
            return Some(
                "The window in front now is of a program this session was not let into, so it \
                 is not read; takeover_windows names it."
                    .into(),
            );
        }
        if out_of_reach(&w, false).is_some() {
            return Some(
                "The window in front now runs as administrator, so it is not read.".into(),
            );
        }
        mark_here("ride.start", None, "");
        let read = match self.read_kept(&w) {
            Ok(read) => read,
            Err(why) => {
                mark_here("ride.end", None, "not read");
                return Some(format!("The window in front now could not be read: {why}."));
            }
        };
        let (nodes, refs, _, _) = read;
        let items = items_of(&nodes, &refs);
        let n = items.len();
        let (told, lines) =
            tree_diff::tell(&mut self.snap.seen, w.hwnd, items, RIDE_LINES, RIDE_BYTES);
        let out = format!(
            "{}\n\nThe window in front now: {:?} id={}, {}. {told}",
            horadric_ui::companion::front::FRAMING,
            w.title,
            w.hwnd,
            w.exe
        );
        mark_here(
            "ride.end",
            Some(out.len() as u64),
            &format!("bytes, {n} elements, {lines} lines"),
        );
        Some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_actions_ride_along() {
        for name in ["takeover_click", "takeover_type", "takeover_press", "takeover_do"] {
            assert!(acts(name), "{name}");
        }
        for name in ["takeover_snapshot", "takeover_changes", "takeover_windows", "lore_recall"] {
            assert!(!acts(name), "{name}");
        }
        assert!(acts("desktop_click"));
    }
}
