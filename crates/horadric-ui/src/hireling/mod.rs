//! The Hireling's talker, the app's side (docs/plan/skydive.md, step 1):
//! one hidden, quiet Folio session behind the orb, started when the orb
//! is summoned and kept warm, so a sentence is a `send_prompt` into a
//! claude that is already up, not a new session.
//!
//! [`say`] is the one way in: the orb's typed text, dictation's final
//! words and a reflex that missed all come through it. A plain command a
//! reflex can do is done there without the talker ([`reflex`]). Each
//! sentence is a trace turn of its own (a rolling turn, see
//! [`horadric_core::hireling_trace::rolling`]), begun at the chord when
//! the chord brought it. The sentence carries the window in front as a
//! diff of what this talker saw there before, read off the drawing thread
//! ([`App::hireling_front`]). The reply is read off the talker's stream as
//! it comes ([`tap`]), partial messages on, and each sentence goes to the
//! orb and the voice as soon as it ends.
//!
//! The rules the session lives under are its start's ([`talker`]): only
//! the takeover tools and the trail, Claude Code's own tools gone, no
//! Bypass, `HORADRIC_HIRELING` in its environment. The app's side of
//! them is [`guard`]: no programs that run as administrator, grants that
//! end after 15 minutes with no command or when the PC locks, nothing
//! done while the human has it stopped, and the plate's Bypass never
//! reaching it.
//!
//! The stops' hooks are in from the Hireling's first allowed action until
//! nothing of it acts any more ([`App::hireling_rest_if_idle`]): a run
//! left in would take the human's next move of the mouse for a touch.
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
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use horadric_core::hireling_grants::Program;
use horadric_core::hireling_talk::{self as talk, Heard, Memory, Reply};
use horadric_core::hireling_trace as trace;
use horadric_core::tree_diff::Seen;

use super::App;
use crate::orb::{self, OrbState};

/// What the orb says and the voice speaks the moment a sentence goes to
/// the talker, before any model has answered.
const ON_IT: &str = "On it.";

/// How long a talker may take to come up before one that is not running
/// is taken for one that died.
const COMING_UP: Duration = Duration::from_secs(10);

/// How long a sentence may wait for the talker to take it. A talker whose
/// process runs but never gets ready would otherwise leave the orb on
/// "On it." for good. A cold start of the CLI takes seconds, not this.
const NOT_TAKEN_WITHIN: Duration = Duration::from_secs(45);

/// What the orb says when the sentences waited that long.
const NOT_TAKEN: &str = "The Hireling's session did not get ready, so nothing was done. Say it \
    again and a new one starts.";

/// What the orb says when the talker's process went away under a command.
const GONE: &str = "The Hireling's session stopped before it answered. Say it again and a \
    new one starts.";

/// A read of the window in front under way: what the talker had seen
/// comes back with what is to be told of it now.
type FrontRead = Receiver<(Seen, Option<String>)>;

/// What the talker is doing, kept on the thread that draws.
#[derive(Default)]
struct State {
    /// The talker's session id, once started.
    talker: Option<String>,
    /// When it was started, so one that never came up is told apart from
    /// one still coming up.
    started: Option<Instant>,
    /// The talker a rotation ended, whose grants the next one takes.
    rotated: Option<String>,
    /// Sentences said before the talker could take them, in order.
    waiting: Vec<String>,
    /// When the oldest of `waiting` was said, for giving up on a talker
    /// that never takes them.
    waiting_since: Option<Instant>,
    /// The command in flight, for the memory once its turn ends.
    current: Option<String>,
    /// A prompt went to the talker and its turn's end was not read yet.
    turn_out: bool,
    /// The turn the command in flight is traced in.
    turn: Option<String>,
    /// The turn the talk chord began, for the sentence it brings.
    chord_turn: Option<String>,
    /// Whether its first sentence was heard yet, for the trace.
    first_said: bool,
    /// The last commands and what came of each, for a fresh talker.
    memory: Memory,
    /// Whether the fresh talker still has to be told the memory.
    carry: bool,
    /// The talker's stream, read for the orb.
    reply: Reply,
    /// What this talker was told of each window, for the next diff. None
    /// while a read of the window in front has it.
    seen: Option<Seen>,
    /// The read of the window in front for the sentences waiting.
    front: Option<FrontRead>,
    /// The human stopped it (a touch, Esc twice, the talk chord): nothing
    /// of the Hireling's acts until their next sentence.
    paused: bool,
    /// When the human last gave a command, or the Hireling last worked on
    /// one, which the grants end by.
    last_command: Option<Instant>,
    /// When the talker last finished a turn, which rotation goes by.
    last_turn: Option<Instant>,
    /// The orb showed the limits' mark since.
    marked: bool,
    /// A task was handed to the doer since the human's last sentence. One
    /// per sentence: the doer's report is a turn of the talker's, which
    /// could otherwise hand over again and again with nobody asking.
    handed: bool,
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

/// Whether the human has the Hireling stopped: the app refuses its calls
/// until the next sentence. On the thread that draws. A stop still on its
/// way counts: a call taken up before the wake that brings it would
/// otherwise get a yes newer than the touch, which the engine then lets
/// through.
pub(crate) fn paused() -> bool {
    with(|s| s.paused)
        || inbox(|i| i.pause || i.interrupt)
        || crate::hireling_touch::heard_pending()
}

/// The talk chord was tapped, not held: the human types instead. The
/// orb's field takes the keyboard, and the turn the chord began is over.
/// On the thread that draws, from dictation's window.
pub(crate) fn tapped() {
    if let Some(turn) = with(|s| s.chord_turn.take()) {
        trace::mark(&turn, "dropped", None, "tapped");
    }
    orb::set_heard("");
    orb::set_state(OrbState::Idle);
    orb::focus();
}

/// The one way a command reaches the talker. Starts it when it is not
/// up; the sentence waits until it can take it.
pub(super) fn say(app: &mut App, text: String) {
    let text = text.trim().to_string();
    if text.is_empty() {
        // The chord held through silence: the orb must not stay listening.
        if with(|s| s.chord_turn.take()).is_some() {
            orb::set_heard("");
            orb::set_state(OrbState::Idle);
            orb::set_line("I heard nothing.");
        }
        return;
    }
    let turn = with(|s| s.chord_turn.take())
        .unwrap_or_else(|| trace::new_turn("app", trace::now()));
    if let Some(file) = talker::turn_file() {
        let _ = trace::roll(&file, &turn);
    }
    // The voice and the screen's read mark in it from their own threads.
    trace::set_current(Some(turn.clone()));
    trace::mark(&turn, "text.final", Some(text.len() as u64), "hireling");
    orb::set_heard(&text);
    if let Some(why) = guard::front_refused() {
        trace::mark(&turn, "dropped", None, "elevated in front");
        return tell(why);
    }
    // Before this command counts, so a quarter of an hour of quiet ends
    // the grants it would otherwise renew.
    app.hireling_grants_tend();
    let idle = with(|s| {
        s.last_command = Some(Instant::now());
        s.turn = Some(turn.clone());
        s.paused = false;
        s.handed = false;
        !s.turn_out && s.waiting.is_empty()
    });
    // A reflex never acts beside a talker or a doer still at work. "Stop"
    // touches no program, and is wanted most while something works.
    let stop = horadric_core::reflex::parse(&text) == Some(horadric_core::reflex::Command::Stop);
    let may_reflex = stop || (idle && app.hireling_doer_acting().is_none());
    if let Some(done) = may_reflex
        .then(|| reflex::try_reflex(app, &text, &turn))
        .flatten()
    {
        trace::mark(&turn, "reflex.taken", None, &done.what);
        return;
    }
    app.hireling_rotate();
    with(|s| {
        if s.waiting.is_empty() {
            s.waiting_since = Some(Instant::now());
        }
        s.waiting.push(text);
    });
    orb::set_state(OrbState::Thinking);
    orb::set_line(ON_IT);
    speak(ON_IT);
    // After "On it", so the line saying a limit is near is seen once.
    app.hireling_mark_limits();
    app.hireling_summon();
    app.hireling_send();
}

/// Dictation for the Hireling ended with an error: the orb says so.
/// On the thread that draws, from dictation's window.
pub(crate) fn missed(why: &str) {
    with(|s| s.chord_turn = None);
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

/// The first sentence of why a turn failed, as the CLI said it, for the
/// orb: plain words, never a wall of text.
fn why_failed(v: &serde_json::Value) -> String {
    let said = v["result"].as_str().unwrap_or_default().trim();
    let first = said.lines().find(|l| !l.trim().is_empty()).unwrap_or("").trim();
    let short: String = first.chars().take(160).collect();
    match short.is_empty() {
        true => "That did not finish.".to_string(),
        false => format!("That did not finish: {short}"),
    }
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
    // Stopped, the orb keeps saying so: what the cut turn still streams
    // is not the human's to read as a fresh answer.
    let paused = with(|s| s.paused);
    for h in heard {
        match h {
            Heard::Sentence(s) => {
                let first = with(|st| !std::mem::replace(&mut st.first_said, true));
                if first {
                    if let Some(turn) = with(|st| st.turn.clone()) {
                        trace::mark(&turn, "reply.first_sentence", Some(s.len() as u64), "");
                    }
                }
                // Nor heard: the voice hushes a reply only once it began
                // streaming, and a stop can come before the first word.
                if !paused {
                    orb::set_state(OrbState::Speaking);
                    orb::set_line(&s);
                    // As a line of its own, so the voice speaks it whole
                    // now even when it ends without a stop (cut at a tool
                    // call).
                    crate::voice::feed(&format!("{s}\n"));
                }
            }
            Heard::Tool(_) if !paused => orb::set_state(OrbState::Acting),
            Heard::Tool(_) => {}
            Heard::End { said, ok } => {
                crate::voice::feed_end();
                let turn = with(|st| {
                    if let Some(command) = st.current.take() {
                        let outcome = if ok { said.as_str() } else { "it did not finish" };
                        st.memory.remember(&command, outcome);
                    }
                    st.turn_out = false;
                    st.last_turn = Some(Instant::now());
                    st.turn.take()
                });
                if let Some(turn) = turn {
                    trace::mark(&turn, "reply.end", None, if ok { "" } else { "failed" });
                }
                if !paused {
                    orb::set_state(OrbState::Idle);
                    if !ok {
                        orb::set_line(&why_failed(&v));
                    }
                }
                // A sentence said while it worked goes now, and the stops
                // rest if nothing else acts.
                crate::app::wake();
            }
        }
    }
}

/// Session `id`'s host is up and takes prompts: the talker's sentences
/// that waited for it go now. Called inside the Folios' borrow.
pub(crate) fn live(id: &str) {
    if with(|s| s.talker.as_deref() == Some(id)) {
        crate::app::wake();
    }
}

/// A prompt of the app's own went to the talker (the doer's report): its
/// turn is out as a sentence's would be.
fn prompted() {
    with(|s| s.turn_out = true);
}

impl App {
    /// The Hireling's chord went down: the orb comes up, the talker
    /// warms, and the microphone listens while the chord is held, through
    /// dictation's ear. A tap instead opens the orb's field ([`tapped`]).
    /// What it hears goes to [`say`].
    pub(crate) fn hireling_chord(&mut self) {
        // The chord is a stop while it acts (`chord_down` wrote it): taken
        // now, so the orb shows the listening that follows, not the stop.
        stop_speaking();
        self.hireling_tend();
        if orb::window().is_none() {
            self.orb_chord();
        }
        self.hireling_summon();
        let turn = trace::new_turn("app", trace::now());
        trace::mark(&turn, "chord.down", None, "hireling");
        // Dictation's stages go to it until the sentence is said.
        trace::set_current(Some(turn.clone()));
        with(|s| s.chord_turn = Some(turn));
        orb::set_heard("");
        orb::set_line("");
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
        orb::set_voice(crate::voice::is_on());
        orb::set_limit(self.hireling_limit_mark());
        let have = with(|s| s.talker.clone());
        if let Some(id) = have {
            if crate::folio::running(&id) {
                return;
            }
            // It ended under us: the next one starts fresh.
            with(|s| s.talker = None);
        }
        if let Some(id) = self.hireling_find_talker() {
            with(|s| {
                s.talker = Some(id);
                s.started = Some(Instant::now());
                s.seen = Some(Seen::default());
            });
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
                    s.started = Some(Instant::now());
                    s.reply = Reply::default();
                    s.carry = !s.memory.is_empty();
                    s.turn_out = false;
                    // The quiet that rotated the last one is not this
                    // one's: kept, every sentence before its first turn
                    // ends would start yet another session.
                    s.last_turn = None;
                    // A fresh talker saw nothing yet: its first sentence
                    // tells the window in front whole.
                    s.seen = Some(Seen::default());
                    s.front = None;
                });
            }
            Err(e) => {
                with(|s| s.waiting.clear());
                tell(&format!("The Hireling could not start: {e}"));
            }
        }
    }

    /// Sends the sentences that waited, once the talker takes them and
    /// the window in front is read. One prompt for all that waited, so two
    /// quick sentences are one turn.
    fn hireling_send(&mut self) {
        let Some(id) = with(|s| s.talker.clone()) else {
            return;
        };
        // Not beside a reflex still acting: its end wakes the app.
        if !crate::folio::ready(&id) || with(|s| s.waiting.is_empty()) || reflex::busy() {
            return;
        }
        let Some(screen) = self.hireling_front(&id) else {
            return;
        };
        let words = with(|s| std::mem::take(&mut s.waiting)).join("\n");
        let framing = crate::companion::takeover::FRAMING;
        // The read starts with the fence itself; without one the window
        // in front is named, as before step 8.
        let screen = match screen {
            Some(t) => t.strip_prefix(framing).unwrap_or(&t).trim().to_string(),
            None => crate::companion::takeover::front(),
        };
        let mut prompt = talk::prompt(&words, &screen, framing);
        let told = reflex::take_told();
        if !told.is_empty() {
            prompt = format!("{}\n\n{prompt}", told.join("\n"));
        }
        let carried = with(|s| match std::mem::take(&mut s.carry) {
            true => s.memory.carried(),
            false => String::new(),
        });
        if !carried.is_empty() {
            prompt = format!("{carried}\n\n{prompt}");
        }
        let turn = with(|s| s.turn.clone()).unwrap_or_default();
        // A new reply: whatever an earlier stop hushed is lifted.
        if !with(|s| s.turn_out) {
            crate::voice::feed_end();
        }
        if crate::folio::prompt(&id, &prompt) {
            trace::mark(&turn, "prompt.handed", Some(prompt.len() as u64), "");
            with(|s| {
                // Said while it worked, it joins the turn's command.
                s.current = Some(match s.current.take() {
                    Some(before) => format!("{before}\n{words}"),
                    None => words,
                });
                s.first_said = false;
                s.turn_out = true;
                s.waiting_since = None;
            });
        } else {
            // Not taken: it waits for the next wake, the reflexes' lines
            // with it.
            with(|s| s.waiting.insert(0, words));
            for line in told {
                reflex::tell_again(line);
            }
        }
    }

    /// The window in front for the next sentence, read on a thread of its
    /// own since a slow program would hold up every window of the app.
    /// None while the read is under way: the app is woken when it is done.
    /// Some(None) when nothing is to be told of it.
    fn hireling_front(&mut self, talker: &str) -> Option<Option<String>> {
        let polled = with(|s| s.front.as_ref().map(Receiver::try_recv));
        match polled {
            Some(Ok((seen, told))) => {
                with(|s| {
                    s.front = None;
                    s.seen = Some(seen);
                });
                return Some(told);
            }
            Some(Err(TryRecvError::Empty)) => return None,
            // The read died: what the talker saw is lost, and its next
            // sentence tells the window whole.
            Some(Err(TryRecvError::Disconnected)) => {
                with(|s| s.front = None);
                return Some(None);
            }
            None => {}
        }
        let mut seen = with(|s| s.seen.take()).unwrap_or_default();
        let may: Vec<Program> = self.takeover.looks_at(talker);
        let (tx, rx) = mpsc::channel();
        let read = std::thread::Builder::new()
            .name("hireling-sentence".into())
            .spawn(move || {
                let told = crate::companion::front::front_state(&mut seen, |_, exe| {
                    may.iter().any(|p| p.named_by(exe))
                });
                let _ = tx.send((seen, told));
                crate::app::wake();
            });
        match read {
            Ok(_) => {
                with(|s| s.front = Some(rx));
                None
            }
            Err(_) => Some(None),
        }
    }

    /// Once per wake of the app: what other threads handed in, sentences
    /// that waited for the talker, the reflexes' results, the grants'
    /// clock and the stops' rest.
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
            // A question the stopped turn put stays no question: left up,
            // a yes after the human's next sentence would do it.
            self.takeover_orb_withdraw();
            with(|s| {
                s.paused = true;
                s.waiting.clear();
                s.front = None;
            });
            orb::set_state(if interrupt { OrbState::Idle } else { OrbState::Paused });
            orb::set_line(if interrupt {
                "Stopped. Nothing more is done until you say."
            } else {
                "Paused, since you took the mouse or keys. Say go on to carry on."
            });
        }
        for text in said {
            say(self, text);
        }
        reflex::tend();
        self.hireling_grants_tend();
        self.hireling_watch_talker();
        self.hireling_send();
        self.hireling_rest_if_idle();
    }

    /// The talker's process went away under a command, which then never
    /// ends: the orb says so, and the next sentence starts a new one.
    fn hireling_watch_talker(&mut self) {
        let Some(id) = with(|s| s.talker.clone()) else {
            return;
        };
        if self.hireling_not_taken(&id) {
            return;
        }
        let up = with(|s| s.started.is_some_and(|t| t.elapsed() < COMING_UP));
        if up || crate::folio::running(&id) {
            return;
        }
        let lost = with(|s| {
            let lost = s.turn_out || !s.waiting.is_empty();
            s.talker = None;
            s.turn_out = false;
            s.waiting.clear();
            s.front = None;
            s.current = None;
            lost
        });
        if lost {
            tell(GONE);
        }
    }

    /// Gives up on sentences the talker `id` never took: its process runs
    /// but never got ready, or the read of the window in front never came
    /// back. The orb says so in a plain line. A talker that is not ready is
    /// ended, so the human's next sentence starts a fresh one; nothing is
    /// started again by itself, which a talker that can not come up would
    /// turn into a loop. True when it gave up.
    fn hireling_not_taken(&mut self, id: &str) -> bool {
        let since = with(|s| s.waiting_since.filter(|_| !s.waiting.is_empty()));
        if !waited_too_long(since, Instant::now()) {
            return false;
        }
        let stuck = !crate::folio::ready(id) && !with(|s| s.turn_out);
        let turn = with(|s| {
            s.waiting.clear();
            s.waiting_since = None;
            s.front = None;
            // A turn still out keeps its trace turn for its own end.
            match s.turn_out {
                true => None,
                false => s.turn.take(),
            }
        });
        if let Some(turn) = turn {
            trace::mark(&turn, "dropped", None, "talker not ready");
        }
        if stuck {
            // Ended as a rotation ends one: what the human allowed it is
            // the next one's, since this end is the app's doing.
            self.end(id);
            with(|s| {
                s.talker = None;
                s.rotated = Some(id.to_string());
            });
        }
        tell(NOT_TAKEN);
        true
    }

    /// Once a second, beside the wakes: a sentence that waited, a talker
    /// that went away, and the stops' rest once a turn's last hook is in.
    pub(crate) fn hireling_tick(&mut self) {
        self.hireling_watch_talker();
        self.hireling_send();
        self.hireling_rest_if_idle();
    }

    /// Takes the stops' hooks out once nothing of the Hireling's acts: no
    /// talker turn out, no doer at work, no reflex under way. Left in, the
    /// human's first move of the mouse after a finished task would pause
    /// a Hireling that does nothing.
    fn hireling_rest_if_idle(&self) {
        if !crate::hireling_touch::acting() {
            return;
        }
        let talker = with(|s| s.turn_out || !s.waiting.is_empty() || s.front.is_some());
        if talker || self.hireling_doer_acting().is_some() || reflex::busy() {
            return;
        }
        crate::hireling_touch::rest();
    }

    /// Starts the next command in a fresh talker when this one is past
    /// the rotation rule. Nothing is summarized: the fresh one is told
    /// the memory's plain lines.
    fn hireling_rotate(&mut self) {
        let Some(id) = with(|s| s.talker.clone()) else {
            return;
        };
        let (percent, quiet, out) = with(|s| {
            let quiet = s.last_turn.map_or(0, |t| t.elapsed().as_secs());
            (s.reply.context_percent(), quiet, s.turn_out)
        });
        // Never under a turn: ending it would lose the command in flight.
        if out || !talk::rotate(percent, quiet) || !crate::folio::ready(&id) {
            return;
        }
        self.end(&id);
        with(|s| {
            s.talker = None;
            s.rotated = Some(id);
        });
    }

    /// The orb says once when a limit of the account is at 80 percent,
    /// and keeps its mark while it is: the Hireling goes on, since what
    /// it does is asked.
    fn hireling_mark_limits(&mut self) {
        let mark = self.hireling_limit_mark();
        orb::set_limit(mark);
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

/// Whether sentences waiting since `since` have waited past
/// [`NOT_TAKEN_WITHIN`] at `now`. None waits for nothing.
fn waited_too_long(since: Option<Instant>, now: Instant) -> bool {
    since.is_some_and(|t| now.saturating_duration_since(t) >= NOT_TAKEN_WITHIN)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sentences_are_given_up_only_past_the_wait() {
        let now = Instant::now();
        let said = now.checked_sub(NOT_TAKEN_WITHIN).expect("the clock runs");
        assert!(waited_too_long(Some(said), now));
        assert!(!waited_too_long(Some(said + Duration::from_secs(1)), now));
        assert!(!waited_too_long(None, now));
        // Said after now (a wake before the push): not given up.
        assert!(!waited_too_long(Some(now + Duration::from_secs(1)), now));
    }
}
