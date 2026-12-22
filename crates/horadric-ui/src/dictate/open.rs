//! The Hireling's open microphone: while its orb is up and the orb's mic
//! switch is on, it listens all the time, and each sentence the human
//! says, ended by a pause, is written down and said to the Hireling
//! (decided 2026-12-15: "When I open the Hireling, it should just always
//! listen unless I mute.").
//!
//! It is dictation's ear and writer ([`super::Ear`], [`super::writer`]),
//! with these differences. Nothing goes to the model unless it sounds
//! like speech ([`sounds_like_speech`]), so the room, the keyboard and a
//! cough cost no CPU and no model call. It hears nothing while a
//! dictation records elsewhere and while the PC is locked: what is heard
//! then is dropped, not kept for later.
//!
//! Whether it hears while the Hireling's own voice speaks depends on
//! where the PC's sound goes ([`super::output`]). Into a headset or
//! headphones the microphone does not hear the voice, so it stays open,
//! and the human speaking over the voice cuts it at once
//! ([`Out::Barge`], decided 2026-12-20): what they say is a sentence like
//! any other, "stop" too. Through speakers it would hear itself, so while
//! the voice speaks there it hears through Windows' echo canceller
//! ([`super::echo`], decided 2026-12-20), which takes the PC's sound back
//! out, and speech must stand clear of what the canceller leaves of the
//! voice ([`Residual`]). With no canceller it is deaf until the voice is
//! done, as before.
//!
//! The same goes for every other sound the PC plays through speakers, a
//! video, music or a ding (decided 2026-12-20: "it must only listen to my
//! microphone, not all the other sounds on the PC"): while any of it
//! sounds, the ear hears through the canceller ([`Through`]), so a
//! video's words are taken out before anything is written down. With no
//! canceller the room is heard as it is, since being deaf under music
//! would leave the human unheard.
//!
//! Each sentence is also told apart from what the PC itself played: the
//! output's loudness is measured under its speech, and the sentence goes
//! on with where it came from ([`horadric_core::hireling_said`]). Under
//! the voice that is what plays besides it ([`said::apart`]).
//!
//! And the end of a sentence comes as soon as the human is done, and not
//! before. A quarter second after speech stops, what was said so far is
//! written down in the background ([`EARLY_QUIET`]), so when the pause is
//! over the words are already there and go at once; speech that goes on
//! throws them away. The words then say how long the pause is
//! ([`horadric_core::hireling_hush`]): a stop acts at once, a command or
//! an answer ends at the pace's floor, a sentence that may get a second
//! one waits longer, one cut on "and" or "um" nearly the ceiling, and
//! "wait" alone holds the turn and is never said. Speech that starts
//! again just after a sentence went ([`JOIN`]) tells the app, which holds
//! the Hireling's answer so the two go as one. While the human speaks,
//! drafts of the words go to the orb, so they see it hearing them.
//!
//! How the voice sounded has a say too: a small model hears the end of the
//! turn a breath after its last word ([`TURN_QUIET`], [`super::turn`]), and
//! where it is sure, a sentence the words leave open waits less or longer
//! ([`horadric_core::hireling_hush::sounded`]). It is never waited for.
//!
//! The pause is not waited out idle (decided 2026-12-20: speed is the
//! feature). A whole harmless command ends after a breath
//! ([`horadric_core::reflex::early`]), since no model is asked about it.
//! Any other sentence is told to the app a breath after its last word,
//! while the pause still runs ([`Out::Early`]), so the talker thinks
//! meanwhile; speech that goes on takes it back ([`Out::Unsaid`]), and the
//! pause ending on the same words confirms it.
//!
//! Nothing heard is kept: a sentence's samples live until the model wrote
//! them, and only its words go on.

use std::borrow::Cow;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use horadric_core::hireling_ahead as ahead;
use horadric_core::hireling_hush::{hush, sounded, Hush, Pace};
use horadric_core::hireling_said::{self as said, Over, Said, Sample};
use horadric_core::hireling_trace as trace;
use horadric_core::reflex::early;
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};

use super::output::{Kind, Output};
use super::{ms, turn, Ear, Job, LONGEST_PHRASE, TAIL};

pub mod phone;

/// Speech that begins this soon after a sentence went is its second
/// half more often than a new command ("What's happening? I don't see
/// LinkedIn up."): the app holds the first so both go as one. Past the
/// thinking pauses that a floor or a short sentence's wait cuts into.
const JOIN: usize = ms(1500);

/// How many chunks of the last speech the voice's fall is judged on:
/// about the last syllable.
const FADE_TAIL: usize = 10;

/// This much quiet after speech and what was said is written down early,
/// while the pause may still end it. As long as [`TAIL`], so the writing
/// holds the same sound the sentence would be cut with.
const EARLY_QUIET: usize = ms(250);

/// This much quiet after speech and the model hears whether the turn is
/// over: what it was trained to hear after the last word, and soon enough
/// that its answer is here before any pause ends.
const TURN_QUIET: usize = ms(200);

/// The quiet after which a sentence is told to the app ahead of its pause.
const AHEAD_QUIET: usize = ms(ahead::QUIET_MS as usize);

/// This much more speech after that, and the human is going on.
const WENT_ON: usize = ms(ahead::WENT_ON_MS as usize);

/// The quiet that ends a whole harmless command.
const EARLY_REFLEX: usize = ms(early::QUIET_MS as usize);

/// A writing stands for the sentence only if its sound ran this far past
/// the last speech in it: less, and its last word may be cut off.
const FIRM_TAIL: usize = ms(150);

/// Less speech than this in a phrase is a cough, a click or a word in
/// passing, never a command: dropped before the model.
const MIN_SPEECH: usize = ms(300);

/// Drafts for the orb begin once this much speech is heard, dense as a
/// voice: sooner than [`MIN_SPEECH`], so the words show while the first
/// of them is still said, and late enough that a click is not written.
const DRAFT_SPEECH: usize = ms(200);

/// Of the stretch from a phrase's first speech to its last, at least this
/// share must be speech, in tenths. Speech fills most of it; typing is
/// short loud clicks with quiet between, a fifth or so.
const SPEECH_SHARE: usize = 4;

/// The first this long of each time the Hireling's voice speaks through
/// the echo canceller, the ear only learns what the canceller leaves of
/// it ([`Residual`]) and hears no speech: no one cuts in before the voice
/// has said a word, and the leftover is loudest before the canceller has
/// learned the room. Not for any other sound: a ding in the middle of a
/// sentence must not make the ear deaf to the human, and what is learned
/// of the leftover covers a video from its start ([`Residual`]).
const SETTLE: usize = ms(400);

/// Speech through the canceller is at least this many times as loud as
/// its leftover: 6 dB, which the human's voice close to the microphone
/// clears and the leftover's own peaks do not.
const MARGIN: f32 = 2.0;

/// The leftover is learned as its loudness over the output's, the
/// canceller leaving a share of what plays, over this many of the last
/// chunks heard with nobody speaking: 10 s. Long, so a voice that rises
/// slowly under the bar is a small part of it and can not lift the bar
/// ahead of itself, as a peak that followed every chunk did.
const LEARN_CHUNKS: usize = 500;

/// Of those shares, the one this far up is the leftover's: above most of
/// its own peaks, and moved by a rising voice only once that is a tenth
/// of the window.
const LEFTOVER_AT: f32 = 0.9;

/// Until enough of the leftover is learned, it is taken for this share of
/// what plays, so a video's first words through a canceller nothing was
/// learned of yet are not taken for speech. A guess, not a measure: the
/// bar it makes is held to [`PRIOR_MOST`].
const PRIOR_SHARE: f32 = 0.02;

/// The most the guessed bar may stand, an RMS of full scale: a quiet
/// leftover's words stay under it, a voice at the microphone clears it,
/// and a voice under it that is learned as leftover is near the floor of
/// speech anyway.
const PRIOR_MOST: f32 = 0.01;

/// What the leftover is set against when the output's meter reads less:
/// the meter is a moment behind, and the room rings on after it falls.
const LEAST_OUT: f32 = said::LOUD;

/// The ear stays on the canceller this long after the PC last sounded
/// through speakers: the room rings on after the output's meter falls,
/// and a video's short pauses must not flip it between the two streams.
const LINGER: usize = ms(1000);

/// This long without a sample from the canceller and it has stopped
/// handing over: the plain stream is heard again rather than nothing.
/// The DSP stops when nothing plays, and when the sound moved to another
/// output than the one it was opened on.
const STALLED: usize = ms(60);

/// The microphone is opened anew after this long, for a canceller that
/// failed to come back, but only between sentences: opening it takes a
/// moment that would be missing from the middle of one.
const REFRESH: Duration = Duration::from_secs(180);

/// After the microphone fails, how long before it is tried again.
const RETRY: Duration = Duration::from_secs(3);

/// The listening now, moved on at each start and stop, so a sentence
/// written after the orb went away or was muted is not said.
static GEN: AtomicU64 = AtomicU64::new(0);
/// The stop flag of the listening thread running now.
static RUNNING: Mutex<Option<Arc<AtomicBool>>> = Mutex::new(None);
/// The PC is locked: nothing is heard, nothing is sent.
static LOCKED: AtomicBool = AtomicBool::new(false);
/// Speech is being heard this moment, for the orb's runes.
static HEARING: AtomicBool = AtomicBool::new(false);
/// How loud the microphone's last chunk was, 0 to 1, as `f32` bits, for
/// the orb's cube to move with the voice it hears.
static LEVEL: AtomicU32 = AtomicU32::new(0);
/// The `hireling_pause` setting, as its place in [`Pace::ALL`].
static PACE: AtomicU8 = AtomicU8::new(1);
/// The Hireling's last words asked something, or the orb asks: a short
/// reply is the answer, done sooner.
static ASKED: AtomicBool = AtomicBool::new(false);
/// The Hireling acts: "wait" is meant for it, said so the run stops.
static ACTING: AtomicBool = AtomicBool::new(false);

/// How long the Hireling waits before it answers, as set.
pub fn pace() -> Pace {
    Pace::ALL[usize::from(PACE.load(Ordering::Relaxed)).min(Pace::ALL.len() - 1)]
}

/// Sets it, from the state file at start or from Settings.
pub fn set_pace(pace: Pace) {
    let at = Pace::ALL.iter().position(|p| *p == pace).unwrap_or(1);
    PACE.store(at as u8, Ordering::Relaxed);
}

/// What the Hireling is doing, from the app's thread, for how long a
/// quiet ends what the human says next.
pub fn set_turn(asked: bool, acting: bool) {
    ASKED.store(asked, Ordering::Relaxed);
    ACTING.store(acting, Ordering::Relaxed);
}

/// What the writer gave back for the listening thread to take up.
struct Written {
    gen: u64,
    seq: u64,
    text: Result<String, String>,
    took: Duration,
}

static WRITTEN: Mutex<Vec<Written>> = Mutex::new(Vec::new());

/// The draft for the orb, until the app's thread shows it.
struct Draft {
    text: String,
    turn: Option<String>,
    /// The sentence's first draft is in it, which the trace marks.
    first: bool,
}

static DRAFT: Mutex<Option<Draft>> = Mutex::new(None);

/// Where each sentence on its way to the writer came from, by its trace
/// turn: the writer hands back only the words and the turn.
static SAIDS: Mutex<Vec<(String, Said)>> = Mutex::new(Vec::new());

/// Keeps where the sentence traced in `turn` came from until its words
/// are back.
fn keep_said(turn: &str, said: Said) {
    if let Ok(mut all) = SAIDS.lock() {
        // A writer that failed leaves its own behind; a handful is plenty.
        if all.len() >= 8 {
            all.remove(0);
        }
        all.push((turn.to_string(), said));
    }
}

/// Where the sentence traced in `turn` came from. One nothing was kept
/// for is vouched for by nobody.
fn take_said(turn: Option<&str>) -> Said {
    let kept = SAIDS.lock().ok().and_then(|mut all| {
        let at = all.iter().position(|(t, _)| Some(t.as_str()) == turn)?;
        Some(all.remove(at).1)
    });
    kept.unwrap_or(Said::SpokenOverOutput)
}

/// Opens the microphone, unless it is open. False when the speech model
/// is not on this machine yet: the orb says how to get it rather than
/// fetch hundreds of megabytes unasked.
pub fn start() -> bool {
    let fetched = super::models().is_some_and(|m| super::listening_with().is_fetched(&m));
    if !fetched {
        return false;
    }
    let Ok(mut running) = RUNNING.lock() else {
        return false;
    };
    if running.is_some() {
        return true;
    }
    let stop = Arc::new(AtomicBool::new(false));
    let gen = GEN.fetch_add(1, Ordering::AcqRel) + 1;
    let s = stop.clone();
    let spawned = thread::Builder::new()
        .name("hireling-ear".into())
        .spawn(move || listen(gen, &s));
    if spawned.is_ok() {
        *running = Some(stop);
    }
    spawned.is_ok()
}

/// Closes the microphone. What it heard and the model still writes is
/// not said.
pub fn stop() {
    let stop = RUNNING.lock().ok().and_then(|mut r| r.take());
    if let Some(stop) = stop {
        GEN.fetch_add(1, Ordering::AcqRel);
        stop.store(true, Ordering::Release);
    }
    HEARING.store(false, Ordering::Release);
    LEVEL.store(0, Ordering::Relaxed);
    // A draft not shown yet would come up after the orb went deaf.
    if let Ok(mut d) = DRAFT.lock() {
        *d = None;
    }
}

/// Whether speech is being heard this moment.
pub fn hearing() -> bool {
    HEARING.load(Ordering::Acquire)
}

/// How loud what the microphone hears is this moment, 0 to 1.
pub fn level() -> f32 {
    f32::from_bits(LEVEL.load(Ordering::Relaxed))
}

/// The loudness of a chunk, 0 to 1: speech near a twentieth of full scale
/// already moves the cube well, and a near shout fills it.
pub(super) fn loudness(chunk: &[f32]) -> f32 {
    if chunk.is_empty() {
        return 0.0;
    }
    let mean = chunk.iter().map(|x| x * x).sum::<f32>() / chunk.len() as f32;
    (mean.sqrt() * 8.0).sqrt().min(1.0)
}

/// The PC locked or unlocked. Locked, the microphone stays open but hears
/// nothing, and a sentence written since is not said.
pub fn set_locked(locked: bool) {
    LOCKED.store(locked, Ordering::Release);
    crate::app::hireling::phone::locked_now(locked);
}

/// Whether the PC is locked.
pub fn locked() -> bool {
    LOCKED.load(Ordering::Acquire)
}

/// Whether what listening `gen` hears is still to be said: the orb's
/// microphone while it is open and the PC unlocked, the phone's while its
/// session is open, locked or not (decided 2026-12-20: the phone works
/// while the human is away from the PC).
fn live(gen: u64) -> bool {
    match phone::owns(gen) {
        true => phone::live(gen),
        false => gen == GEN.load(Ordering::Acquire) && !LOCKED.load(Ordering::Acquire),
    }
}

/// The newest draft of the words being said, for the orb, on the app's
/// thread as it shows it. None when none came since the last.
pub fn take_draft() -> Option<String> {
    let d = DRAFT.lock().ok()?.take()?;
    if d.first {
        if let Some(t) = &d.turn {
            trace::mark(t, "orb.shown", Some(d.text.len() as u64), "draft");
        }
    }
    Some(d.text)
}

/// What the model wrote of a sentence from listening `gen`, on the
/// writer's thread: said to the Hireling while that listening is still
/// the one.
pub(super) fn heard(gen: u64, text: Result<String, String>, turn: Option<String>) {
    let live = live(gen);
    let from = take_said(turn.as_deref());
    // Whatever is not said lets go of an answer the app held for it, and
    // of a turn the talker began on it ahead of its pause.
    let mark = |why: &str| {
        if let Some(t) = &turn {
            trace::mark(t, "dropped", None, why);
        }
        crate::app::hireling::resume_dropped();
        crate::app::hireling::early_unsaid();
    };
    let acting = ACTING.load(Ordering::Relaxed);
    match text {
        _ if !live => mark("mic closed"),
        // The writer's own sentence, which the ear could not judge.
        Ok(text) if !acting && hush(&text, false) == Hush::Hold => mark("hold"),
        Ok(text) if worth_saying(&text) => crate::app::hireling::heard_open(text, turn, from),
        Ok(_) => mark("no words"),
        Err(e) => {
            crate::app::hireling::resume_dropped();
            crate::app::hireling::early_unsaid();
            crate::app::hireling::ear_failed(e);
        }
    }
}

/// What the model wrote of [`Job::Hearing`] `seq`, on the writer's thread,
/// `took` long: taken up by the listening thread at its next chunk.
pub(super) fn written(gen: u64, seq: u64, text: Result<String, String>, took: Duration) {
    if phone::owns(gen) {
        return phone::written(gen, seq, text, took);
    }
    if gen != GEN.load(Ordering::Acquire) {
        return;
    }
    if let Ok(mut w) = WRITTEN.lock() {
        w.push(Written {
            gen,
            seq,
            text,
            took,
        });
    }
}

/// The listening thread: the microphone until `stop`, opened again after
/// a failure and now and then between sentences ([`REFRESH`]), each
/// sentence said as it ends.
fn listen(gen: u64, stop: &AtomicBool) {
    // For the output's meter, which lives across the recordings below,
    // each of which sets COM up and lets it go again.
    // SAFETY: paired with the CoUninitialize at the end of this thread.
    let com = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok();
    let mut output = Output::new();
    let mut ear = OpenEar::new();
    let mut picks = Through::default();
    let mut fed = Fed::default();
    let mut turns = Turns::default();
    let mut failed = false;
    turn::prepare();
    super::tick(true);
    while !stop.load(Ordering::Acquire) {
        let opened = Instant::now();
        let heard = super::record_both(
            stop,
            true,
            None,
            &mut |chunk: &[f32], cancelled: Option<&[f32]>| {
                let written = WRITTEN
                    .lock()
                    .map(|mut w| std::mem::take(&mut *w))
                    .unwrap_or_default();
                let mut outs = Vec::new();
                for w in written.into_iter().filter(|w| w.gen == gen) {
                    outs.extend(ear.written(w.seq, w.text, ms(w.took.as_millis() as usize)));
                }
                take_turns(gen, &mut ear, &mut turns);
                ear.set_turn(
                    pace(),
                    ASKED.load(Ordering::Relaxed),
                    ACTING.load(Ordering::Relaxed),
                );
                // Speakers nobody could ask about may sound: deaf to the voice.
                // Speakers the canceller is pointed at count as what plays;
                // others it can not take out are heard whole.
                let (covered, away) = output.as_mut().map_or((0.0, 0.0), Output::elsewhere);
                let mix = said::with_covered(
                    output.as_mut().map_or(Sample::Unknown, Output::sample),
                    covered,
                );
                let speaking = crate::voice::speaking();
                // What the PC plays through speakers the microphone hears
                // too, the voice and a video alike: only through the
                // canceller, or the PC would command itself.
                let hears = picks.pick(mix, speaking, chunk.len(), handed(chunk, cancelled));
                let through = matches!(hears, Hears::Cancelled | Hears::Wait);
                // Where a sentence came from is judged when it is heard
                // ([`said::heard`]): through the canceller the PC's sound is
                // out of it. The rest of the mix is still traced.
                let sample = match through && speaking {
                    true => said::apart(mix, output.as_mut().and_then(Output::others)),
                    false => mix,
                };
                ear.set_away(away);
                ear.set_level(match mix {
                    Sample::Speakers(peak) => peak,
                    _ => 0.0,
                });
                ear.set_output(sample, speaking, through);
                // While a phone has the voice the PC speakers are silent, so
                // the room near the PC would barge in on a reply it never
                // hears and send its own words in the phone's turn.
                let deaf = hears == Hears::Deaf
                    || super::recording()
                    || LOCKED.load(Ordering::Acquire)
                    || crate::voice::elsewhere();
                let hears = if deaf { Hears::Deaf } else { hears };
                let heard = fed.take(hears, speaking, chunk, cancelled.unwrap_or(&[]));
                if deaf {
                    outs.extend(ear.deaf());
                    HEARING.store(false, Ordering::Release);
                    LEVEL.store(0, Ordering::Relaxed);
                } else {
                    if !heard.is_empty() {
                        let every = ms(super::draft_every().as_millis() as usize);
                        outs.extend(ear.hear(&heard, every));
                        LEVEL.store(loudness(&heard).to_bits(), Ordering::Relaxed);
                    }
                    HEARING.store(ear.voiced(), Ordering::Release);
                }
                let kind = output.as_ref().and_then(Output::kind);
                for out in outs {
                    act(gen, out, &mut turns, kind, through);
                }
                opened.elapsed() >= REFRESH && !ear.voiced()
            },
        );
        match heard {
            Ok(_) => failed = false,
            Err(e) => {
                // Told once, not at every retry.
                if !std::mem::replace(&mut failed, true) && gen == GEN.load(Ordering::Acquire) {
                    crate::app::hireling::ear_failed(e);
                }
                let mut waited = Duration::ZERO;
                while waited < RETRY && !stop.load(Ordering::Acquire) {
                    thread::sleep(Duration::from_millis(100));
                    waited += Duration::from_millis(100);
                }
            }
        }
    }
    HEARING.store(false, Ordering::Release);
    LEVEL.store(0, Ordering::Relaxed);
    super::tick(false);
    // Its COM pointers go before COM does.
    drop(output);
    if com {
        // SAFETY: pairs with the CoInitializeEx at the top.
        unsafe { CoUninitialize() };
    }
}

/// Takes up what the model made of how the turns listening `gen` hears
/// ended, traced so a pause too short or too long can be told from the
/// words'.
fn take_turns(gen: u64, ear: &mut OpenEar, turns: &mut Turns) {
    for (seq, over) in turn::take(gen) {
        if let Some(phrase) = ear.judged(seq, over) {
            let percent = (over * 100.0).round() as u64;
            trace::mark(&turns.of(phrase), "speech.turn", Some(percent), "% over");
        }
    }
}

/// Marks where the sentence traced in `turn` came from, and keeps it for
/// when its words are said. `kind` is where the PC's sound goes, and
/// `through` whether the microphone heard through the echo canceller.
fn mark_said(gen: u64, turn: &str, over: Over, kind: Option<Kind>, through: bool) {
    if phone::owns(gen) {
        // What the PC plays says nothing of whose words a phone heard, and
        // the browser takes the phone's own sound out: a sentence from it
        // counts as one said at the PC in a quiet room (decided
        // 2026-12-20), so music on the PC never makes it less sure.
        let from = Said::SpokenQuiet;
        let note = format!("{}, from the phone", said::word(from));
        trace::mark(turn, trace::SAID, Some(over.percent()), &note);
        keep_said(turn, from);
        return;
    }
    let from = over.said();
    let device = kind.map_or("no output", Kind::word);
    let voice = match (crate::voice::speaking(), through) {
        (true, true) => ", the voice speaking, through the echo canceller",
        (true, false) => ", the voice speaking",
        (false, true) => ", through the echo canceller",
        (false, false) => "",
    };
    let note = format!("{}, {device}{voice}; {}", said::word(from), over.path());
    trace::mark(turn, trace::SAID, Some(over.percent()), &note);
    keep_said(turn, from);
}

/// The trace turn of each phrase written down or said, made at its first
/// writing so the orb's first draft is timed in the sentence's turn.
#[derive(Default)]
struct Turns {
    by_phrase: Vec<(u64, String)>,
    /// The phrase whose draft the orb shows.
    shown: Option<u64>,
}

impl Turns {
    fn of(&mut self, phrase: u64) -> String {
        if let Some((_, t)) = self.by_phrase.iter().find(|(p, _)| *p == phrase) {
            return t.clone();
        }
        let t = trace::new_turn("app", trace::now());
        // Phrases dropped as noise leave theirs behind; a handful is plenty.
        if self.by_phrase.len() >= 8 {
            self.by_phrase.remove(0);
        }
        self.by_phrase.push((phrase, t.clone()));
        t
    }

    /// The turn of `phrase`, which ended: it and those before it are done.
    fn done(&mut self, phrase: u64) -> String {
        let t = self.of(phrase);
        self.by_phrase.retain(|(p, _)| *p > phrase);
        t
    }
}

fn act(gen: u64, out: Out, turns: &mut Turns, kind: Option<Kind>, through: bool) {
    match out {
        Out::Write {
            seq,
            phrase,
            pcm,
            early,
        } => {
            let turn = turns.of(phrase);
            if early {
                trace::mark(&turn, "speech.quiet", Some(pcm.len() as u64), "open");
            }
            let _ = super::writer().send(Job::Hearing {
                gen,
                seq,
                pcm,
                turn: early.then_some(turn),
            });
        }
        Out::Judge { seq, pcm } => turn::ask(gen, seq, pcm),
        Out::Draft { text, .. } if phone::owns(gen) => phone::draft(text),
        Out::Draft { phrase, text } => {
            let first = turns.shown.replace(phrase) != Some(phrase);
            let turn = Some(turns.of(phrase));
            if let Ok(mut d) = DRAFT.lock() {
                let first = first || d.as_ref().is_some_and(|d| d.first);
                *d = Some(Draft { text, turn, first });
            }
            crate::app::wake();
        }
        Out::Said {
            phrase,
            text,
            quiet,
            over,
        } => {
            // Already written: said at once, the pause that ended it in
            // the note, so the trace shows the time from the last word.
            let turn = turns.done(phrase);
            let note = format!("open early, {} ms quiet", quiet * 1000 / ms(1000));
            trace::mark(&turn, "speech.end", None, &note);
            mark_said(gen, &turn, over, kind, through);
            heard(gen, Ok(text), Some(turn));
        }
        Out::Sentence {
            phrase,
            pcm,
            quiet,
            over,
        } => {
            let turn = turns.done(phrase);
            let note = format!("open, {} ms quiet", quiet * 1000 / ms(1000));
            trace::mark(&turn, "speech.end", Some(pcm.len() as u64), &note);
            mark_said(gen, &turn, over, kind, through);
            let _ = super::writer().send(Job::Sentence {
                gen,
                pcm,
                turn: Some(turn),
            });
        }
        Out::Resumed => crate::app::hireling::resumed(),
        Out::Dropped => crate::app::hireling::resume_dropped(),
        Out::Early { phrase, text } => {
            if live(gen) && worth_saying(&text) {
                crate::app::hireling::heard_early(text, turns.of(phrase));
            }
        }
        Out::Unsaid => crate::app::hireling::early_unsaid(),
        Out::Barge { phrase, speech } => {
            // From this thread, not at the app's next wake: the human is
            // talking over it now.
            crate::voice::stop();
            let heard = (speech * 1000 / ms(1000)) as u64;
            let note = match through {
                true => "voice stopped, through the echo canceller",
                false => "voice stopped",
            };
            trace::mark(&turns.of(phrase), trace::BARGE, Some(heard), note);
        }
    }
}

/// What the open ear wants done.
#[derive(Debug)]
enum Out {
    /// Write `pcm`, phrase `phrase` so far, down in the background: a
    /// draft for the orb, or `early` the sentence's own words once speech
    /// stopped. Its answer comes back to [`OpenEar::written`] as `seq`.
    Write {
        seq: u64,
        phrase: u64,
        pcm: Vec<f32>,
        early: bool,
    },
    /// Judge by its sound whether the turn in `pcm` is over: the answer
    /// comes back to [`OpenEar::judged`] as `seq`, or never.
    Judge { seq: u64, pcm: Vec<f32> },
    /// Show this of what is being said.
    Draft { phrase: u64, text: String },
    /// The sentence ended with its words written: said now. `quiet` is
    /// the quiet after its last word, in samples.
    /// `over` is what the PC played under its speech.
    Said {
        phrase: u64,
        text: String,
        quiet: usize,
        over: Over,
    },
    /// The sentence ended with no writing of it: the writer writes it.
    Sentence {
        phrase: u64,
        pcm: Vec<f32>,
        quiet: usize,
        over: Over,
    },
    /// Speech began again within [`JOIN`] of the last sentence going.
    Resumed,
    /// That speech came to nothing said: a cough, a hold, the ear gone
    /// deaf.
    Dropped,
    /// The words so far, a breath after the last of them, while the pause
    /// that may end the sentence still runs: the talker may think ahead.
    /// Not the human's command until [`Out::Said`] brings the same words.
    Early { phrase: u64, text: String },
    /// The sentence told [`Out::Early`] is not what the human says: they
    /// went on, or it came to nothing said.
    Unsaid,
    /// The human speaks while the Hireling's voice does, `speech` samples
    /// of it so far: the voice stops for them. Once a phrase.
    Barge { phrase: u64, speech: usize },
}

/// A sentence told to the app ahead of its pause.
struct Went {
    /// The speech heard in its phrase by then, in samples.
    speech: usize,
    text: String,
}

/// A writing asked of the writer: of which phrase, where the last speech
/// it holds ended, and where its sound ends.
#[derive(Clone, Copy, Debug)]
struct Run {
    seq: u64,
    phrase: u64,
    voice: usize,
    upto: usize,
}

impl Run {
    /// Whether it holds all of phrase `phrase` up to its last speech at
    /// `voice`, the last word whole: then it is the sentence's words.
    fn covers(&self, phrase: u64, voice: usize) -> bool {
        self.phrase == phrase && self.voice == voice && self.upto >= voice + FIRM_TAIL
    }
}

/// A sentence the pause ended while its writing was still with the
/// writer: said when it comes, its sound kept should the writing fail.
struct Ended {
    seq: u64,
    phrase: u64,
    pcm: Vec<f32>,
    quiet: usize,
    over: Over,
}

/// Dictation's [`Ear`] over a microphone that never closes: only the
/// phrase being heard and the lead before it are kept, so an hour open
/// holds no more than one sentence. It asks for writings and decides
/// when a sentence ends, the writer being told and answering through
/// [`Out`] and [`OpenEar::written`]. Pure, so it is tested without a
/// microphone or a model.
struct OpenEar {
    ear: Ear,
    /// The samples from `base` on.
    pcm: Vec<f32>,
    base: usize,
    /// Samples heard in all.
    end: usize,
    /// The phrase being heard, counted on at each one that ends.
    phrase: u64,
    seq: u64,
    /// The writing with the writer: one at a time, so a slow model is
    /// never handed more than it can do.
    asked: Option<Run>,
    /// Where the last writing was asked, and how long the last one took,
    /// in samples, for how often the next may be.
    asked_at: usize,
    took: usize,
    /// The last speech the last writing held, so no draft writes the
    /// same speech twice.
    drafted: usize,
    /// The newest writing of this phrase.
    got: Option<(Run, String)>,
    /// This phrase had an early writing already.
    early: bool,
    ended: Option<Ended>,
    /// The last speech the turn model was asked about, as which number,
    /// and how likely it said the turn was over there.
    turn: Option<(usize, u64)>,
    over_at: Option<(usize, f32)>,
    /// The pause setting, and what the Hireling is doing (see
    /// [`set_turn`]), as of this chunk.
    pace: Pace,
    question: bool,
    acting: bool,
    /// Where the last sentence went, for [`JOIN`].
    sent_at: Option<usize>,
    /// This phrase began within [`JOIN`] and the app was told.
    resumed: bool,
    /// A hold ("wait", "um") was heard and cut, unsaid: speech before
    /// this sample is the rest of what was held, so the app keeps
    /// holding. Its audio is dropped at once, since minutes of thinking in
    /// one phrase would look like noise to [`sounds_like_speech`].
    hold_until: Option<usize>,
    /// The hold carried a [`Out::Resumed`] the app still holds for.
    carried: bool,
    /// The sentence the app has ahead of its pause.
    ahead: Option<Went>,
    /// The writing last weighed for going ahead, so each is weighed once.
    weighed: Option<u64>,
    level: Level,
    /// What the PC plays, and whether the Hireling's voice speaks, as of
    /// this chunk (see [`OpenEar::set_output`]).
    output: Sample,
    /// How loud the whole output plays (see [`OpenEar::set_level`]).
    out: f32,
    /// How loud other speakers than the default play (see
    /// [`OpenEar::set_away`]).
    away: f32,
    speaking: bool,
    /// What the PC played under this phrase's speech.
    over: Over,
    /// This phrase cut the voice already.
    barged: bool,
    /// This chunk comes through the echo canceller, the PC sounding
    /// through speakers.
    through: bool,
    residual: Residual,
}

/// What the echo canceller leaves of the PC's sound: learned while it
/// sounds and nobody speaks, so speech over it is told from it. Kept from
/// one time to the next, since the room and the canceller stay the same.
/// Learned against how loud the output plays ([`LEARN_CHUNKS`]), so a
/// video that starts or grows louder raises the bar at once, and the
/// human's own voice, which the output knows nothing of, does not.
#[derive(Default)]
struct Residual {
    /// Each chunk's loudness over the output's, newest last.
    shares: VecDeque<f32>,
    /// How much has been heard through the canceller this time the voice
    /// speaks, for [`SETTLE`].
    heard: usize,
    /// The human was in the middle of a phrase when the canceller or the
    /// voice came on: until that phrase ends nothing is learned, or
    /// their own words would be taken for the leftover and the bar set
    /// over them.
    spoken: bool,
}

impl Residual {
    /// The leftover's share of the output, once enough is learned.
    fn share(&self) -> Option<f32> {
        if self.shares.len() < SETTLE / ms(20) {
            return None;
        }
        let mut all: Vec<f32> = self.shares.iter().copied().collect();
        let at = ((all.len() - 1) as f32 * LEFTOVER_AT) as usize;
        Some(*all.select_nth_unstable_by(at, f32::total_cmp).1)
    }

    /// How loud speech through the canceller must be as the next chunk
    /// comes in, the output playing `out` loud and the Hireling's `voice`
    /// speaking or not: nothing can be while it settles.
    fn least(&self, out: f32, voice: bool) -> f32 {
        match self.share() {
            _ if voice && self.heard < SETTLE => f32::INFINITY,
            None => (PRIOR_SHARE * out * MARGIN).min(PRIOR_MOST),
            Some(share) => share * out.max(LEAST_OUT) * MARGIN,
        }
    }

    /// A chunk `rms` loud and `len` long came through the canceller, the
    /// output playing `out` loud, and was `speech` or not. Speech teaches
    /// nothing of the leftover.
    fn heard(&mut self, rms: f32, out: f32, len: usize, speech: bool) {
        self.heard += len;
        if !speech && !self.spoken {
            if self.shares.len() >= LEARN_CHUNKS {
                self.shares.pop_front();
            }
            self.shares.push_back(rms / out.max(LEAST_OUT));
        }
    }
}

/// What the ear hears of one turn of the microphone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Hears {
    /// The microphone as it is.
    Plain,
    /// The microphone with the PC's output taken out.
    Cancelled,
    /// Nothing this turn: the canceller's frames are still to come.
    Wait,
    /// Nothing, and what was begun is dropped: the voice speaks through
    /// speakers and nothing takes it out.
    Deaf,
}

/// Which of the microphone's two streams the ear hears, turn by turn: the
/// canceller's while the PC sounds through speakers and a moment after,
/// the plain one in a quiet room, where recognition keeps the sound it
/// was tuned on. The talk key's ear hears the same way ([`super::held`]).
pub(super) struct Through {
    /// Samples since the PC last sounded through speakers.
    quiet: usize,
    /// Samples since the canceller last handed any over.
    empty: usize,
}

impl Default for Through {
    fn default() -> Self {
        Through {
            quiet: LINGER,
            empty: 0,
        }
    }
}

impl Through {
    /// A turn of `plain` samples came while the PC played `mix`, the
    /// Hireling's voice `speaking` or not, the canceller handing over
    /// `cancelled` samples, None when there is no canceller.
    pub(super) fn pick(
        &mut self,
        mix: Sample,
        speaking: bool,
        plain: usize,
        cancelled: Option<usize>,
    ) -> Hears {
        if mix.echo_free() {
            // A headset: nothing of the PC reaches the microphone.
            *self = Through::default();
            return Hears::Plain;
        }
        // The voice counts before its first sample plays: the meter is a
        // moment behind, and one word of it heard plain is a command.
        let sounds = speaking || mix.sounds();
        self.quiet = match sounds {
            true => 0,
            false => self.quiet.saturating_add(plain),
        };
        if self.quiet >= LINGER {
            self.empty = 0;
            return Hears::Plain;
        }
        match cancelled {
            None if speaking => Hears::Deaf,
            None => Hears::Plain,
            Some(0) => {
                self.empty = self.empty.saturating_add(plain);
                // A canceller that hands over nothing is no canceller,
                // whatever the meter says: it may listen to an output the
                // sound has left, or the meter may be unreadable. Only
                // the voice is waited out, its echo being a command.
                match !speaking && self.empty >= STALLED {
                    true => Hears::Plain,
                    false => Hears::Wait,
                }
            }
            Some(_) => {
                self.empty = 0;
                Hears::Cancelled
            }
        }
    }
}

/// How much the canceller handed over this turn of `plain`, for
/// [`Through::pick`]: none when what it gave is all exact zeros while the
/// microphone hears sound, which is a canceller that lost the microphone
/// and not a quiet room, so the plain stream is heard instead.
pub(super) fn handed(plain: &[f32], cancelled: Option<&[f32]>) -> Option<usize> {
    let dead = |c: &[f32]| {
        !c.is_empty()
            && c.iter().all(|&x| x == 0.0)
            && super::speech::loudness(plain) > super::NO_SOUND
    };
    cancelled.map(|c| if dead(c) { 0 } else { c.len() })
}

/// The samples the ear is given each turn, of the stream [`Through`]
/// picked, so that going from one stream to the other neither drops
/// sound nor says it twice.
pub(super) struct Fed {
    /// The plain sound of the turns spent waiting for the canceller.
    withheld: Vec<f32>,
    last: Hears,
}

impl Default for Fed {
    fn default() -> Self {
        Fed {
            withheld: Vec::new(),
            last: Hears::Plain,
        }
    }
}

impl Fed {
    /// What the ear hears of a turn that brought `plain` and `cancelled`,
    /// the Hireling's voice `speaking` or not.
    pub(super) fn take<'a>(
        &mut self,
        hears: Hears,
        speaking: bool,
        plain: &'a [f32],
        cancelled: &'a [f32],
    ) -> Cow<'a, [f32]> {
        let was = std::mem::replace(&mut self.last, hears);
        match hears {
            Hears::Deaf => {
                self.withheld.clear();
                Cow::Borrowed(&[])
            }
            // The canceller hands over in its own frames, now and then
            // none in a turn.
            Hears::Wait => {
                match speaking {
                    // Never kept under the voice: plain, it is its echo.
                    true => self.withheld.clear(),
                    false => self.withheld.extend_from_slice(plain),
                }
                // No more than a stall is waited out without the voice.
                let over = self.withheld.len().saturating_sub(STALLED);
                self.withheld.drain(..over);
                Cow::Borrowed(&[])
            }
            Hears::Cancelled => {
                self.withheld.clear();
                // The canceller's first frames after the plain stream
                // hold what that stream gave already.
                let fresh = match was {
                    Hears::Plain => cancelled.len().saturating_sub(plain.len()),
                    _ => 0,
                };
                Cow::Borrowed(&cancelled[fresh..])
            }
            // The canceller stalled: what was heard while it was waited
            // for is the human's still.
            Hears::Plain if !self.withheld.is_empty() => {
                let mut all = std::mem::take(&mut self.withheld);
                all.extend_from_slice(plain);
                Cow::Owned(all)
            }
            Hears::Plain => Cow::Borrowed(plain),
        }
    }
}

/// How loud this phrase's speech was, for how its end fell.
#[derive(Default)]
struct Level {
    sum: f32,
    n: usize,
    last: VecDeque<f32>,
}

impl Level {
    fn add(&mut self, rms: f32) {
        self.sum += rms;
        self.n += 1;
        self.last.push_back(rms);
        if self.last.len() > FADE_TAIL {
            self.last.pop_front();
        }
    }

    /// The last moment's loudness over the phrase's, once there is enough
    /// speech to tell.
    fn fade(&self) -> Option<f32> {
        if self.n < 3 * FADE_TAIL || self.sum <= 0.0 {
            return None;
        }
        let last = self.last.iter().sum::<f32>() / self.last.len() as f32;
        Some(last / (self.sum / self.n as f32))
    }
}

impl OpenEar {
    fn new() -> Self {
        // A sentence ends only on a pause: one cut in the middle sent half
        // of what the human said as a turn of its own.
        let ear = Ear {
            longest: None,
            ..Ear::with_pause(ms(Pace::default().ceiling_ms() as usize))
        };
        OpenEar {
            ear,
            pcm: Vec::new(),
            base: 0,
            end: 0,
            phrase: 0,
            seq: 0,
            asked: None,
            asked_at: 0,
            took: 0,
            drafted: 0,
            got: None,
            early: false,
            ended: None,
            turn: None,
            over_at: None,
            pace: Pace::default(),
            question: false,
            acting: false,
            sent_at: None,
            resumed: false,
            hold_until: None,
            carried: false,
            ahead: None,
            weighed: None,
            level: Level::default(),
            output: Sample::Silent,
            out: 0.0,
            away: 0.0,
            speaking: false,
            over: Over::default(),
            barged: false,
            through: false,
            residual: Residual::default(),
        }
    }

    /// What the PC plays as the next chunk is heard, whether the
    /// Hireling's voice speaks then, and whether the chunk comes through
    /// the echo canceller.
    fn set_output(&mut self, output: Sample, speaking: bool, through: bool) {
        let voice = through && speaking;
        let came_on = (through && !self.through) || (voice && self.residual.heard == 0);
        if came_on {
            self.residual.spoken = self.ear.voiced;
        }
        if !voice {
            // The next time the voice speaks settles anew.
            self.residual.heard = 0;
        }
        (self.output, self.speaking) = (output, speaking);
        self.through = through;
        self.ear.least = match through {
            true => self.residual.least(self.out, speaking),
            false => 0.0,
        };
    }

    /// How loud the whole output plays as the next chunk is heard, the
    /// Hireling's voice too, 0 to 1: what the canceller's leftover follows.
    fn set_level(&mut self, out: f32) {
        self.out = out;
    }

    /// How loud speakers other than the default output play, which the
    /// canceller does not take out ([`said::heard_with`]).
    fn set_away(&mut self, away: f32) {
        self.away = away;
    }

    fn set_turn(&mut self, pace: Pace, asked: bool, acting: bool) {
        (self.pace, self.question, self.acting) = (pace, asked, acting);
    }

    /// The quiet that ends a phrase whose words are `text`, and whether
    /// they are a hold, dropped at the end of it rather than said.
    fn wait(&self, text: &str) -> (usize, bool) {
        let judged = match hush(text, self.question) {
            Hush::Hold if self.acting => Hush::Done(1.0),
            Hush::Done(done) => {
                // Only of the last word: speech since, and it is not known.
                let over = self.over_at.filter(|(v, _)| *v == self.ear.last_voice);
                Hush::Done(sounded(done, over.map(|o| o.1), self.level.fade()))
            }
            h => h,
        };
        let mut wait = ms(self.pace.wait_ms(judged) as usize);
        // No model is asked about a reflex, so the pause is all of its
        // latency: a command that is plainly whole goes after a breath.
        // Not while the Hireling acts, when any sentence is a barge in.
        if !self.acting && early::complete(text) {
            wait = wait.min(EARLY_REFLEX);
        }
        (wait, judged == Hush::Hold)
    }

    /// Tells the app the sentence `text`, writing `seq`, ahead of its
    /// pause when it is worth a turn, and takes back one told before that
    /// the newer writing no longer bears out.
    fn think_ahead(&mut self, seq: u64, text: String, out: &mut Vec<Out>) {
        if self.weighed.replace(seq) == Some(seq) {
            return;
        }
        if self.ahead.as_ref().is_some_and(|a| a.text == text) {
            return;
        }
        let worth = ahead::worth(&text, self.question);
        if self.ahead.take().is_some() && !worth {
            out.push(Out::Unsaid);
        }
        if worth {
            out.push(Out::Early {
                phrase: self.phrase,
                text: text.clone(),
            });
            self.ahead = Some(Went {
                speech: self.ear.voiced_len,
                text,
            });
        }
    }

    /// The sentence told ahead came to nothing said.
    fn unsay(&mut self, out: &mut Vec<Out>) {
        if self.ahead.take().is_some() {
            out.push(Out::Unsaid);
        }
    }

    /// `chunk` came in, drafts asked at most `every` samples apart: what
    /// to do about it.
    fn hear(&mut self, chunk: &[f32], every: usize) -> Vec<Out> {
        let at = self.end;
        self.pcm.extend_from_slice(chunk);
        self.end += chunk.len();
        // The ear cuts a phrase by itself only after the longest wait its
        // words could want.
        self.ear.pause = ms(self.pace.ceiling_ms() as usize);
        let mut out = Vec::new();
        let cut = self.ear.hear(at, chunk);
        if self.through {
            let speech = self.ear.voiced && self.ear.last_voice == self.end;
            let rms = super::speech::loudness(chunk);
            self.residual.heard(rms, self.out, chunk.len(), speech);
        }
        if !self.ear.voiced {
            self.residual.spoken = false;
        }
        if let Some(phrase) = cut {
            self.finish(phrase, &mut out);
        } else if self.ear.voiced {
            if self.ear.last_voice == self.end {
                self.level.add(super::speech::loudness(chunk));
                // Only under speech: what the PC plays in the pause after
                // says nothing of whose words these are.
                let heard = (chunk.len() * 1000 / ms(1000)) as u64;
                self.over
                    .add_heard(self.output, self.through, self.away, heard);
                if self.through {
                    self.over.bar(self.ear.least);
                }
            }
            if self.hold_until.take().is_some() {
                // What the hold waited for: the app's hold is its.
                self.resumed |= std::mem::take(&mut self.carried);
            }
            // More than a click since the sentence went ahead: the human
            // goes on, and the turn begun on half of it is cut now, so it
            // has ended by the time the whole of it is said.
            let speech = self.ear.voiced_len;
            if (self.ahead.as_ref()).is_some_and(|a| speech >= a.speech + WENT_ON) {
                self.unsay(&mut out);
            }
            // As much speech as makes a command, dense as a voice: a
            // cough or the keyboard does not silence the Hireling.
            let span = self.ear.last_voice - self.ear.first_voice;
            if self.speaking && !self.barged && sounds_like_speech(speech, span) {
                self.barged = true;
                out.push(Out::Barge {
                    phrase: self.phrase,
                    speech,
                });
            }
            self.judge(every, &mut out);
        }
        if self.hold_until.is_some_and(|until| self.end >= until) {
            self.hold_until = None;
            if std::mem::take(&mut self.carried) {
                out.push(Out::Dropped);
            }
        }
        // The ear never goes back before its phrase's start.
        let keep = self.ear.start.clamp(self.base, self.end);
        self.pcm.drain(..keep - self.base);
        self.base = keep;
        out
    }

    /// The ear cut `phrase` itself, at the long pause: said with its
    /// writing if one holds it all, else written.
    fn finish(&mut self, phrase: std::ops::Range<usize>, out: &mut Vec<Out>) {
        let (speech, span) = self.ear.cut_speech;
        let quiet = self.end - self.ear.last_voice;
        let voice = self.ear.last_voice;
        let id = self.phrase;
        let got = self.got.take().filter(|(r, _)| r.covers(id, voice));
        let hold = got.as_ref().is_some_and(|(_, text)| self.wait(text).1);
        let resumed = std::mem::take(&mut self.resumed);
        let over = self.over;
        self.next_phrase();
        if hold {
            self.unsay(out);
            self.hold(resumed);
            return;
        }
        if !sounds_like_speech(speech, span) {
            self.unsay(out);
            if resumed {
                out.push(Out::Dropped);
            }
            return;
        }
        // Said or written now: the app sets it against what went ahead.
        self.ahead = None;
        self.sent_at = Some(self.end);
        if let Some((_, text)) = got {
            out.push(Out::Said {
                phrase: id,
                text,
                quiet,
                over,
            });
            return;
        }
        let pcm = self.pcm[phrase.start - self.base..phrase.end - self.base].to_vec();
        match self.asked {
            // Writing it again would only queue behind the one on its way.
            Some(r) if r.covers(id, voice) => {
                self.ended = Some(Ended {
                    seq: r.seq,
                    phrase: id,
                    pcm,
                    quiet,
                    over,
                })
            }
            _ => out.push(Out::Sentence {
                phrase: id,
                pcm,
                quiet,
                over,
            }),
        }
    }

    /// Asks the turn model about the phrase so far, once after each last
    /// word.
    fn ask_turn(&mut self, out: &mut Vec<Out>) {
        let voice = self.ear.last_voice;
        if self.end - voice < TURN_QUIET || self.turn.is_some_and(|(v, _)| v == voice) {
            return;
        }
        self.seq += 1;
        self.turn = Some((voice, self.seq));
        let from = self.ear.start.clamp(self.base, self.end) - self.base;
        let from = from.max(
            self.pcm
                .len()
                .saturating_sub(horadric_memory::turn::LONGEST),
        );
        out.push(Out::Judge {
            seq: self.seq,
            pcm: self.pcm[from..].to_vec(),
        });
    }

    /// The turn model answered `seq`: how likely the turn was `over`. The
    /// phrase it is of, None when the human has spoken on or the phrase
    /// ended.
    fn judged(&mut self, seq: u64, over: f32) -> Option<u64> {
        let voice = self.ear.last_voice;
        if !self.ear.voiced || self.turn != Some((voice, seq)) {
            return None;
        }
        self.over_at = Some((voice, over));
        Some(self.phrase)
    }

    /// In a phrase, speech or the quiet after it: ends the sentence if its
    /// words say the quiet is long enough, else asks for a writing if one
    /// is due.
    fn judge(&mut self, every: usize, out: &mut Vec<Out>) {
        let voice = self.ear.last_voice;
        let quiet = self.end - voice;
        let (speech, span) = (self.ear.voiced_len, voice - self.ear.first_voice);
        let soon = self
            .sent_at
            .is_some_and(|at| self.ear.first_voice.saturating_sub(at) <= JOIN);
        // Told once there is speech enough to be a voice, so a click does
        // not hold the Hireling's answer.
        if soon && !self.resumed && speech >= DRAFT_SPEECH && dense(speech, span) {
            self.resumed = true;
            out.push(Out::Resumed);
        }
        if sounds_like_speech(speech, span) {
            self.ask_turn(out);
        }
        let held = self
            .got
            .as_ref()
            .filter(|(r, _)| r.covers(self.phrase, voice));
        if let Some((seq, text)) = held.map(|(r, t)| (r.seq, t.clone())) {
            let (wait, hold) = self.wait(&text);
            if hold {
                self.ear.cut((self.ear.last_voice + TAIL).min(self.end));
                let resumed = std::mem::take(&mut self.resumed);
                self.next_phrase();
                self.unsay(out);
                self.hold(resumed);
            } else if quiet >= wait && sounds_like_speech(speech, span) {
                // Short of speech, it waits for the ear's own cut, which
                // drops it.
                self.end_now(text, quiet, out);
            } else if quiet >= AHEAD_QUIET && !self.acting && sounds_like_speech(speech, span) {
                self.think_ahead(seq, text, out);
            }
            return;
        }
        if self.asked.is_some() || !dense(speech, span) {
            return;
        }
        let since = self.end - self.asked_at;
        // A phrase has no longest, but the writer keeps the pieces of it
        // it has written ([`horadric_memory::pieces`]), so a writing costs
        // what came since and never much more. Past dictation's longest
        // the model rests a little longer between them, and no more than
        // that: the last one, due at the pause, waits for this too.
        let long = usize::from(self.end - self.ear.start >= LONGEST_PHRASE);
        let rest = self.took * (2 + long);
        let (ask, early) = if quiet >= EARLY_QUIET {
            // The first early writing of a phrase goes at once. One after
            // a breath waits as drafts do, so long speech with many breaths
            // keeps the model busy half the time at most.
            let due = !self.early || since >= rest;
            (due && speech >= MIN_SPEECH, true)
        } else {
            let due = since >= every.max(rest) && voice > self.drafted;
            (due && speech >= DRAFT_SPEECH, false)
        };
        if !ask {
            return;
        }
        self.seq += 1;
        self.asked = Some(Run {
            seq: self.seq,
            phrase: self.phrase,
            voice,
            upto: self.end,
        });
        self.asked_at = self.end;
        self.drafted = voice;
        self.early |= early;
        let from = self.ear.start.clamp(self.base, self.end) - self.base;
        out.push(Out::Write {
            seq: self.seq,
            phrase: self.phrase,
            pcm: self.pcm[from..].to_vec(),
            early,
        });
    }

    /// The writer answered writing `seq`, which took `took` samples' time.
    fn written(&mut self, seq: u64, text: Result<String, String>, took: usize) -> Vec<Out> {
        let mut out = Vec::new();
        let Some(run) = self.asked.filter(|r| r.seq == seq) else {
            return out;
        };
        self.asked = None;
        self.took = took;
        if let Some(e) = self.ended.take_if(|e| e.seq == seq) {
            out.push(match text {
                Ok(text) => Out::Said {
                    phrase: e.phrase,
                    text,
                    quiet: e.quiet,
                    over: e.over,
                },
                Err(_) => Out::Sentence {
                    phrase: e.phrase,
                    pcm: e.pcm,
                    quiet: e.quiet,
                    over: e.over,
                },
            });
            return out;
        }
        let Ok(text) = text else { return out };
        if run.phrase != self.phrase {
            return out;
        }
        if worth_saying(&text) {
            out.push(Out::Draft {
                phrase: run.phrase,
                text: text.clone(),
            });
        }
        // A stop goes without any pause, as long as nothing was said
        // after the sound it was written from.
        let voice = self.ear.last_voice;
        if self.ear.voiced && run.voice == voice && hush(&text, self.question) == Hush::Now {
            self.end_now(text, self.end - voice, &mut out);
            return out;
        }
        self.got = Some((run, text));
        out
    }

    /// Ends the phrase being heard here, its words `text`.
    fn end_now(&mut self, text: String, quiet: usize, out: &mut Vec<Out>) {
        self.ear.cut((self.ear.last_voice + TAIL).min(self.end));
        // Said, a phrase that resumed is the second half the app waits for.
        self.resumed = false;
        // And the app sets it against what went ahead.
        self.ahead = None;
        self.sent_at = Some(self.end);
        let over = self.over;
        let phrase = self.next_phrase();
        out.push(Out::Said {
            phrase,
            text,
            quiet,
            over,
        });
    }

    /// A hold was cut, unsaid: speech within the hold's time is what it
    /// waited for. `resumed` when the app holds an answer for it.
    fn hold(&mut self, resumed: bool) {
        self.hold_until = Some(self.end + ms(self.pace.hold_ms() as usize));
        self.carried |= resumed;
    }

    /// The phrase being heard ended: the next is a new one. Its id.
    fn next_phrase(&mut self) -> u64 {
        self.got = None;
        self.early = false;
        self.weighed = None;
        self.level = Level::default();
        self.over = Over::default();
        self.barged = false;
        self.phrase += 1;
        self.phrase - 1
    }

    /// Heard nothing this moment: a phrase begun is dropped whole, since
    /// half a sentence is no command. One already ended is still said.
    fn deaf(&mut self) -> Vec<Out> {
        let held = self.hold_until.take().is_some() && std::mem::take(&mut self.carried);
        let dropped = held || (self.ear.voiced && std::mem::take(&mut self.resumed));
        if self.ear.voiced {
            self.next_phrase();
        }
        self.ear.forget(self.end);
        self.pcm.clear();
        self.base = self.end;
        let mut out = Vec::new();
        if dropped {
            out.push(Out::Dropped);
        }
        self.unsay(&mut out);
        out
    }

    fn voiced(&self) -> bool {
        self.ear.voiced
    }
}

/// Whether a phrase with `speech` samples of speech, its first and last
/// speech `span` samples apart, is worth writing down: long enough to be
/// a command, and dense enough to be a voice and not the keyboard.
fn sounds_like_speech(speech: usize, span: usize) -> bool {
    speech >= MIN_SPEECH && dense(speech, span)
}

/// Whether speech fills enough of its `span` to be a voice.
fn dense(speech: usize, span: usize) -> bool {
    speech * 10 >= span * SPEECH_SHARE
}

/// What Whisper writes for noise it took for speech: said to the
/// Hireling, each would be a turn of the model for nothing.
const NOT_SAID: [&str; 8] = [
    "you",
    "thank you",
    "thanks for watching",
    "bye",
    "blank_audio",
    "music",
    "silence",
    "inaudible",
];

/// Whether Whisper's `text` is words someone said: letters, and not one
/// of the lines it makes up from noise.
pub(super) fn worth_saying(text: &str) -> bool {
    let bare: String = text
        .chars()
        .filter(|c| c.is_alphanumeric() || c.is_whitespace() || *c == '_')
        .collect::<String>()
        .to_lowercase();
    let bare = bare.split_whitespace().collect::<Vec<_>>().join(" ");
    !bare.is_empty() && !NOT_SAID.contains(&bare.as_str())
}

/// The same for words said with the talk key held: the human meant to
/// speak, so "thank you" is said, and only a mark such as "[Music]" is
/// not.
pub(super) fn keyed_words(text: &str) -> bool {
    let text = text.trim().trim_end_matches('.');
    let mark = (text.starts_with('[') && text.ends_with(']'))
        || (text.starts_with('(') && text.ends_with(')'));
    !mark && text.contains(char::is_alphanumeric)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Parakeet's draft pace, in samples.
    const EVERY: usize = ms(200);

    /// `secs` of a tone `loud` RMS, in 20 ms chunks as WASAPI gives them.
    fn sound(loud: f32, secs: f32) -> Vec<Vec<f32>> {
        let amp = loud * std::f32::consts::SQRT_2;
        let n = (secs * super::super::RATE as f32) as usize;
        let all: Vec<f32> = (0..n).map(|i| (i as f32 * 0.3).sin() * amp).collect();
        all.chunks(ms(20)).map(<[f32]>::to_vec).collect()
    }

    /// A sentence that came out: where it did, in samples, and its words,
    /// or its length when the writer is still to write it.
    #[derive(Debug, PartialEq)]
    enum Came {
        Said(usize, String),
        Sentence(usize, usize),
    }

    /// A writer that answers each writing `late` chunks after it was
    /// asked, with what `says` makes of its length.
    struct Writer<'a> {
        says: &'a dyn Fn(usize) -> String,
        late: usize,
        due: Vec<(usize, u64, String)>,
        writings: usize,
        early: usize,
        drafts: Vec<String>,
        resumed: usize,
        dropped: usize,
        /// The sentences told ahead of their pause, each with where.
        ahead: Vec<(usize, String)>,
        unsaid: usize,
        /// Where the voice was cut, in samples.
        barges: Vec<usize>,
        /// Where each sentence that came out came from.
        from: Vec<Said>,
        /// The voice speaks through speakers the whole time, heard
        /// through the echo canceller, the PC playing this besides it.
        voice: Option<Sample>,
        /// What the turn model answers, as late as the writer, if it is
        /// there to; and how long each sound it was asked about was.
        turn: Option<f32>,
        turns_due: Vec<(usize, u64)>,
        judged: Vec<usize>,
    }

    impl<'a> Writer<'a> {
        fn new(late: usize, says: &'a dyn Fn(usize) -> String) -> Self {
            Writer {
                says,
                late,
                due: Vec::new(),
                writings: 0,
                early: 0,
                drafts: Vec::new(),
                resumed: 0,
                dropped: 0,
                ahead: Vec::new(),
                unsaid: 0,
                barges: Vec::new(),
                from: Vec::new(),
                voice: None,
                turn: None,
                turns_due: Vec::new(),
                judged: Vec::new(),
            }
        }

        fn hear(&mut self, ear: &mut OpenEar, parts: &[(f32, f32)]) -> Vec<Came> {
            let mut came = Vec::new();
            let mut tick = 0;
            for &(loud, secs) in parts {
                for c in sound(loud, secs) {
                    tick += 1;
                    let mut outs = Vec::new();
                    let (now, later): (Vec<_>, Vec<_>) =
                        self.due.drain(..).partition(|(at, _, _)| *at <= tick);
                    self.due = later;
                    for (_, seq, text) in now {
                        outs.extend(ear.written(seq, Ok(text), self.late * ms(20)));
                    }
                    if let Some(over) = self.turn {
                        let late = |(at, _): &(usize, u64)| *at > tick;
                        for (_, seq) in self.turns_due.iter().filter(|d| !late(d)) {
                            ear.judged(*seq, over);
                        }
                        self.turns_due.retain(late);
                    }
                    if let Some(besides) = self.voice {
                        ear.set_output(besides, true, true);
                    }
                    outs.extend(ear.hear(&c, EVERY));
                    for o in outs {
                        match o {
                            Out::Write {
                                seq, pcm, early, ..
                            } => {
                                self.writings += 1;
                                self.early += usize::from(early);
                                self.due
                                    .push((tick + self.late, seq, (self.says)(pcm.len())));
                            }
                            Out::Judge { seq, pcm } => {
                                self.judged.push(pcm.len());
                                self.turns_due.push((tick + self.late, seq));
                            }
                            Out::Draft { text, .. } => self.drafts.push(text),
                            Out::Said { text, over, .. } => {
                                self.from.push(over.said());
                                came.push(Came::Said(ear.end, text))
                            }
                            Out::Sentence { pcm, over, .. } => {
                                self.from.push(over.said());
                                came.push(Came::Sentence(ear.end, pcm.len()))
                            }
                            Out::Barge { .. } => self.barges.push(ear.end),
                            Out::Resumed => self.resumed += 1,
                            Out::Dropped => self.dropped += 1,
                            Out::Early { text, .. } => self.ahead.push((ear.end, text)),
                            Out::Unsaid => self.unsaid += 1,
                        }
                    }
                }
            }
            came
        }
    }

    /// What comes of `parts` with Parakeet's pace and words that may go
    /// on, so only a pause near the ceiling ends a sentence.
    fn hear(ear: &mut OpenEar, parts: &[(f32, f32)]) -> Vec<Came> {
        Writer::new(5, &|_| "Open the settings and".to_string()).hear(ear, parts)
    }

    fn said(text: &'static str) -> impl Fn(usize) -> String {
        move |_| text.to_string()
    }

    /// The quiet that ends `text` at the default pace, a steady voice.
    fn pause(text: &str) -> usize {
        ms(Pace::Normal.wait_ms(hush(text, false)) as usize)
    }

    /// Whether a sentence came `after` its last word as `text`'s pause
    /// says, give or take the chunk it came in.
    fn on_time(after: usize, wait: usize) -> bool {
        (wait..wait + ms(40)).contains(&after)
    }

    /// Where the speech of `parts` ends, the quiet after it the last part.
    fn last_word(parts: &[(f32, f32)]) -> usize {
        let all: f32 = parts[..parts.len() - 1].iter().map(|p| p.1).sum();
        ms((all * 1000.0).round() as usize)
    }

    #[test]
    fn a_thinking_pause_inside_a_sentence_does_not_cut_it() {
        // "Open the settings and ... (a second and a half to think) ...".
        let mut ear = OpenEar::new();
        let came = hear(
            &mut ear,
            &[
                (0.001, 1.0),
                (0.1, 1.5),
                (0.001, 1.5),
                (0.1, 1.0),
                (0.001, 3.5),
            ],
        );
        let [Came::Said(at, _)] = came.as_slice() else {
            panic!("{came:?}")
        };
        assert!(
            on_time(at - ms(5000), pause("Open the settings and")),
            "{at}"
        );
    }

    #[test]
    fn a_long_sentence_without_a_pause_is_never_cut() {
        let mut ear = OpenEar::new();
        let mut w = Writer::new(5, &|_| "Open the settings and".to_string());
        // Syllables with the short dips between them a voice has, so the
        // room's noise is not learned as the voice itself.
        let mut parts = vec![(0.001, 1.0)];
        parts.extend([(0.1, 0.5), (0.001, 0.04)].repeat(83));
        parts.push((0.001, 3.5));
        let came = w.hear(&mut ear, &parts);
        let [Came::Said(at, _)] = came.as_slice() else {
            panic!("{came:?}")
        };
        assert!(*at > ms(45_000), "{at}");
        // Fewer writings than a steady pace of one every 2 took would ask.
        assert!(w.writings < 45_000 / (2 * 5 * 20), "{}", w.writings);
    }

    #[test]
    fn a_pause_ends_one_sentence_and_the_next_is_its_own() {
        let mut ear = OpenEar::new();
        let came = hear(
            &mut ear,
            &[
                (0.001, 1.0),
                (0.1, 1.0),
                (0.001, 3.2),
                (0.1, 1.0),
                (0.001, 3.2),
            ],
        );
        assert_eq!(came.len(), 2, "{came:?}");
    }

    #[test]
    fn a_click_or_a_cough_is_not_sent() {
        let mut ear = OpenEar::new();
        let says = said("Stop.");
        let mut w = Writer::new(2, &says);
        assert!(w
            .hear(&mut ear, &[(0.001, 1.0), (0.2, 0.15), (0.001, 3.5)])
            .is_empty());
        assert_eq!(w.writings, 0);
        // A cough as long as a short word may be drafted, never said.
        assert!(hear(&mut ear, &[(0.2, 0.25), (0.001, 3.5)]).is_empty());
    }

    #[test]
    fn typing_is_not_speech_and_is_never_written() {
        // A key every 200 ms, each click a chunk loud.
        let keys: Vec<(f32, f32)> = (0..20).flat_map(|_| [(0.2, 0.02), (0.001, 0.18)]).collect();
        let mut ear = OpenEar::new();
        let mut parts = vec![(0.001, 1.0)];
        parts.extend(keys);
        parts.push((0.001, 3.5));
        let says = said("Open it.");
        let mut w = Writer::new(2, &says);
        assert!(w.hear(&mut ear, &parts).is_empty());
        assert_eq!(w.writings, 0);
        assert!(!sounds_like_speech(ms(800), ms(4000)));
        assert!(sounds_like_speech(ms(800), ms(1200)));
    }

    #[test]
    fn an_hour_of_quiet_keeps_nothing_and_writes_nothing() {
        let mut ear = OpenEar::new();
        let says = said("Thank you.");
        let mut w = Writer::new(2, &says);
        w.hear(&mut ear, &[(0.001, 30.0)]);
        assert_eq!(w.writings, 0);
        assert!(
            ear.pcm.len() <= super::super::LEAD + ms(20),
            "{}",
            ear.pcm.len()
        );
    }

    #[test]
    fn going_deaf_drops_the_half_sentence() {
        let mut ear = OpenEar::new();
        hear(&mut ear, &[(0.001, 0.5), (0.1, 0.8)]);
        assert!(ear.deaf().is_empty());
        let came = hear(&mut ear, &[(0.001, 3.5)]);
        assert!(came.is_empty());
        assert!(ear.pcm.len() <= super::super::LEAD + ms(20));
    }

    #[test]
    fn a_reflex_command_goes_at_the_floor_without_writing_it_again() {
        let parts = [(0.001, 1.0), (0.1, 1.2), (0.001, 1.5)];
        let mut ear = OpenEar::new();
        // Parakeet: about 100 ms a writing.
        let says = said("Open LinkedIn in a new browser window.");
        let mut w = Writer::new(5, &says);
        let came = w.hear(&mut ear, &parts);
        assert_eq!(came.len(), 1, "{came:?}");
        let Came::Said(at, text) = &came[0] else {
            panic!("{came:?}")
        };
        assert_eq!(text, "Open LinkedIn in a new browser window.");
        let after = at - last_word(&parts);
        assert!(
            on_time(after, ms(Pace::Normal.floor_ms() as usize)),
            "{after}"
        );
        assert_eq!(w.early, 1);
        assert!(!w.drafts.is_empty());
    }

    #[test]
    fn a_whole_sentence_gets_a_second_to_think() {
        // Said on 2026-12-15, when the Hireling took the turn too soon.
        for text in ["What's happening?", "I don't see LinkedIn up."] {
            let parts = [(0.001, 1.0), (0.1, 1.2), (0.001, 2.5)];
            let mut ear = OpenEar::new();
            let says = |_: usize| text.to_string();
            let mut w = Writer::new(5, &says);
            let came = w.hear(&mut ear, &parts);
            let [Came::Said(at, _)] = came.as_slice() else {
                panic!("{text}: {came:?}")
            };
            let after = at - last_word(&parts);
            assert!(on_time(after, pause(text)), "{text}: {after}");
            assert!((ms(1300)..ms(1800)).contains(&after), "{text}: {after}");
        }
    }

    #[test]
    fn the_pace_setting_moves_the_wait() {
        let parts = [(0.001, 1.0), (0.1, 1.2), (0.001, 3.0)];
        let mut after = Vec::new();
        for pace in Pace::ALL {
            let mut ear = OpenEar::new();
            ear.set_turn(pace, false, false);
            let says = said("What's happening?");
            let mut w = Writer::new(5, &says);
            let came = w.hear(&mut ear, &parts);
            let [Came::Said(at, _)] = came.as_slice() else {
                panic!("{pace:?}: {came:?}")
            };
            after.push(at - last_word(&parts));
        }
        // Short is the pause before the feedback, about 0.9 s.
        assert!(on_time(after[0], ms(890)), "{after:?}");
        assert!(after[0] < after[1] && after[1] < after[2], "{after:?}");
    }

    /// How long after its last word `text` is said, the turn model
    /// answering `turn` as late as `late` chunks.
    fn said_after(text: &'static str, turn: Option<f32>, late: usize) -> usize {
        let parts = [(0.001, 1.0), (0.1, 1.2), (0.001, 3.5)];
        let says = said(text);
        let mut w = Writer::new(late, &says);
        w.turn = turn;
        let came = w.hear(&mut OpenEar::new(), &parts);
        let [Came::Said(at, _)] = came.as_slice() else {
            panic!("{came:?}")
        };
        at - last_word(&parts)
    }

    #[test]
    fn a_voice_sure_of_its_end_shortens_the_pause_and_one_going_on_lengthens_it() {
        let text = "I don't see LinkedIn up.";
        let after = |turn| said_after(text, turn, 5);
        assert!(on_time(after(None), ms(1505)), "{}", after(None));
        assert!(on_time(after(Some(0.5)), ms(1505)), "{}", after(Some(0.5)));
        assert!(
            on_time(after(Some(0.98)), ms(1160)),
            "{}",
            after(Some(0.98))
        );
        assert!(
            on_time(after(Some(0.01)), ms(2253)),
            "{}",
            after(Some(0.01))
        );
        // A command goes as soon as ever, whatever the voice.
        for turn in [None, Some(0.98), Some(0.01)] {
            let after = said_after("Open LinkedIn in a new browser window.", turn, 5);
            assert!(on_time(after, ms(700)), "{after}");
        }
    }

    #[test]
    fn the_turn_model_hears_each_breath_once_and_only_its_last_word_counts() {
        // A breath in the middle, where it hears the human going on, and
        // an end it is sure of.
        let mut ear = OpenEar::new();
        let says = said("I don't see LinkedIn up.");
        let mut w = Writer::new(5, &says);
        w.turn = Some(0.01);
        w.hear(&mut ear, &[(0.001, 1.0), (0.1, 1.0), (0.001, 0.4)]);
        assert_eq!(w.judged.len(), 1);
        // Speech goes on: what it said of the breath is no longer so.
        w.turn = None;
        let came = w.hear(&mut ear, &[(0.1, 1.0), (0.001, 3.0)]);
        assert_eq!(w.judged.len(), 2);
        let [Came::Said(at, _)] = came.as_slice() else {
            panic!("{came:?}")
        };
        assert!(on_time(at - ms(3400), ms(1505)), "{at}");
        // It hears the turn from its lead on, with the breath after it.
        assert!(w.judged[1] >= ms(2400 + 400 + 200), "{:?}", w.judged);
    }

    #[test]
    fn the_turn_model_hears_no_more_than_the_end_of_a_long_turn() {
        let says = said("I don't see LinkedIn up.");
        let mut w = Writer::new(5, &says);
        // Words with gaps between: a steady sound is the room's.
        let mut parts = vec![(0.001, 1.0)];
        for _ in 0..12 {
            parts.extend([(0.1, 0.9), (0.001, 0.1)]);
        }
        parts.push((0.001, 0.3));
        w.hear(&mut OpenEar::new(), &parts);
        assert_eq!(w.judged, [horadric_memory::turn::LONGEST]);
    }

    #[test]
    fn an_answer_for_a_sentence_gone_is_not_taken() {
        let mut ear = OpenEar::new();
        assert_eq!(ear.judged(1, 0.9), None);
        let says = said("I don't see LinkedIn up.");
        let mut w = Writer::new(5, &says);
        let came = w.hear(&mut ear, &[(0.001, 1.0), (0.1, 1.2), (0.001, 3.5)]);
        assert_eq!(came.len(), 1);
        let (_, seq) = ear.turn.unwrap();
        assert_eq!(ear.judged(seq, 0.01), None);
    }

    #[test]
    fn a_short_reply_to_a_question_goes_sooner() {
        let parts = [(0.001, 1.0), (0.1, 1.0), (0.001, 2.0)];
        let says = said("The one from Acme.");
        let at = |asked| {
            let mut ear = OpenEar::new();
            ear.set_turn(Pace::Normal, asked, false);
            let mut w = Writer::new(5, &says);
            let came = w.hear(&mut ear, &parts);
            let [Came::Said(at, _)] = came.as_slice() else {
                panic!("{came:?}")
            };
            at - last_word(&parts)
        };
        assert!(at(true) < ms(900), "{}", at(true));
        assert!(at(false) > ms(1300), "{}", at(false));
    }

    #[test]
    fn a_sentence_that_may_go_on_waits_nearly_the_ceiling_but_is_written_once() {
        let parts = [(0.001, 1.0), (0.1, 1.2), (0.001, 3.5)];
        let mut ear = OpenEar::new();
        let says = said("Open LinkedIn and");
        let mut w = Writer::new(5, &says);
        let came = w.hear(&mut ear, &parts);
        let [Came::Said(at, _)] = came.as_slice() else {
            panic!("{came:?}")
        };
        let after = at - last_word(&parts);
        assert!(on_time(after, pause("Open LinkedIn and")), "{after}");
        assert!(after > ms(2500), "{after}");
        assert_eq!(w.early, 1);
    }

    #[test]
    fn speech_after_the_early_writing_throws_it_away() {
        let parts = [
            (0.001, 1.0),
            (0.1, 1.0),
            (0.001, 0.32),
            (0.1, 1.0),
            (0.001, 3.5),
        ];
        let mut ear = OpenEar::new();
        // The first writing is short; the one after the breath holds it all.
        let says = |len: usize| {
            if len < ms(2000) {
                "Open LinkedIn.".to_string()
            } else {
                "Open LinkedIn and the inbox from Acme.".to_string()
            }
        };
        let mut w = Writer::new(3, &says);
        let came = w.hear(&mut ear, &parts);
        let [Came::Said(_, text)] = came.as_slice() else {
            panic!("{came:?}")
        };
        assert_eq!(text, "Open LinkedIn and the inbox from Acme.");
        assert_eq!(w.early, 2);
    }

    #[test]
    fn stop_acts_before_any_pause() {
        let parts = [(0.001, 1.0), (0.1, 0.4), (0.001, 1.5)];
        let mut ear = OpenEar::new();
        let says = said("Stop.");
        let mut w = Writer::new(4, &says);
        let came = w.hear(&mut ear, &parts);
        let [Came::Said(at, text)] = came.as_slice() else {
            panic!("{came:?}")
        };
        assert_eq!(text, "Stop.");
        let after = at - last_word(&parts);
        assert!(after < EARLY_QUIET, "{after}");
        assert_eq!(w.early, 0);
    }

    #[test]
    fn wait_alone_holds_the_turn_and_is_never_said() {
        let parts = [(0.001, 1.0), (0.1, 0.6), (0.001, 7.0)];
        for text in ["Wait.", "Hmm...", "Lige et øjeblik."] {
            let mut ear = OpenEar::new();
            let says = |_: usize| text.to_string();
            let mut w = Writer::new(5, &says);
            assert!(w.hear(&mut ear, &parts).is_empty(), "{text}");
        }
        // While the Hireling acts, "wait" is meant for it: said, it stops
        // the run.
        let mut ear = OpenEar::new();
        ear.set_turn(Pace::Normal, false, true);
        let says = said("Wait.");
        let came = Writer::new(5, &says).hear(&mut ear, &parts);
        assert_eq!(came.len(), 1, "{came:?}");
    }

    #[test]
    fn a_hold_lets_the_human_think_then_hears_the_rest() {
        // "Hold on." then four seconds to think, then the command.
        let parts = [
            (0.001, 1.0),
            (0.1, 0.6),
            (0.001, 4.0),
            (0.1, 1.5),
            (0.001, 2.5),
        ];
        let mut ear = OpenEar::new();
        let says = |len: usize| match len < ms(1500) {
            true => "Hold on.".to_string(),
            false => "Open the mail from Acme.".to_string(),
        };
        let mut w = Writer::new(5, &says);
        let came = w.hear(&mut ear, &parts);
        let [Came::Said(_, text)] = came.as_slice() else {
            panic!("{came:?}")
        };
        assert_eq!(text, "Open the mail from Acme.");
        assert_eq!(w.dropped, 0);
    }

    #[test]
    fn a_hold_right_after_a_sentence_keeps_the_answer_held_while_the_human_thinks() {
        // "What's happening?", then "hold on" at once, four seconds to
        // think, then "I don't see LinkedIn up."
        let says = |len: usize| match len {
            l if l < ms(1200) => "Hold on.".to_string(),
            l if l < ms(2000) => "What's happening?".to_string(),
            _ => "I don't see LinkedIn up.".to_string(),
        };
        let mut ear = OpenEar::new();
        let mut w = Writer::new(5, &says);
        let came = w.hear(
            &mut ear,
            &[
                (0.001, 1.0),
                (0.1, 1.0),
                (0.001, 2.0),
                (0.1, 0.3),
                (0.001, 4.0),
                (0.1, 1.5),
                (0.001, 2.5),
            ],
        );
        let texts: Vec<_> = came
            .iter()
            .map(|c| match c {
                Came::Said(_, t) => t.as_str(),
                Came::Sentence(..) => "",
            })
            .collect();
        assert_eq!(texts, ["What's happening?", "I don't see LinkedIn up."]);
        assert_eq!((w.resumed, w.dropped), (1, 0));
        // Nothing after the hold: the held answer goes once it is over.
        let mut ear = OpenEar::new();
        let mut w = Writer::new(5, &says);
        w.hear(
            &mut ear,
            &[
                (0.001, 1.0),
                (0.1, 1.0),
                (0.001, 2.0),
                (0.1, 0.3),
                (0.001, 7.0),
            ],
        );
        assert_eq!((w.resumed, w.dropped), (1, 1));
    }

    #[test]
    fn speech_soon_after_a_sentence_tells_the_app_to_join_them() {
        // "What's happening?" goes at 1.5 s of quiet; "I don't see
        // LinkedIn up." begins half a second later.
        let mut ear = OpenEar::new();
        let says = |len: usize| match len < ms(3000) {
            true => "What's happening?".to_string(),
            false => "I don't see LinkedIn up.".to_string(),
        };
        let mut w = Writer::new(5, &says);
        let came = w.hear(
            &mut ear,
            &[
                (0.001, 1.0),
                (0.1, 1.0),
                (0.001, 2.0),
                (0.1, 1.2),
                (0.001, 2.0),
            ],
        );
        assert_eq!(came.len(), 2, "{came:?}");
        assert_eq!((w.resumed, w.dropped), (1, 0));
        // Begun later than the window, it is a new command.
        let mut ear = OpenEar::new();
        let mut w = Writer::new(5, &says);
        w.hear(
            &mut ear,
            &[
                (0.001, 1.0),
                (0.1, 1.0),
                (0.001, 4.0),
                (0.1, 1.2),
                (0.001, 2.0),
            ],
        );
        assert_eq!(w.resumed, 0);
    }

    #[test]
    fn a_cough_soon_after_a_sentence_lets_the_answer_go() {
        let mut ear = OpenEar::new();
        let says = said("What's happening?");
        let mut w = Writer::new(5, &says);
        let came = w.hear(
            &mut ear,
            &[
                (0.001, 1.0),
                (0.1, 1.0),
                (0.001, 2.0),
                (0.2, 0.25),
                (0.001, 3.5),
            ],
        );
        assert_eq!(came.len(), 1, "{came:?}");
        assert_eq!((w.resumed, w.dropped), (1, 1));
        // And speech the ear goes deaf to.
        let mut ear = OpenEar::new();
        let mut w = Writer::new(5, &says);
        w.hear(
            &mut ear,
            &[(0.001, 1.0), (0.1, 1.0), (0.001, 2.0), (0.1, 0.5)],
        );
        assert_eq!(w.resumed, 1);
        assert!(matches!(ear.deaf().as_slice(), [Out::Dropped]));
    }

    #[test]
    fn a_whole_sentence_goes_ahead_a_breath_after_its_last_word() {
        // "What's happening?" waits about 1.5 s for a second sentence;
        // the talker has it after a third of a second.
        let parts = [(0.001, 1.0), (0.1, 1.2), (0.001, 2.5)];
        let mut ear = OpenEar::new();
        let says = said("What's happening?");
        let mut w = Writer::new(5, &says);
        let came = w.hear(&mut ear, &parts);
        let [Came::Said(at, text)] = came.as_slice() else {
            panic!("{came:?}")
        };
        let [(early, ahead)] = w.ahead.as_slice() else {
            panic!("{:?}", w.ahead)
        };
        assert_eq!(ahead, text);
        let after = early - last_word(&parts);
        assert!((AHEAD_QUIET..ms(450)).contains(&after), "{after}");
        assert!(at - early >= ms(1000), "{at} {early}");
        assert_eq!(w.unsaid, 0);
    }

    #[test]
    fn going_on_takes_the_early_sentence_back_and_the_whole_one_goes_ahead() {
        // A question, then after a breath of 0.6 s a second sentence.
        let parts = [
            (0.001, 1.0),
            (0.1, 1.0),
            (0.001, 0.6),
            (0.1, 1.0),
            (0.001, 3.5),
        ];
        let mut ear = OpenEar::new();
        let says = |len: usize| match len < ms(2500) {
            true => "What is on the screen?".to_string(),
            false => "What is on the screen? I see no inbox.".to_string(),
        };
        let mut w = Writer::new(3, &says);
        let came = w.hear(&mut ear, &parts);
        let [Came::Said(_, text)] = came.as_slice() else {
            panic!("{came:?}")
        };
        assert_eq!(text, "What is on the screen? I see no inbox.");
        let told: Vec<&str> = w.ahead.iter().map(|(_, t)| t.as_str()).collect();
        assert_eq!(
            told,
            [
                "What is on the screen?",
                "What is on the screen? I see no inbox."
            ]
        );
        // Taken back once, as soon as the human went on: well before the
        // second half is over.
        assert_eq!(w.unsaid, 1);
    }

    #[test]
    fn a_click_in_the_pause_keeps_the_early_sentence() {
        // One loud chunk moves the pause, not the words.
        let parts = [
            (0.001, 1.0),
            (0.1, 1.2),
            (0.001, 0.6),
            (0.3, 0.02),
            (0.001, 3.0),
        ];
        let mut ear = OpenEar::new();
        let says = said("What's happening?");
        let mut w = Writer::new(5, &says);
        let came = w.hear(&mut ear, &parts);
        assert_eq!(came.len(), 1, "{came:?}");
        assert_eq!(w.ahead.len(), 1, "{:?}", w.ahead);
        assert_eq!(w.unsaid, 0);
    }

    #[test]
    fn what_goes_on_a_hold_and_a_reflex_command_do_not_go_ahead() {
        let parts = [(0.001, 1.0), (0.1, 1.2), (0.001, 7.0)];
        for text in ["Open the mail from", "Hold on.", "Click Reply.", "Stop."] {
            let mut ear = OpenEar::new();
            let says = |_: usize| text.to_string();
            let mut w = Writer::new(5, &says);
            w.hear(&mut ear, &parts);
            assert!(w.ahead.is_empty(), "{text}: {:?}", w.ahead);
        }
        // Nor while the Hireling acts: the sentence is a barge in.
        let mut ear = OpenEar::new();
        ear.set_turn(Pace::Normal, false, true);
        let says = said("What's happening?");
        let mut w = Writer::new(5, &says);
        w.hear(&mut ear, &parts);
        assert!(w.ahead.is_empty(), "{:?}", w.ahead);
    }

    #[test]
    fn going_deaf_takes_the_early_sentence_back() {
        let mut ear = OpenEar::new();
        let says = said("What's happening?");
        let mut w = Writer::new(5, &says);
        w.hear(&mut ear, &[(0.001, 1.0), (0.1, 1.2), (0.001, 0.6)]);
        assert_eq!(w.ahead.len(), 1);
        assert!(matches!(ear.deaf().as_slice(), [Out::Unsaid]));
    }

    #[test]
    fn a_whole_harmless_command_goes_after_a_breath() {
        let parts = [(0.001, 1.0), (0.1, 0.8), (0.001, 1.5)];
        let after = |text: &'static str, acting: bool| {
            let mut ear = OpenEar::new();
            ear.set_turn(Pace::Normal, false, acting);
            let says = said(text);
            let mut w = Writer::new(5, &says);
            let came = w.hear(&mut ear, &parts);
            let [Came::Said(at, _)] = came.as_slice() else {
                panic!("{text}: {came:?}")
            };
            assert!(w.ahead.is_empty(), "{text}: {:?}", w.ahead);
            at - last_word(&parts)
        };
        let floor = ms(Pace::Normal.floor_ms() as usize);
        // The early writing is asked at a quarter second and takes a
        // tenth: the command goes when it is back.
        for text in ["Scroll down.", "Next tab.", "Go back.", "Volume up."] {
            let took = after(text, false);
            assert!((EARLY_REFLEX..ms(450)).contains(&took), "{text}: {took}");
        }
        // A name may be half said, and one word begins many sentences.
        for text in ["Click Reply.", "Go to YouTube.", "Next.", "Close this."] {
            assert!(on_time(after(text, false), floor), "{text}");
        }
        // While the Hireling acts it is a barge in, at the usual pause.
        assert!(after("Scroll down.", true) >= floor);
    }

    #[test]
    fn speech_over_the_voice_cuts_it_once_and_is_a_sentence_of_its_own() {
        // The voice speaks into a headset; the human says "Stop." over it.
        let parts = [(0.001, 1.0), (0.1, 0.5), (0.001, 1.5)];
        let mut ear = OpenEar::new();
        ear.set_output(Sample::Private, true, false);
        let says = said("Stop.");
        let mut w = Writer::new(4, &says);
        let came = w.hear(&mut ear, &parts);
        let [Came::Said(_, text)] = came.as_slice() else {
            panic!("{came:?}")
        };
        assert_eq!(text, "Stop.");
        let [at] = w.barges.as_slice() else {
            panic!("{:?}", w.barges)
        };
        // Cut while the word is still said, not at the pause after it.
        let into = at - ms(1000);
        assert!((MIN_SPEECH..ms(450)).contains(&into), "{into}");
        // With the voice quiet nothing is cut.
        let mut ear = OpenEar::new();
        let mut w = Writer::new(4, &says);
        w.hear(&mut ear, &parts);
        assert!(w.barges.is_empty());
    }

    #[test]
    fn a_cough_or_typing_over_the_voice_does_not_cut_it() {
        let mut ear = OpenEar::new();
        ear.set_output(Sample::Private, true, false);
        let says = said("Stop.");
        let mut w = Writer::new(4, &says);
        w.hear(&mut ear, &[(0.001, 1.0), (0.2, 0.2), (0.001, 3.5)]);
        let keys: Vec<(f32, f32)> = (0..20).flat_map(|_| [(0.2, 0.02), (0.001, 0.18)]).collect();
        w.hear(&mut ear, &keys);
        assert!(w.barges.is_empty(), "{:?}", w.barges);
    }

    /// What the echo canceller leaves of the voice for `secs`: syllables
    /// at `loud` with softer stretches between, loud enough on their own
    /// to pass for speech in a quiet room.
    fn leftover(loud: f32, secs: f32) -> Vec<(f32, f32)> {
        let n = (secs / 0.25) as usize;
        (0..n)
            .flat_map(|_| [(loud, 0.15), (loud / 4.0, 0.1)])
            .collect()
    }

    #[test]
    fn the_voices_leftover_through_the_canceller_does_not_cut_it() {
        let mut ear = OpenEar::new();
        let says = said("Stop.");
        let mut w = Writer::new(4, &says);
        w.voice = Some(Sample::Speakers(0.0));
        assert!(leftover(0.015, 1.0)[0].0 > super::super::VOICE);
        let came = w.hear(&mut ear, &leftover(0.015, 6.0));
        assert!(w.barges.is_empty(), "{:?}", w.barges);
        assert!(came.is_empty(), "{came:?}");
        // And the plain ear, which nothing protects, would have been cut.
        let mut plain = OpenEar::new();
        let mut w = Writer::new(4, &says);
        plain.set_output(Sample::Private, true, false);
        w.hear(&mut plain, &leftover(0.015, 6.0));
        assert!(!w.barges.is_empty());
    }

    #[test]
    fn stop_through_the_canceller_cuts_the_voice_within_half_a_second() {
        let mut ear = OpenEar::new();
        let says = said("Stop.");
        let mut w = Writer::new(4, &says);
        // Nothing else plays: the sentence is the human's own.
        w.voice = Some(Sample::Speakers(0.0));
        let mut parts = leftover(0.015, 2.0);
        parts.extend([(0.1, 0.5), (0.005, 1.5)]);
        let came = w.hear(&mut ear, &parts);
        let [at] = w.barges.as_slice() else {
            panic!("{:?}", w.barges)
        };
        let into = at - ms(2000);
        assert!((MIN_SPEECH..ms(500)).contains(&into), "{into}");
        let [Came::Said(_, text)] = came.as_slice() else {
            panic!("{came:?}")
        };
        assert_eq!(text, "Stop.");
        assert_eq!(w.from, [Said::SpokenQuiet]);
    }

    /// What the ear hears over `turns` of 20 ms, the canceller handing
    /// over each turn's worth.
    fn picked(t: &mut Through, mix: Sample, speaking: bool, turns: usize) -> Vec<Hears> {
        (0..turns)
            .map(|_| t.pick(mix, speaking, ms(20), Some(ms(20))))
            .collect()
    }

    #[test]
    fn a_video_through_speakers_is_heard_through_the_canceller() {
        let mut t = Through::default();
        let quiet = Sample::Speakers(0.0);
        let video = Sample::Speakers(0.2);
        // A quiet room keeps the plain microphone.
        assert_eq!(picked(&mut t, quiet, false, 50), [Hears::Plain; 50]);
        // The video's words never reach the ear as they are.
        assert_eq!(picked(&mut t, video, false, 50), [Hears::Cancelled; 50]);
        // Its short pauses do not flip the ear back and forth.
        assert_eq!(picked(&mut t, quiet, false, 25), [Hears::Cancelled; 25]);
        assert_eq!(picked(&mut t, video, false, 5), [Hears::Cancelled; 5]);
        // Once it is over, the plain microphone again.
        let after = picked(&mut t, quiet, false, 100);
        // A second to the sample, 50 turns of 20 ms: the 50th is plain.
        assert_eq!(ms(20) * 50, LINGER);
        assert_eq!(after[..49], [Hears::Cancelled; 49]);
        assert_eq!(after[49..], [Hears::Plain; 51]);
        // Speakers nobody could measure may sound.
        assert_eq!(
            picked(&mut t, Sample::Unknown, false, 1),
            [Hears::Cancelled]
        );
    }

    #[test]
    fn a_headset_keeps_the_plain_microphone_whatever_plays() {
        let mut t = Through::default();
        assert_eq!(picked(&mut t, Sample::Private, false, 5), [Hears::Plain; 5]);
        assert_eq!(picked(&mut t, Sample::Private, true, 5), [Hears::Plain; 5]);
        // And at once when the sound moves there from the speakers.
        picked(&mut t, Sample::Speakers(0.3), false, 5);
        assert_eq!(picked(&mut t, Sample::Private, false, 1), [Hears::Plain]);
        assert_eq!(picked(&mut t, Sample::Silent, true, 1), [Hears::Plain]);
    }

    #[test]
    fn with_no_canceller_only_the_voice_deafens() {
        let mut t = Through::default();
        let video = Sample::Speakers(0.2);
        assert_eq!(t.pick(video, false, ms(20), None), Hears::Plain);
        assert_eq!(t.pick(video, true, ms(20), None), Hears::Deaf);
        // Before the voice's first sample plays, too.
        let mut t = Through::default();
        assert_eq!(
            t.pick(Sample::Speakers(0.0), true, ms(20), None),
            Hears::Deaf
        );
    }

    #[test]
    fn a_canceller_gone_quiet_after_the_sound_gives_the_plain_microphone_back() {
        let mut t = Through::default();
        let quiet = Sample::Speakers(0.0);
        picked(&mut t, Sample::Speakers(0.2), false, 10);
        // While it sounds, a turn without frames waits for them.
        assert_eq!(
            t.pick(Sample::Speakers(0.2), false, ms(20), Some(0)),
            Hears::Wait
        );
        assert_eq!(
            t.pick(Sample::Speakers(0.2), false, ms(20), Some(ms(40))),
            Hears::Cancelled
        );
        // The sound stopped and the canceller with it: the human is not
        // left unheard for the rest of the second.
        let after: Vec<_> = (0..5)
            .map(|_| t.pick(quiet, false, ms(20), Some(0)))
            .collect();
        assert_eq!(after[..2], [Hears::Wait; 2]);
        assert_eq!(after[2..], [Hears::Plain; 3]);
        // Under the voice it waits however long: its first word is on its way.
        let mut t = Through::default();
        let waits: Vec<_> = (0..20)
            .map(|_| t.pick(quiet, true, ms(20), Some(0)))
            .collect();
        assert_eq!(waits, [Hears::Wait; 20]);
    }

    #[test]
    fn a_canceller_that_hands_over_nothing_never_leaves_the_human_unheard() {
        // The sound moved to another output than the canceller's, or the
        // meter can not be read: it says "sounds" for as long as it likes.
        for mix in [Sample::Unknown, Sample::Speakers(0.2)] {
            let mut t = Through::default();
            let heard: Vec<_> = (0..500)
                .map(|_| t.pick(mix, false, ms(20), Some(0)))
                .collect();
            assert_eq!(heard[..2], [Hears::Wait; 2], "{mix:?}");
            assert_eq!(heard[2..], [Hears::Plain; 498], "{mix:?}");
            // And the canceller is heard again as soon as it hands over.
            assert_eq!(t.pick(mix, false, ms(20), Some(ms(20))), Hears::Cancelled);
        }
    }

    #[test]
    fn a_canceller_handing_over_zeros_under_sound_is_no_canceller() {
        let voice = sound(0.05, 0.02).remove(0);
        let hiss = sound(0.0001, 0.02).remove(0);
        let zeros = vec![0.0; ms(20)];
        assert_eq!(handed(&voice, Some(&zeros)), Some(0));
        assert_eq!(handed(&voice, Some(&voice)), Some(ms(20)));
        // A quiet room through a canceller that quiets it is no fault.
        assert_eq!(handed(&hiss, Some(&zeros)), Some(ms(20)));
        assert_eq!(handed(&voice, None), None);
        // And so the plain stream is heard once the stall is waited out.
        let mut t = Through::default();
        let mix = Sample::Speakers(0.3);
        let turns: Vec<Hears> = (0..5)
            .map(|_| t.pick(mix, false, ms(20), handed(&voice, Some(&zeros))))
            .collect();
        assert_eq!(turns.last(), Some(&Hears::Plain), "{turns:?}");
    }

    #[test]
    fn going_between_the_streams_neither_drops_nor_repeats_sound() {
        let turn = |n: usize| vec![n as f32; ms(20)];
        let mut fed = Fed::default();
        let none: &[f32] = &[];
        assert_eq!(*fed.take(Hears::Plain, false, &turn(1), none), turn(1)[..]);
        // The canceller stalls: its three turns of waiting are heard plain.
        assert!(fed.take(Hears::Wait, false, &turn(2), none).is_empty());
        assert!(fed.take(Hears::Wait, false, &turn(3), none).is_empty());
        let caught_up = fed.take(Hears::Plain, false, &turn(4), none).into_owned();
        assert_eq!(caught_up, [turn(2), turn(3), turn(4)].concat());
        assert_eq!(*fed.take(Hears::Plain, false, &turn(5), none), turn(5)[..]);
        // The canceller's first frames hold what was heard plain already.
        let backlog = [turn(4), turn(5), turn(6)].concat();
        assert_eq!(
            *fed.take(Hears::Cancelled, false, &turn(6), &backlog),
            turn(6)[..]
        );
        // After a turn of its own without frames, both turns are new.
        assert!(fed.take(Hears::Wait, false, &turn(7), none).is_empty());
        let both = [turn(7), turn(8)].concat();
        assert_eq!(
            *fed.take(Hears::Cancelled, false, &turn(8), &both),
            both[..]
        );
        // Under the voice the plain sound is its echo: never kept.
        assert!(fed.take(Hears::Wait, true, &turn(9), none).is_empty());
        assert_eq!(
            *fed.take(Hears::Plain, false, &turn(10), none),
            turn(10)[..]
        );
        // Going deaf drops what was kept.
        assert!(fed.take(Hears::Wait, false, &turn(11), none).is_empty());
        assert!(fed.take(Hears::Deaf, false, &turn(12), none).is_empty());
        assert_eq!(
            *fed.take(Hears::Plain, false, &turn(13), none),
            turn(13)[..]
        );
    }

    /// How much speech the ear counted of `secs` of the human talking,
    /// `output` set before each chunk.
    fn counted(ear: &mut OpenEar, secs: f32, output: (Sample, bool, bool)) -> usize {
        let before = ear.ear.voiced_len;
        for c in sound(0.1, secs) {
            ear.set_output(output.0, output.1, output.2);
            ear.hear(&c, EVERY);
        }
        ear.ear.voiced_len - before
    }

    #[test]
    fn a_ding_in_the_middle_of_a_sentence_does_not_deafen_the_ear() {
        let plain = (Sample::Speakers(0.0), false, false);
        let ding = (Sample::Speakers(0.2), false, true);
        let mut ear = OpenEar::new();
        hear(&mut ear, &[(0.001, 0.5)]);
        assert_eq!(counted(&mut ear, 1.0, plain), ms(1000));
        // The ding flips the ear onto the canceller: every word still counts.
        assert_eq!(counted(&mut ear, 1.0, ding), ms(1000));
        assert!(ear.residual.shares.is_empty());
        assert_eq!(counted(&mut ear, 1.0, plain), ms(1000));
        // And when the human begins just after the sound did.
        let mut ear = OpenEar::new();
        for c in sound(0.001, 0.1) {
            ear.set_output(ding.0, ding.1, ding.2);
            ear.hear(&c, EVERY);
        }
        assert_eq!(counted(&mut ear, 1.0, ding), ms(1000));
    }

    /// The loudness of each 20 ms of what the canceller leaves of a video:
    /// syllables at `loud`, softer between, `secs` long.
    fn left_of_video(loud: f32, secs: f32) -> Vec<f32> {
        let n = (secs / 0.02) as usize;
        (0..n)
            .map(|i| match i % 13 < 8 {
                true => loud,
                false => loud / 4.0,
            })
            .collect()
    }

    /// A command over `under`, the leftover: a voice whose syllables rise
    /// over 1.5 s from 30 dB under `db` over the leftover's syllables to
    /// `db`, then hold for 2.5 s, softer between syllables as speech is.
    fn rising_over(under: &[f32], loud: f32, db: f32) -> Vec<f32> {
        let peak = loud * 10f32.powf(db / 20.0);
        (0..200)
            .map(|i| {
                let rise = (i as f32 / 75.0).min(1.0);
                let env = peak * 10f32.powf((rise - 1.0) * 30.0 / 20.0);
                let voice = match i % 14 < 10 {
                    true => env,
                    false => env / 5.0,
                };
                let left = under[i % under.len()];
                (voice * voice + left * left).sqrt()
            })
            .collect()
    }

    /// Plays chunks of `rms` through the canceller, the output at `out`:
    /// the speech the ear counted and where its first came.
    fn through_canceller(ear: &mut OpenEar, rms: &[f32], out: f32) -> (usize, usize) {
        let (before, at) = (ear.ear.voiced_len, ear.end);
        let mut first = None;
        for &r in rms {
            ear.set_level(out);
            ear.set_output(Sample::Speakers(out), false, true);
            let was = ear.ear.voiced;
            ear.hear(&sound(r, 0.02)[0], EVERY);
            if ear.ear.voiced && !was && first.is_none() {
                first = Some(ear.ear.first_voice - at);
            }
        }
        (ear.ear.voiced_len - before, first.unwrap_or(usize::MAX))
    }

    #[test]
    fn a_voice_rising_slowly_over_the_leftover_is_heard_from_early_on() {
        let loud = 0.015;
        for db in [10.0, 14.0, 20.0, 30.0] {
            let mut ear = OpenEar::new();
            let under = left_of_video(loud, 10.0);
            // Ten seconds of the video alone teach the leftover.
            let (alone, _) = through_canceller(&mut ear, &under, 0.3);
            assert_eq!(alone, 0, "{db} dB");
            let (heard, first) = through_canceller(&mut ear, &rising_over(&under, loud, db), 0.3);
            // Most of the 2.5 s held and some of the rise count as speech,
            // and the first of it within the rise.
            assert!(heard >= ms(1500), "{db} dB: {heard}");
            assert!(first < ms(1500), "{db} dB: {first}");
        }
    }

    #[test]
    fn a_video_through_a_canceller_nothing_is_learned_of_is_held_to_a_guess() {
        let mut ear = OpenEar::new();
        // A quiet leftover of a loud video, from its first chunk.
        let (heard, _) = through_canceller(&mut ear, &left_of_video(0.008, 0.4), 0.8);
        assert_eq!(heard, 0);
        // A voice at the microphone is heard from its first word.
        let mut ear = OpenEar::new();
        let mut parts = vec![0.001; 10];
        parts.extend([0.05; 25]);
        let (heard, first) = through_canceller(&mut ear, &parts, 0.8);
        assert_eq!((heard, first), (ms(500), ms(200)));
    }

    #[test]
    fn the_leftover_alone_never_passes_for_speech() {
        let mut ear = OpenEar::new();
        // Loud and soft passages: the leftover follows what plays.
        for out in [0.3, 0.05, 0.6, 0.3] {
            let (heard, _) = through_canceller(&mut ear, &left_of_video(0.05 * out, 5.0), out);
            assert_eq!(heard, 0, "{out}");
        }
        // A video that starts loud, once a leftover is learned, raises the
        // bar at once: no settling needed.
        let (heard, _) = through_canceller(&mut ear, &left_of_video(0.05, 2.0), 1.0);
        assert_eq!(heard, 0);
    }

    #[test]
    fn the_voice_starting_over_a_sentence_does_not_learn_the_human_as_its_leftover() {
        let plain = (Sample::Speakers(0.0), false, false);
        let voice = (Sample::Speakers(0.0), true, true);
        let mut ear = OpenEar::new();
        hear(&mut ear, &[(0.001, 0.5)]);
        assert_eq!(counted(&mut ear, 1.0, plain), ms(1000));
        // The voice settles, as ever, and then the human is heard again.
        assert_eq!(counted(&mut ear, 1.0, voice), ms(1000) - SETTLE);
        assert!(ear.residual.shares.is_empty());
    }

    #[test]
    fn speech_through_the_canceller_over_a_video_is_the_humans() {
        let mut ear = OpenEar::new();
        let says = said("Send it.");
        let mut w = Writer::new(4, &says);
        w.voice = Some(Sample::Speakers(0.2));
        let mut parts = leftover(0.015, 2.0);
        parts.extend([(0.1, 1.0), (0.005, 2.5)]);
        w.hear(&mut ear, &parts);
        assert_eq!(w.from, [Said::SpokenQuiet]);
    }

    #[test]
    fn a_sentence_goes_on_with_what_the_pc_played_under_it() {
        let parts = [(0.001, 1.0), (0.1, 1.2), (0.001, 2.5)];
        let from = |output: Sample| {
            let mut ear = OpenEar::new();
            ear.set_output(output, false, false);
            let says = said("Send it.");
            let mut w = Writer::new(5, &says);
            w.hear(&mut ear, &parts);
            w.from
        };
        assert_eq!(from(Sample::Speakers(0.0)), [Said::SpokenQuiet]);
        assert_eq!(from(Sample::Speakers(0.3)), [Said::SpokenOverOutput]);
        assert_eq!(from(Sample::Private), [Said::SpokenQuiet]);
        // The next phrase is judged on its own speech.
        let mut ear = OpenEar::new();
        let says = said("Send it.");
        let mut w = Writer::new(5, &says);
        ear.set_output(Sample::Speakers(0.3), false, false);
        w.hear(&mut ear, &parts);
        ear.set_output(Sample::Speakers(0.0), false, false);
        w.hear(&mut ear, &[(0.001, 3.0), (0.1, 1.2), (0.001, 2.5)]);
        assert_eq!(w.from, [Said::SpokenOverOutput, Said::SpokenQuiet]);
    }

    #[test]
    fn a_slow_writer_is_waited_for_not_asked_twice() {
        // A writer slower than the ceiling: the ear cuts the phrase while
        // the writing is out, and says it when it comes. Its draft is still
        // out when speech stops, so the early writing waits for it.
        let parts = [(0.001, 1.0), (0.1, 1.2), (0.001, 9.0)];
        let mut ear = OpenEar::new();
        let says = said("Open the inbox and");
        let mut w = Writer::new(165, &says);
        let came = w.hear(&mut ear, &parts);
        let [Came::Said(at, text)] = came.as_slice() else {
            panic!("{came:?}")
        };
        assert_eq!(text, "Open the inbox and");
        let after = at - last_word(&parts);
        let ceiling = ms(Pace::Normal.ceiling_ms() as usize);
        assert!(after > ceiling && after <= ms(2 * 3300 + 40), "{after}");
        // One draft and the early writing, never the sentence again.
        assert_eq!(w.writings, 2);
    }

    #[test]
    fn long_dictation_is_not_written_over_and_over() {
        // Thirty seconds of talk in two second runs with a breath between,
        // each long enough for an early writing, with a model that takes
        // a second.
        let mut parts = vec![(0.001, 1.0)];
        for _ in 0..15 {
            parts.extend([(0.1, 2.0), (0.001, 0.4)]);
        }
        parts.push((0.001, 1.5));
        let mut ear = OpenEar::new();
        let says = said("and then the next thing,");
        let mut w = Writer::new(50, &says);
        w.hear(&mut ear, &parts);
        // At most one writing in flight and a rest as long as the last
        // writing took between them: about half of 37 seconds, with the
        // first early writing and the sentence's own on top.
        assert!(w.writings <= 37 / 2 + 2, "{}", w.writings);
    }

    #[test]
    fn what_whisper_makes_of_noise_is_not_said() {
        assert!(!worth_saying(""));
        assert!(!worth_saying(" . "));
        assert!(!worth_saying("Thank you."));
        assert!(!worth_saying("[BLANK_AUDIO]"));
        assert!(!worth_saying("you"));
        assert!(worth_saying("Open the settings."));
        assert!(worth_saying("Stop."));
        assert!(worth_saying("Thank you, close it."));
        // With the key held they were said, all but a mark for no words.
        assert!(keyed_words("Thank you.") && keyed_words("you"));
        assert!(!keyed_words("[BLANK_AUDIO]") && !keyed_words("(music)"));
        assert!(!keyed_words(" . "));
    }
}
