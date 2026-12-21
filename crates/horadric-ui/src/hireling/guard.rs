//! The app's side of the Hireling's safety rules (docs/plan/skydive.md,
//! step 1 and Control and safety): no programs that run as
//! administrator, look and operate both, nor any call while one is in
//! front, and nothing while the human has it stopped. No Bypass is the
//! plate's own rule (`ghost::bypass_covers_for`), and the Hireling needs
//! none: it is asked nothing by default.
//!
//! The elevated rule holds unless the human turned on `hireling_elevated`:
//! a hook in a process that is not elevated most likely sees no input
//! while an elevated window is in front, so the app's touch and double Esc
//! could both be blind there. The elevated helper has hooks of its own for
//! that (`takeover_helper/hooks.rs`), which the human tries before the
//! setting goes on.

use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;

use super::super::App;

/// Why a call in a program that runs as administrator is refused, for the
/// talker to say in a few words.
const ELEVATED: &str = "That program runs as administrator, which the Hireling does not \
    work in. Nothing was done.";

/// Why a takeover call is refused while such a program is in front. Only
/// the user's own desktop is off: the talker still does the rest.
const ELEVATED_FRONT: &str = "An administrator program is in front of the user's desktop, so \
    the Hireling can not act on that desktop now. Nothing was done there. Sessions, quests, web \
    search, the agent's desk and the browser still work, so do the task with those if you can.";

/// Why a call is refused while the human has the Hireling stopped.
const PAUSED: &str = "The human stopped the Hireling, with the mouse, the keys or the talk \
    chord. Nothing was done. Do nothing more until they speak again; say in one sentence where \
    you stopped.";

/// Why a takeover call is refused while the PC is locked: the human talks
/// with the Hireling from a phone (decided 2026-12-20).
pub(super) const LOCKED: &str = "The PC is locked, so the Hireling can not use the user's own \
    desktop now. Everything else still works: sessions, quests, web search, the agent's desk \
    and the browser. Do the task with those if you can, and tell the user in one sentence only \
    if it truly needs their own desktop.";

/// Why the Hireling's takeover calls are refused now, when a program
/// that runs as administrator is in front.
pub(super) fn front_refused() -> Option<&'static str> {
    if crate::hireling_touch::elevated_saved() {
        return None;
    }
    // SAFETY: plain call.
    let hwnd = unsafe { GetForegroundWindow() };
    if hwnd.is_invalid() {
        return None;
    }
    super::super::takeover::above_me(hwnd.0 as isize).then_some(ELEVATED_FRONT)
}

impl App {
    /// Why a takeover call of session `id`, about a program that runs as
    /// administrator when `elevated`, is refused for being the
    /// Hireling's. None for every other session.
    pub(crate) fn hireling_refuses(&self, id: &str, elevated: bool) -> Option<&'static str> {
        if !self.hireling_owns(id) {
            return None;
        }
        if elevated && !crate::hireling_touch::elevated_saved() {
            return Some(ELEVATED);
        }
        if super::paused() {
            return Some(PAUSED);
        }
        if self.away.locked() {
            return Some(LOCKED);
        }
        front_refused()
    }

    /// The PC locked: the orb's microphone hears nothing until it is
    /// unlocked. The grants stay: the next command is the human's yes
    /// again, so ending them would only cost a lookup.
    pub(crate) fn hireling_locked(&mut self) {
        crate::dictate::open::set_locked(true);
    }
}
