//! The hand over to the doer, the app's side (docs/plan/skydive.md,
//! step 6). The talker, on a fast model, calls `hireling_hand_over` with a
//! task and the programs it is about; the app starts the doer, a second
//! Hireling session on a strong model in the same folder and under the
//! same rules (the same tools but the hand over, `HORADRIC_HIRELING`, no
//! Bypass), and lends it the talker's grants for those programs (see
//! [`horadric_core::hireling_grants`] for the rule, `takeover.rs` for
//! where it is kept). While it works, each new line of its tile goes to
//! the orb. When its turn ends, when it is stopped, when it has been quiet
//! for 15 minutes or when the PC locks, the loan ends and the talker is
//! told what came of it, so it says it.
//!
//! The doer shows on the stage in the Hireling's project like any
//! session, but is not brought forward: the human is in the program it
//! works in. One doer at a time; the one before is ended when the next
//! starts, so finished doers do not pile up as tiles.
//!
//! The models of both sessions are settings, kept with the app's state
//! (`hireling_talker_model`, `hireling_doer_model`).

use std::cell::RefCell;
use std::time::Instant;

use horadric_core::hireling_grants::{self as loans, Doer, End};
use horadric_core::hireling_models as models;
use horadric_hooks::listener::BrowserCall;
use serde_json::{json, Value};

use super::super::{App, SessionSpec, Workplace};
use super::talker;
use crate::orb::{self, OrbState};

/// The start of a doer's id, so it is never read as the talker's.
const DOER_ID: &str = "Hireling-doer";

/// What a doer's tile is called.
const DOER_NAME: &str = "Hireling doer";

/// Why a second hand over for one sentence of the human's is refused.
const ONCE: &str = "A task was handed to the doer already since the user last spoke. Tell the \
    user in a sentence what came of it, and wait for what they say next.";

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
    /// The doer before the one at work, ended when the next one starts.
    last: Option<String>,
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
/// after the default. A model set by hand in the state file stands too.
pub(crate) const MODEL_CHOICES: [(&str, &str); 3] = [
    ("claude-haiku-5-5", "Haiku 5.5"),
    ("claude-sonnet-5-5", "Sonnet 5.5"),
    ("claude-opus-5-5", "Opus 5.5"),
];

/// A model's label, by its id.
fn label_of(model: &str) -> String {
    (MODEL_CHOICES.iter())
        .find(|(id, _)| *id == model)
        .map_or(model.to_string(), |(_, label)| label.to_string())
}

/// The Settings list for a session's model: the default first, named,
/// then each choice. With the place of `saved` in it.
pub(crate) fn model_list(saved: Option<&str>, default: &str) -> (Vec<String>, usize) {
    let mut labels = vec![format!("Default, {}", label_of(default))];
    labels.extend(MODEL_CHOICES.iter().map(|(_, l)| l.to_string()));
    let at = saved.and_then(|m| MODEL_CHOICES.iter().position(|(id, _)| *id == m));
    (labels, at.map_or(0, |i| i + 1))
}

/// What the Settings row shows for a session's model.
pub(crate) fn model_shown(saved: Option<&str>, default: &str) -> String {
    match saved {
        Some(m) => label_of(m),
        None => format!("Default, {}", label_of(default)),
    }
}

/// The model picked at place `i` of [`model_list`]: None for the default.
pub(crate) fn model_picked(i: usize) -> Option<String> {
    i.checked_sub(1)
        .and_then(|i| MODEL_CHOICES.get(i))
        .map(|(id, _)| id.to_string())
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

/// Whether session `id` is a doer, not the talker.
pub(crate) fn is_doer(id: &str) -> bool {
    horadric_core::session::made_from(id, DOER_ID)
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

    /// Starts the doer on `body`'s task, lending it the talker's grants
    /// for the programs named. What the talker is told back.
    fn hireling_hand_over(&mut self, asker: &str, body: &Value) -> Result<String, String> {
        let task = body["task"].as_str().unwrap_or_default().trim().to_string();
        let named: Vec<String> = (body["programs"].as_array().into_iter().flatten())
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect();
        let is_talker = self.hireling_owns(asker) && talker::is_talker(asker) && !is_doer(asker);
        let talker = is_talker.then_some(asker);
        loans::may_hand_over(self.takeover.loan(), asker, talker, &task)
            .map_err(|e| e.text().to_string())?;
        if super::with(|s| s.handed) {
            return Err(ONCE.to_string());
        }
        let dir = talker::folder().ok_or("the Hireling has no folder to work in")?;
        if let Some(before) = watch(|w| w.last.take()) {
            self.end(&before);
        }
        let lent = self.takeover.lend(asker, &task, &named);
        let id = self.unique_id(DOER_ID);
        let started = self.start_session(SessionSpec {
            id: Some(id),
            name: Some(DOER_NAME.into()),
            args: models::doer_args(&doer_model(), &horadric_hooks::install::enabled_plugins()),
            prompt: Some(loans::doer_prompt(&task, &lent)),
            place: Workplace::Here,
            chat: true,
            show: false,
            quiet: true,
            // The talker's rolling turn: a task is a step of the sentence
            // that handed it over, and its model calls are timed in it.
            trace: talker::rolling_turn(),
            ..SessionSpec::new(dir, true)
        });
        let id = match started {
            Ok(id) => id,
            Err(e) => {
                self.takeover.loan_end();
                return Err(format!("The doer could not start: {e}. Tell the user."));
            }
        };
        let line = match self.takeover.loan_mut() {
            Some(h) => {
                h.doer = id.clone();
                h.orb_line()
            }
            None => String::new(),
        };
        watch(|w| {
            *w = Watch {
                last: Some(id),
                ..Watch::default()
            }
        });
        super::with(|s| s.handed = true);
        orb::set_state(OrbState::Acting);
        orb::set_line(&line);
        let names: Vec<String> = lent.iter().map(loans::Program::name).collect();
        let may = match names.is_empty() {
            true => "It asks the user before it uses a program.".to_string(),
            false => format!(
                "It may operate {} as you could; you may only look at them until it is done.",
                names.join(", ")
            ),
        };
        Ok(format!(
            "Handed to the doer. {may} Tell the user in a few words that it is on it. You will \
             be told what it did when it is done."
        ))
    }

    /// Once a tick while a task is handed over: the doer's new lines to
    /// the orb, and the loan's end when its turn ends, it is stopped, it
    /// has been quiet too long or the PC is locked.
    pub(crate) fn hireling_doer_tend(&mut self) {
        let Some(doer) = self.takeover.loan().map(|h| h.doer.clone()) else {
            return;
        };
        let seen = (self.shared.registry.lock().ok()).map(|r| {
            let s = r.get(&doer);
            (
                Doer::of(s.map(|s| &s.phase)),
                s.map(|s| s.last_line.clone()).unwrap_or_default(),
                s.and_then(|s| s.last_turn.clone()),
            )
        });
        let Some((state, line, said)) = seen else {
            return;
        };
        let now = Instant::now();
        let moved = watch(|w| std::mem::replace(&mut w.line, line.clone()) != line);
        if let Some(h) = self.takeover.loan_mut() {
            let working = state == Doer::Working;
            if moved || (working && !h.worked) {
                h.touched(now, working);
            }
        }
        if moved && !line.trim().is_empty() && state == Doer::Working {
            orb::set_state(OrbState::Acting);
            orb::set_line(&format!("Doer: {}", line.trim()));
        }
        let stopped = watch(|w| w.stopped);
        let locked = self.away.locked();
        let end = (self.takeover.loan()).and_then(|h| h.end(now, state, stopped, locked));
        if let Some(end) = end {
            self.hireling_hand_back(end, said.as_deref().unwrap_or_default());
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

    /// The touch, the double Esc or the talk chord while the doer acts:
    /// its turn is cut, and the next tick hands the programs back to the
    /// talker as stopped. False when no doer was at work.
    pub(crate) fn hireling_stop_doer(&mut self) -> bool {
        let Some(doer) = self.hireling_doer_acting() else {
            return false;
        };
        watch(|w| w.stopped = true);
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
        });
        // The loan is over, so whatever the doer still does is done
        // without the talker's grants: its turn is cut, not left to run.
        if matches!(end, End::Quiet | End::Locked) {
            self.interrupt(&h.doer);
        }
        let first = said.lines().find(|l| !l.trim().is_empty()).unwrap_or("");
        let shown = match end {
            End::Done if !first.is_empty() => format!("Doer done: {}", first.trim()),
            End::Done => "The doer is done.".to_string(),
            End::Stopped => "The doer was stopped.".to_string(),
            End::Quiet => "The doer was quiet too long and was stopped.".to_string(),
            End::Locked => "The PC locked, so the doer was stopped.".to_string(),
            End::Gone => "The doer's session closed.".to_string(),
        };
        orb::set_state(OrbState::Thinking);
        orb::set_line(&shown);
        let told = loans::back_line(end, &h.task, said);
        if self.send_prompt(&h.talker, &told) {
            super::prompted();
        } else {
            // No talker to say it: the orb's line is all there is.
            orb::set_state(OrbState::Idle);
        }
    }
}
