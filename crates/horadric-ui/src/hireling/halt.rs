//! What outlives a stopped turn, and the human's stop ending it too.
//!
//! An interrupt ends the turn, and of what the session has in the
//! background only its subagents: a shell started with `run_in_background`
//! goes on (Claude Code 2.1.347, anthropics/claude-code#117627), and when
//! it is done the CLI begins a turn by itself, with nobody having asked. So
//! a stop also has the CLI stop each task it lists, by the task's id: no
//! process is looked for by its name or its number, so nothing of another
//! session can be hit. One whose tasks will not end is ended itself, by its
//! own host, which holds all it started. And a stopped session's turn that
//! no prompt began is cut as it begins, until one does.
//!
//! What a command left running on purpose, a program it opened for the
//! human, is no task of the CLI's and stays.
//!
//! Only a stop does this, never a sentence said over the Hireling at work:
//! that corrects it, and what runs in the background is still wanted.

use std::cell::RefCell;
use std::collections::HashMap;
use std::time::{Duration, Instant};

use horadric_core::folio::Folio;

use super::super::App;
use super::{doer, goals, talker, with};

/// How long a task has to end before it is told again.
const AGAIN: Duration = Duration::from_secs(2);

/// How long a stopped session's tasks may take to end before the session
/// is ended for them.
const STUCK: Duration = Duration::from_secs(12);

/// When a task was first told to stop, and last.
type Told = (Instant, Instant);

#[derive(Default)]
struct Halts {
    /// The sessions the human stopped that had no prompt since, and
    /// whether the turn cut then is still ending.
    halted: HashMap<String, bool>,
    /// The tasks told to stop that were still listed, by session and id.
    told: HashMap<(String, String), Told>,
    /// Halted sessions that began a turn by themselves, to be cut.
    begun: Vec<String>,
}

impl Halts {
    /// A turn of session `id` ended: the cut one, when it is halted.
    fn ended(&mut self, id: &str) {
        if let Some(ending) = self.halted.get_mut(id) {
            *ending = false;
        }
    }

    /// A turn of session `id` begins. `busy` is whether the Folio waits for
    /// an answer, `queued` whether a prompt was written behind a turn.
    /// Whether it is one to cut: busy says nothing while the cut turn is
    /// still ending, since the next one may begin before that one's result.
    fn begins(&mut self, id: &str, busy: bool, queued: bool) -> bool {
        let Some(&ending) = self.halted.get(id) else {
            return false;
        };
        if queued || busy && !ending {
            self.halted.remove(id);
            return false;
        }
        self.begun.push(id.to_string());
        true
    }

    /// Which of `running`, the tasks session `id` has at `now`, are told to
    /// stop now: all while it is halted, and after that those of the stop
    /// that still run. Not told every second: each has a while to end.
    fn tell(&mut self, id: &str, running: &[String], now: Instant) -> Vec<String> {
        self.told
            .retain(|(s, task), _| s != id || running.contains(task));
        let halted = self.halted.contains_key(id);
        let mut tell = Vec::new();
        for task in running {
            let key = (id.to_string(), task.clone());
            match self.told.get_mut(&key) {
                Some((_, last)) if now.saturating_duration_since(*last) < AGAIN => continue,
                Some((_, last)) => *last = now,
                None if halted => {
                    self.told.insert(key, (now, now));
                }
                None => continue,
            }
            tell.push(task.clone());
        }
        tell
    }

    /// Whether session `id`, halted yet, has a task that will not end. One
    /// prompted since is at work for the human again and never ended.
    fn stuck(&self, id: &str, now: Instant) -> bool {
        self.halted.contains_key(id)
            && (self.told.iter()).any(|((s, _), (first, _))| {
                s == id && now.saturating_duration_since(*first) >= STUCK
            })
    }

    fn forget(&mut self, id: &str) {
        self.halted.remove(id);
        self.told.retain(|(s, _), _| s != id);
    }
}

thread_local! {
    static HALTS: RefCell<Halts> = RefCell::new(Halts::default());
}

fn halts<R>(f: impl FnOnce(&mut Halts) -> R) -> R {
    HALTS.with(|h| f(&mut h.borrow_mut()))
}

/// A line of session `id`'s stream as it comes, before `folio` reads it.
/// Every turn begins with an init, one the CLI begins by itself too.
pub(super) fn tap(id: &str, line: &str, folio: &Folio) {
    let may_be = line.contains("\"init\"") || line.contains("\"result\"");
    if !may_be || !halts(|h| h.halted.contains_key(id)) {
        return;
    }
    let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else {
        return;
    };
    if v["type"] == "result" {
        halts(|h| h.ended(id));
    } else if v["type"] == "system"
        && v["subtype"] == "init"
        && halts(|h| h.begins(id, folio.busy, !folio.queued.is_empty()))
    {
        crate::app::wake();
    }
}

impl App {
    /// The human stopped the Hireling: every session of its is halted, its
    /// turn and what it has in the background.
    pub(super) fn hireling_halt(&mut self) {
        for id in self.hireling_sessions() {
            // One the CLI began by itself is no turn the Folio knows of,
            // so all are told, and a brain at one goes on later as one cut.
            let busy = crate::folio::busy(&id);
            if !busy && self.mid_turn(&id) {
                goals::cut(&id);
            }
            crate::folio::interrupt(&id);
            halts(|h| h.halted.insert(id, busy));
        }
        self.hireling_halt_tend();
    }

    /// Once per wake and per tick: the turns halted sessions began by
    /// themselves are cut, and what a stop left running is seen to its end.
    pub(super) fn hireling_halt_tend(&mut self) {
        for id in halts(|h| std::mem::take(&mut h.begun)) {
            // A brain is told to go on by the word that ends the stop.
            goals::cut(&id);
            crate::folio::interrupt(&id);
        }
        if halts(|h| h.halted.is_empty() && h.told.is_empty()) {
            return;
        }
        let now = Instant::now();
        for id in self.hireling_sessions() {
            let running = crate::folio::background(&id);
            for task in halts(|h| h.tell(&id, &running, now)) {
                crate::folio::stop_task(&id, &task);
            }
            if halts(|h| h.stuck(&id, now)) {
                eprintln!("horadric: {id} did not stop its background work, so it is ended");
                self.hireling_halt_end(&id);
            }
        }
        // Gone by whoever's doing: its id may be another's one day.
        halts(|h| {
            h.halted.retain(|id, _| self.folios.contains_key(id));
            h.told.retain(|(id, _), _| self.folios.contains_key(id));
        });
    }

    /// Ends session `id`, whose background work will not stop: its host
    /// ends all it started. The next sentence, task or goal starts another.
    fn hireling_halt_end(&mut self, id: &str) {
        halts(|h| h.forget(id));
        if doer::is_doer(id) {
            return self.hireling_doer_drop(id);
        }
        self.hireling_end(id);
        if talker::is_talker(id) && with(|s| s.talker.as_deref() == Some(id)) {
            with(|s| {
                s.talker = None;
                s.rotated = Some(id.to_string());
                s.turn_out = false;
                s.superseded = false;
                s.cut_out = false;
                s.current = None;
            });
        }
    }

    fn hireling_sessions(&self) -> Vec<String> {
        (self.folios.keys())
            .filter(|id| self.hireling_owns(id))
            .cloned()
            .collect()
    }

    fn mid_turn(&self, id: &str) -> bool {
        (self.shared.registry.lock()).is_ok_and(|r| r.get(id).is_some_and(|s| s.phase.mid_turn()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn a_stopped_sessions_own_turn_is_cut_until_a_prompt_goes() {
        let mut h = Halts::default();
        // Never stopped: what it begins by itself is its own affair.
        assert!(!h.begins("Hireling-1", false, false));
        h.halted.insert("Hireling-1".into(), false);
        assert!(h.begins("Hireling-1", false, false));
        assert!(h.begins("Hireling-1", false, false), "and the next one too");
        assert!(!h.begins("fix-it-2", false, false), "another session's");
        assert!(!h.begins("Hireling-1", true, false), "the human's words");
        assert!(!h.begins("Hireling-1", false, false));
        assert_eq!(h.begun, ["Hireling-1", "Hireling-1"]);
    }

    #[test]
    fn a_turn_begun_while_the_cut_one_ends_is_no_prompts() {
        let mut h = Halts::default();
        h.halted.insert("a".into(), true);
        assert!(h.begins("a", true, false), "busy with the cut one still");
        h.ended("a");
        assert!(
            !h.begins("a", true, false),
            "busy with what they said since"
        );
        h.halted.insert("a".into(), true);
        assert!(!h.begins("a", true, true), "their words wait behind it");
    }

    #[test]
    fn only_a_stopped_sessions_tasks_are_told_to_stop() {
        let mut h = Halts::default();
        let t = Instant::now();
        let running = ids(&["b1", "b2"]);
        assert!(h.tell("a", &running, t).is_empty());
        h.halted.insert("a".into(), false);
        assert_eq!(h.tell("a", &running, t), running);
        assert!(
            h.tell("b", &running, t).is_empty(),
            "the same ids elsewhere"
        );
        // Told again only once it had its time.
        assert!(h.tell("a", &running, t + AGAIN / 2).is_empty());
        assert_eq!(h.tell("a", &ids(&["b2"]), t + AGAIN), ["b2"]);
        // Prompted since: what the stop left still ends, what it starts now
        // is wanted.
        h.halted.remove("a");
        assert_eq!(h.tell("a", &ids(&["b2", "b3"]), t + AGAIN * 2), ["b2"]);
    }

    #[test]
    fn a_session_is_ended_only_for_work_that_will_not_end() {
        let mut h = Halts::default();
        let t = Instant::now();
        h.halted.insert("a".into(), false);
        h.halted.insert("b".into(), false);
        h.tell("a", &ids(&["b1"]), t);
        assert!(!h.stuck("a", t + STUCK / 2));
        assert!(h.stuck("a", t + STUCK));
        assert!(!h.stuck("b", t + STUCK), "it has nothing running");
        h.tell("a", &[], t + STUCK);
        assert!(!h.stuck("a", t + STUCK), "it ended after all");
        h.tell("a", &ids(&["b1"]), t);
        h.halted.remove("a");
        assert!(!h.stuck("a", t + STUCK), "at work for the human again");
    }
}
