//! The hand over to the doer, the app's side (docs/plan/skydive.md,
//! step 6). The talker, on a fast model, calls `hireling_hand_over` with a
//! task and the programs it is about; the app starts the doer, a second
//! Hireling session on a strong model in the same folder and under the
//! same rules (the same tools but the hand over, `HORADRIC_HIRELING`, no
//! Bypass), and lends it the talker's hold on those programs (see
//! [`horadric_core::hireling_grants`] for the rule, `takeover.rs` for
//! where it is kept). While it works, each new line of its tile goes to
//! the orb. When its turn ends, when it is stopped, or when it hangs, the
//! loan ends and the talker is told what came of it, so it says it. A lock
//! ends nothing: a task goes on, and only what needs the human's own
//! desktop fails there.
//!
//! One doer, kept warm between tasks ([`horadric_core::hireling_doer`]
//! has the rules): started without a prompt when the orb comes up, so no
//! model is called and even the first task finds it up; each task sent
//! into it as a new prompt, so it keeps its context, its prompt cache and
//! what it found of the screen; rotated by the talker's rule, ended when
//! the orb has been away long and nothing was asked of it. A task handed over after
//! the human spoke again stops the one on and takes its place; one more
//! for the same sentence is queued and goes when the one on is done. The
//! turn that tells a report may hand over the next step, for so many tasks
//! since the human's last word ([`doers::Chain`]). Never two doers:
//! one left by a reload is taken up, any second one ended.
//!
//! The models of both sessions are settings, kept with the app's state
//! (`hireling_talker_model`, `hireling_doer_model`).

use std::cell::RefCell;
use std::time::{Instant, SystemTime};

use horadric_core::hireling_doer::{self as doers, Arrives, Between, Starts, Turn, Why};
use horadric_core::hireling_grants::{self as loans, Doer, End, NotHanded};
use horadric_core::hireling_models as models;
use horadric_core::usage;
use horadric_hooks::listener::BrowserCall;
use serde_json::{json, Value};

use super::super::{App, SessionSpec, Workplace};
use super::talker;
use crate::orb::{self, OrbState};

/// The start of a doer's id, so it is never read as the talker's.
const DOER_ID: &str = "Hireling-doer";

/// What a doer's tile is called.
const DOER_NAME: &str = "Hireling doer";

/// A task handed over while the doer was on one for the same sentence,
/// waiting its turn.
struct Queued {
    asker: String,
    task: String,
    named: Vec<String>,
}

/// What the talker is told of tasks asked for that no doer has, so none
/// is lost without a word.
fn still_to_do<'a>(queued: impl Iterator<Item = &'a String>) -> String {
    let tasks: Vec<String> = queued.map(|t| format!("\"{t}\"")).collect();
    format!("Still to do, and not with the doer: {}.", tasks.join(", "))
}

/// The settings as the human set them, None for the defaults.
#[derive(Default)]
struct Models {
    talker: Option<String>,
    doer: Option<String>,
}

/// What the app watched of the doer, beside the loan in `takeover.rs`.
#[derive(Default)]
struct Watch {
    /// Its tile's line as last sent to the orb.
    line: String,
    /// The human stopped it: the next look ends the loan as stopped.
    stopped: bool,
    /// The warm doer's session, with a task or without.
    doer: Option<String>,
    /// When it was started or taken up, for [`doers::COMING_UP`].
    started: Option<Instant>,
    /// It has taken prompts since it was started.
    up: bool,
    /// It had a task since it was started, so the next says that one is
    /// over.
    tasked: bool,
    /// The task's prompt, until the doer takes it: still coming up, or
    /// still ending the turn a newer task stopped.
    pending: Option<String>,
    /// When the task's prompt went, None until it did.
    sent: Option<SystemTime>,
    /// The doer's last words before the task, to tell its own from them.
    said_before: Option<String>,
    /// When its turn was last seen running, or the prompt went.
    ran: Option<Instant>,
    /// When its last task ended or it came up, for the rotation's quiet.
    rested: Option<Instant>,
    /// Since when the orb is away.
    orb_away: Option<Instant>,
    /// Its last task was cut short, so the next is told not to go on
    /// with it.
    cut: bool,
    starts: Starts,
    /// The tasks handed over since the human's last word.
    chain: doers::Chain,
    /// Tasks waiting for the one on to be done, the oldest first.
    queued: Vec<Queued>,
}

thread_local! {
    static MODELS: RefCell<Models> = RefCell::new(Models::default());
    static WATCH: RefCell<Watch> = RefCell::new(Watch::default());
}

fn watch<R>(f: impl FnOnce(&mut Watch) -> R) -> R {
    WATCH.with(|w| f(&mut w.borrow_mut()))
}

/// The settings as the saved state holds them, read once at start.
pub(crate) fn set_models_saved(talker: Option<String>, doer: Option<String>) {
    MODELS.with(|m| *m.borrow_mut() = Models { talker, doer });
}

/// The settings for the saved state: None where the default stands.
pub(crate) fn models_saved() -> (Option<String>, Option<String>) {
    MODELS.with(|m| {
        let m = m.borrow();
        (m.talker.clone(), m.doer.clone())
    })
}

/// The models the Settings window offers each session, by id and label,
/// after the default: the newest of each family Claude Code offered last,
/// each family it lacks from the built in list ([`usage::model_families`]),
/// so a new model is offered without a build.
fn model_choices() -> Vec<(String, String)> {
    usage::model_families()
}

/// A model's label, by its id. An alias such as `opus` reads as "Opus".
fn label_of(model: &str) -> String {
    (model_choices().into_iter())
        .find(|(id, _)| id == model)
        .map_or_else(|| usage::pretty_id(model), |(_, label)| label)
}

thread_local! {
    /// The model ids of the list last shown, in its order after the
    /// default, so a pick is read against what the human saw even when
    /// the CLI's list changed while it was open.
    static SHOWN: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

/// The Settings list for a session's model: the default first, named,
/// then each choice, and `saved` as its own line when it is none of them
/// ([`models::choices_keeping`]). With the place of `saved` in it.
pub(crate) fn model_list(saved: Option<&str>, default: &str) -> (Vec<String>, usize) {
    let (choices, at) = models::choices_keeping(model_choices(), saved, label_of);
    let mut labels = vec![format!("Default, newest {}", label_of(default))];
    labels.extend(choices.iter().map(|(_, l)| l.clone()));
    SHOWN.with(|s| *s.borrow_mut() = choices.into_iter().map(|(id, _)| id).collect());
    (labels, at.map_or(0, |i| i + 1))
}

/// What the Settings row shows for a session's model.
pub(crate) fn model_shown(saved: Option<&str>, default: &str) -> String {
    match saved {
        Some(m) => label_of(m),
        None => format!("Default, newest {}", label_of(default)),
    }
}

/// The model picked at place `i` of the list [`model_list`] last gave:
/// None for the default.
pub(crate) fn model_picked(i: usize) -> Option<String> {
    let i = i.checked_sub(1)?;
    SHOWN.with(|s| s.borrow().get(i).cloned())
}

/// Sets the talker's model, or the doer's, from the Settings window.
pub(crate) fn set_model(doer: bool, model: Option<String>) {
    MODELS.with(|m| {
        let mut m = m.borrow_mut();
        match doer {
            true => m.doer = model,
            false => m.talker = model,
        }
    });
}

/// The talker's model, for its start's arguments
/// ([`models::talker_args`]).
pub(crate) fn talker_model() -> String {
    MODELS.with(|m| models::model_or(m.borrow().talker.as_deref(), models::TALKER_MODEL))
}

/// The doer's model.
pub(crate) fn doer_model() -> String {
    MODELS.with(|m| models::model_or(m.borrow().doer.as_deref(), models::DOER_MODEL))
}

/// The human said or typed something to the Hireling: a new chain of tasks
/// may begin ([`doers::Chain`]).
pub(super) fn human_spoke() {
    watch(|w| w.chain.human_spoke());
}

/// Whether session `id` is a doer, not the talker.
pub(crate) fn is_doer(id: &str) -> bool {
    horadric_core::session::made_from(id, DOER_ID)
}

/// Whether session `id`, of the project `key` the app knows it by, is the
/// Hireling's own, the talker or the doer, for the questions it is spared:
/// started by the app, and by its id no goal's brain. The caller has shown
/// the session's key.
pub(crate) fn own_session(key: &str, id: &str) -> bool {
    super::owns(id)
        && talker::is_folder(std::path::Path::new(key))
        && (talker::is_talker(id) || is_doer(id))
}

impl App {
    /// A `hireling.` call from `horadric mcp`. The caller has shown the
    /// session's key already.
    pub(crate) fn hireling_call(&mut self, op: &str, call: BrowserCall) {
        let answer = match op {
            "hireling.hand_over" => self.hireling_hand_over(&call.session, &call.body),
            _ => Err("unknown Hireling call".to_string()),
        };
        match answer {
            Ok(text) => call.reply.send(json!({ "text": text })),
            Err(e) => call.reply.send(json!({ "error": e })),
        }
    }

    /// Sends `body`'s task into the warm doer, starting it when none is
    /// up, and lends it the talker's hold on the programs named. What the
    /// talker is told back.
    fn hireling_hand_over(&mut self, asker: &str, body: &Value) -> Result<String, String> {
        // A call of the turn the human's stop cut may still come.
        if super::paused() {
            return Err(super::guard::PAUSED.to_string());
        }
        let task = body["task"].as_str().unwrap_or_default().trim().to_string();
        let named: Vec<String> = (body["programs"].as_array().into_iter().flatten())
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect();
        let is_talker = self.hireling_owns(asker) && talker::is_talker(asker) && !is_doer(asker);
        let talker = is_talker.then_some(asker);
        let spoke = !super::with(|s| s.handed);
        let mut superseded = None;
        let may = loans::may_hand_over(self.takeover.loan(), asker, talker, &task);
        if matches!(may, Ok(()) | Err(NotHanded::Busy)) {
            watch(|w| w.chain.take())?;
        }
        match may {
            Ok(()) => {}
            Err(NotHanded::Busy) if doers::arrives(true, spoke) == Arrives::Supersedes => {
                superseded = self.hireling_doer_supersede();
                loans::may_hand_over(self.takeover.loan(), asker, talker, &task)
                    .map_err(|e| e.text().to_string())?;
            }
            // More asked in the same sentence: done after the task on.
            Err(NotHanded::Busy) => {
                watch(|w| {
                    w.queued.push(Queued {
                        asker: asker.to_string(),
                        task,
                        named,
                    })
                });
                return Ok(
                    "Queued: the doer takes it when its task now is done. Tell the user \
                    in a few words that it is next. You will be told what it did."
                        .to_string(),
                );
            }
            Err(e) => return Err(e.text().to_string()),
        }
        let told = self.hireling_doer_give(asker, &task, &named, superseded)?;
        super::with(|s| s.handed = true);
        Ok(told)
    }

    /// Gives the doer `task`, its loan the talker `asker`'s hold on the
    /// programs `named`. What the talker is told back.
    fn hireling_doer_give(
        &mut self,
        asker: &str,
        task: &str,
        named: &[String],
        superseded: Option<String>,
    ) -> Result<String, String> {
        let doer = self.hireling_doer_up(Why::Task)?;
        let lent = self.takeover.lend(asker, task, named);
        let line = match self.takeover.loan_mut() {
            Some(h) => {
                h.doer = doer.clone();
                h.orb_line()
            }
            None => String::new(),
        };
        let (now_line, said_before) = (self.shared.registry.lock().ok())
            .and_then(|r| {
                r.get(&doer)
                    .map(|s| (s.last_line.clone(), s.last_turn.clone()))
            })
            .unwrap_or_default();
        let first = watch(|w| !std::mem::replace(&mut w.tasked, true));
        let prompt = loans::doer_prompt(task, &lent);
        let cut = watch(|w| std::mem::take(&mut w.cut)) || superseded.is_some();
        let prompt = doers::task_prompt(&prompt, first, cut);
        watch(|w| {
            w.pending = Some(prompt);
            w.sent = None;
            w.ran = None;
            w.stopped = false;
            // What the doer said for the task before is not this one's
            // progress, so the orb waits for a new line.
            w.line = now_line;
            w.said_before = said_before;
        });
        self.hireling_doer_send();
        orb::float::set_handed(true);
        orb::set_state(OrbState::Acting);
        orb::set_line(&line);
        let before = match superseded {
            Some(t) => format!("Its task before, \"{t}\", was stopped for this one. "),
            None => String::new(),
        };
        Ok(format!(
            "Handed to the doer. {before}Tell the user in a few words that it is on it. \
             You will be told what it did when it is done."
        ))
    }

    /// The human spoke again while the doer was on a task, and the talker
    /// handed over a new one: the newest sentence wins. The old task's
    /// turn is cut and its loan ended without a report, since the talker
    /// is told in the new task's answer. The old task, if any.
    fn hireling_doer_supersede(&mut self) -> Option<String> {
        let h = self.takeover.loan_end()?;
        let sent = watch(|w| {
            w.stopped = false;
            w.pending = None;
            // What the sentence before queued goes with its task.
            w.queued.clear();
            w.rested = Some(Instant::now());
            w.sent.take().is_some()
        });
        if sent {
            self.interrupt(&h.doer);
        }
        Some(h.task)
    }

    /// The warm doer, started when none is up. One a reload left running
    /// is taken up rather than a second started beside it.
    fn hireling_doer_up(&mut self, why: Why) -> Result<String, String> {
        if let Some(id) = watch(|w| w.doer.clone()) {
            let coming =
                watch(|w| !w.up && w.started.is_some_and(|t| t.elapsed() < doers::COMING_UP));
            if coming || crate::folio::running(&id) {
                return Ok(id);
            }
            self.hireling_doer_drop(&id);
        }
        let found: Vec<String> = (self.folios.keys())
            .filter(|id| self.hireling_owns(id) && is_doer(id) && crate::folio::running(id))
            .cloned()
            .collect();
        if let Some((first, rest)) = found.split_first() {
            for other in rest {
                self.hireling_end(other);
            }
            watch(|w| {
                w.doer = Some(first.clone());
                w.started = Some(Instant::now());
                w.up = false;
                // It may hold tasks from before the reload.
                w.tasked = true;
            });
            return Ok(first.clone());
        }
        let now = Instant::now();
        watch(|w| w.starts.may(now, why)).map_err(|e| e.text().to_string())?;
        let dir =
            talker::folder().ok_or("The Hireling has no folder to work in. Tell the user.")?;
        watch(|w| w.starts.started(now));
        let id = self.unique_id(DOER_ID);
        super::own(&id);
        // No prompt: the CLI comes up and waits, and no model is called
        // until a task is sent.
        let started = self.start_session(SessionSpec {
            id: Some(id),
            name: Some(DOER_NAME.into()),
            args: models::doer_args(&doer_model(), &horadric_hooks::install::enabled_plugins()),
            place: Workplace::Here,
            chat: true,
            show: false,
            quiet: true,
            // The talker's rolling turn: a task is a step of the sentence
            // that handed it over, and its model calls are timed in it.
            trace: talker::rolling_turn(),
            ..SessionSpec::new(dir, true)
        });
        match started {
            Ok(id) => {
                watch(|w| {
                    w.doer = Some(id.clone());
                    w.started = Some(now);
                    w.up = false;
                    w.tasked = false;
                });
                Ok(id)
            }
            Err(e) => {
                watch(|w| w.starts.failed());
                Err(format!(
                    "The doer could not start: {e}. Do the task yourself, with your own tools."
                ))
            }
        }
    }

    /// The orb came up: the doer starts warm beside the talker, so the
    /// first task finds it up. Nothing is said when it can not: a task
    /// that needs it says why.
    pub(crate) fn hireling_doer_warm(&mut self) {
        if self.away.locked() {
            return;
        }
        if let Err(e) = self.hireling_doer_up(Why::Warm) {
            eprintln!("horadric: the Hireling's doer was not warmed: {e}");
        }
    }

    /// Ends the doer's session, what it said handed to the memory first:
    /// its last turn may have no hook left to come. A loan on it ends as
    /// gone at the next look.
    pub(super) fn hireling_doer_drop(&mut self, id: &str) {
        self.hireling_end(id);
        watch(|w| {
            if w.doer.as_deref() == Some(id) {
                w.doer = None;
                w.started = None;
                w.up = false;
                w.tasked = false;
                w.pending = None;
                w.sent = None;
            }
        });
    }

    /// The task's prompt into the doer, once it takes prompts and no turn
    /// of its own runs: a turn a newer task stopped is let end first, so
    /// its end is never read as the new task's.
    fn hireling_doer_send(&mut self) {
        let Some(doer) = watch(|w| w.doer.clone()) else {
            return;
        };
        if !crate::folio::ready(&doer) || crate::folio::busy(&doer) {
            return;
        }
        let Some(prompt) = watch(|w| w.pending.clone()) else {
            return;
        };
        if !self.send_prompt(&doer, &prompt) {
            return;
        }
        let now = Instant::now();
        watch(|w| {
            w.pending = None;
            w.sent = Some(SystemTime::now());
            w.ran = Some(now);
        });
        // Its turn begins now: the next time it is idle, the task is over.
        if let Some(h) = self.takeover.loan_mut() {
            h.touched(now, true);
        }
    }

    /// Once a tick, task or not: whether the doer came up or failed to,
    /// and between tasks whether it is kept, rotated or ended.
    fn hireling_doer_life(&mut self) {
        let now = Instant::now();
        let orb_up = orb::window().is_some();
        watch(|w| match orb_up {
            true => w.orb_away = None,
            false => {
                w.orb_away.get_or_insert(now);
            }
        });
        let Some(id) = watch(|w| w.doer.clone()) else {
            return;
        };
        let (up, started) = watch(|w| (w.up, w.started));
        if !up {
            if crate::folio::ready(&id) {
                watch(|w| {
                    w.up = true;
                    w.rested = Some(now);
                    w.starts.came_up();
                });
            } else if started.is_none_or(|t| now.saturating_duration_since(t) >= doers::COMING_UP) {
                // Not started again on its own: only a task tries once more.
                watch(|w| w.starts.failed());
                self.hireling_doer_drop(&id);
            }
            return;
        }
        if !crate::folio::running(&id) {
            // It went away by no doing of the app's: as a failed start, so
            // nothing restarts it unasked.
            watch(|w| w.starts.failed());
            self.hireling_doer_drop(&id);
            return;
        }
        if self.takeover.loan().is_some() {
            return;
        }
        let context = (self.shared.registry.lock().ok())
            .and_then(|r| r.get(&id).and_then(|s| s.status.as_ref()?.context));
        let (quiet, away) = watch(|w| {
            let since = |t: Option<Instant>| t.map(|t| now.saturating_duration_since(t));
            (since(w.rested).unwrap_or_default(), since(w.orb_away))
        });
        match doers::between(context, quiet, away) {
            Between::Keep => {}
            Between::End => self.hireling_doer_drop(&id),
            Between::Rotate => {
                self.hireling_doer_drop(&id);
                if orb_up {
                    if let Err(e) = self.hireling_doer_up(Why::Rotate) {
                        eprintln!("horadric: the Hireling's doer was not rotated: {e}");
                    }
                }
            }
        }
    }

    /// Once a tick: the doer's life, and while a task is handed over its
    /// new lines to the orb, and the loan's end when its turn ends, it is
    /// stopped or it hangs. Then the
    /// orb's little stones circle for as long as a task is out, since the
    /// talker goes quiet once it has handed one over.
    pub(crate) fn hireling_doer_tend(&mut self) {
        self.hireling_doer_tend_task();
        orb::float::set_handed(self.hireling_doer_acting().is_some());
    }

    fn hireling_doer_tend_task(&mut self) {
        self.hireling_doer_life();
        let Some(doer) = self.takeover.loan().map(|h| h.doer.clone()) else {
            return;
        };
        // Stopped, its loan ends below, and nothing goes to it first.
        if !watch(|w| w.stopped) {
            self.hireling_doer_send();
        }
        let seen = (self.shared.registry.lock().ok()).map(|r| {
            let s = r.get(&doer);
            (
                Doer::of(s.map(|s| &s.phase)) == Doer::Idle,
                s.map_or(SystemTime::UNIX_EPOCH, |s| s.since),
                s.map(|s| s.last_line.clone()).unwrap_or_default(),
                s.and_then(|s| s.last_turn.clone()),
                s.is_some_and(|s| {
                    let open = s.band.main.iter().any(|m| m.end.is_none());
                    doers::shows_life(open, s.heard_at.and_then(|t| t.elapsed().ok()))
                }),
            )
        });
        let Some((settled, since, line, last, alive)) = seen else {
            return;
        };
        let now = Instant::now();
        // Still coming up it may not run yet; one that never does is
        // dropped by its life above, which ends the loan here as gone.
        let (ours, up) = watch(|w| (w.doer.as_deref() == Some(doer.as_str()), w.up));
        let busy = crate::folio::busy(&doer);
        let sent = watch(|w| {
            if busy {
                w.ran = Some(now);
            }
            w.sent
                .map(|t| (t, w.ran.map(|r| now.saturating_duration_since(r))))
        });
        let mut said = String::new();
        let state = match sent {
            _ if !ours || (up && !crate::folio::running(&doer)) => Doer::Gone,
            // Its prompt waits: not begun, so not over.
            None => Doer::Idle,
            Some((at, quiet)) => {
                match doers::turn(at, busy, settled, since, quiet.unwrap_or_default()) {
                    Turn::Running => Doer::Working,
                    Turn::Over { fresh } => {
                        let before = watch(|w| w.said_before.clone());
                        // Without the hook's word the last words are told only
                        // when they changed since the task was sent.
                        if fresh || last != before {
                            said = last.unwrap_or_default();
                        }
                        Doer::Idle
                    }
                }
            }
        };
        let moved = watch(|w| std::mem::replace(&mut w.line, line.clone()) != line);
        if let Some(h) = self.takeover.loan_mut() {
            let working = state == Doer::Working;
            // At work it goes on however long it takes: only one that
            // shows no life for the loan's quiet hangs.
            if moved || (working && (alive || !h.worked)) {
                h.touched(now, working);
            }
        }
        if moved && !line.trim().is_empty() && state == Doer::Working {
            orb::set_state(OrbState::Acting);
            orb::set_line(&format!("Doer: {}", line.trim()));
        }
        let stopped = watch(|w| w.stopped);
        // A lock ends no task: the human sent it from a phone, or left it
        // running.
        let end = (self.takeover.loan()).and_then(|h| h.end(now, state, stopped));
        if let Some(end) = end {
            self.hireling_hand_back(end, &said);
        }
    }

    /// The session that has the Hireling's hands now: the doer while a
    /// task is handed over, else None and it is the talker's. For the
    /// stops, which stop whichever acts, and the orb, which shows it.
    pub(crate) fn hireling_doer_acting(&self) -> Option<String> {
        self.takeover
            .loan()
            .map(|h| h.doer.clone())
            .filter(|d| !d.is_empty())
    }

    /// The human's stop (Esc twice, the talk chord, "stop") while the doer acts:
    /// its turn is cut, not its session, and the next tick hands the
    /// programs back to the talker as stopped. False when no doer was at
    /// work.
    pub(crate) fn hireling_stop_doer(&mut self) -> bool {
        let Some(doer) = self.hireling_doer_acting() else {
            return false;
        };
        watch(|w| {
            w.stopped = true;
            // Not gone yet, it never goes, nor what waits behind it.
            w.pending = None;
            w.queued.clear();
        });
        self.interrupt(&doer);
        true
    }

    /// Ends the loan as `end` says, and tells the talker what the doer
    /// `said` last, so it can say it.
    fn hireling_hand_back(&mut self, end: End, said: &str) {
        let Some(h) = self.takeover.loan_end() else {
            return;
        };
        watch(|w| {
            w.stopped = false;
            w.line.clear();
            w.pending = None;
            w.sent = None;
            w.rested = Some(Instant::now());
            w.cut = end != End::Done;
        });
        // It hangs, so no interrupt reaches it: its session is ended, and
        // the next task starts a fresh one.
        if end == End::Quiet {
            self.hireling_doer_drop(&h.doer);
        }
        let first = said.lines().find(|l| !l.trim().is_empty()).unwrap_or("");
        let shown = match end {
            End::Done if !first.is_empty() => format!("Doer done: {}", first.trim()),
            End::Done => "The doer is done.".to_string(),
            End::Stopped => "The doer was stopped.".to_string(),
            End::Quiet => "The doer hung and was ended.".to_string(),
            End::Gone => "The doer's session closed.".to_string(),
        };
        orb::float::set_handed(false);
        // Stopped, the orb goes on saying so: nobody thinks of a report
        // that is held until the human speaks.
        if !super::paused() {
            orb::set_state(OrbState::Thinking);
            orb::set_line(&shown);
        }
        // A task the human stopped takes what waited behind it along: they
        // stopped the run, not one step of it. One that hung does not. A
        // session that closed may have been closed by them, so no other is
        // started for what waited: the talker is told of it instead.
        let (next, left) = watch(|w| match end {
            End::Stopped => {
                w.queued.clear();
                (None, Vec::new())
            }
            End::Gone => (None, std::mem::take(&mut w.queued)),
            _ => {
                let next = (!w.queued.is_empty()).then(|| w.queued.remove(0));
                (next, Vec::new())
            }
        });
        let mut told = loans::back_line(end, &h.task, said);
        if !left.is_empty() {
            told = format!("{told}\n{}", still_to_do(left.iter().map(|q| &q.task)));
        }
        if let Some(q) = next {
            told = match self.hireling_doer_give(&q.asker, &q.task, &q.named, None) {
                Ok(_) => format!(
                    "{told}\nThe next task asked for, \"{}\", went to the doer now. You will \
                     be told what it did.",
                    q.task
                ),
                // Told whole, and nothing left behind: a task still queued
                // would go off after some later one.
                Err(e) => {
                    let rest = watch(|w| std::mem::take(&mut w.queued));
                    let tasks = std::iter::once(&q.task).chain(rest.iter().map(|q| &q.task));
                    format!("{told}\n{} {e}", still_to_do(tasks))
                }
            };
        }
        // To whichever talker is there, not the one that handed over:
        // that one may have been ended for a new topic since.
        super::report(told, &h.task, said);
        self.hireling_report();
    }
}
