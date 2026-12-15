//! The app's side of the Hireling's safety rules (docs/plan/skydive.md,
//! step 1 and Control and safety): no programs that run as
//! administrator, look and operate both, nor any call while one is in
//! front; and grants that end. No Bypass is the plate's own rule
//! (`ghost::bypass_covers_for`).
//!
//! The elevated rule holds unless the human turned on `hireling_elevated`:
//! a hook in a process that is not elevated most likely sees no input
//! while an elevated window is in front, so the app's touch and double Esc
//! could both be blind there. The elevated helper has hooks of its own for
//! that (`takeover_helper/hooks.rs`), which the human tries before the
//! setting goes on.

use std::time::Instant;

use horadric_core::hireling_talk as talk;
use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;

use super::super::App;
use super::with;

/// Why a call in a program that runs as administrator is refused.
const ELEVATED: &str = "The Hireling does not work in programs that run as administrator: \
    its stops may not reach them. An ordinary session can, with the glide.";

/// Why nothing is done while such a program is in front.
const ELEVATED_FRONT: &str = "A program that runs as administrator is in front, and the \
    Hireling does not act while one is. An ordinary session can, with the glide.";

/// Why a call is refused while the human has the Hireling stopped.
const PAUSED: &str = "The human stopped the Hireling, with the mouse, the keys or the talk \
    chord. Nothing was done. Do nothing more until they speak again; say in one sentence where \
    you stopped.";

/// Said on the orb when the grants end on their own.
const GRANTS_ENDED: &str = "I need your yes again before I use a program: it has been quiet a while.";

/// Why the Hireling does nothing now, when a program that runs as
/// administrator is in front.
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
    /// Hireling's. None for every other session. Ends the talker's
    /// grants first when their time is up, so a call after a long quiet
    /// asks again.
    pub(crate) fn hireling_refuses(&mut self, id: &str, elevated: bool) -> Option<&'static str> {
        if !self.hireling_owns(id) {
            return None;
        }
        self.hireling_grants_tend();
        if elevated && !crate::hireling_touch::elevated_saved() {
            return Some(ELEVATED);
        }
        if super::paused() {
            return Some(PAUSED);
        }
        front_refused()
    }

    /// Ends the talker's grants after [`talk::GRANTS_IDLE_SECS`] with no
    /// command. A command still being worked on, by the talker or by the
    /// doer it was handed to, counts as one: the doer borrows the talker's
    /// grants live, and a long task must not lose them half way.
    pub(crate) fn hireling_grants_tend(&mut self) {
        let Some(id) = with(|s| s.talker.clone()) else {
            return;
        };
        let working = with(|s| s.turn_out) || self.hireling_doer_acting().is_some();
        if working {
            with(|s| s.last_command = Some(Instant::now()));
            return;
        }
        let idle = with(|s| s.last_command.map_or(u64::MAX, |t| t.elapsed().as_secs()));
        if !talk::grants_end(idle, false) {
            return;
        }
        // The doer's own grants too: it stays up after its task, and the
        // human may talk to it on the stage.
        let mut dropped = self.takeover.drop_grants(&id);
        for other in self.hireling_sessions() {
            dropped += self.takeover.drop_grants(&other);
        }
        if dropped > 0 {
            crate::orb::set_line(GRANTS_ENDED);
        }
    }

    /// The PC locked: every grant of the Hireling's ends, and the orb's
    /// microphone hears nothing until it is unlocked.
    pub(crate) fn hireling_locked(&mut self) {
        crate::dictate::open::set_locked(true);
        for id in self.hireling_sessions() {
            self.takeover.drop_grants(&id);
        }
    }

    /// The Hireling's sessions the app runs: the talker and the doer.
    fn hireling_sessions(&self) -> Vec<String> {
        (self.folios.keys())
            .filter(|id| self.hireling_owns(id))
            .cloned()
            .collect()
    }
}
