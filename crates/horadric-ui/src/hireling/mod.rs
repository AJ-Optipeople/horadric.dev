//! The Hireling's talker, the app's side (docs/plan/skydive.md, step 1):
//! one hidden, quiet Folio session behind the orb, started when the orb
//! is summoned and kept warm, so a sentence is a `send_prompt` into a
//! claude that is already up, not a new session.
//!
//! [`say`] is the one way in: the orb's typed text, dictation's final
//! words and a reflex that missed all come through it. Each sentence is a
//! trace turn of its own (a rolling turn, see
//! [`horadric_core::hireling_trace::rolling`]). The reply is read off the
//! talker's stream as it comes ([`tap`]), partial messages on, and each
//! sentence goes to the orb and the voice as soon as it ends.
//!
//! The rules the session lives under are its start's ([`talker`]): only
//! the takeover tools and the trail, Claude Code's own tools gone, no
//! Bypass, `HORADRIC_HIRELING` in its environment. The app's side of
//! them is [`guard`]: no programs that run as administrator, grants that
//! end after 15 minutes with no command or when the PC locks, and the
//! plate's Bypass never reaching it.
//!
//! The rest of the state is per thread, the thread that draws, as the
//! Folios' is. What other threads hand in ([`heard`], [`pause`],
//! [`interrupt`]) waits in [`INBOX`] for the app to be woken.

pub(crate) mod doer;
mod guard;
pub(crate) mod reflex;
mod talker;

pub(crate) use talker::{env_for, is_folder};

use std::cell::RefCell;
use std::sync::Mutex;
use std::time::Instant;

use horadric_core::hireling_talk::{self as talk, Heard, Memory, Reply};
use horadric_core::hireling_trace as trace;

use super::App;
use crate::orb::{self, OrbState};

/// What the talker is doing, kept on the thread that draws.
#[derive(Default)]
struct State {
    /// The talker's session id, once started.
    talker: Option<String>,
    /// The talker a rotation ended, whose grants the next one takes.
    rotated: Option<String>,
    /// Sentences said before the talker could take them, in order.
    waiting: Vec<String>,
    /// The command in flight, for the memory once its turn ends.
    current: Option<String>,
    /// The turn the command in flight is traced in.
    turn: Option<String>,
    /// Whether its first sentence was heard yet, for the trace.
    first_said: bool,
    /// The last commands and what came of each, for a fresh talker.
    memory: Memory,
    /// Whether the fresh talker still has to be told the memory.
    carry: bool,
    /// The talker's stream, read for the orb.
    reply: Reply,
    /// When the human last gave a command, which the grants end by.
    last_command: Option<Instant>,
    /// When the talker last finished a turn, which rotation goes by.
    last_turn: Option<Instant>,
    /// The orb showed the limits' mark since.
    marked: bool,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
}

fn with<R>(f: impl FnOnce(&mut State) -> R) -> R {
    STATE.with(|s| f(&mut s.borrow_mut()))
}

/// What other threads hand the app.
#[derive(Default)]
struct Inbox {
    said: Vec<String>,
    interrupt: bool,
    pause: bool,
}

static INBOX: Mutex<Inbox> = Mutex::new(Inbox {
    said: Vec::new(),
    interrupt: false,
    pause: false,
});

fn inbox<R>(f: impl FnOnce(&mut Inbox) -> R) -> R {
    f(&mut INBOX.lock().unwrap_or_else(|e| e.into_inner()))
}

/// Dictation's final words for the Hireling, from any thread: they go to
/// [`say`] once the app is woken.
pub(crate) fn heard(text: String) {
    inbox(|i| i.said.push(text));
    crate::app::wake();
}

/// The human took the mouse or the keyboard back, from any thread: the
/// talker's turn stops and the orb shows it paused. "Go on" is a new
/// sentence through [`say`].
pub(crate) fn pause() {
    inbox(|i| i.pause = true);
    crate::app::wake();
}

/// Stop everything, from any thread: the talker's turn ends (the CLI
/// stays up for the next sentence) and the voice stops.
pub(crate) fn interrupt() {
    inbox(|i| i.interrupt = true);
    crate::app::wake();
}

/// The one way a command reaches the talker. Starts it when it is not
/// up; the sentence waits until it can take it.
pub(super) fn say(app: &mut App, text: String) {
    let text = text.trim().to_string();
    if text.is_empty() {
        return;
    }
    let turn = trace::new_turn("app", trace::now());
    if let Some(file) = talker::turn_file() {
        let _ = trace::roll(&file, &turn);
    }
    trace::mark(&turn, "text.final", Some(text.len() as u64), "hireling");
    if let Some(why) = guard::front_refused() {
        trace::mark(&turn, "dropped", None, "elevated in front");
        return tell(why);
    }
    with(|s| {
        s.last_command = Some(Instant::now());
        s.turn = Some(turn);
    });
    app.hireling_grants_tend();
    app.hireling_mark_limits();
    app.hireling_rotate();
    with(|s| s.waiting.push(text));
    orb::set_state(OrbState::Thinking);
    orb::set_line("On it");
    app.hireling_summon();
    app.hireling_send();
}

/// Dictation for the Hireling ended with an error: the orb says so.
/// On the thread that draws, from dictation's window.
pub(crate) fn missed(why: &str) {
    orb::set_heard("");
    orb::set_state(OrbState::Idle);
    orb::set_line(&format!("I heard nothing: {why}"));
}

/// Says `line` on the orb and aloud, for what the app says itself.
fn tell(line: &str) {
    orb::set_state(OrbState::Idle);
    orb::set_line(line);
    speak(line);
}

/// Hands a sentence to the voice, which queues it after the one being
/// said, and says nothing while the orb's switch has it off.
fn speak(line: &str) {
    crate::voice::speak(line);
}

fn stop_speaking() {
    crate::voice::stop();
}

/// A line of session `id`'s stream, as its Folio reads it: the talker's
/// is cut into sentences for the orb and the voice. `live` is false for
/// a reattach's replay, which was said already. Called inside the
/// Folios' borrow, so it touches no Folio.
pub(crate) fn tap(id: &str, line: &str, live: bool) {
    if !with(|s| s.talker.as_deref() == Some(id)) {
        return;
    }
    let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else {
        return;
    };
    // Read in a replay too, so the context's size is known after a reload.
    let heard = with(|s| s.reply.see(&v));
    if v["type"] == "system" && v["subtype"] == "init" {
        // It can take the sentences that waited for it now.
        crate::app::wake();
    }
    if !live {
        return;
    }
    for h in heard {
        match h {
            Heard::Sentence(s) => {
                let first = with(|st| !std::mem::replace(&mut st.first_said, true));
                if first {
                    if let Some(turn) = with(|st| st.turn.clone()) {
                        trace::mark(&turn, "reply.first_sentence", Some(s.len() as u64), "");
                    }
                }
                orb::set_state(OrbState::Speaking);
                orb::set_line(&s);
                speak(&s);
            }
            Heard::Tool(_) => orb::set_state(OrbState::Acting),
            Heard::End { said, ok } => {
                let turn = with(|st| {
                    if let Some(command) = st.current.take() {
                        let outcome = if ok { said.as_str() } else { "it did not finish" };
                        st.memory.remember(&command, outcome);
                    }
                    st.last_turn = Some(Instant::now());
                    st.turn.take()
                });
                if let Some(turn) = turn {
                    trace::mark(&turn, "reply.end", None, if ok { "" } else { "failed" });
                }
                orb::set_state(OrbState::Idle);
                if said.is_empty() && !ok {
                    orb::set_line("That did not finish.");
                }
                // A sentence said while it worked goes now.
                crate::app::wake();
            }
        }
    }
}

impl App {
    /// The Hireling's chord: the orb comes up, the talker warms, and the
    /// microphone listens while the chord is held, or until the next tap,
    /// through dictation's ear. What it hears goes to [`say`].
    pub(crate) fn hireling_chord(&mut self) {
        if orb::window().is_none() {
            self.orb_chord();
        }
        self.hireling_summon();
        orb::set_state(OrbState::Listening);
        crate::dictate::anywhere::press(
            &self.shared,
            self.keys[crate::hotkey::Action::Hireling.index()].key,
            crate::dictate::anywhere::Purpose::Hireling,
        );
    }

    /// The orb came up: the talker starts now, so it is warm by the time
    /// the human has said what they want.
    pub(crate) fn hireling_summon(&mut self) {
        let have = with(|s| s.talker.clone());
        if let Some(id) = have {
            if crate::folio::running(&id) {
                return;
            }
            // It ended under us: the next one starts fresh.
            with(|s| s.talker = None);
        }
        if let Some(id) = self.hireling_find_talker() {
            with(|s| s.talker = Some(id));
            return;
        }
        match self.hireling_start() {
            Ok(id) => {
                // What the human allowed the old one is still allowed:
                // rotating is the app's doing, not a new helper.
                if let Some(old) = with(|s| s.rotated.take()) {
                    self.takeover.pass_grants(&old, &id);
                }
                with(|s| {
                    s.talker = Some(id);
                    s.reply = Reply::default();
                    s.carry = !s.memory.is_empty();
                });
            }
            Err(e) => tell(&format!("The Hireling could not start: {e}")),
        }
    }

    /// Sends the sentences that waited, once the talker takes them. One
    /// prompt for all that waited, so two quick sentences are one turn.
    fn hireling_send(&mut self) {
        let Some(id) = with(|s| s.talker.clone()) else {
            return;
        };
        if !crate::folio::ready(&id) || with(|s| s.waiting.is_empty()) {
            return;
        }
        let words = with(|s| std::mem::take(&mut s.waiting)).join("\n");
        let framing = crate::companion::takeover::FRAMING;
        let mut prompt = talk::prompt(&words, &crate::companion::takeover::front(), framing);
        let carried = with(|s| match std::mem::take(&mut s.carry) {
            true => s.memory.carried(),
            false => String::new(),
        });
        if !carried.is_empty() {
            prompt = format!("{carried}\n\n{prompt}");
        }
        let turn = with(|s| s.turn.clone()).unwrap_or_default();
        if crate::folio::prompt(&id, &prompt) {
            trace::mark(&turn, "prompt.handed", Some(prompt.len() as u64), "");
            with(|s| {
                // Said while it worked, it joins the turn's command.
                s.current = Some(match s.current.take() {
                    Some(before) => format!("{before}
{words}"),
                    None => words,
                });
                s.first_said = false;
            });
        } else {
            // Not taken: it waits for the next wake.
            with(|s| s.waiting.insert(0, words));
        }
    }

    /// Once per wake of the app: what other threads handed in, sentences
    /// that waited for the talker, and the grants' clock.
    pub(crate) fn hireling_tend(&mut self) {
        let (said, interrupt, pause) = inbox(|i| {
            (
                std::mem::take(&mut i.said),
                std::mem::take(&mut i.interrupt),
                std::mem::take(&mut i.pause),
            )
        });
        if interrupt || pause {
            stop_speaking();
            if let Some(id) = with(|s| s.talker.clone()) {
                crate::folio::stop(&id);
            }
            // The stops reach the doer too, whichever of the two acts.
            self.hireling_stop_doer();
            with(|s| s.waiting.clear());
            orb::set_state(if pause { OrbState::Paused } else { OrbState::Idle });
            orb::set_line(if pause {
                "Paused. Say go on to carry on."
            } else {
                "Stopped."
            });
        }
        for text in said {
            say(self, text);
        }
        self.hireling_grants_tend();
        self.hireling_send();
    }

    /// Starts the next command in a fresh talker when this one is past
    /// the rotation rule. Nothing is summarized: the fresh one is told
    /// the memory's plain lines.
    fn hireling_rotate(&mut self) {
        let Some(id) = with(|s| s.talker.clone()) else {
            return;
        };
        let (percent, quiet) = with(|s| {
            let quiet = s.last_turn.map_or(0, |t| t.elapsed().as_secs());
            (s.reply.context_percent(), quiet)
        });
        if !talk::rotate(percent, quiet) || !crate::folio::ready(&id) {
            return;
        }
        self.end(&id);
        with(|s| {
            s.talker = None;
            s.rotated = Some(id);
        });
    }

    /// The orb says once when a limit of the account is at 80 percent:
    /// the Hireling goes on, since what it does is asked.
    fn hireling_mark_limits(&mut self) {
        let mark = self.hireling_limit_mark();
        let told = with(|s| std::mem::replace(&mut s.marked, mark));
        if mark && !told {
            orb::set_line("Your Claude limits are past 80 percent. I go on as you ask.");
        }
    }

    /// Whether a limit of the account in use is at 80 percent or past it,
    /// for the orb's mark.
    pub(crate) fn hireling_limit_mark(&self) -> bool {
        let usage = self.shared.usage.lock().ok().and_then(|u| u.clone());
        usage.is_some_and(|u| talk::limit_mark(&u.limits, super::unix_now()))
    }

    /// The talker this app started before a reload: its host outlives the
    /// app, and a second one would answer beside it.
    fn hireling_find_talker(&self) -> Option<String> {
        let ids: Vec<String> = self.folios.keys().cloned().collect();
        ids.into_iter().find(|id| {
            self.hireling_owns(id) && talker::is_talker(id) && crate::folio::running(id)
        })
    }
}
