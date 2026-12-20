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

/// The setting that lets the Hireling into programs that run as
/// administrator, in the app's state file. Off unless it says true: there
/// the stops rest on the elevated helper's own hooks, which the human has
/// to have tried first (docs/hireling-testing.md).
pub const ELEVATED_SETTING: &str = "hireling_elevated";

/// Whether the state file `state` turns [`ELEVATED_SETTING`] on. Anything
/// but a plain true, a file that does not parse included, is off.
pub fn elevated_on(state: &[u8]) -> bool {
    serde_json::from_slice::<serde_json::Value>(state)
        .ok()
        .and_then(|v| v.get(ELEVATED_SETTING).and_then(serde_json::Value::as_bool))
        == Some(true)
}

// The elevated helper's own memory. A program that runs as administrator
// is reached only through the helper (`takeover_helper.rs`), and a hook in
// the app, which is not elevated, most likely hears nothing while such a
// program is in front. So while the helper acts for the Hireling it hooks
// the mouse and keys itself, and keeps what it hears in memory of its own
// process: that is what lets it send, and nothing outside it can write
// there. What it heard it also publishes here, for the app to pause the
// Hireling and show it, and what the helper asks the human in its own
// window, so the app's hooks take neither the answer nor the hand moving
// off it for a touch.
//
// Which way each piece goes is the whole of its safety. The helper runs
// high, the app medium. The helper reads the app's memory, which any
// program of the user can write, but only ever to refuse more: a touch or
// stop there refuses, and a forged "nothing happened" there changes
// nothing, since its own hooks must say so too ([`helper_may_send`]). The
// app reads this memory, which the helper labels high, so no program that
// is not elevated can write it: the app may be told to spare the human's
// input here, and only an elevated process can tell it so.

/// The helper's memory's name, beside [`flag_name`].
pub fn helper_flag_name(dev: bool) -> String {
    if dev {
        "Local\\HoradricHirelingHelper-dev".into()
    } else {
        "Local\\HoradricHirelingHelper".into()
    }
}

/// The helper's memory: little endian u64 words, each written whole.
pub const HELPER_WORDS: usize = 6;
pub const HELPER_SIZE: usize = HELPER_WORDS * 8;
pub const H_MAGIC: usize = 0;
/// The last human touch the helper's hooks heard.
pub const H_TOUCH: usize = 1;
/// The last double Esc they heard.
pub const H_STOP: usize = 2;
/// The helper's beat, while it serves the Hireling: the app spares
/// nothing on the word of a helper that is gone.
pub const H_BEAT: usize = 3;
/// Since when the helper's own question is on screen, 0 when none is.
pub const H_ASKING: usize = 4;
/// When the human last said yes in the helper's own question.
pub const H_YES: usize = 5;
pub const HELPER_MAGIC: u64 = u64::from_le_bytes(*b"HRDHLP01");

/// The longest the helper's question counts as up, past its own longest
/// wait (`ASKING_MOST`, 135 s): a helper stuck in it must not leave the
/// app's hooks sparing the human's input for good.
pub const ASKING_MOST_US: u64 = 150_000_000;

/// What the app read of the helper's memory.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct HelperFlag {
    pub magic: u64,
    pub touch: u64,
    pub stop: u64,
    pub beat: u64,
    pub asking: u64,
    pub yes: u64,
}

impl HelperFlag {
    pub fn from_words(w: [u64; HELPER_WORDS]) -> HelperFlag {
        HelperFlag {
            magic: w[H_MAGIC],
            touch: w[H_TOUCH],
            stop: w[H_STOP],
            beat: w[H_BEAT],
            asking: w[H_ASKING],
            yes: w[H_YES],
        }
    }
}

/// When the helper counts the human's touch from for an action: the app's
/// yes `app_at`, which covers the answer's way to it, but never later than
/// `received`, when the helper had it. The app's time comes through the
/// session, which is not elevated and could say a later one to hide a
/// touch; the helper's own clock it can not move.
pub fn helper_go_ahead(app_at: u64, received: u64) -> u64 {
    match app_at {
        0 => received,
        at => at.min(received),
    }
}

/// Whether the elevated helper may send, for the Hireling. `own` is what
/// its own hooks heard, from memory of its own process; `app` the app's
/// memory, `app_at` the app's yes and `received` when the helper had it.
/// Both must allow: the app's memory can add a touch, a stop or a dead
/// hook, but a program that writes it can never stand in for the helper's
/// own hooks, which must be in and have heard nothing since the yes.
pub fn helper_may_send(
    own: &Flag,
    app: Option<Flag>,
    app_at: u64,
    received: u64,
    now: u64,
) -> Result<(), Refusal> {
    let own = Flag {
        magic: MAGIC,
        yes: 0,
        ..*own
    };
    may_send(Some(own), helper_go_ahead(app_at, received), now)?;
    may_send(app, app_at, now)
}

/// A verdict of [`may_send`] for an action that sends no input and moves
/// no pointer (a box ticked or a row picked through UI Automation): the
/// human's touch does not hold it back. A touch hands the mouse and the
/// keyboard back to the human, and such an action takes neither, so they
/// go on working while it is done. Everything else still refuses: a stop
/// (Esc twice, the talk chord) names itself even when a touch came with
/// it, and so do a watch that is gone, no yes and a clock that does not
/// line up.
pub fn without_input(verdict: Result<(), Refusal>) -> Result<(), Refusal> {
    match verdict {
        Err(Refusal::Touched) => Ok(()),
        other => other,
    }
}

/// What an action that sends no input does to the program.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unsent {
    /// A click done by a pattern: a box ticked, a row picked, a list
    /// expanded, a button invoked.
    Click,
    /// A field's value set whole.
    Value,
}

/// Whether the human's touch leaves an action that sends no input alone.
/// Only a click by a pattern: it lands on one control and takes nothing
/// from the human. A value set replaces what a field holds, and a touch
/// may well be the human typing in that very field, so it waits for them
/// as typed keys do.
pub fn spared_by_touch(what: Unsent) -> bool {
    what == Unsent::Click
}

/// [`may_send`] for an action that sends no input and moves no pointer
/// ([`without_input`]).
pub fn may_act(flag: Option<Flag>, go_ahead: u64, now: u64) -> Result<(), Refusal> {
    without_input(may_send(flag, go_ahead, now))
}

/// [`helper_may_send`] for an action that sends no input and moves no
/// pointer. Each side is asked on its own, so a stop the app heard is not
/// hidden behind a touch the helper's own hooks heard first.
pub fn helper_may_act(
    own: &Flag,
    app: Option<Flag>,
    app_at: u64,
    received: u64,
    now: u64,
) -> Result<(), Refusal> {
    let own = Flag {
        magic: MAGIC,
        yes: 0,
        ..*own
    };
    may_act(Some(own), helper_go_ahead(app_at, received), now)?;
    may_act(app, app_at, now)
}

/// What is new in the helper's memory since the app last looked, `seen`
/// being the touch and stop it looked at then: a touch, a stop, both or
/// neither. The app pauses the Hireling for a touch and ends the turn for
/// a stop, as it does for its own hooks.
pub fn helper_news(seen: (u64, u64), h: &HelperFlag) -> (bool, bool) {
    if h.magic != HELPER_MAGIC {
        return (false, false);
    }
    (h.touch > seen.0, h.stop > seen.1)
}

/// Whether the app's hooks spare the human's `input` at `at`, by the
/// helper's word: while the helper's own question is up the human is
/// answering it, and in the second after their yes there the hand moving
/// off it is no touch either, as after a yes on the orb. Only a live
/// helper is heard, and only for so long: `trusted` says its memory is
/// labelled so that nothing but an elevated process could have written it.
pub fn helper_spares(h: &HelperFlag, trusted: bool, input: Input, at: u64) -> bool {
    if !trusted || h.magic != HELPER_MAGIC {
        return false;
    }
    if h.beat == 0 || at.saturating_sub(h.beat) > BEAT_STALE_US {
        return false;
    }
    let asking = h.asking != 0 && at >= h.asking && at - h.asking < ASKING_MOST_US;
    asking || !is_touch(input, at, h.yes)
}

/// The mandatory label Windows needs on the helper's memory before the
/// app takes its word: high or above (`rid`, the label's last part), and
/// not writable from below (`policy`). A program that is not elevated can
/// not label anything above itself, so such a label says an elevated
/// process made it.
pub fn labelled_high(rid: u32, policy: u32) -> bool {
    const HIGH_RID: u32 = 0x3000;
    const NO_WRITE_UP: u32 = 0x1;
    rid >= HIGH_RID && policy & NO_WRITE_UP != 0
}

/// Whether the desktop that takes input now is the one this process draws
/// on. When Windows asks for administrator rights on its secure desktop,
/// or the PC is locked, input goes to Windows' own desktop, which a
/// program is not even let open (`input` None). `mine` None is a desktop
/// this process could not name, which tells nothing either way.
pub fn input_desktop_ours(input: Option<&str>, mine: Option<&str>) -> bool {
    match (input, mine) {
        (_, None) => true,
        (None, Some(_)) => false,
        (Some(i), Some(m)) => i.eq_ignore_ascii_case(m),
    }
}

/// Whether a window is Windows asking for administrator rights on the
/// ordinary desktop, as it does when the secure desktop is turned off: by
/// its class, which any program may read, or its program's file when
/// Windows says it.
pub fn consent_window(class: &str, exe: &str) -> bool {
    const CLASSES: &[&str] = &[
        "Credential Dialog Xaml Host",
        "$$$Secure UAP Dummy Window Class For Interim Dialog",
    ];
    let file = exe.rsplit(['\\', '/']).next().unwrap_or(exe);
    CLASSES.contains(&class) || file.eq_ignore_ascii_case("consent.exe")
}

/// What every session is told while Windows asks for administrator rights
/// or the PC is locked. Nothing is ever clicked or typed there: that
/// question is the human's alone, and saying so is the session's to do.
pub const UAC_PROMPT: &str = "Windows is asking for administrator rights (or the screen is \
    locked), and only the human may answer that. Nothing was sent: no session ever clicks or \
    types in Windows' own question. Tell the human plainly that Windows is waiting for their \
    answer, and go on only once they have given it";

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

/// What the human can see of the Hireling at work, for whether a press of
/// theirs (the talk chord, a click on the cube, Esc twice) stops it rather
/// than doing what it does at rest.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Busy {
    /// A talker turn is out: the orb thinks, acts or streams its reply.
    pub turn_out: bool,
    /// Sentences wait for the talker: the orb shows "On it.".
    pub waiting: bool,
    /// The doer works on a task handed over.
    pub doer: bool,
    /// A reflex is under way.
    pub reflex: bool,
    /// The voice says something, or is about to.
    pub speaking: bool,
    /// The human stopped it already and has not spoken since.
    pub paused: bool,
}

/// Whether the human sees the Hireling at work now, so their press is a
/// stop. The voice counts even once stopped: a line the app says after a
/// stop is heard, and must be as easy to cut. The rest does not once
/// stopped: a cut turn still ending shows nothing, and the press is the
/// orb's own again.
pub fn busy(b: Busy) -> bool {
    b.speaking || (!b.paused && (b.turn_out || b.waiting || b.doer || b.reflex))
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
    fn an_action_without_input_goes_on_through_a_touch_but_not_a_stop() {
        let now = 10_000_000;
        let yes = now - 2000;
        // The human moved the mouse or typed: a click would wait, a box
        // ticked through UI Automation does not.
        assert_eq!(
            may_send(flag(yes + 1, 0, now), yes, now),
            Err(Refusal::Touched)
        );
        assert_eq!(may_act(flag(yes + 1, 0, now), yes, now), Ok(()));
        assert_eq!(may_act(flag(0, 0, now), yes, now), Ok(()));
        // Esc twice or the talk chord stops it all the same, with a touch
        // beside it or not.
        assert_eq!(
            may_act(flag(0, yes + 1, now), yes, now),
            Err(Refusal::Stopped)
        );
        assert_eq!(
            may_act(flag(yes + 5, yes + 1, now), yes, now),
            Err(Refusal::Stopped)
        );
        // And nothing is done without the watch, a yes or a clock.
        assert_eq!(may_act(None, yes, now), Err(Refusal::NoFlag));
        assert_eq!(
            may_act(flag(yes + 1, 0, now - BEAT_STALE_US - 1), yes, now),
            Err(Refusal::DeadHook)
        );
        assert_eq!(
            may_act(flag(yes + 1, 0, now), 0, now),
            Err(Refusal::NoGoAhead)
        );
        assert_eq!(
            may_act(flag(yes + 1, 0, now), now + 5, now),
            Err(Refusal::Clock)
        );
    }

    #[test]
    fn a_touch_spares_a_pattern_click_and_not_a_value_set() {
        assert!(spared_by_touch(Unsent::Click));
        // The human may be typing in the field it would overwrite.
        assert!(!spared_by_touch(Unsent::Value));
    }

    #[test]
    fn the_helper_s_action_without_input_hears_a_stop_from_either_side() {
        let now = 10_000_000;
        let yes = now - 2000;
        let own = |touch, stop| flag(touch, stop, now).unwrap();
        // A touch on either side holds a send and not an action without
        // input.
        assert_eq!(
            helper_may_send(&own(yes + 1, 0), flag(0, 0, now), yes, yes, now),
            Err(Refusal::Touched)
        );
        assert_eq!(
            helper_may_act(&own(yes + 1, 0), flag(yes + 1, 0, now), yes, yes, now),
            Ok(())
        );
        // A stop the app heard is not hidden by a touch the helper heard.
        assert_eq!(
            helper_may_act(&own(yes + 1, 0), flag(0, yes + 2, now), yes, yes, now),
            Err(Refusal::Stopped)
        );
        assert_eq!(
            helper_may_act(&own(0, yes + 2), flag(0, 0, now), yes, yes, now),
            Err(Refusal::Stopped)
        );
        // The helper's own hooks must still be in.
        assert_eq!(
            helper_may_act(&own(0, 0), None, yes, yes, now),
            Err(Refusal::NoFlag)
        );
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
    fn only_a_plain_true_lets_the_hireling_into_elevated_programs() {
        assert!(elevated_on(br#"{"version":1,"hireling_elevated":true}"#));
        assert!(!elevated_on(br#"{"version":1,"hireling_elevated":false}"#));
        assert!(!elevated_on(br#"{"version":1,"hireling_elevated":"true"}"#));
        assert!(!elevated_on(br#"{"version":1}"#));
        assert!(!elevated_on(b"not json"));
        assert!(!elevated_on(b""));
    }

    fn own(touch: u64, stop: u64, beat: u64) -> Flag {
        // Not stamped: the helper's own words carry no magic.
        Flag {
            magic: 0,
            touch,
            stop,
            beat,
            yes: 0,
        }
    }

    #[test]
    fn the_helper_sends_when_its_own_hooks_and_the_apps_allow() {
        let now = 10_000_000;
        let at = now - 3000;
        let got = now - 2000;
        assert_eq!(
            helper_may_send(&own(0, 0, now), flag(0, 0, now), at, got, now),
            Ok(())
        );
    }

    #[test]
    fn a_clean_app_flag_never_stands_in_for_the_helpers_own_hooks() {
        let now = 10_000_000;
        let at = now - 3000;
        let got = now - 2000;
        let clean = flag(0, 0, now);
        // A touch only the helper heard, the app's memory saying nothing.
        assert_eq!(
            helper_may_send(&own(got + 1, 0, now), clean, at, got, now),
            Err(Refusal::Touched)
        );
        assert_eq!(
            helper_may_send(&own(got + 1, got + 1, now), clean, at, got, now),
            Err(Refusal::Stopped)
        );
        // The helper's hooks are not in: no app beat makes up for that.
        assert_eq!(
            helper_may_send(&own(0, 0, 0), clean, at, got, now),
            Err(Refusal::DeadHook)
        );
        assert_eq!(
            helper_may_send(&own(0, 0, now - BEAT_STALE_US - 1), clean, at, got, now),
            Err(Refusal::DeadHook)
        );
    }

    #[test]
    fn the_apps_flag_still_adds_its_touches_and_stops() {
        let now = 10_000_000;
        let at = now - 3000;
        let got = now - 2000;
        assert_eq!(
            helper_may_send(&own(0, 0, now), flag(at + 1, 0, now), at, got, now),
            Err(Refusal::Touched)
        );
        assert_eq!(
            helper_may_send(&own(0, 0, now), flag(0, at + 1, now), at, got, now),
            Err(Refusal::Stopped)
        );
        assert_eq!(
            helper_may_send(&own(0, 0, now), None, at, got, now),
            Err(Refusal::NoFlag)
        );
    }

    #[test]
    fn a_later_yes_said_through_the_session_hides_no_touch_from_the_helper() {
        let now = 10_000_000;
        let got = now - 5000;
        // The helper heard a touch after it had the yes; the session said
        // the app's yes came later still, after the touch.
        let touch = got + 100;
        let forged = touch + 100;
        assert_eq!(helper_go_ahead(forged, got), got);
        assert_eq!(
            helper_may_send(&own(touch, 0, now), flag(0, 0, now), forged, got, now),
            Err(Refusal::Touched)
        );
        // An earlier yes only counts more touches.
        assert_eq!(helper_go_ahead(got - 400, got), got - 400);
        assert_eq!(helper_go_ahead(0, got), got);
    }

    fn helper(beat: u64, asking: u64, yes: u64) -> HelperFlag {
        HelperFlag {
            magic: HELPER_MAGIC,
            touch: 0,
            stop: 0,
            beat,
            asking,
            yes,
        }
    }

    #[test]
    fn the_app_hears_what_is_new_in_the_helpers_memory() {
        let h = HelperFlag {
            touch: 50,
            stop: 40,
            ..helper(60, 0, 0)
        };
        assert_eq!(helper_news((0, 0), &h), (true, true));
        assert_eq!(helper_news((50, 0), &h), (false, true));
        assert_eq!(helper_news((50, 40), &h), (false, false));
        let other = HelperFlag { magic: 9, ..h };
        assert_eq!(helper_news((0, 0), &other), (false, false));
    }

    #[test]
    fn the_app_spares_the_answer_to_the_helpers_question() {
        let now = 10_000_000;
        let up = helper(now - 50_000, now - 2_000_000, 0);
        assert!(helper_spares(&up, true, Input::Button, now));
        assert!(helper_spares(&up, true, Input::Key, now));
        // The hand moving off the helper's yes, but not a click after it.
        let said = helper(now - 50_000, 0, now - 300_000);
        assert!(helper_spares(&said, true, Input::Move, now));
        assert!(!helper_spares(&said, true, Input::Button, now));
        assert!(!helper_spares(
            &said,
            true,
            Input::Move,
            now - 300_000 + ORB_YES_GRACE_US
        ));
        assert!(!helper_spares(&helper(now, 0, 0), true, Input::Move, now));
    }

    #[test]
    fn the_app_spares_nothing_on_a_word_it_can_not_trust() {
        let now = 1_000_000_000;
        let up = helper(now - 50_000, now - 1000, 0);
        // Memory a program that is not elevated could have written.
        assert!(!helper_spares(&up, false, Input::Key, now));
        // A helper that went quiet.
        let gone = helper(now - BEAT_STALE_US - 1, now - 1000, 0);
        assert!(!helper_spares(&gone, true, Input::Key, now));
        // A question up past any the helper asks.
        let stuck = helper(now, now - ASKING_MOST_US, 0);
        assert!(!helper_spares(&stuck, true, Input::Key, now));
        let wrong = HelperFlag { magic: 1, ..up };
        assert!(!helper_spares(&wrong, true, Input::Key, now));
    }

    #[test]
    fn only_a_high_label_not_writable_from_below_is_trusted() {
        assert!(labelled_high(0x3000, 0x1));
        assert!(labelled_high(0x4000, 0x3));
        assert!(!labelled_high(0x2000, 0x1));
        assert!(!labelled_high(0x3000, 0x0));
        assert!(!labelled_high(0, 0x1));
    }

    #[test]
    fn input_on_windows_own_desktop_is_not_ours() {
        assert!(input_desktop_ours(Some("Default"), Some("Default")));
        assert!(input_desktop_ours(Some("default"), Some("Default")));
        assert!(!input_desktop_ours(Some("Winlogon"), Some("Default")));
        // Not let open: the secure desktop.
        assert!(!input_desktop_ours(None, Some("Default")));
        assert!(input_desktop_ours(None, None));
    }

    #[test]
    fn windows_question_for_administrator_rights_is_known() {
        assert!(consent_window("Credential Dialog Xaml Host", ""));
        assert!(consent_window(
            "$$$Secure UAP Dummy Window Class For Interim Dialog",
            ""
        ));
        assert!(consent_window(
            "Whatever",
            r"C:\Windows\System32\consent.exe"
        ));
        assert!(consent_window(
            "Whatever",
            r"C:\WINDOWS\system32\Consent.EXE"
        ));
        assert!(!consent_window(
            "Notepad",
            r"C:\Windows\System32\notepad.exe"
        ));
        assert!(!consent_window("Notepad", "notconsent.exe"));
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

    #[test]
    fn a_press_stops_only_what_is_seen_at_work() {
        assert!(!busy(Busy::default()));
        let thinking = Busy {
            turn_out: true,
            ..Busy::default()
        };
        assert!(busy(thinking));
        // Stopped, the turn that is still ending is nobody's to stop again.
        assert!(!busy(Busy {
            paused: true,
            ..thinking
        }));
        // The voice is cut whenever it speaks, stopped or not.
        assert!(busy(Busy {
            speaking: true,
            paused: true,
            ..Busy::default()
        }));
        assert!(busy(Busy {
            waiting: true,
            ..Busy::default()
        }));
        assert!(busy(Busy {
            doer: true,
            ..Busy::default()
        }));
    }
}
