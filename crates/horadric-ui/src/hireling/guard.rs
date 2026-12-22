//! What a desktop call of the Hireling's is still held to
//! (docs/plan/skydive.md, Control and safety). The Hireling is the human
//! at work, so no rule refuses it (decided by the human 2026-12-21). What
//! is left is the human's own word and plain facts:
//!
//! - The human stopped it: Esc twice, the talk chord, "stop". A touch of
//!   the mouse or keys is no stop, the engine only waits for their hand.
//! - The PC is locked, so there is no desktop to act on.
//! - The call is for a program that runs as administrator and the human
//!   has not turned on `hireling_elevated`: Windows takes input there only
//!   from the elevated helper, which that setting lets it use. Such a
//!   program in front of the one a call is for refuses nothing.

use super::super::App;

/// Why a call in a program that runs as administrator is refused, for the
/// talker to say in a few words.
const ELEVATED: &str = "That program runs as administrator, and Windows lets me work there only \
    when \"Work in programs running as administrator\" is on in Settings, Hireling. Nothing was \
    done. If the task can be done another way, do that; else tell the user about the setting.";

/// Why a call is refused while the human has the Hireling stopped.
pub(super) const PAUSED: &str =
    "The human stopped the Hireling, with Esc twice, the talk chord or a word. \
    Nothing was done. Do nothing more until they speak again; say in one sentence where you \
    stopped.";

/// Why a takeover call is refused while the PC is locked: the human talks
/// with the Hireling from a phone (decided 2026-12-20).
const LOCKED: &str = "The PC is locked, so the Hireling can not use the user's own \
    desktop now. Everything else still works: sessions, quests, web search, the agent's desk \
    and the browser. Do the task with those if you can, and tell the user in one sentence only \
    if it truly needs their own desktop.";

/// Why a takeover call of the Hireling's can not go now, None when it can.
/// What is in front of the user's desktop is not asked about: only the
/// program the call is for counts.
fn refusal(elevated: bool, allowed: bool, stopped: bool, locked: bool) -> Option<&'static str> {
    // The human's stop first: it says more than any other reason.
    if stopped {
        return Some(PAUSED);
    }
    if locked {
        return Some(LOCKED);
    }
    (elevated && !allowed).then_some(ELEVATED)
}

impl App {
    /// Why a takeover call of session `id`, about a program that runs as
    /// administrator when `elevated`, can not go when it is the
    /// Hireling's. None for every other session.
    pub(crate) fn hireling_refuses(&self, id: &str, elevated: bool) -> Option<&'static str> {
        if !self.hireling_owns(id) {
            return None;
        }
        refusal(
            elevated,
            crate::hireling_touch::elevated_saved(),
            super::paused(),
            self.away.locked(),
        )
    }

    /// The PC locked: the orb's microphone hears nothing until it is
    /// unlocked. The grants stay: the next command is the human's yes
    /// again, so ending them would only cost a lookup.
    pub(crate) fn hireling_locked(&mut self) {
        crate::dictate::open::set_locked(true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_stop_a_lock_and_the_program_itself_hold_a_call() {
        assert_eq!(refusal(false, false, false, false), None);
        assert_eq!(refusal(true, false, false, false), Some(ELEVATED));
        assert_eq!(refusal(true, true, false, false), None);
        assert_eq!(refusal(false, false, false, true), Some(LOCKED));
        assert_eq!(refusal(true, false, true, true), Some(PAUSED));
    }
}
