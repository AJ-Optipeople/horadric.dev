//! The Hireling's stops, the parts that are easy to get wrong: whose input
//! an event is, when movement is a touch, when two Esc taps are one stop,
//! and when the engine may send. See docs/plan/skydive.md, step 3.
//!
//! Two processes share this. The app's low level hooks (`ghost/touch.rs`)
//! see the human's input and write times into a small piece of named shared
//! memory, [`flag_name`]. The engine (`horadric mcp`, `takeover/touch.rs`)
//! reads it right before every `SendInput` and asks [`may_send`]. Times are
//! microseconds of `QueryPerformanceCounter` ([`ticks_us`]): one counter
//! for the whole machine, so both processes read the same clock, and it
//! never goes back. The wall clock lined up too, but Windows sets it back
//! now and then, and a touch stamped after that reads as older than the
//! yes it came after.

/// Two Esc taps this close together are a stop.
pub const DOUBLE_ESC_US: u64 = 400_000;
/// Movement past this many pixels within [`MOVE_WINDOW_US`] is a touch.
pub const MOVE_PX: f32 = 8.0;
pub const MOVE_WINDOW_US: u64 = 100_000;
/// After the human's Yes on the orb, their movement is no touch for this
/// long: the hand that pressed Yes moves away from the orb, and that must
/// not refuse the action it just approved.
pub const ORB_YES_GRACE_US: u64 = 1_000_000;
/// How often the hook thread writes its beat while the hooks are in.
pub const BEAT_EVERY_MS: u32 = 100;
/// A beat older than this means the hooks may be gone: Windows drops a low
/// level hook that answers slowly, without a word.
pub const BEAT_STALE_US: u64 = 300_000;

/// What `horadric mcp` carries when its session is the Hireling's.
pub const HIRELING_ENV: &str = "HORADRIC_HIRELING";

/// Whether [`HIRELING_ENV`]'s value marks a Hireling session.
pub fn is_hireling(value: Option<&str>) -> bool {
    value.is_some_and(|v| v.trim() == "1")
}

/// Whether a call must be refused because the app's answer is where the
/// engine first heard it serves the Hireling: `asked_as` says the engine
/// asked as the Hireling, `now` that it knows it is one after the answer.
/// What was judged before (the wider risk, the refusal of elevated
/// windows) was judged without the Hireling's rules, so that one call
/// does not go ahead; the app may say so, never unsay it.
pub fn told_late(asked_as: bool, now: bool) -> bool {
    now && !asked_as
}

/// The shared memory's name. `Local\` keeps it to this logon session, so
/// another user's Hireling never reads this one's touches. A dev instance
/// has its own, so a test beside the installed app reads its own hooks.
pub fn flag_name(dev: bool) -> String {
    if dev {
        "Local\\HoradricHirelingTouch-dev".into()
    } else {
        "Local\\HoradricHirelingTouch".into()
    }
}

/// The memory is this many little endian u64 words, each written whole.
pub const WORDS: usize = 5;
pub const SIZE: usize = WORDS * 8;
/// Says the memory is laid out as here, so an older app's is not misread:
/// one on another clock as well, whose times are not comparable.
pub const W_MAGIC: usize = 0;
/// The last human touch.
pub const W_TOUCH: usize = 1;
/// The last stop: double Esc or the talk chord.
pub const W_STOP: usize = 2;
/// The hook thread's beat.
pub const W_BEAT: usize = 3;
/// The app's last yes to a Hireling action, written before the answer
/// leaves: a touch during the answer's way or a glide counts too.
pub const W_YES: usize = 4;
pub const MAGIC: u64 = u64::from_le_bytes(*b"HRDTCH02");

/// Microseconds from a count of `ticks` of a counter that runs `per_second`
/// ticks a second: `QueryPerformanceCounter` and its frequency, the stops'
/// clock on both sides. 0 for a frequency that is not one.
pub fn ticks_us(ticks: i64, per_second: i64) -> u64 {
    if ticks <= 0 || per_second <= 0 {
        return 0;
    }
    // Wide, since ticks times a million passes u64 after a few days up at
    // a 10 MHz counter.
    (ticks as u128 * 1_000_000 / per_second as u128) as u64
}

/// What the engine read of the memory.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Flag {
    pub magic: u64,
    pub touch: u64,
    pub stop: u64,
    pub beat: u64,
    pub yes: u64,
}

impl Flag {
    pub fn from_words(w: [u64; WORDS]) -> Flag {
        Flag {
            magic: w[W_MAGIC],
            touch: w[W_TOUCH],
            stop: w[W_STOP],
            beat: w[W_BEAT],
            yes: w[W_YES],
        }
    }
}

// The flags Windows sets on input a program sent, from WinUser.h. Here and
// not taken from the windows crate so the filter is tested without it.
pub const LLMHF_INJECTED: u32 = 0x01;
pub const LLMHF_LOWER_IL_INJECTED: u32 = 0x02;
pub const LLKHF_INJECTED: u32 = 0x10;
pub const LLKHF_LOWER_IL_INJECTED: u32 = 0x02;

/// Whether a low level mouse event was sent by a program: the engine's
/// own, or any other's. Never a touch.
pub fn mouse_injected(flags: u32) -> bool {
    flags & (LLMHF_INJECTED | LLMHF_LOWER_IL_INJECTED) != 0
}

/// Whether a low level keyboard event was sent by a program.
pub fn key_injected(flags: u32) -> bool {
    flags & (LLKHF_INJECTED | LLKHF_LOWER_IL_INJECTED) != 0
}

/// Why the engine may not send.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// The memory is not there: the app made none, or is another kind.
    NoFlag,
    /// The beat is old: the hooks may be gone.
    DeadHook,
    /// No yes was heard for an action in this process.
    NoGoAhead,
    Touched,
    Stopped,
    /// Now is before a yes already written. The stops' clock never goes
    /// back, so the yes is from another clock (an "at" not of the
    /// counter): a touch stamped meanwhile could read as older than it.
    Clock,
}

impl Refusal {
    /// What the agent reads, cut into the action's own result.
    pub fn says(self) -> &'static str {
        match self {
            Refusal::NoFlag => {
                "Horadric is not watching the human's mouse and keys, and the Hireling does not \
                 act without that watch; nothing was sent"
            }
            Refusal::DeadHook => {
                "Horadric's watch on the human's mouse and keys stopped answering, and the \
                 Hireling does not act without it; nothing was sent"
            }
            Refusal::NoGoAhead => "Horadric did not allow this action, so nothing was sent",
            Refusal::Touched => {
                "the human touched the mouse or the keyboard, which hands control back to them, \
                 so nothing more was sent; wait until they say go on"
            }
            Refusal::Stopped => {
                "the human stopped the Hireling (Esc twice or the talk chord), so nothing more \
                 was sent and the rest of this is dropped; do not go on until they ask"
            }
            Refusal::Clock => {
                "the time of Horadric's yes could not be lined up with the human's touches, so a \
                 touch could not be told from before; nothing was sent, ask again"
            }
        }
    }

    /// A word for the trace.
    pub fn word(self) -> &'static str {
        match self {
            Refusal::NoFlag => "no_flag",
            Refusal::DeadHook => "dead_hook",
            Refusal::NoGoAhead => "no_go_ahead",
            Refusal::Touched => "touched",
            Refusal::Stopped => "stopped",
            Refusal::Clock => "clock",
        }
    }
}

/// Whether the engine may send now, `go_ahead` being when the engine heard
/// the app's yes to this action (0 when none was heard). A touch or a stop
/// at or after the yes refuses: the app covers what came before it, since
/// a paused Hireling is refused there. The yes is the app's own time when
/// it wrote one before ours, so the answer's way here is covered as well.
/// A stop is named over a touch, since it says more: drop the rest, not
/// only wait.
pub fn may_send(flag: Option<Flag>, go_ahead: u64, now: u64) -> Result<(), Refusal> {
    let Some(f) = flag.filter(|f| f.magic == MAGIC) else {
        return Err(Refusal::NoFlag);
    };
    if f.beat == 0 || now.saturating_sub(f.beat) > BEAT_STALE_US {
        return Err(Refusal::DeadHook);
    }
    if go_ahead == 0 {
        return Err(Refusal::NoGoAhead);
    }
    // Both yeses were written before `now` was read, and the counter
    // never goes back, so one after it is on another clock, where a
    // touch stamped meanwhile may read as older than the yes.
    if now < go_ahead || now < f.yes {
        return Err(Refusal::Clock);
    }
    stopped_since(&f, go_ahead).map_or(Ok(()), Err)
}

/// Whether the human touched or stopped since the yes heard at
/// `go_ahead`, whatever the beat says: for dropping the rest of a script
/// between actions, where a dead hook is the next send's to refuse.
pub fn stopped_since(f: &Flag, go_ahead: u64) -> Option<Refusal> {
    if f.magic != MAGIC || go_ahead == 0 {
        return None;
    }
    let go_ahead = if f.yes != 0 && f.yes <= go_ahead {
        f.yes
    } else {
        go_ahead
    };
    if f.stop != 0 && f.stop >= go_ahead {
        return Some(Refusal::Stopped);
    }
    if f.touch != 0 && f.touch >= go_ahead {
        return Some(Refusal::Touched);
    }
    None
}

/// The human's movement of the pointer, for telling a touch from a hand
/// resting on the mouse. Each move counts by its own distance from where
/// the pointer was just before it, so the engine's jump to a target and
/// back (sent, so not counted) moves where the next human move is measured
/// from but adds nothing.
#[derive(Debug, Clone, Default)]
pub struct Movement {
    last: Option<(i32, i32)>,
    /// The latest human moves, when and how far. Pixels are whole, so
    /// every counted move is at least one, and nine always pass
    /// [`MOVE_PX`]: more than sixteen are never needed.
    ring: [(u64, f32); 16],
    next: usize,
}

impl Movement {
    /// A move to `x, y` at `at`. True when it makes a touch.
    pub fn see(&mut self, at: u64, x: i32, y: i32, injected: bool) -> bool {
        let Some((lx, ly)) = self.last.replace((x, y)) else {
            return false;
        };
        if injected {
            return false;
        }
        let d = ((x - lx) as f32).hypot((y - ly) as f32);
        if d == 0.0 {
            return false;
        }
        self.ring[self.next] = (at, d);
        self.next = (self.next + 1) % self.ring.len();
        let since = at.saturating_sub(MOVE_WINDOW_US);
        let moved: f32 = self
            .ring
            .iter()
            .filter(|(t, d)| *d > 0.0 && *t >= since && *t <= at)
            .map(|(_, d)| d)
            .sum();
        if moved > MOVE_PX {
            // One touch per gesture's start; the next counts afresh.
            self.ring = Default::default();
            return true;
        }
        false
    }

    /// Forgets where the pointer was, for a new run of the hooks.
    pub fn reset(&mut self) {
        *self = Movement::default();
    }
}

/// What kind of human input a hook saw.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Input {
    /// Movement past [`MOVE_PX`], as [`Movement::see`] tells it.
    Move,
    /// A button down or the wheel.
    Button,
    Key,
}

/// Whether the human's `input` at `at` is a touch, `orb_yes` being when
/// they last said Yes on the orb (0 for never). Only movement is spared,
/// and only within [`ORB_YES_GRACE_US`] of that Yes, counted from the Yes
/// and never from the movement, so a hand that keeps moving is a touch
/// again once the second is up. A click or a key is a choice, not a hand
/// on its way somewhere, so it still hands control back.
pub fn is_touch(input: Input, at: u64, orb_yes: u64) -> bool {
    let spared = orb_yes != 0 && at >= orb_yes && at - orb_yes < ORB_YES_GRACE_US;
    !(input == Input::Move && spared)
}

/// What an Esc down was.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tap {
    /// The key repeating while held: nothing new.
    Repeat,
    /// A first tap: a touch.
    First,
    /// The second within [`DOUBLE_ESC_US`]: a stop.
    Second,
}

/// The human's Esc taps, and which of them are kept from the program in
/// front. While the Hireling acts both taps are swallowed, so the stop
/// does not close or discard anything there; otherwise Esc is the
/// program's, and Claude Code's own interrupt key in Horadric's terminals.
#[derive(Debug, Clone, Default)]
pub struct EscTaps {
    down: bool,
    first: Option<u64>,
    /// The down was swallowed, so its up is too: a program that sees an
    /// up with no down may still act on it.
    swallowed: bool,
}

impl EscTaps {
    /// Esc went down at `at`, `acting` while the Hireling has a run in
    /// flight. Says what it was and whether to swallow it.
    pub fn down(&mut self, at: u64, acting: bool) -> (Tap, bool) {
        if self.down {
            return (Tap::Repeat, self.swallowed);
        }
        self.down = true;
        // A first tap in flight pauses the run, so the second comes when
        // it no longer acts: it is still swallowed, being half of a stop
        // begun in flight.
        let pending = self.pending(at);
        let tap = if pending {
            self.first = None;
            Tap::Second
        } else {
            self.first = acting.then_some(at);
            Tap::First
        };
        self.swallowed = acting || pending;
        (tap, self.swallowed)
    }

    /// Esc came up. Whether to swallow it.
    pub fn up(&mut self) -> bool {
        self.down = false;
        std::mem::take(&mut self.swallowed)
    }

    /// Whether a first tap made in flight still waits for its second.
    pub fn pending(&self, at: u64) -> bool {
        self.first
            .is_some_and(|f| at >= f && at - f <= DOUBLE_ESC_US)
    }

    /// How long until a waiting first tap can no longer be doubled, in
    /// microseconds, 0 when none waits.
    pub fn left(&self, at: u64) -> u64 {
        match self.first {
            Some(f) if self.pending(at) => DOUBLE_ESC_US - (at - f),
            _ => 0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flag(touch: u64, stop: u64, beat: u64) -> Option<Flag> {
        Some(Flag {
            magic: MAGIC,
            touch,
            stop,
            beat,
            yes: 0,
        })
    }

    #[test]
    fn injected_input_is_never_a_touch() {
        assert!(mouse_injected(LLMHF_INJECTED));
        assert!(mouse_injected(LLMHF_LOWER_IL_INJECTED));
        assert!(!mouse_injected(0));
        assert!(key_injected(LLKHF_INJECTED));
        assert!(key_injected(LLKHF_LOWER_IL_INJECTED | 0x01));
        // Extended (0x01) and alt (0x20) are not a program's mark.
        assert!(!key_injected(0x01 | 0x20));
    }

    #[test]
    fn only_a_one_marks_the_hireling() {
        assert!(is_hireling(Some("1")));
        assert!(!is_hireling(Some("0")));
        assert!(!is_hireling(Some("")));
        assert!(!is_hireling(None));
    }

    #[test]
    fn a_hireling_word_heard_only_in_the_answer_refuses_that_call() {
        assert!(told_late(false, true));
        assert!(!told_late(true, true));
        assert!(!told_late(false, false));
        // Asked as the Hireling stays the Hireling's: never laxer.
        assert!(!told_late(true, false));
    }

    #[test]
    fn sends_with_a_fresh_beat_and_nothing_after_the_yes() {
        let now = 10_000_000;
        assert_eq!(may_send(flag(0, 0, now - 50_000), now - 1000, now), Ok(()));
        // A touch before the yes is the app's to have refused.
        assert_eq!(may_send(flag(now - 5000, 0, now), now - 1000, now), Ok(()));
    }

    #[test]
    fn a_touch_or_stop_after_the_yes_refuses() {
        let now = 10_000_000;
        let yes = now - 2000;
        assert_eq!(
            may_send(flag(yes + 1, 0, now), yes, now),
            Err(Refusal::Touched)
        );
        assert_eq!(may_send(flag(yes, 0, now), yes, now), Err(Refusal::Touched));
        assert_eq!(
            may_send(flag(yes + 1, yes + 1, now), yes, now),
            Err(Refusal::Stopped)
        );
    }

    #[test]
    fn a_touch_while_the_yes_was_on_its_way_refuses() {
        let now = 10_000_000;
        let app_yes = now - 300_000;
        let heard = now - 1000;
        let f = |touch| {
            Some(Flag {
                yes: app_yes,
                ..flag(touch, 0, now).unwrap()
            })
        };
        // Touched during a glide, after the app said yes and before the
        // engine heard it.
        assert_eq!(may_send(f(app_yes + 5), heard, now), Err(Refusal::Touched));
        assert_eq!(may_send(f(app_yes - 5), heard, now), Ok(()));
        // A yes the app wrote after ours is another action's.
        let later = Some(Flag {
            yes: now,
            ..flag(heard - 10, 0, now).unwrap()
        });
        assert_eq!(may_send(later, heard, now), Ok(()));
    }

    #[test]
    fn a_missing_flag_or_dead_hook_refuses() {
        let now = 10_000_000;
        assert_eq!(may_send(None, now, now), Err(Refusal::NoFlag));
        let wrong = Some(Flag {
            magic: 7,
            ..Flag::default()
        });
        assert_eq!(may_send(wrong, now, now), Err(Refusal::NoFlag));
        assert_eq!(may_send(flag(0, 0, 0), now, now), Err(Refusal::DeadHook));
        assert_eq!(
            may_send(flag(0, 0, now - BEAT_STALE_US - 1), now, now),
            Err(Refusal::DeadHook)
        );
        assert_eq!(
            may_send(flag(0, 0, now - BEAT_STALE_US), now - 1, now),
            Ok(())
        );
        assert_eq!(may_send(flag(0, 0, now), 0, now), Err(Refusal::NoGoAhead));
    }

    #[test]
    fn ticks_turn_into_microseconds_without_overflow() {
        assert_eq!(ticks_us(10_000_000, 10_000_000), 1_000_000);
        assert_eq!(ticks_us(15, 10_000_000), 1);
        // Thirty days up at 10 MHz: ticks times a million passes u64.
        let month = 30 * 24 * 3600 * 10_000_000i64;
        assert_eq!(ticks_us(month, 10_000_000), 30 * 24 * 3600 * 1_000_000);
        // A 3 GHz counter, a year up.
        let year = 365 * 24 * 3600 * 3_000_000_000i64;
        assert_eq!(ticks_us(year, 3_000_000_000), 365 * 24 * 3600 * 1_000_000);
        assert_eq!(ticks_us(5, 0), 0);
        assert_eq!(ticks_us(-5, 10), 0);
    }

    #[test]
    fn a_yes_ahead_of_now_refuses() {
        let now = 10_000_000;
        let yes = now + 2_000_000;
        // A touch after the yes, stamped before it on another clock.
        assert_eq!(
            may_send(flag(now - 1000, 0, now), yes, now),
            Err(Refusal::Clock)
        );
        let app_yes = Some(Flag {
            yes: now + 500,
            ..flag(0, 0, now).unwrap()
        });
        assert_eq!(may_send(app_yes, now - 10, now), Err(Refusal::Clock));
        assert_eq!(may_send(flag(0, 0, now), now, now), Ok(()));
    }

    #[test]
    fn a_stop_between_actions_is_seen_with_the_hooks_resting() {
        let yes = 10_000_000;
        // The touch paused the run, the hooks came out, the beat is old.
        let f = flag(yes + 10, 0, yes - 50_000).unwrap();
        assert_eq!(stopped_since(&f, yes), Some(Refusal::Touched));
        let f = flag(yes + 10, yes + 10, yes - 50_000).unwrap();
        assert_eq!(stopped_since(&f, yes), Some(Refusal::Stopped));
        assert_eq!(stopped_since(&flag(yes - 1, 0, yes).unwrap(), yes), None);
        assert_eq!(stopped_since(&flag(yes + 1, 0, yes).unwrap(), 0), None);
    }

    #[test]
    fn small_moves_add_up_within_the_window() {
        let mut m = Movement::default();
        assert!(!m.see(0, 100, 100, false));
        // 3 + 3 = 6 pixels: a hand on the mouse.
        assert!(!m.see(10_000, 103, 100, false));
        assert!(!m.see(20_000, 106, 100, false));
        // 9 pixels within 100 ms.
        assert!(m.see(30_000, 109, 100, false));
    }

    #[test]
    fn moves_spread_past_the_window_do_not_add_up() {
        let mut m = Movement::default();
        m.see(0, 0, 0, false);
        let mut x = 0;
        for i in 1..=10 {
            x += 3;
            // 3 pixels every 60 ms: never more than 6 in 100 ms.
            assert!(!m.see(i * 60_000, x, 0, false), "move {i}");
        }
    }

    #[test]
    fn the_engines_jump_and_put_back_add_nothing() {
        let mut m = Movement::default();
        m.see(0, 100, 100, false);
        // The engine jumps to a target far away and back: sent input.
        assert!(!m.see(1000, 900, 700, true));
        assert!(!m.see(62_000, 100, 100, true));
        // A human twitch of 2 pixels after the put back is measured from
        // the put back, not from the target.
        assert!(!m.see(63_000, 102, 100, false));
    }

    #[test]
    fn one_long_move_is_a_touch() {
        let mut m = Movement::default();
        m.see(0, 0, 0, false);
        assert!(m.see(8000, 6, 7, false));
    }

    #[test]
    fn movement_just_after_a_yes_on_the_orb_is_no_touch() {
        let yes = 10_000_000;
        assert!(!is_touch(Input::Move, yes, yes));
        assert!(!is_touch(Input::Move, yes + 500_000, yes));
        assert!(!is_touch(Input::Move, yes + ORB_YES_GRACE_US - 1, yes));
        // With no Yes on the orb, movement is a touch as ever.
        assert!(is_touch(Input::Move, yes, 0));
    }

    #[test]
    fn a_click_or_key_just_after_a_yes_on_the_orb_is_still_a_touch() {
        let yes = 10_000_000;
        assert!(is_touch(Input::Button, yes + 1000, yes));
        assert!(is_touch(Input::Key, yes + 1000, yes));
    }

    #[test]
    fn movement_after_the_grace_is_a_touch_again() {
        let yes = 10_000_000;
        assert!(is_touch(Input::Move, yes + ORB_YES_GRACE_US, yes));
        assert!(is_touch(Input::Move, yes + 5 * ORB_YES_GRACE_US, yes));
    }

    #[test]
    fn moving_on_does_not_stretch_the_grace() {
        let yes = 10_000_000;
        let mut m = Movement::default();
        m.see(yes, 0, 0, false);
        // A hand moving 20 pixels every 50 ms from the Yes on: each move
        // passes the threshold, and none of them pushes the end out.
        let mut first_touch = None;
        for i in 1..=30u64 {
            let at = yes + i * 50_000;
            let moved = m.see(at, (i * 20) as i32, 0, false);
            if moved && is_touch(Input::Move, at, yes) && first_touch.is_none() {
                first_touch = Some(at);
            }
        }
        assert_eq!(first_touch, Some(yes + ORB_YES_GRACE_US));
    }

    #[test]
    fn two_taps_in_flight_stop_and_are_swallowed() {
        let mut e = EscTaps::default();
        assert_eq!(e.down(0, true), (Tap::First, true));
        assert!(e.up());
        // The first tap paused the run, so the second comes after it.
        assert_eq!(e.down(300_000, false), (Tap::Second, true));
        assert!(e.up());
        // A third is a fresh first, and with no run the program's.
        assert_eq!(e.down(350_000, false), (Tap::First, false));
        assert!(!e.up());
    }

    #[test]
    fn taps_too_far_apart_are_two_touches() {
        let mut e = EscTaps::default();
        assert_eq!(e.down(0, true).0, Tap::First);
        e.up();
        assert_eq!(e.down(DOUBLE_ESC_US + 1, true).0, Tap::First);
    }

    #[test]
    fn a_held_esc_repeats_without_a_second_tap() {
        let mut e = EscTaps::default();
        assert_eq!(e.down(0, true), (Tap::First, true));
        assert_eq!(e.down(30_000, true), (Tap::Repeat, true));
        assert_eq!(e.down(60_000, true), (Tap::Repeat, true));
        assert!(e.up());
    }

    #[test]
    fn esc_with_no_run_is_the_programs() {
        let mut e = EscTaps::default();
        assert_eq!(e.down(0, false), (Tap::First, false));
        assert!(!e.up());
        // Not a first tap in flight, so no stop waits on it.
        assert_eq!(e.down(100_000, false), (Tap::First, false));
        assert!(!e.pending(100_000));
    }

    #[test]
    fn the_wait_for_a_second_tap_runs_out() {
        let mut e = EscTaps::default();
        e.down(1000, true);
        e.up();
        assert_eq!(e.left(1000), DOUBLE_ESC_US);
        assert_eq!(e.left(101_000), DOUBLE_ESC_US - 100_000);
        assert_eq!(e.left(1000 + DOUBLE_ESC_US + 1), 0);
    }
}
