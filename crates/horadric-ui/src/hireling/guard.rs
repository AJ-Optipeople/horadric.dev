//! The app's side of the Hireling's safety rules (docs/plan/skydive.md,
//! step 1 and Control and safety): no programs that run as
//! administrator, look and operate both, nor any call while one is in
//! front; and grants that end. No Bypass is the plate's own rule
//! (`ghost::bypass_covers_for`).
//!
//! The elevated rule holds until the elevated helper has a stop of its
//! own: a hook in a process that is not elevated most likely sees no
//! input while an elevated window is in front, so the touch and the
//! double Esc could both be blind there.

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

/// Said on the orb when the grants end on their own.
const GRANTS_ENDED: &str = "I need your yes again before I use a program: it has been quiet a while.";

/// Why the Hireling does nothing now, when a program that runs as
/// administrator is in front.
pub(super) fn front_refused() -> Option<&'static str> {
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
        if elevated {
            return Some(ELEVATED);
        }
        front_refused()
    }

    /// Ends the talker's grants after [`talk::GRANTS_IDLE_SECS`] with no
    /// command.
    pub(crate) fn hireling_grants_tend(&mut self) {
        let Some(id) = with(|s| s.talker.clone()) else {
            return;
        };
        let idle = with(|s| s.last_command.map_or(u64::MAX, |t| t.elapsed().as_secs()));
        if talk::grants_end(idle, false) && self.takeover.drop_grants(&id) > 0 {
            crate::orb::set_line(GRANTS_ENDED);
        }
    }

    /// The PC locked: every grant of the Hireling's ends.
    pub(crate) fn hireling_locked(&mut self) {
        let ids: Vec<String> = (self.folios.keys())
            .filter(|id| self.hireling_owns(id))
            .cloned()
            .collect();
        for id in ids {
            self.takeover.drop_grants(&id);
        }
    }

    /// The programs the talker may look at or operate, by name, for the
    /// orb to list.
    pub(crate) fn hireling_grants(&self) -> Vec<String> {
        with(|s| s.talker.clone())
            .map(|id| self.takeover.granted_to(&id))
            .unwrap_or_default()
    }

    /// Drops the talker's grants, as the orb offers. How many went.
    pub(crate) fn hireling_drop_grants(&mut self) -> usize {
        match with(|s| s.talker.clone()) {
            Some(id) => self.takeover.drop_grants(&id),
            None => 0,
        }
    }
}
