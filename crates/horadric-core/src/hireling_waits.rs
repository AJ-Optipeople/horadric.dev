//! How long a take over waits after an action, by the program and not by
//! the clock (docs/plan/skydive.md, step 5). Pure, so the rules are tested
//! without a program; `takeover.rs` and `takeover_watch.rs` in the binary
//! do the waiting.
//!
//! Every session but the Hireling still waits [`SETTLE`] after an action.
//! The Hireling waits until the program has said nothing for [`QUIET`],
//! at most [`QUIET_MOST`]. A slow dialog that comes after that is not in
//! the answer, but the watcher keeps it, so the next call tells it.

use std::time::Duration;

/// The fixed wait after an action, for every session but the Hireling,
/// before the keyboard is given back a second time.
pub const SETTLE: Duration = Duration::from_millis(400);

/// How long a program says nothing before it counts as quiet.
pub const QUIET: Duration = Duration::from_millis(100);

/// The longest wait for a program to go quiet. One that is still busy
/// then is answered anyway, and the answer says it was not waited for.
pub const QUIET_MOST: Duration = Duration::from_millis(600);

/// The longest a flush waits for the watcher to catch up, which it only
/// takes when the watcher is behind a flood of events or stuck.
pub const FLUSH_MOST: Duration = Duration::from_millis(600);

/// The wait for typed keys to reach a field whose value did not hold them
/// at once, before it is read again.
pub const KEYS_LAND: Duration = Duration::from_millis(120);

/// What a wait for quiet does next, `waited` into it and `still` since
/// the program last changed (or since the wait began, when it has not),
/// with `behind` the watcher having events it has not read yet. None when
/// the wait is over, else how long to wait for the next change.
pub fn quiet_next(waited: Duration, still: Duration, behind: bool) -> Option<Duration> {
    let left = QUIET_MOST.checked_sub(waited).filter(|d| !d.is_zero())?;
    // Unread events are a change not yet seen, so quiet can not be told.
    if behind {
        return Some(QUIET.min(left));
    }
    let quiet_in = QUIET.checked_sub(still).filter(|d| !d.is_zero())?;
    Some(quiet_in.min(left))
}

/// How a wait for quiet ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Quiet {
    /// The program said nothing at all.
    Still,
    /// It changed, then went quiet.
    Settled,
    /// It was still changing at [`QUIET_MOST`].
    Busy,
}

impl Quiet {
    /// How it ended, from whether anything changed and where the wait
    /// stood when [`quiet_next`] ended it.
    pub fn of(changed: bool, waited: Duration, still: Duration, behind: bool) -> Quiet {
        let unquiet = still < QUIET || behind;
        match (changed || behind, waited >= QUIET_MOST && unquiet) {
            (_, true) => Quiet::Busy,
            (false, false) => Quiet::Still,
            (true, false) => Quiet::Settled,
        }
    }

    /// Whether the keyboard is given back again: a window the action
    /// opened may have taken it, and with nothing changed none did.
    pub fn hand_back_again(self) -> bool {
        self != Quiet::Still
    }

    /// The trace's note for the wait.
    pub fn note(self) -> &'static str {
        match self {
            Quiet::Still => "ms still",
            Quiet::Settled => "ms quiet",
            Quiet::Busy => "ms busy",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    #[test]
    fn hireling_waits_for_quiet_and_never_past_the_ceiling() {
        // Nothing yet: wait out the quiet window.
        assert_eq!(quiet_next(ms(0), ms(0), false), Some(QUIET));
        // A change 30 ms ago: 70 ms more of quiet is wanted.
        assert_eq!(quiet_next(ms(250), ms(30), false), Some(ms(70)));
        // Quiet long enough: done.
        assert_eq!(quiet_next(ms(100), ms(100), false), None);
        assert_eq!(quiet_next(ms(400), ms(150), false), None);
        // Close to the ceiling, the wait is cut to it.
        assert_eq!(quiet_next(ms(560), ms(0), false), Some(ms(40)));
        // At or past the ceiling, done whatever the program does.
        assert_eq!(quiet_next(QUIET_MOST, ms(0), false), None);
        assert_eq!(quiet_next(ms(900), ms(0), true), None);
        // Unread events are never quiet, however long ago the last change.
        assert_eq!(quiet_next(ms(300), ms(250), true), Some(QUIET));
        assert_eq!(quiet_next(ms(550), ms(250), true), Some(ms(50)));
    }

    #[test]
    fn hireling_quiet_says_how_it_ended_and_when_to_hand_back_again() {
        assert_eq!(Quiet::of(false, ms(100), ms(100), false), Quiet::Still);
        assert_eq!(Quiet::of(true, ms(180), ms(100), false), Quiet::Settled);
        assert_eq!(Quiet::of(true, QUIET_MOST, ms(20), false), Quiet::Busy);
        // At the ceiling but quiet by then is settled, not busy.
        assert_eq!(Quiet::of(true, QUIET_MOST, QUIET, false), Quiet::Settled);
        // Events still unread at the ceiling: busy, even with none read.
        assert_eq!(Quiet::of(false, QUIET_MOST, ms(600), true), Quiet::Busy);
        assert!(!Quiet::Still.hand_back_again());
        assert!(Quiet::Settled.hand_back_again());
        assert!(Quiet::Busy.hand_back_again());
    }
}
