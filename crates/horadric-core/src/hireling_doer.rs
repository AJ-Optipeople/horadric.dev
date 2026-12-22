//! The Hireling's one warm doer: when it is started, kept for the next
//! task, rotated and ended (docs/plan/skydive.md, step 6).
//!
//! A doer started afresh for each task cost 4.6 to 6 s of cold start, 2 to
//! 5 s finding windows it had found the task before, and a cold prompt
//! cache. So one doer stays up between tasks: started without a prompt
//! when the orb comes up (no model call), each task sent into it as a new
//! prompt, rotated by the talker's own rule
//! ([`crate::hireling_talk::rotate`]) and ended when the orb has been away
//! long. A lock ends nothing: the human talks with the Hireling from a
//! phone. Who holds which program while a task lasts is
//! [`crate::hireling_grants`]'s.
//!
//! Starts are counted, and a doer that failed to come up is not started
//! again on its own: only a task the human asked for tries once more.
//! Pure, so the app's side (`crates/horadric-ui/src/hireling/doer.rs`)
//! only keeps the state and acts on what this says.

use std::time::{Duration, Instant, SystemTime};

use crate::hireling_talk as talk;

/// How long the orb may be away before the idle doer is ended: the human
/// stopped using the Hireling, and a session kept up for nobody holds
/// memory and a place on the stage.
pub const ORB_AWAY: Duration = Duration::from_secs(10 * 60);

/// How long a doer may take to take prompts before its start is taken for
/// failed. A cold start of the CLI takes seconds, not this.
pub const COMING_UP: Duration = Duration::from_secs(45);

/// The most doers started within [`STARTS_WITHIN`]. Past it nothing more
/// starts, whatever asks: a fault that ends each doer as it comes up must
/// not become a loop that starts claude after claude.
pub const MOST_STARTS: usize = 4;

/// The window [`MOST_STARTS`] is counted in.
pub const STARTS_WITHIN: Duration = Duration::from_secs(10 * 60);

/// How long the doer may sit with no turn running and no hook saying its
/// turn ended before the task is taken for over anyway: a missed Stop
/// hook must not hold the programs for the loan's 15 minutes.
pub const SETTLE: Duration = Duration::from_secs(5);

/// Why a doer would be started.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    /// The orb came up: warm it before any task.
    Warm,
    /// The one before was rotated, with the orb still up.
    Rotate,
    /// The talker handed a task over and no doer is up.
    Task,
}

/// Why no doer is started now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoStart {
    /// [`MOST_STARTS`] within [`STARTS_WITHIN`] already.
    TooMany,
    /// The last start failed, and this one is not for a task.
    Failed,
}

impl NoStart {
    /// What the talker is told when its task finds no doer.
    pub fn text(self) -> &'static str {
        match self {
            NoStart::TooMany => {
                "The doer was started too often in the last minutes, so it is not started again \
                 for a while. Do the task yourself now, with your own tools."
            }
            NoStart::Failed => {
                "The doer could not start. Do the task yourself, with your own tools."
            }
        }
    }
}

/// The doers started lately, and whether the last one failed.
#[derive(Clone, Debug, Default)]
pub struct Starts {
    at: Vec<Instant>,
    failed: bool,
}

impl Starts {
    /// Whether a doer may be started at `now` for `why`.
    pub fn may(&self, now: Instant, why: Why) -> Result<(), NoStart> {
        let recent = (self.at.iter())
            .filter(|t| now.saturating_duration_since(**t) < STARTS_WITHIN)
            .count();
        if recent >= MOST_STARTS {
            return Err(NoStart::TooMany);
        }
        // Only the human's task tries again after a failure: each is one
        // sentence of theirs, so it can not run away.
        if self.failed && why != Why::Task {
            return Err(NoStart::Failed);
        }
        Ok(())
    }

    /// A doer was started at `now`.
    pub fn started(&mut self, now: Instant) {
        self.at
            .retain(|t| now.saturating_duration_since(*t) < STARTS_WITHIN);
        self.at.push(now);
    }

    /// The doer started last never came up, or could not be started.
    pub fn failed(&mut self) {
        self.failed = true;
    }

    /// The doer started last takes prompts.
    pub fn came_up(&mut self) {
        self.failed = false;
    }
}

/// The most tasks handed over since the human last said or typed
/// something. A report may bring the next task, and that task's report the
/// next, so a talker and a doer that keep each other busy would go on for
/// ever with nobody in it. Far more than one sentence's work needs.
pub const MOST_TASKS: u32 = 25;

/// What the talker is told past [`MOST_TASKS`].
pub const CHAIN_FULL: &str = "The doer has had 25 tasks since the user last said anything, so \
    this one was not handed over. Tell the user in a line what is done and what is left, ask \
    whether to go on, and wait: any word from them and it goes on. Do not do the rest yourself \
    meanwhile.";

/// The tasks handed over since the human's last word.
#[derive(Clone, Copy, Debug, Default)]
pub struct Chain {
    tasks: u32,
}

impl Chain {
    /// Counts one more task, or says why it waits for the human.
    pub fn take(&mut self) -> Result<(), &'static str> {
        if self.tasks >= MOST_TASKS {
            return Err(CHAIN_FULL);
        }
        self.tasks += 1;
        Ok(())
    }

    /// The human said or typed something, whatever it was.
    pub fn human_spoke(&mut self) {
        self.tasks = 0;
    }
}

/// What becomes of the doer between tasks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Between {
    /// Kept warm for the next task.
    Keep,
    /// Ended, and a fresh one started when the orb is up.
    Rotate,
    /// Ended, and none started until the orb comes up again.
    End,
}

/// What becomes of the idle doer: `context` how full its context is in
/// percent (None before it was measured), `quiet` since its last task
/// ended or it came up, `orb_away` how long the orb has been away (None
/// while it is up). With the orb away it must have been quiet as long too:
/// the human hands tasks over from a phone with the orb away for hours,
/// and a doer ended after each would run into [`MOST_STARTS`].
pub fn between(context: Option<f32>, quiet: Duration, orb_away: Option<Duration>) -> Between {
    if quiet >= ORB_AWAY && orb_away.is_some_and(|d| d >= ORB_AWAY) {
        return Between::End;
    }
    match talk::rotate(context.unwrap_or(0.0), quiet.as_secs()) {
        true => Between::Rotate,
        false => Between::Keep,
    }
}

/// Whether a doer whose turn runs shows life, so its task goes on however
/// long it takes: a tool of its is under way, or its session was heard of
/// (`unheard` ago) since the last look or so. Only one that shows none for
/// the loan's whole quiet hangs.
pub fn shows_life(tool_open: bool, unheard: Option<Duration>) -> bool {
    tool_open || unheard.is_some_and(|d| d < Duration::from_secs(60))
}

/// How long the doer's report waits for a talker that is coming up
/// before it is kept in the carried lines.
pub const REPORT_WAIT: Duration = Duration::from_secs(60);

/// Where the doer's report of a task goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Report {
    /// To the talker, which says it.
    Tell,
    /// Kept until the talker takes prompts.
    Wait,
    /// Into the carried lines: nobody is there to say it, and the next
    /// talker is told it with them.
    Carry,
}

/// Where the report goes: `talker` is None with no talker, else whether
/// it takes prompts yet, and `waited` how long the report has been kept.
/// The talker that handed the task over may be gone by now, ended for a
/// new topic in the very turn that handed over, with the next one still
/// starting: the report is the task's, not that session's.
pub fn report(talker: Option<bool>, waited: Duration) -> Report {
    match talker {
        Some(true) => Report::Tell,
        Some(false) if waited < REPORT_WAIT => Report::Wait,
        _ => Report::Carry,
    }
}

/// What a task handed over does to the one the doer is on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Arrives {
    /// No task is on: it goes to the doer.
    Free,
    /// The human spoke since the task on was handed over: their newest
    /// sentence wins, so the old task is stopped and this one goes.
    Supersedes,
    /// Handed over within the same sentence of the human's: refused, the
    /// talker waits for the doer's result.
    Busy,
}

/// What a task arriving does, with `on` whether the doer has a task now
/// and `spoke_since` whether the human said something after it was
/// handed over.
pub fn arrives(on: bool, spoke_since: bool) -> Arrives {
    match (on, spoke_since) {
        (false, _) => Arrives::Free,
        (true, true) => Arrives::Supersedes,
        (true, false) => Arrives::Busy,
    }
}

/// Where the doer's turn for a task is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Turn {
    Running,
    /// Over. `fresh` when a hook said so after the task was sent, so the
    /// session's last words are this task's; else they may be the task
    /// before's, and are not told.
    Over {
        fresh: bool,
    },
}

/// Where the turn for the task `sent` at is: `busy` whether the doer's
/// stream has a turn running, `settled` whether its hooks put it at rest
/// (done, idle or failed) and `since` when they did, `quiet` how long no
/// turn has run.
pub fn turn(
    sent: SystemTime,
    busy: bool,
    settled: bool,
    since: SystemTime,
    quiet: Duration,
) -> Turn {
    if busy {
        return Turn::Running;
    }
    if settled && since >= sent {
        return Turn::Over { fresh: true };
    }
    match quiet >= SETTLE {
        true => Turn::Over { fresh: false },
        false => Turn::Running,
    }
}

/// The prompt a task goes to the doer in. `first` for the doer's first
/// task; a later one says the task before is over, since the doer keeps
/// its context, and when it was `cut` short (stopped, or replaced by the
/// human's newer command) not to go on with it.
pub fn task_prompt(prompt: &str, first: bool, cut: bool) -> String {
    if first {
        return prompt.to_string();
    }
    let before = match cut {
        true => "The task before this one was stopped before it was done: do not go on with it.",
        false => "The task before this one is over.",
    };
    format!(
        "A new task. {before} The screen may have changed since you last looked, so check \
         what you rely on before you act.\n\n{prompt}"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_report_waits_for_a_talker_coming_up_and_is_never_dropped() {
        let soon = Duration::from_secs(2);
        assert_eq!(report(Some(true), soon), Report::Tell);
        assert_eq!(report(Some(true), REPORT_WAIT), Report::Tell);
        // The next talker is still starting: kept, not lost.
        assert_eq!(report(Some(false), soon), Report::Wait);
        // One that never comes up, or none at all: the next one is told.
        assert_eq!(report(Some(false), REPORT_WAIT), Report::Carry);
        assert_eq!(report(None, soon), Report::Carry);
    }

    #[test]
    fn starts_are_capped_and_a_failure_is_retried_only_for_a_task() {
        let t0 = Instant::now();
        let mut s = Starts::default();
        for i in 0..MOST_STARTS {
            assert_eq!(s.may(t0, Why::Warm), Ok(()));
            s.started(t0 + Duration::from_secs(i as u64));
        }
        let now = t0 + Duration::from_secs(60);
        assert_eq!(s.may(now, Why::Task), Err(NoStart::TooMany));
        // Once the window has passed, one may start again.
        assert_eq!(
            s.may(t0 + STARTS_WITHIN + Duration::from_secs(60), Why::Warm),
            Ok(())
        );

        let mut s = Starts::default();
        s.started(t0);
        s.failed();
        assert_eq!(s.may(t0, Why::Warm), Err(NoStart::Failed));
        assert_eq!(s.may(t0, Why::Rotate), Err(NoStart::Failed));
        assert_eq!(s.may(t0, Why::Task), Ok(()));
        s.came_up();
        assert_eq!(s.may(t0, Why::Warm), Ok(()));
    }

    #[test]
    fn a_chain_of_tasks_ends_until_the_human_says_a_word() {
        let mut c = Chain::default();
        for _ in 0..MOST_TASKS {
            assert_eq!(c.take(), Ok(()));
        }
        assert_eq!(c.take(), Err(CHAIN_FULL));
        // Asking again changes nothing, only the human does.
        assert_eq!(c.take(), Err(CHAIN_FULL));
        assert!(CHAIN_FULL.contains(&MOST_TASKS.to_string()));
        c.human_spoke();
        assert_eq!(c.take(), Ok(()));
    }

    #[test]
    fn the_idle_doer_is_kept_rotated_by_the_talkers_rule_or_ended() {
        let short = Duration::from_secs(60);
        assert_eq!(between(Some(10.0), short, None), Between::Keep);
        assert_eq!(between(None, short, None), Between::Keep);
        let full = talk::ROTATE_AT_PERCENT;
        assert_eq!(between(Some(full), short, None), Between::Rotate);
        let quiet = Duration::from_secs(talk::ROTATE_QUIET_SECS);
        assert_eq!(between(Some(1.0), quiet, None), Between::Rotate);
        // The orb away a while is kept; away long and unused ends it.
        let away = Some(ORB_AWAY - Duration::from_secs(1));
        assert_eq!(between(Some(1.0), ORB_AWAY, away), Between::Keep);
        assert_eq!(between(Some(1.0), ORB_AWAY, Some(ORB_AWAY)), Between::End);
        // Used from a phone a moment ago: kept for the next task.
        assert_eq!(between(Some(1.0), short, Some(ORB_AWAY)), Between::Keep);
    }

    #[test]
    fn a_doer_at_work_shows_life_and_only_a_hung_one_does_not() {
        let long = Some(Duration::from_secs(60 * 60));
        assert!(shows_life(true, long));
        assert!(shows_life(false, Some(Duration::from_secs(5))));
        assert!(!shows_life(false, long));
        assert!(!shows_life(false, None));
    }

    #[test]
    fn the_humans_newest_sentence_wins_over_the_task_on() {
        assert_eq!(arrives(false, false), Arrives::Free);
        assert_eq!(arrives(false, true), Arrives::Free);
        assert_eq!(arrives(true, true), Arrives::Supersedes);
        assert_eq!(arrives(true, false), Arrives::Busy);
    }

    #[test]
    fn a_turn_is_over_by_its_hook_or_after_a_quiet_without_one() {
        let sent = SystemTime::now();
        let before = sent - Duration::from_secs(30);
        let after = sent + Duration::from_secs(3);
        let none = Duration::ZERO;
        assert_eq!(turn(sent, true, true, after, none), Turn::Running);
        assert_eq!(
            turn(sent, false, true, after, none),
            Turn::Over { fresh: true }
        );
        // At rest since before the task was sent: the task before's end,
        // not this one's, until the quiet says otherwise.
        assert_eq!(turn(sent, false, true, before, none), Turn::Running);
        assert_eq!(
            turn(sent, false, true, before, SETTLE),
            Turn::Over { fresh: false }
        );
        assert_eq!(
            turn(sent, false, false, after, SETTLE),
            Turn::Over { fresh: false }
        );
    }

    #[test]
    fn a_later_task_says_the_one_before_is_over() {
        assert_eq!(task_prompt("do it", true, false), "do it");
        let next = task_prompt("do it", false, false);
        assert!(next.starts_with("A new task. The task before this one is over."));
        assert!(next.ends_with("\n\ndo it"));
        assert!(task_prompt("do it", false, true).contains("do not go on with it"));
    }
}
