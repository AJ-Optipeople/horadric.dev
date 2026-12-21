//! The Hireling's talker, the app's side (docs/plan/skydive.md, step 1):
//! one hidden, quiet Folio session behind the orb, started when the orb
//! is summoned and kept warm, so a sentence is a `send_prompt` into a
//! claude that is already up, not a new session.
//!
//! [`say`] is the one way in: the orb's typed text, the sentences its
//! open microphone hears ([`crate::dictate::open`]) and a reflex that
//! missed all come through it, each with where it came from ([`said`]):
//! typed, spoken in the quiet, or spoken while the PC itself sounded,
//! which may be a video's words and not the human's. A plain command a
//! reflex can do is done there without the talker ([`reflex`]). Each
//! sentence is a trace turn of its own (a rolling turn, see
//! [`horadric_core::hireling_trace::rolling`]), begun at the chord when
//! the chord brought it. The sentence carries the window in front as a
//! diff of what this talker saw there before, read off the drawing thread
//! ([`App::hireling_front`]). The reply is read off the talker's stream as
//! it comes ([`tap`]), partial messages on, and each sentence goes to the
//! orb and the voice as soon as it ends.
//!
//! A sentence the open microphone hears goes to the talker a breath after
//! its last word, while the pause that ends it still runs ([`ahead`]):
//! nothing of that turn is seen, said or done until the pause is over on
//! the same words, and it is cut if the human goes on.
//!
//! The rules the session lives under are its start's ([`talker`]): only
//! the takeover tools and the trail, Claude Code's own tools gone, no
//! Bypass, `HORADRIC_HIRELING` in its environment. The app's side of
//! them is [`guard`]: no programs that run as administrator and nothing
//! done while the human has it stopped. The human's command is the
//! approval (decided 2026-12-15): a program is granted at the Hireling's
//! first call (`App::hireling_grant` in `takeover.rs`), and a risky action
//! is asked only as [`ask_setting`] says, judged against [`sentence`].
//!
//! The stops' hooks are in from the Hireling's first allowed action until
//! nothing of it acts any more ([`App::hireling_rest_if_idle`]): a run
//! left in would take the human's next move of the mouse for a touch.
//!
//! The rest of the state is per thread, the thread that draws, as the
//! Folios' is. What other threads hand in ([`heard_open`], [`ear_failed`],
//! [`pause`], [`interrupt`]) waits in [`INBOX`] for the app to be woken.

mod ahead;
pub(crate) mod doer;
mod guard;
pub(crate) mod held_key;
pub(crate) mod phone;
mod reach;
pub(crate) mod reflex;
mod talker;

pub(crate) use ahead::{early_unsaid, heard_early, unconfirmed};
pub(crate) use talker::{env_for, forget_saved, is_folder};

use std::cell::{Cell, RefCell};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use horadric_core::hireling_ahead as ahead_rules;
use horadric_core::hireling_doer as doers;
use horadric_core::hireling_risk::{Ask, Said};
use horadric_core::hireling_said;
use horadric_core::hireling_talk::{self as talk, Heard, Memory, Reply};
use horadric_core::hireling_trace as trace;
use horadric_core::tree_diff::Seen;

use super::App;
use crate::orb::{self, OrbState};

/// What the orb shows the moment a sentence goes to the talker, before
/// any model has answered. Shown, not spoken: said aloud it held the
/// talker's own first words back behind it, and through speakers the open
/// microphone is deaf while the voice speaks.
const ON_IT: &str = "On it.";

/// What the orb puts before [`ON_IT`] for the first sentence of a new
/// thread: after a long quiet, or when the talker saw the topic change.
const NEW_THREAD: &str = "New thread.";

/// The same for the first sentence after going back.
const BACK_THREAD: &str = "Back to the earlier thread.";

/// What the orb says when the thread before could not be carried on: its
/// transcript is gone, or the CLI would not resume it.
const BACK_LOST: &str = "I could not go back to the earlier thread, so this is a new one.";

/// What `hireling_fresh` is refused with before the talker has ended a
/// turn: a fresh session that asked for a fresh one would do so on every
/// sentence.
const FRESH_ALREADY: &str = "This session is fresh already. Just do or answer what the human \
    asked.";

/// What `hireling_back` is refused with when no talker came before.
const NO_BEFORE: &str = "There is no earlier thread to go back to. Say so in a few words.";

/// Within this long of its start, a talker resumed for a way back that
/// went away is taken as a resume the CLI refused.
const BACK_FAILS_WITHIN: Duration = Duration::from_secs(60);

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

/// The longest the talker's answer is held for the human's second half
/// ([`resumed`]): past it the first half goes alone, should the ear never
/// say how the second ended.
const HELD_LONGEST: Duration = Duration::from_secs(30);

/// How long a stopped turn may take to end before it is taken for one
/// whose end never comes ([`App::hireling_unstick`]). A stopped CLI turn
/// ends within a second or two.
const SUPERSEDED_LONGEST: Duration = Duration::from_secs(6);

/// How long after the orb's question went up a yes must have begun to be
/// its answer, in microseconds: one begun before it, or with it, answers
/// something else. Nobody reads a question and answers it this fast.
const ANSWER_AFTER: u64 = 300_000;

/// How many sentences taken on by reflexes are remembered for where they
/// came from. One is at work at a time, with a few said behind it.
const REFLEXED_MOST: usize = 8;

/// How many cut turns are remembered, to refuse a call of theirs that
/// comes late.
const CUT_TURNS_MOST: usize = 8;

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
    /// What the human said or typed for the command the Hireling acts on
    /// now, sentences said while it worked joined to it: what the
    /// `hireling_ask` setting judges a risky action by.
    sentence: String,
    /// Where `sentence` came from, the less sure of them when it is
    /// several joined. None with no sentence.
    said: Option<Said>,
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
    /// The memory was read from its file, once per app.
    carry_read: bool,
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
    /// When the talker last finished a turn, which rotation goes by.
    last_turn: Option<Instant>,
    /// The orb said a limit is near since.
    marked: bool,
    /// A task was handed to the doer since the human's last sentence: one
    /// more handed over now is queued behind it, where one after the
    /// human spoke again takes its place. The words the doer works under
    /// are kept with its loan, apart from `sentence` (`Takeover::lend` in
    /// `takeover.rs`).
    handed: bool,
    /// The talker's turn now was brought by the human's own words, not by
    /// the app's report of the doer: only such a turn may start a session,
    /// send one a prompt or add a quest ([`human_turn`]).
    human_turn: bool,
    /// The talker said or did something in the turn now: past that, a
    /// second half of the human's sentence is a sentence of its own.
    answered: bool,
    /// The talker's last sentence asked the human something.
    asked: bool,
    /// That sentence, when it was asked in a turn the human's words began
    /// and that ended well: what the human's bare yes in the next turn
    /// agrees to ([`agreed_to`]).
    question: String,
    /// What the human's sentence now said yes to: the talker's question
    /// before it, put as a command ([`agreed_to`]). The floor reads it with
    /// the yes, so "shall I reply to Ann?" and "yes do that" is a reply
    /// the human asked for, not one to ask about again.
    agreed: String,
    /// What vouches for a task the doer takes from its queue: the words
    /// of the turn that handed it over, not the turn now ([`lend_as`]).
    lending: Option<Vouched>,
    /// What the talker said to the human in its last turn, when the
    /// human's words began that turn and it ended well: a message it
    /// proposed there may go on the human's bare yes in the next turn
    /// ([`offered`]). Replaced at every turn's end, so a yes approves only
    /// what was offered just before it.
    offered: String,
    /// The talker called `hireling_clear`: it ends once its turn does,
    /// and the next one starts with no memory carried ([`ask_clear`]).
    clear: bool,
    /// The talker called `hireling_fresh`, with this handoff: it ends
    /// once its turn does ([`ask_fresh`]).
    fresh: Option<String>,
    /// The talker called `hireling_back`: it ends once its turn does, and
    /// the next one resumes the thread before ([`ask_back`]).
    back: bool,
    /// What the next talker's first prompt starts with, before the lines
    /// carried: the thread before in a line, or that it is back in its
    /// own.
    handoff: Option<String>,
    /// The conversation the next talker started carries on.
    resume: Option<String>,
    /// The talker now was started to carry on the thread before and has
    /// not ended a turn yet: gone this early, its resume failed.
    went_back: bool,
    /// The talker before this one, which `hireling_back` goes back to.
    before: Option<talk::Before>,
    /// What the orb's next "On it." starts with: a new thread began.
    mark: Option<&'static str>,
    /// What the doer reported of its tasks that no talker has been told
    /// yet, the oldest first ([`report`]).
    reports: Vec<DoerReport>,
    /// The human went on speaking right after a sentence ([`resumed`]):
    /// what waits is not sent until the rest of it comes, or since when.
    held: Option<Instant>,
    /// The turn the human's second half cut is still ending: its output
    /// is not the human's to see, and nothing is sent until it has.
    superseded: bool,
    /// Since when that was first seen to be so, for a turn whose end
    /// never comes.
    superseded_since: Option<Instant>,
    /// Where each sentence a reflex took on came from, for the one it
    /// gives back: by then `said` may be a later sentence's.
    reflexed: Vec<(String, Said)>,
    /// The trace turns of the turns that were cut, the newest last.
    cut_turns: Vec<String>,
    /// The sentence the talker has before its pause is over ([`ahead`]):
    /// its turn is nobody's command until the pause ends on the same
    /// words.
    ahead: Option<ahead::Ahead>,
    /// The turn still ending is one that went ahead and was cut: no words
    /// of the human's are in it, so it joins nothing and holds no reflex.
    cut_out: bool,
    /// A call of a cut turn may still be on its way: what acts is refused
    /// until the talker's next prompt goes.
    cut_calls: bool,
    /// Words of cut turns the talker's session still holds as said: its
    /// next prompt says they were cut short and are replaced.
    cut_short: Vec<String>,
    /// The human cut the voice in the turn now ([`hush`]): the rest of its
    /// reply is shown on the cube but never said. The voice's own hush
    /// lifts once its stream has been quiet a moment, which a tool call
    /// is, so the next sentence after it would be heard again.
    hushed: bool,
}

/// The doer's report of a task, kept until a talker takes it.
struct DoerReport {
    /// What the talker is told.
    told: String,
    /// The task and the doer's last words, for the carried lines when no
    /// talker comes to be told.
    task: String,
    said: String,
    since: Instant,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
    /// The `hireling_ask` setting.
    static ASK: Cell<Ask> = const { Cell::new(Ask::Floor) };
}

/// When the Hireling asks before a risky action, as set.
pub(crate) fn ask_setting() -> Ask {
    ASK.get()
}

/// Sets it, from the state file at start or from Settings.
pub(crate) fn set_ask(ask: Ask) {
    ASK.set(ask);
}

/// What the human said for the command at hand, their own words only:
/// a message sent as theirs, or a mark on the screen, takes nothing of the
/// talker's question they said yes to.
pub(crate) fn sentence() -> String {
    with(|s| match s.ahead.is_some() || s.said.is_none() {
        true => String::new(),
        false => s.sentence.clone(),
    })
}

/// What the talker said to the human in the turn before this one, for a
/// message it proposed there that the human now says yes to.
pub(crate) fn offered() -> String {
    with(|s| s.offered.clone())
}

/// Where [`sentence`] came from. With no sentence of the human's at hand
/// nobody vouches for anything, which is what spoken over output means to
/// the rules.
pub(crate) fn said() -> Said {
    vouched().said
}

/// The words of the human's that vouch for what the Hireling does: what
/// a risky action is judged by.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Vouched {
    pub sentence: String,
    /// Where the sentence came from.
    pub said: Said,
    /// The turn it began, none once that ended.
    pub turn: Option<String>,
}

impl Vouched {
    /// Nobody's words: no sentence, and nothing waived.
    pub(crate) fn nobody() -> Vouched {
        Vouched {
            sentence: String::new(),
            said: Said::SpokenOverOutput,
            turn: None,
        }
    }
}

/// What vouches for the talker's calls now. Nothing while its sentence
/// still waits for its pause ([`ahead`]): those words are no command yet,
/// and the sentence before them is not this turn's.
pub(crate) fn vouched() -> Vouched {
    with(|s| {
        if let Some(v) = &s.lending {
            return v.clone();
        }
        match (s.ahead.is_some(), s.said) {
            (false, Some(said)) if !s.sentence.is_empty() => Vouched {
                sentence: match s.agreed.is_empty() {
                    true => s.sentence.clone(),
                    false => format!("{}\n{}", s.sentence, s.agreed),
                },
                said,
                turn: trace::current(),
            },
            _ => Vouched::nobody(),
        }
    })
}

/// Runs `f`, the hand over of a task the doer queued, with `v` vouching:
/// the loan it makes keeps the words the task was handed over under, not
/// whatever the turn now holds.
pub(super) fn lend_as<R>(v: Vouched, f: impl FnOnce() -> R) -> R {
    with(|s| s.lending = Some(v));
    let out = f();
    with(|s| s.lending = None);
    out
}

/// Leads that make a talker's question an offer: what follows them is
/// what it would do. Lower case.
const OFFER_LEADS: &[&str] = &[
    "do you want me to ",
    "would you like me to ",
    "want me to ",
    "shall i ",
    "should i ",
    "can i ",
    "may i ",
    "vil du have at jeg ",
    "vil du have jeg ",
    "skal jeg ",
    "må jeg ",
    "kan jeg ",
];

/// The talker's question `q`, which the human said yes to, put as the
/// command it offered: "Shall I reply to Ann that Thursday works?" is
/// "reply to Ann that Thursday works". A question that offers nothing
/// stays a question, which the floor reads as commanding nothing.
fn agreed_to(q: &str) -> String {
    let q = q.trim().trim_end_matches('?').trim_end();
    let low = q.to_lowercase();
    let at = (OFFER_LEADS.iter())
        .filter_map(|lead| {
            let i = low.find(lead)?;
            let word_start = low[..i].chars().next_back().is_none_or(|c| !c.is_alphanumeric());
            word_start.then_some(i + lead.len())
        })
        .min();
    // Lower casing may move byte places in a sentence with letters whose
    // cases differ in length: then the question stays whole.
    match at {
        Some(i) if low.len() == q.len() && q.is_char_boundary(i) => q[i..].trim().to_string(),
        _ => format!("{q}?"),
    }
}

/// Whether the talker's turn now carries the human's words. A turn the
/// app began with the doer's report has none: whatever it would start or
/// send there, nobody asked for.
fn human_turn() -> bool {
    with(|s| s.human_turn)
}

/// Moved on at every stop of the human's, from the thread that draws, and
/// read by the reflexes' thread: a page or a program it opens without the
/// engine, which looks at the stops itself, is not opened once a stop
/// came after its sentence.
static STOPS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// The stops so far, for a reflex taken on now.
fn stops_now() -> u64 {
    STOPS.load(std::sync::atomic::Ordering::Acquire)
}

/// Why a reflex taken on at `stops` may not act now without the engine,
/// from any thread: takeover is off, or the human stopped the Hireling
/// since, or a stop is on its way to the app.
fn halted_since(stops: u64) -> Option<&'static str> {
    if crate::takeover_mode::mode() == horadric_core::takeover_programs::Mode::Off {
        return Some("takeover is off in the tray, so the Hireling has no hands");
    }
    let stopped = stops_now() != stops
        || inbox(|i| i.pause || i.interrupt)
        || crate::hireling_touch::heard_pending();
    stopped.then_some("the human stopped the Hireling, so nothing was done")
}

fn with<R>(f: impl FnOnce(&mut State) -> R) -> R {
    STATE.with(|s| f(&mut s.borrow_mut()))
}

/// What other threads hand the app.
#[derive(Default)]
struct Inbox {
    /// Sentences given back by a reflex that did nothing with them.
    said: Vec<String>,
    /// Sentences the open microphone heard, each with its trace turn and
    /// where it came from.
    heard: Vec<(String, Option<String>, Said)>,
    /// Why the microphone or the speech model failed, last told.
    failed: Option<String>,
    interrupt: bool,
    pause: bool,
    /// The human began speaking again just after a sentence went.
    resumed: bool,
    /// What they began came to nothing said.
    released: bool,
    /// Sentences told ahead of their pause, and those taken back.
    early: Vec<ahead::Early>,
    /// The human cut the voice ([`hush`]).
    hush: bool,
}

static INBOX: Mutex<Inbox> = Mutex::new(Inbox {
    said: Vec::new(),
    heard: Vec::new(),
    failed: None,
    interrupt: false,
    pause: false,
    resumed: false,
    released: false,
    early: Vec::new(),
    hush: false,
});

fn inbox<R>(f: impl FnOnce(&mut Inbox) -> R) -> R {
    f(&mut INBOX.lock().unwrap_or_else(|e| e.into_inner()))
}

/// A sentence for [`say`] from any thread, said once the app is woken:
/// one a reflex gave back.
pub(crate) fn heard(text: String) {
    inbox(|i| i.said.push(text));
    crate::app::wake();
}

/// A sentence the orb's open microphone heard, from any thread, traced
/// in `turn` and come from `said`: it goes to [`say`] once the app is
/// woken, as a barge in while the Hireling acts, the way the talk chord
/// was.
pub(crate) fn heard_open(text: String, turn: Option<String>, said: Said) {
    inbox(|i| i.heard.push((text, turn, said)));
    crate::app::wake();
}

/// The open microphone heard speech begin within its join window of the
/// last sentence, from any thread: likely that sentence's second half
/// ("What's happening? I don't see LinkedIn up."), so the talker's answer
/// to the first is held until it comes, and both go as one.
pub(crate) fn resumed() {
    inbox(|i| i.resumed = true);
    crate::app::wake();
}

/// The speech [`resumed`] told of came to nothing said, from any thread:
/// what was held goes now.
pub(crate) fn resume_dropped() {
    inbox(|i| i.released = true);
    crate::app::wake();
}

/// The orb's microphone or the speech model failed, from any thread: the
/// orb says why.
pub(crate) fn ear_failed(why: String) {
    inbox(|i| i.failed = Some(why));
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

/// The human cut the voice, from any thread (Esc once): it stops mid word
/// now, and the rest of the reply it was saying is dropped, but what the
/// Hireling does goes on. A stop is Esc twice, the chord or "stop". A
/// reply the human sat through would make it a lecture, not a talk.
pub(crate) fn hush() {
    stop_speaking();
    inbox(|i| i.hush = true);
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

/// What the human typed to the orb, as a command. It goes the way a
/// sentence the open microphone heard goes, at once: it cuts the voice,
/// and while the Hireling works it stops the work and is taken in its
/// place ([`App::hireling_tend`]), so it never waits behind either.
pub(super) fn say(app: &mut App, text: String) {
    if text.trim().is_empty() {
        return;
    }
    inbox(|i| i.heard.push((text, None, Said::Typed)));
    app.hireling_tend();
}

/// The one way a command reaches the talker, `from` where the human's
/// words came. Starts the talker when it is not up; the sentence waits
/// until it can take it.
fn say_from(app: &mut App, text: String, from: Said) {
    let text = text.trim().to_string();
    if text.is_empty() {
        with(|s| s.chord_turn = None);
        return;
    }
    // The human has the word now: whatever the voice was still saying is
    // over, and its reply's rest is not said after their sentence.
    hush_now();
    // Other words than those that went ahead of their pause, or words
    // typed meanwhile: that turn was never the human's command.
    app.hireling_ahead_cut("another sentence");
    // A yes or no while the orb asks is the answer, not a command: the
    // talker it would go to can not pass it on, and the question would
    // wait out its time.
    let began = with(|s| s.chord_turn.clone());
    if let Some(OrbReply { id, yes, early }) = answers_orb(app, &text, began.as_deref()) {
        with(|s| s.chord_turn = None);
        orb::set_heard(&text);
        // A yes begun before the question went up answers nothing: an
        // "Okay." to something else must not let a send or a delete go.
        // The question stays up for the yes that is meant for it.
        if yes && early {
            return;
        }
        // A video or a call can say yes as well as the human can. A no is
        // taken from anywhere, since it can only hold the Hireling back.
        if yes && matches!(from, Said::SpokenOverOutput) {
            tell("I heard a yes over other sound. Type yes to go on.");
            return;
        }
        app.takeover_orb_answer(id, yes);
        // "No, stop" is the answer and a stop as well: the run the
        // question held must not carry on past it.
        if !yes && horadric_core::reflex::parse(&text) == Some(horadric_core::reflex::Command::Stop)
        {
            crate::hireling_touch::stop_now();
            interrupt();
        }
        return;
    }
    let turn =
        with(|s| s.chord_turn.take()).unwrap_or_else(|| trace::new_turn("app", trace::now()));
    if let Some(file) = talker::turn_file() {
        let _ = trace::roll(&file, &turn);
    }
    // The voice and the screen's read mark in it from their own threads.
    trace::set_current(Some(turn.clone()));
    let note = format!("hireling, {}", hireling_said::word(from));
    trace::mark(&turn, "text.final", Some(text.len() as u64), &note);
    // The orb's next paint is the first the human sees of it.
    orb::trace_shown(&turn);
    orb::set_heard(&text);
    let busy = app.hireling_doer_acting().is_some();
    let idle = with(|s| {
        // A cut turn still ending carries no words of the human's.
        let out = s.turn_out && !s.cut_out;
        let working = out || !s.waiting.is_empty() || busy;
        let joins = working && !s.sentence.is_empty();
        s.sentence = match joins {
            true => format!("{}\n{text}", s.sentence),
            false => text.clone(),
        };
        s.said = Some(match s.said.filter(|_| joins) {
            Some(before) => hireling_said::joined(before, from),
            None => from,
        });
        s.turn = Some(turn.clone());
        s.paused = false;
        s.handed = false;
        // A bare yes to the talker's question is a yes to what it offered.
        let question = std::mem::take(&mut s.question);
        let yes = s.asked
            && !question.is_empty()
            && horadric_core::hireling_risk::yes_no(&text) == Some(true);
        if yes {
            s.agreed = agreed_to(&question);
        } else if !joins {
            s.agreed.clear();
        }
        s.asked = false;
        // The rest the human went on with: what was held goes with it.
        s.held = None;
        !out && s.waiting.is_empty()
    });
    // A reflex never acts beside a talker or a doer still at work. "Stop"
    // touches no program, and is wanted most while something works. A
    // locked PC takes no reflex either: they open, switch and press keys on
    // the human's desktop past the lock guard, so the sentence goes to the
    // talker, whose desktop calls are refused with a reason it can say.
    let stop = horadric_core::reflex::parse(&text) == Some(horadric_core::reflex::Command::Stop);
    let may_reflex = stop || (idle && !busy && !app.away.locked());
    if let Some(done) = may_reflex
        .then(|| reflex::try_reflex(&text, &turn))
        .flatten()
    {
        trace::mark(&turn, "reflex.taken", None, &done.what);
        with(|s| reflex_took(&mut s.reflexed, &text, from));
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
    orb::set_line(&on_it());
    // After "On it", so the line saying a limit is near is seen once.
    app.hireling_mark_limits();
    app.hireling_summon();
    app.hireling_send();
    // Esc twice stops it from the first "On it.", not a tick later.
    crate::hireling_touch::watch(true);
}

/// A sentence that answers the orb's question.
struct OrbReply {
    /// The question's id.
    id: u64,
    yes: bool,
    /// It began before the question was up long enough to be answered.
    early: bool,
}

/// The orb's question `text` answers, and how, when one is up and `text`
/// is a bare yes or no. `turn` is the trace turn of the phrase it was
/// spoken in, none for typed words.
fn answers_orb(app: &App, text: &str, turn: Option<&str>) -> Option<OrbReply> {
    let up = app.takeover_orb_up()?;
    // Against the effect asked about: "ok delete that" is no yes to
    // "Send this?".
    let yes = horadric_core::hireling_risk::yes_no_to(text, up.effect)?;
    let early = answered_early(up.asked, turn.and_then(turn_began), trace::now());
    Some(OrbReply {
        id: up.id,
        yes,
        early,
    })
}

/// When trace turn `turn` began, in microseconds since 1970, read off its
/// id ([`trace::new_turn`]). The ear makes a phrase's turn while the
/// phrase is still being said, so this is close to when its words began.
fn turn_began(turn: &str) -> Option<u64> {
    u64::from_str_radix(turn.rsplit('-').next()?, 16).ok()
}

/// Whether words are too early to answer a question put up at `asked`:
/// `began` when their phrase began, and for typed words, which have no
/// phrase, `now` when they came. All in microseconds since 1970.
fn answered_early(asked: u64, began: Option<u64>, now: u64) -> bool {
    began.unwrap_or(now) < asked.saturating_add(ANSWER_AFTER)
}

/// Remembers that a reflex took on `text`, come from `from`.
fn reflex_took(kept: &mut Vec<(String, Said)>, text: &str, from: Said) {
    if kept.len() >= REFLEXED_MOST {
        kept.remove(0);
    }
    kept.push((text.to_string(), from));
}

/// Where the sentence `text` a reflex gives back came from, taken out of
/// `kept`. One not known there is vouched for by nobody: never typed,
/// which would let a video's words waive a question.
fn given_back(kept: &mut Vec<(String, Said)>, text: &str) -> Said {
    match kept.iter().position(|(t, _)| t == text) {
        Some(i) => kept.remove(i).1,
        None => Said::SpokenOverOutput,
    }
}

/// What the orb says when its microphone cannot open because the speech
/// model is not here, `key` dictation's chord: fetching hundreds of
/// megabytes unasked is not the orb's to do.
fn no_model(key: &str) -> String {
    format!(
        "No speech model yet. Dictate once with {key} to fetch it, then open me again. \
         You can type to me meanwhile."
    )
}

/// Says `line` on the orb and aloud, for what the app says itself.
fn tell(line: &str) {
    orb::set_state(OrbState::Idle);
    orb::set_line(line);
    speak(line);
}

/// Says what went wrong on the orb, its cube red until the line fades,
/// and aloud: the line holds only its first words.
fn fail(line: &str) {
    orb::set_error(line);
    speak(line);
}

/// Cuts the voice and drops the rest of the reply in flight, on the
/// thread that draws. What the Hireling does is left alone.
fn hush_now() {
    stop_speaking();
    with(|s| {
        if s.turn_out && !s.hushed {
            s.hushed = true;
            if let Some(t) = &s.turn {
                trace::mark(t, "voice.hushed", None, "");
            }
        }
    });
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
    let first = said
        .lines()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("")
        .trim();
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
    // is not the human's to read as a fresh answer. Nor is what a turn the
    // human's second half superseded streams before it ends.
    let paused = with(|s| s.paused);
    for h in heard {
        if with(|s| s.superseded) {
            if let Heard::End { .. } = h {
                crate::voice::feed_end();
                with(|s| {
                    s.superseded = false;
                    s.cut_out = false;
                    s.turn_out = false;
                    s.last_turn = Some(Instant::now());
                });
                // The joined sentence goes now.
                crate::app::wake();
            }
            continue;
        }
        // Of a sentence whose pause is not over: kept, unseen.
        let Some(h) = ahead::keep(h, &v) else {
            continue;
        };
        let failed = match &h {
            Heard::End { ok: false, .. } => Some(why_failed(&v)),
            _ => None,
        };
        show(h, failed, paused);
    }
}

/// Shows and says `h` of the talker's reply, as it streams or once the
/// pause confirmed the sentence it answers. `failed` is why the turn did
/// not finish, for its end. Nothing of it is shown while `paused`.
fn show(h: Heard, failed: Option<String>, paused: bool) {
    if matches!(h, Heard::Sentence(_) | Heard::Tool(_)) {
        with(|s| s.answered = true);
    }
    match h {
        Heard::Sentence(s) => {
            let question = s.trim_end().ends_with('?');
            with(|st| {
                st.asked = question;
                st.question = match question {
                    true => s.trim().to_string(),
                    false => String::new(),
                };
            });
            let first = with(|st| !std::mem::replace(&mut st.first_said, true));
            if first {
                if let Some(turn) = with(|st| st.turn.clone()) {
                    trace::mark(&turn, "reply.first_sentence", Some(s.len() as u64), "");
                }
            }
            // Nor heard: the voice hushes a reply only once it began
            // streaming, and a stop can come before the first word.
            if !paused {
                orb::set_line(&s);
                // Hushed, the rest is read on the cube, never heard.
                if !with(|st| st.hushed) {
                    orb::set_state(OrbState::Speaking);
                    // As a line of its own, so the voice speaks it whole
                    // now even when it ends without a stop (cut at a tool
                    // call).
                    crate::voice::feed(&format!("{s}\n"));
                }
            }
        }
        Heard::Tool(_) if !paused => orb::set_state(OrbState::Acting),
        Heard::Tool(_) => {}
        Heard::End { said, ok } => {
            crate::voice::feed_end();
            let turn = with(|st| {
                if let Some(command) = st.current.take() {
                    let outcome = if ok {
                        said.as_str()
                    } else {
                        "it did not finish"
                    };
                    st.memory.remember(&command, outcome);
                    talker::carry_save(&st.memory);
                }
                // A report of the doer's or a cut turn carries no words of
                // the human's, so what it said was offered to nobody.
                st.offered = match ok && st.human_turn && !st.cut_out {
                    true => said.clone(),
                    false => String::new(),
                };
                // Likewise a question: a yes agrees only to what was asked
                // in a turn of the human's that they saw end.
                if !(ok && st.human_turn && !st.cut_out) {
                    st.question.clear();
                }
                st.turn_out = false;
                // It answered: the thread before was carried on.
                st.went_back = false;
                st.hushed = false;
                st.last_turn = Some(Instant::now());
                // The sentence does not outlive its turn: a later turn
                // nobody spoke for is not judged by it. What still waits
                // is the next turn's command. A task handed over is worked
                // on under the words it was handed with, which its loan
                // keeps, so a sentence said since can not take them away.
                st.sentence = st.waiting.join("\n");
                if st.sentence.is_empty() {
                    st.said = None;
                    st.agreed.clear();
                }
                st.turn.take()
            });
            if let Some(turn) = turn {
                trace::mark(&turn, "reply.end", None, if ok { "" } else { "failed" });
                // Left current, every dictation after it would be timed
                // as part of this turn.
                trace::end_current(&turn);
            }
            if !paused {
                orb::set_state(OrbState::Idle);
                if let Some(why) = failed {
                    orb::set_error(&why);
                }
            }
            // A sentence said while it worked goes now, and the stops
            // rest if nothing else acts.
            crate::app::wake();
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

/// The talker asked to be cleared, from inside its turn: it is ended once
/// that turn ends ([`App::hireling_clear_if_asked`]), not now, which would
/// cut the answer the human waits for.
pub(super) fn ask_clear() {
    with(|s| s.clear = true);
}

/// The talker saw the topic change, from inside the turn that answers the
/// new one: it is ended once that turn ends
/// ([`App::hireling_fresh_if_asked`]), and the next one is told `handoff`.
pub(super) fn ask_fresh(handoff: &str) -> Result<(), &'static str> {
    with(|s| match s.last_turn {
        None => Err(FRESH_ALREADY),
        Some(_) => {
            s.fresh = Some(handoff.to_string());
            Ok(())
        }
    })
}

/// The human asked for the thread before: the talker is ended once its
/// turn ends, and the next one carries that thread on.
pub(super) fn ask_back() -> Result<(), &'static str> {
    with(|s| match s.before {
        None => Err(NO_BEFORE),
        Some(_) => {
            s.back = true;
            Ok(())
        }
    })
}

/// The orb's line as a sentence goes to the talker, with the mark of a
/// new thread before it the once.
fn on_it() -> String {
    match with(|s| s.mark.take()) {
        Some(mark) => format!("{mark} {ON_IT}"),
        None => ON_IT.to_string(),
    }
}

/// The doer ended a task: `told` is for the talker to say, whichever
/// talker is there by then ([`App::hireling_report`]). `task` and what
/// the doer `said` last are kept beside it.
pub(super) fn report(told: String, task: &str, said: &str) {
    with(|s| {
        s.reports.push(DoerReport {
            told,
            task: task.trim().to_string(),
            said: said.trim().to_string(),
            since: Instant::now(),
        })
    });
}

/// A talker is gone, by whoever's doing: what it asked for itself, and
/// what was meant for it alone, goes with it. Left behind, a
/// `hireling_fresh` or `hireling_back` of a talker ended for another
/// reason would end the one that replaced it, and a talker that never
/// got back into its thread would leave the next, fresh one told that it
/// is back in it.
pub(super) fn talker_ended() {
    with(|s| {
        s.fresh = None;
        s.back = false;
        if std::mem::take(&mut s.went_back) {
            s.handoff = None;
            s.mark = None;
        }
    });
}

/// A prompt of the app's own went to the talker (the doer's report): its
/// turn is out as a sentence's would be.
fn prompted() {
    with(|s| {
        // The doer is done, and with it the sentence its task came from,
        // unless the human said more since, which the talker has or gets.
        if !(s.turn_out && s.human_turn) && s.waiting.is_empty() {
            s.sentence.clear();
            s.said = None;
        }
        s.turn_out = true;
        s.human_turn = false;
        // The doer's report is news the human did not cut.
        s.hushed = false;
        // Calls from here on are this turn's, not a cut one's.
        s.cut_calls = false;
    });
}

impl App {
    /// Whether the human sees the Hireling at work: thinking, speaking,
    /// acting or a task handed over. Then their chord, a click on the cube
    /// and Esc twice stop it.
    pub(crate) fn hireling_busy(&self) -> bool {
        // A sentence gone ahead of its pause, and one cut, are nothing the
        // human sees: their chord must not stop what they do not know of.
        let busy = with(|s| horadric_core::hireling_stops::Busy {
            turn_out: s.turn_out && s.ahead.is_none() && !s.cut_out,
            waiting: !s.waiting.is_empty() && s.ahead.is_none(),
            doer: false,
            reflex: false,
            speaking: false,
            paused: s.paused,
        });
        horadric_core::hireling_stops::busy(horadric_core::hireling_stops::Busy {
            doer: self.hireling_doer_acting().is_some(),
            reflex: reflex::busy(),
            speaking: crate::voice::speaking(),
            ..busy
        })
    }

    /// The human asked it to stop: the voice is cut mid word, what waits
    /// is dropped and the turn in flight ends, as Esc twice would. The
    /// engine refuses any input allowed before now.
    pub(crate) fn hireling_stop(&mut self) {
        crate::hireling_touch::stop_now();
        // At once, not at the wake: the voice thread drops what it plays.
        stop_speaking();
        interrupt();
    }

    /// The human cut the voice on the cube, by a click or the first key
    /// typed to it: see [`hush`].
    pub(crate) fn hireling_hush(&mut self) {
        inbox(|i| i.hush = false);
        hush_now();
    }

    /// A sentence of the human's came while the talker's turn is out: that
    /// turn is stopped and its output from here on dropped, and the new
    /// sentence goes once it has ended, as the human's second half does
    /// ([`Self::hireling_hold`]). Taken as a correction ("no, the other
    /// one") rather than queued behind an answer they no longer want: the
    /// talker's session still holds the words before, so a question that
    /// did not mean to correct anything is answered all the same.
    fn hireling_supersede(&mut self) {
        let id = with(|s| {
            let stops = supersedes(s.turn_out, s.ahead.is_some(), s.cut_out, s.superseded);
            s.talker.clone().filter(|_| stops)
        });
        let Some(id) = id else {
            return;
        };
        if !crate::folio::stop(&id) {
            return;
        }
        with(|s| {
            s.superseded = true;
            if let Some(t) = &s.turn {
                trace::mark(t, "superseded", None, "the human said more");
            }
        });
    }

    /// Stops it when [`Self::hireling_busy`]. True when it did.
    pub(crate) fn hireling_stop_if_busy(&mut self) -> bool {
        if !self.hireling_busy() {
            return false;
        }
        self.hireling_stop();
        true
    }

    /// The Hireling's chord went down. While the Hireling acts it was a
    /// stop (`stopped`, from `chord_down`), and the orb stays up with it.
    /// Otherwise it is the orb's ([`crate::orb::chord`]): up, listening
    /// ([`Self::hireling_listen`] on its summons); up already, the keyboard
    /// for typing to it; typing, away, which closes the microphone. Held,
    /// it is one press: holding to talk is over, since the orb listens.
    pub(crate) fn hireling_chord(&mut self, stopped: bool) {
        let key = self.keys[crate::hotkey::Action::Hireling.index()].key;
        if !crate::dictate::anywhere::hireling_press(key) {
            return;
        }
        let up = orb::window().is_some();
        let turn = trace::new_turn("app", trace::now());
        trace::mark(&turn, "chord.down", None, if up { "away" } else { "up" });
        if stopped {
            // Taken now, so the orb shows the stop.
            self.hireling_tend();
            if up {
                return;
            }
        }
        self.orb_chord();
    }

    /// The orb came up, or its mic switch went on: the microphone opens,
    /// unless the switch is off. With push to talk it opens only while
    /// the talk key is held ([`held_key`]), never here.
    pub(crate) fn hireling_listen(&mut self) {
        held_key::arm();
        if !orb::mic_on() || orb::window().is_none() || held_key::push() {
            orb::set_listening(false);
            return;
        }
        if crate::dictate::open::start() {
            orb::set_listening(true);
        } else {
            orb::set_listening(false);
            let key = self.keys[crate::hotkey::Action::DictateAnywhere.index()].name();
            fail(&no_model(&key));
        }
    }

    /// The orb went away, or its mic switch went off: the microphone
    /// closes, and what it was still writing is not said.
    pub(crate) fn hireling_deaf(&mut self) {
        held_key::arm();
        // No pause will end the sentence that went ahead.
        self.hireling_ahead_cut("the microphone closed");
        with(|s| s.held = None);
        crate::dictate::open::stop();
        orb::set_listening(false);
    }

    /// The orb came up: the talker starts now, so it is warm by the time
    /// the human has said what they want.
    pub(crate) fn hireling_summon(&mut self) {
        orb::set_voice(crate::voice::is_on());
        // Before any talker is taken up or started: the lines the app
        // before this one left are this one's to carry.
        with(|s| {
            if !std::mem::replace(&mut s.carry_read, true) {
                if s.memory.is_empty() {
                    s.memory = talker::carry_load();
                }
                if s.before.is_none() {
                    s.before = talker::before_load();
                }
            }
        });
        let have = with(|s| s.talker.clone());
        if let Some(id) = have {
            if crate::folio::running(&id) {
                return;
            }
            // It ended under us: the next one starts fresh, and what
            // the old one said is still kept.
            self.hireling_keep(&id);
            with(|s| s.talker = None);
            talker_ended();
        }
        if let Some(id) = self.hireling_find_talker() {
            with(|s| {
                s.talker = Some(id);
                s.started = Some(Instant::now());
                s.seen = Some(Seen::default());
            });
            return;
        }
        let resume = with(|s| s.resume.take());
        let back = resume.is_some();
        match self.hireling_start(resume) {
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
                    // One that carries its own thread on has those lines.
                    s.carry = !back && !s.memory.is_empty();
                    s.went_back = back;
                    s.turn_out = false;
                    // The quiet that rotated the last one is not this
                    // one's: kept, every sentence before its first turn
                    // ends would start yet another session.
                    s.last_turn = None;
                    // A fresh talker saw nothing yet: its first sentence
                    // tells the window in front whole.
                    s.seen = Some(Seen::default());
                    s.front = None;
                    s.superseded = false;
                    s.answered = false;
                    // A fresh session holds no cut words.
                    s.cut_out = false;
                    s.cut_calls = false;
                    s.cut_short.clear();
                });
            }
            Err(e) => {
                with(|s| s.waiting.clear());
                fail(&format!("The Hireling could not start: {e}"));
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
        // Not beside a reflex still acting: its end wakes the app. Nor
        // while the human is still saying the rest.
        let held = with(|s| {
            s.held = s.held.filter(|at| at.elapsed() < HELD_LONGEST);
            s.held.is_some() || s.superseded
        });
        if held || !crate::folio::ready(&id) || with(|s| s.waiting.is_empty()) || reflex::busy() {
            return;
        }
        let Some(screen) = self.hireling_front() else {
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
        // What the stage shows, before the human's words: "this project"
        // and "this session" mean those.
        let staged = horadric_core::hireling_reach::stage_line(self.hireling_staged().as_ref());
        prompt = format!("{staged}\n\n{prompt}");
        let told = reflex::take_told();
        if !told.is_empty() {
            prompt = format!("{}\n\n{prompt}", told.join("\n"));
        }
        let (handoff, carry) = with(|s| (s.handoff.take(), std::mem::take(&mut s.carry)));
        let carried = match carry {
            true => with(|s| s.memory.carried()),
            false => String::new(),
        };
        let first = talk::first_words(handoff.as_deref().unwrap_or_default(), &carried);
        if !first.is_empty() {
            prompt = format!("{first}\n\n{prompt}");
        }
        // First of all: the session holds words the human never finished.
        let cut = with(|s| std::mem::take(&mut s.cut_short));
        if !cut.is_empty() {
            prompt = format!("{}\n\n{prompt}", ahead_rules::cut_note(&cut));
        }
        let turn = with(|s| s.turn.clone()).unwrap_or_default();
        // A new reply: whatever an earlier stop hushed is lifted.
        if !with(|s| s.turn_out) {
            crate::voice::feed_end();
        }
        if crate::folio::prompt(&id, &prompt) {
            trace::mark(&turn, "prompt.handed", Some(prompt.len() as u64), "");
            with(|s| {
                if !s.turn_out {
                    s.answered = false;
                }
                // Said while it worked, it joins the turn's command.
                s.current = Some(match s.current.take() {
                    Some(before) => format!("{before}\n{words}"),
                    None => words,
                });
                s.first_said = false;
                s.turn_out = true;
                s.human_turn = true;
                // The answer to the human's new words is heard.
                s.hushed = false;
                s.waiting_since = None;
                // Calls from here on are this turn's, not a cut one's.
                s.cut_calls = false;
                if let Some(a) = s.ahead.as_mut() {
                    a.sent = Some(Instant::now());
                }
            });
        } else {
            // Not taken: it waits for the next wake, the reflexes' lines
            // and the note of cut words with it.
            with(|s| {
                s.waiting.insert(0, words);
                s.cut_short = cut;
                // Still to be told: this prompt never reached it.
                s.handoff = handoff;
                s.carry = carry;
            });
            for line in told {
                reflex::tell_again(line);
            }
        }
    }

    /// Tells the talker the oldest report of the doer's that waits. The
    /// talker that handed the task over may be gone (a new topic in the
    /// same turn, a rotation) with the next one still starting: the report
    /// waits for it, and with no talker to come it goes into the carried
    /// lines, so the next one is told. Never dropped.
    pub(super) fn hireling_report(&mut self) {
        let Some(since) = with(|s| s.reports.first().map(|r| r.since)) else {
            return;
        };
        let talker = with(|s| s.talker.clone());
        let ready = talker.as_deref().map(crate::folio::ready);
        let waited = since.elapsed();
        match (doers::report(ready, waited), talker) {
            (doers::Report::Tell, Some(id)) => {
                let told = with(|s| s.reports[0].told.clone());
                if self.send_prompt(&id, &told) {
                    with(|s| s.reports.remove(0));
                    prompted();
                    return;
                }
                // Not taken though it takes prompts: tried again, for as
                // long as a talker coming up is waited for.
                if doers::report(Some(false), waited) == doers::Report::Wait {
                    return;
                }
            }
            (doers::Report::Wait, _) => return,
            _ => {}
        }
        let idle = with(|s| {
            let r = s.reports.remove(0);
            let said = match r.said.is_empty() {
                true => "the doer said nothing".to_string(),
                false => format!("the doer reported: {}", r.said),
            };
            s.memory
                .remember(&format!("(a task handed to the doer) {}", r.task), &said);
            talker::carry_save(&s.memory);
            // A talker that is up but never took it is told the lines
            // with the human's next sentence.
            s.carry = true;
            !s.turn_out && s.waiting.is_empty()
        });
        if idle {
            // Nobody to say it: the orb's line is all there is for now.
            orb::set_state(OrbState::Idle);
        }
    }

    /// The window in front for the next sentence, read on a thread of its
    /// own since a slow program would hold up every window of the app.
    /// None while the read is under way: the app is woken when it is done.
    /// Some(None) when nothing is to be told of it.
    fn hireling_front(&mut self) -> Option<Option<String>> {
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
        let (tx, rx) = mpsc::channel();
        let read = std::thread::Builder::new()
            .name("hireling-sentence".into())
            .spawn(move || {
                // Any program but those never read: the Hireling is granted
                // whatever it is pointed at (decided 2026-12-15), and a
                // takeover call in an elevated window is refused.
                let told = crate::companion::front::front_state(&mut seen, |_, _| true);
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
        // The talk key first: a press cut the voice already, and the cube
        // shows it listening before anything else changes it.
        self.hireling_talk_tend();
        // Before the sentences heard, so a sentence's own words replace
        // its last draft and never the other way round.
        if let Some(draft) = crate::dictate::open::take_draft() {
            orb::set_draft(&draft);
        }
        let (resumed, released) = inbox(|i| {
            (
                std::mem::take(&mut i.resumed),
                std::mem::take(&mut i.released),
            )
        });
        // The ear tells a drop only after its resume, so both in one wake
        // mean the speech has come and gone.
        if resumed {
            self.hireling_hold();
        }
        if released {
            with(|s| s.held = None);
        }
        self.hireling_ahead_tend();
        // A yes or no to the orb's question is its answer, never a stop.
        let barge = inbox(|i| {
            (i.heard.iter()).any(|(t, turn, _)| answers_orb(self, t, turn.as_deref()).is_none())
        });
        if barge {
            // A sentence heard or typed while the Hireling acts is a barge
            // in, as the talk chord was: the run stops first (its
            // interrupt is in the inbox now), then the sentence is said.
            // "Stop" is a sentence too, and a reflex.
            crate::hireling_touch::chord_down();
            // And the talker's turn, run or no run: what it still says or
            // does answers words the human has moved on from.
            self.hireling_supersede();
        }
        if inbox(|i| std::mem::take(&mut i.hush)) {
            hush_now();
        }
        let (said, heard, failed, interrupt, pause) = inbox(|i| {
            (
                std::mem::take(&mut i.said),
                std::mem::take(&mut i.heard),
                i.failed.take(),
                std::mem::take(&mut i.interrupt),
                std::mem::take(&mut i.pause),
            )
        });
        if interrupt || pause {
            STOPS.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
            stop_speaking();
            self.hireling_ahead_cut("stopped");
            if let Some(id) = with(|s| s.talker.clone()) {
                crate::folio::stop(&id);
            }
            // The stops reach the doer too, whichever of the two acts.
            self.hireling_stop_doer();
            // And a session of the Hireling's this app has not taken up,
            // one a reload left at work: the stops' memory refuses its
            // input, but its turn would go on unseen.
            self.hireling_stop_strays();
            // A question the stopped turn put stays no question: left up,
            // a yes after the human's next sentence would do it.
            self.takeover_orb_withdraw();
            with(|s| {
                s.paused = true;
                s.waiting.clear();
                s.front = None;
                s.held = None;
            });
            orb::set_state(if interrupt {
                OrbState::Idle
            } else {
                OrbState::Paused
            });
            orb::set_line(if interrupt {
                "Stopped. Nothing more is done until you say."
            } else {
                "Paused, since you took the mouse or keys. Say go on to carry on."
            });
        }
        if let Some(why) = failed {
            fail(&format!("I cannot hear: {why}"));
        }
        for text in said {
            // A reflex gave back the sentence it was handed: it came from
            // where that one did, whatever was said since.
            let from = with(|s| given_back(&mut s.reflexed, &text));
            say_from(self, text, from);
        }
        for (text, turn, from) in heard {
            if let Some(t) = &turn {
                trace::mark(t, "heard", Some(text.len() as u64), "open");
            }
            // The pause ended on the words the talker already has.
            if from != Said::Typed && self.hireling_ahead_confirm(&text, from) {
                continue;
            }
            with(|s| s.chord_turn = turn);
            say_from(self, text, from);
        }
        reflex::tend();
        self.hireling_watch_talker();
        self.hireling_clear_if_asked();
        self.hireling_fresh_if_asked();
        self.hireling_unstick();
        self.hireling_send();
        self.hireling_report();
        self.hireling_rest_if_idle();
        // For how long a quiet ends what the human says next.
        let acting = with(|s| s.turn_out && s.answered) || self.hireling_doer_acting().is_some();
        let asked = with(|s| s.asked) || self.takeover_orb_asking().is_some();
        crate::dictate::open::set_turn(asked, acting);
        crate::hireling_touch::watch(self.hireling_busy());
    }

    /// The human began speaking again just after a sentence went: unless
    /// the Hireling already said or did something about it, its answer is
    /// held so the rest joins it. A turn out already is stopped and its
    /// words wait again, to go with the rest as one prompt; the voice and
    /// a run the Hireling began are never held, the barge in cuts those.
    fn hireling_hold(&mut self) {
        // A turn gone ahead of its pause is cut or confirmed by the ear's
        // own word, never held and sent again.
        if self.hireling_doer_acting().is_some() || reflex::busy() || unconfirmed() {
            return;
        }
        let (waiting, unanswered) = with(|s| {
            let unanswered =
                s.turn_out && s.human_turn && !s.answered && !s.superseded && s.current.is_some();
            (!s.waiting.is_empty(), unanswered)
        });
        if unanswered {
            let Some(id) = with(|s| s.talker.clone()) else {
                return;
            };
            if !crate::folio::stop(&id) {
                return;
            }
            with(|s| {
                s.superseded = true;
                if let Some(words) = s.current.take() {
                    s.waiting.insert(0, words);
                    s.waiting_since.get_or_insert_with(Instant::now);
                }
                if let Some(t) = &s.turn {
                    trace::mark(t, "held", None, "the human went on");
                }
                s.held = Some(Instant::now());
            });
        } else if waiting {
            with(|s| s.held = Some(Instant::now()));
        }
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
        // The CLI would not carry the thread before on: a fresh talker
        // takes what waits, told the carried lines, and the human is told.
        // `went_back` is left for the end itself to take: gone later than
        // this, it still never got back into its thread, and the words
        // meant for it are not the next talker's ([`talker_ended`]).
        let no_way_back = with(|s| {
            let early = s.started.is_some_and(|t| t.elapsed() < BACK_FAILS_WITHIN);
            s.went_back && early
        });
        if no_way_back {
            self.hireling_end(&id);
            with(|s| {
                s.talker = None;
                s.rotated = Some(id);
                s.turn_out = false;
                s.current = None;
                s.front = None;
                s.handoff = None;
                s.mark = Some(NEW_THREAD);
            });
            orb::set_line(BACK_LOST);
            speak(BACK_LOST);
            self.hireling_summon();
            return;
        }
        // Gone by itself: no hook is left to keep its last turn, and the
        // registry still knows where its transcript is.
        self.hireling_keep(&id);
        talker_ended();
        let lost = with(|s| {
            let lost = s.turn_out || !s.waiting.is_empty();
            s.talker = None;
            s.turn_out = false;
            s.waiting.clear();
            s.front = None;
            s.current = None;
            lost && s.ahead.is_none()
        });
        ahead::forget();
        if lost {
            fail(GONE);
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
        // A stopped turn whose end never came holds every sentence back:
        // that talker is ended too, and its turn is out no longer.
        let superseded = with(|s| {
            let was = std::mem::take(&mut s.superseded);
            s.superseded_since = None;
            if was {
                s.cut_out = false;
                s.turn_out = false;
            }
            was
        });
        let stuck = superseded || (!crate::folio::ready(id) && !with(|s| s.turn_out));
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
            trace::end_current(&turn);
        }
        if stuck {
            // Ended as a rotation ends one: what the human allowed it is
            // the next one's, since this end is the app's doing.
            self.hireling_end(id);
            with(|s| {
                s.talker = None;
                s.rotated = Some(id.to_string());
            });
        }
        fail(NOT_TAKEN);
        true
    }

    /// Lets go of a stopped turn whose end never comes. Nothing is sent
    /// while one still ends, and every sentence the human goes on from
    /// stops a turn, so a result line lost once would hold the Hireling
    /// mute until its session was started anew. A turn that stopped goes
    /// on with the same talker; one that still runs can not be told from
    /// the next, so that talker is ended as a rotation ends one and what
    /// waits goes to a fresh one.
    fn hireling_unstick(&mut self) {
        let now = Instant::now();
        let stuck = with(|s| {
            if !s.superseded {
                s.superseded_since = None;
                return false;
            }
            ended_too_late(Some(*s.superseded_since.get_or_insert(now)), now)
        });
        if !stuck {
            return;
        }
        let id = with(|s| {
            s.superseded = false;
            s.superseded_since = None;
            s.cut_out = false;
            s.turn_out = false;
            s.last_turn = Some(now);
            if let Some(t) = &s.turn {
                trace::mark(t, "unstuck", None, "the stopped turn never ended");
            }
            s.talker.clone()
        });
        let Some(id) = id.filter(|id| crate::folio::busy(id)) else {
            return;
        };
        self.hireling_end(&id);
        let waits = with(|s| {
            s.talker = None;
            s.rotated = Some(id);
            s.current = None;
            !s.waiting.is_empty()
        });
        if waits {
            self.hireling_summon();
        }
    }

    /// Once a second, beside the wakes: a sentence that waited, a talker
    /// that went away, and the stops' rest once a turn's last hook is in.
    pub(crate) fn hireling_tick(&mut self) {
        self.hireling_talk_tick();
        self.hireling_ahead_tend();
        self.hireling_watch_talker();
        self.hireling_clear_if_asked();
        self.hireling_fresh_if_asked();
        self.hireling_unstick();
        self.hireling_send();
        self.hireling_report();
        self.hireling_rest_if_idle();
        // The voice starts and ends on threads of its own: a second late
        // is soon enough for Esc twice to be heard or let go.
        crate::hireling_touch::watch(self.hireling_busy());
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
    /// the memory's plain lines. After a long quiet the one ended is the
    /// thread before, to go back to, and the orb marks the new one; one
    /// that was full goes on as the same thread.
    fn hireling_rotate(&mut self) {
        let Some(id) = with(|s| s.talker.clone()) else {
            return;
        };
        let (percent, quiet, out) = with(|s| {
            let quiet = s.last_turn.map_or(0, |t| t.elapsed().as_secs());
            (s.reply.context_percent(), quiet, s.turn_out)
        });
        // Never under a turn: ending it would lose the command in flight.
        let Some(why) = talk::rotated(percent, quiet) else {
            return;
        };
        if out || !crate::folio::ready(&id) {
            return;
        }
        let quiet = why == talk::Rotated::Quiet;
        let before = (quiet.then(|| self.hireling_conversation(&id)).flatten())
            .and_then(|c| talk::Before::of(&c));
        self.hireling_end(&id);
        // One whose conversation is not known yet is no thread to go
        // back to: the thread before it stays the one.
        if let Some(b) = before.as_ref().filter(|_| quiet) {
            talker::before_save(Some(b));
        }
        with(|s| {
            s.talker = None;
            s.rotated = Some(id);
            if quiet {
                s.before = before.or(s.before.take());
                s.mark = Some(NEW_THREAD);
            }
        });
    }

    /// Ends the talker that called `hireling_fresh` or `hireling_back`
    /// once the turn it called from is over, as a rotation ends one, and
    /// starts the next at once so it is warm for the human's next
    /// sentence. After `hireling_fresh` the next one is told the handoff
    /// and the lines carried: unlike a clear, nothing is dropped. After
    /// `hireling_back` it carries on the conversation of the talker
    /// before, or, when that transcript is gone, starts fresh with the
    /// lines carried and the orb says so. Either way the one ended here
    /// becomes the thread before, so going back twice comes back here.
    /// The grants pass on as in a rotation.
    fn hireling_fresh_if_asked(&mut self) {
        let (asked, out, superseded) =
            with(|s| (s.fresh.is_some() || s.back, s.turn_out, s.superseded));
        if !horadric_core::hireling_reach::clear_now(asked, out, superseded) {
            return;
        }
        let (handoff, back, to, talker) = with(|s| {
            let back = std::mem::take(&mut s.back);
            let to = back.then(|| s.before.take()).flatten();
            (s.fresh.take(), back, to, s.talker.take())
        });
        // It went away by itself: there is no thread to leave.
        let Some(id) = talker else {
            with(|s| s.before = s.before.take().or(to));
            return;
        };
        let held = self.hireling_conversation(&id);
        self.hireling_end(&id);
        let resume = to.map(|b| b.session).filter(|c| talker::has_transcript(c));
        let lost = back && resume.is_none();
        let before = held.as_deref().and_then(talk::Before::of);
        // Left for a new topic with its conversation not known yet, the
        // thread before it stays the one to go back to. Gone back from,
        // there is none: the thread before is the one carried on now.
        let before = match back {
            true => before,
            false => before.or(with(|s| s.before.take())),
        };
        talker::before_save(before.as_ref());
        with(|s| {
            s.rotated = Some(id);
            s.before = before;
            s.handoff = match (back, lost) {
                (true, false) => Some(talk::BACK.to_string()),
                (true, true) => None,
                (false, _) => handoff.map(|h| talk::handoff(&h)),
            };
            s.mark = Some(match back && !lost {
                true => BACK_THREAD,
                false => NEW_THREAD,
            });
            s.resume = resume;
        });
        if lost {
            orb::set_line(BACK_LOST);
            speak(BACK_LOST);
        }
        self.hireling_summon();
    }

    /// Ends the talker that called `hireling_clear` once the turn it called
    /// from is over, as a rotation ends one, and drops the lines a fresh
    /// talker would be told, here and in their file: a clear that carried
    /// the last commands over would clear nothing. Only the context is
    /// fresh: nothing is taken out of the lore, where the old talker's
    /// transcript is kept and the fresh one recalls it. A sentence already sent during the turn joined
    /// the old talker's turn; one still waiting (held, a reflex at work, the
    /// window in front still being read) goes to the fresh one, started
    /// here since nothing else would start it before the human spoke again.
    /// The grants pass on as in a rotation: forgetting the talk takes back
    /// nothing the human allowed.
    fn hireling_clear_if_asked(&mut self) {
        let (asked, out, superseded) = with(|s| (s.clear, s.turn_out, s.superseded));
        if !horadric_core::hireling_reach::clear_now(asked, out, superseded) {
            return;
        }
        let talker = with(|s| {
            s.clear = false;
            s.memory = Memory::default();
            s.carry = false;
            talker::carry_save(&s.memory);
            // A clear outdoes a new topic asked in the same turn, and
            // leaves no thread to go back to.
            s.fresh = None;
            s.back = false;
            s.handoff = None;
            s.resume = None;
            s.mark = None;
            s.before = None;
            talker::before_save(None);
            s.talker.take()
        });
        if let Some(id) = talker {
            self.hireling_end(&id);
            with(|s| s.rotated = Some(id));
        }
        if !with(|s| s.waiting.is_empty()) {
            self.hireling_summon();
        }
    }

    /// The orb says once when a limit of the account is at 80 percent,
    /// in a line that fades like any other: the Hireling goes on, since
    /// the human asked for what it does.
    fn hireling_mark_limits(&mut self) {
        let mark = self.hireling_limit_mark();
        let told = with(|s| std::mem::replace(&mut s.marked, mark));
        if mark && !told {
            orb::set_line("Limits past 80 percent");
        }
    }

    /// Whether a limit of the account in use is at 80 percent or past it,
    /// for the orb's line.
    pub(crate) fn hireling_limit_mark(&self) -> bool {
        let usage = self.shared.usage.lock().ok().and_then(|u| u.clone());
        usage.is_some_and(|u| talk::limit_mark(&u.limits, super::unix_now()))
    }

    /// Cuts the turn of every Hireling session at work that is neither the
    /// talker taken up nor the doer on a task: after a reload neither is
    /// known until the orb comes up again, and a task the old app handed
    /// over may still be running.
    fn hireling_stop_strays(&mut self) {
        let talker = with(|s| s.talker.clone());
        let doer = self.hireling_doer_acting();
        let strays: Vec<String> = (self.folios.keys())
            .filter(|id| Some(*id) != talker.as_ref() && Some(*id) != doer.as_ref())
            .filter(|id| self.hireling_owns(id) && crate::folio::busy(id))
            .cloned()
            .collect();
        for id in strays {
            crate::folio::stop(&id);
        }
    }

    /// The talker this app started before a reload: its host outlives the
    /// app, and a second one would answer beside it.
    fn hireling_find_talker(&self) -> Option<String> {
        let ids: Vec<String> = self.folios.keys().cloned().collect();
        ids.into_iter()
            .find(|id| self.hireling_owns(id) && talker::is_talker(id) && crate::folio::running(id))
    }
}

/// Whether a sentence of the human's stops the talker's turn now: one is
/// out (`turn_out`) that the human sees, so not one gone ahead of its
/// pause (`ahead`), which the sentence cuts or confirms itself, and not
/// one already cut (`cut_out`) or stopped (`superseded`) and still ending.
fn supersedes(turn_out: bool, ahead: bool, cut_out: bool, superseded: bool) -> bool {
    turn_out && !ahead && !cut_out && !superseded
}

/// Whether sentences waiting since `since` have waited past
/// [`NOT_TAKEN_WITHIN`] at `now`. None waits for nothing.
fn waited_too_long(since: Option<Instant>, now: Instant) -> bool {
    since.is_some_and(|t| now.saturating_duration_since(t) >= NOT_TAKEN_WITHIN)
}

/// Whether a turn stopped at `since` has taken past
/// [`SUPERSEDED_LONGEST`] to end at `now`. None is no stopped turn.
fn ended_too_late(since: Option<Instant>, now: Instant) -> bool {
    since.is_some_and(|t| now.saturating_duration_since(t) >= SUPERSEDED_LONGEST)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sentence_a_reflex_gives_back_keeps_where_it_came_from() {
        let mut kept = Vec::new();
        reflex_took(&mut kept, "click send", Said::SpokenOverOutput);
        reflex_took(&mut kept, "open the mail", Said::Typed);
        // Whatever was said last, each comes back as it went.
        assert_eq!(given_back(&mut kept, "click send"), Said::SpokenOverOutput);
        assert_eq!(given_back(&mut kept, "open the mail"), Said::Typed);
        // Given back once: a second time nobody vouches for it.
        assert_eq!(
            given_back(&mut kept, "open the mail"),
            Said::SpokenOverOutput
        );
        // One never taken on is never taken for typed.
        assert!(!given_back(&mut kept, "delete it").may_waive());
        for n in 0..REFLEXED_MOST + 3 {
            reflex_took(&mut kept, &format!("click {n}"), Said::SpokenQuiet);
        }
        assert_eq!(kept.len(), REFLEXED_MOST);
    }

    #[test]
    fn a_yes_agrees_to_what_the_question_offered() {
        assert_eq!(
            agreed_to("Shall I reply to Ann that Thursday works?"),
            "reply to Ann that Thursday works"
        );
        assert_eq!(
            agreed_to("Both are done. Do you want me to send it to Bo?"),
            "send it to Bo"
        );
        assert_eq!(agreed_to("Skal jeg slette den?"), "slette den");
        assert_eq!(agreed_to("Which file?"), "Which file?");
        assert_eq!(agreed_to("Send it to Ann?"), "Send it to Ann?");
    }

    #[test]
    fn a_yes_from_before_the_question_is_no_answer() {
        let asked = 10_000_000;
        // Its phrase began before the question went up, or with it.
        assert!(answered_early(
            asked,
            Some(asked - 800_000),
            asked + 900_000
        ));
        assert!(answered_early(
            asked,
            Some(asked + 100_000),
            asked + 900_000
        ));
        assert!(!answered_early(
            asked,
            Some(asked + ANSWER_AFTER),
            asked + 900_000
        ));
        // Typed words have no phrase and go by when they came.
        assert!(answered_early(asked, None, asked + 50_000));
        assert!(!answered_early(asked, None, asked + 2_000_000));
        let turn = trace::new_turn("app", asked);
        assert_eq!(turn_began(&turn), Some(asked));
        assert_eq!(turn_began("no time in it"), None);
    }

    #[test]
    fn a_new_sentence_stops_only_a_turn_the_human_sees() {
        assert!(supersedes(true, false, false, false));
        // Nothing out, nothing to stop: the sentence just goes.
        assert!(!supersedes(false, false, false, false));
        // Gone ahead of its pause, the ear's words confirm or cut it.
        assert!(!supersedes(true, true, false, false));
        // Already ending: stopping it again would lose nothing but time.
        assert!(!supersedes(true, false, true, false));
        assert!(!supersedes(true, false, false, true));
    }

    #[test]
    fn a_stopped_turn_is_let_go_only_past_its_time() {
        let now = Instant::now();
        let since = now.checked_sub(SUPERSEDED_LONGEST).expect("the clock runs");
        assert!(ended_too_late(Some(since), now));
        assert!(!ended_too_late(Some(since + Duration::from_secs(1)), now));
        assert!(!ended_too_late(None, now));
    }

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
