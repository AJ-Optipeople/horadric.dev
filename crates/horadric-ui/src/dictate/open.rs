//! The Hireling's open microphone: while its orb is up and the orb's mic
//! switch is on, it listens all the time, and each sentence the human
//! says, ended by a pause, is written down and said to the Hireling
//! (decided 2026-12-15: "When I open the Hireling, it should just always
//! listen unless I mute.").
//!
//! It is dictation's ear and writer ([`super::Ear`], [`super::writer`]),
//! with these differences. Nothing goes to the model unless it sounds
//! like speech ([`sounds_like_speech`]), so the room, the keyboard and a
//! cough cost no CPU and no model call. It hears nothing while the
//! Hireling's own voice speaks, while a dictation records elsewhere, and
//! while the PC is locked: what is heard then is dropped, not kept for
//! later.
//!
//! And the end of a sentence is made to feel instant. A quarter second
//! after speech stops, what was said so far is written down in the
//! background ([`EARLY_QUIET`]), so when the pause is over the words are
//! already there and go at once; speech that goes on throws them away.
//! The words then say how long the pause is
//! ([`horadric_core::hireling_hush`]): a stop acts at once, a sentence
//! that is clearly done ends at [`QUICK_PAUSE`], and one that may go on
//! waits the whole [`SENTENCE_PAUSE`]. While the human speaks, drafts of
//! the words go to the orb, so they see it hearing them.
//!
//! Nothing heard is kept: a sentence's samples live until the model wrote
//! them, and only its words go on.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use horadric_core::hireling_hush::{hush, Hush};
use horadric_core::hireling_trace as trace;

use super::{ms, Ear, Job, TAIL};

/// The quiet that ends a sentence whose words may go on. Longer than
/// dictation's 600 ms ([`super::PAUSE`]), since each phrase here is a
/// whole command: a breath or a moment's thought inside a sentence runs
/// 300 to 700 ms, and cut there the Hireling would act on half of it.
const SENTENCE_PAUSE: usize = ms(900);

/// The quiet that ends a sentence whose words are clearly done
/// ([`Hush::Soon`]): a command, an answer, a short sentence with its full
/// stop. Above most breaths between words, which a sentence that reads
/// as done rarely has left in it, and half a second sooner than the long
/// pause on every command.
const QUICK_PAUSE: usize = ms(400);

/// This much quiet after speech and what was said is written down early,
/// while the pause may still end it. As long as [`TAIL`], so the writing
/// holds the same sound the sentence would be cut with.
const EARLY_QUIET: usize = ms(250);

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
fn loudness(chunk: &[f32]) -> f32 {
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
    let live = gen == GEN.load(Ordering::Acquire) && !LOCKED.load(Ordering::Acquire);
    let mark = |why: &str| {
        if let Some(t) = &turn {
            trace::mark(t, "dropped", None, why);
        }
    };
    match text {
        _ if !live => mark("mic closed"),
        Ok(text) if worth_saying(&text) => crate::app::hireling::heard_open(text, turn),
        Ok(_) => mark("no words"),
        Err(e) => crate::app::hireling::ear_failed(e),
    }
}

/// What the model wrote of [`Job::Hearing`] `seq`, on the writer's thread,
/// `took` long: taken up by the listening thread at its next chunk.
pub(super) fn written(gen: u64, seq: u64, text: Result<String, String>, took: Duration) {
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
/// a failure and after dictation's longest recording, each sentence said
/// as it ends.
fn listen(gen: u64, stop: &AtomicBool) {
    let mut ear = OpenEar::new();
    let mut turns = Turns::default();
    let mut failed = false;
    super::tick(true);
    while !stop.load(Ordering::Acquire) {
        let heard = super::record(stop, &mut |chunk: &[f32]| {
            let written = WRITTEN
                .lock()
                .map(|mut w| std::mem::take(&mut *w))
                .unwrap_or_default();
            let mut outs = Vec::new();
            for w in written.into_iter().filter(|w| w.gen == gen) {
                outs.extend(ear.written(w.seq, w.text, ms(w.took.as_millis() as usize)));
            }
            if crate::voice::speaking() || super::recording() || LOCKED.load(Ordering::Acquire) {
                ear.deaf();
                HEARING.store(false, Ordering::Release);
                LEVEL.store(0, Ordering::Relaxed);
            } else {
                outs.extend(ear.hear(chunk, ms(super::draft_every().as_millis() as usize)));
                HEARING.store(ear.voiced(), Ordering::Release);
                LEVEL.store(loudness(chunk).to_bits(), Ordering::Relaxed);
            }
            for out in outs {
                act(gen, out, &mut turns);
            }
            false
        });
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

fn act(gen: u64, out: Out, turns: &mut Turns) {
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
        } => {
            // Already written: said at once, the pause that ended it in
            // the note, so the trace shows the time from the last word.
            let turn = turns.done(phrase);
            let note = format!("open early, {} ms quiet", quiet * 1000 / ms(1000));
            trace::mark(&turn, "speech.end", None, &note);
            heard(gen, Ok(text), Some(turn));
        }
        Out::Sentence { phrase, pcm, quiet } => {
            let turn = turns.done(phrase);
            let note = format!("open, {} ms quiet", quiet * 1000 / ms(1000));
            trace::mark(&turn, "speech.end", Some(pcm.len() as u64), &note);
            let _ = super::writer().send(Job::Sentence {
                gen,
                pcm,
                turn: Some(turn),
            });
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
    /// Show this of what is being said.
    Draft { phrase: u64, text: String },
    /// The sentence ended with its words written: said now. `quiet` is
    /// the quiet after its last word, in samples.
    Said {
        phrase: u64,
        text: String,
        quiet: usize,
    },
    /// The sentence ended with no writing of it: the writer writes it.
    Sentence {
        phrase: u64,
        pcm: Vec<f32>,
        quiet: usize,
    },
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
}

impl OpenEar {
    fn new() -> Self {
        OpenEar {
            ear: Ear::with_pause(SENTENCE_PAUSE),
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
        }
    }

    /// `chunk` came in, drafts asked at most `every` samples apart: what
    /// to do about it.
    fn hear(&mut self, chunk: &[f32], every: usize) -> Vec<Out> {
        let at = self.end;
        self.pcm.extend_from_slice(chunk);
        self.end += chunk.len();
        let mut out = Vec::new();
        if let Some(phrase) = self.ear.hear(at, chunk) {
            self.finish(phrase, &mut out);
        } else if self.ear.voiced {
            self.judge(every, &mut out);
        }
        // The ear never goes back before its phrase's start.
        let keep = self.ear.start.clamp(self.base, self.end);
        self.pcm.drain(..keep - self.base);
        self.base = keep;
        out
    }

    /// The ear cut `phrase` itself, at the long pause or the longest
    /// phrase: said with its writing if one holds it all, else written.
    fn finish(&mut self, phrase: std::ops::Range<usize>, out: &mut Vec<Out>) {
        let (speech, span) = self.ear.cut_speech;
        let quiet = self.end - self.ear.last_voice;
        let voice = self.ear.last_voice;
        let got = self.got.take();
        let id = self.next_phrase();
        if !sounds_like_speech(speech, span) {
            return;
        }
        if let Some((_, text)) = got.filter(|(r, _)| r.covers(id, voice)) {
            out.push(Out::Said {
                phrase: id,
                text,
                quiet,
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
                })
            }
            _ => out.push(Out::Sentence {
                phrase: id,
                pcm,
                quiet,
            }),
        }
    }

    /// In a phrase, speech or the quiet after it: ends the sentence if its
    /// words say the quiet is long enough, else asks for a writing if one
    /// is due.
    fn judge(&mut self, every: usize, out: &mut Vec<Out>) {
        let voice = self.ear.last_voice;
        let quiet = self.end - voice;
        let (speech, span) = (self.ear.voiced_len, voice - self.ear.first_voice);
        let held = self.got.as_ref().filter(|(r, _)| r.covers(self.phrase, voice));
        if let Some((_, text)) = held {
            let wait = match hush(text) {
                Hush::Now => 0,
                Hush::Soon => QUICK_PAUSE,
                Hush::Late => SENTENCE_PAUSE,
            };
            // Short of speech, it waits for the ear's own cut, which drops it.
            if quiet >= wait && sounds_like_speech(speech, span) {
                let text = text.clone();
                self.end_now(text, quiet, out);
            }
            return;
        }
        if self.asked.is_some() || !dense(speech, span) {
            return;
        }
        let since = self.end - self.asked_at;
        let (ask, early) = if quiet >= EARLY_QUIET {
            // The first early writing of a phrase goes at once. One after
            // a breath waits as drafts do, so long speech with many breaths
            // keeps the model busy half the time at most.
            let due = !self.early || since >= 2 * self.took;
            (due && speech >= MIN_SPEECH, true)
        } else {
            let due = since >= every.max(2 * self.took) && voice > self.drafted;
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
                },
                Err(_) => Out::Sentence {
                    phrase: e.phrase,
                    pcm: e.pcm,
                    quiet: e.quiet,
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
        if self.ear.voiced && run.voice == voice && hush(&text) == Hush::Now {
            self.end_now(text, self.end - voice, &mut out);
            return out;
        }
        self.got = Some((run, text));
        out
    }

    /// Ends the phrase being heard here, its words `text`.
    fn end_now(&mut self, text: String, quiet: usize, out: &mut Vec<Out>) {
        self.ear.cut((self.ear.last_voice + TAIL).min(self.end));
        let phrase = self.next_phrase();
        out.push(Out::Said {
            phrase,
            text,
            quiet,
        });
    }

    /// The phrase being heard ended: the next is a new one. Its id.
    fn next_phrase(&mut self) -> u64 {
        self.got = None;
        self.early = false;
        self.phrase += 1;
        self.phrase - 1
    }

    /// Heard nothing this moment: a phrase begun is dropped whole, since
    /// half a sentence is no command. One already ended is still said.
    fn deaf(&mut self) {
        if self.ear.voiced {
            self.next_phrase();
        }
        self.ear.forget(self.end);
        self.pcm.clear();
        self.base = self.end;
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
fn worth_saying(text: &str) -> bool {
    let bare: String = text
        .chars()
        .filter(|c| c.is_alphanumeric() || c.is_whitespace() || *c == '_')
        .collect::<String>()
        .to_lowercase();
    let bare = bare.split_whitespace().collect::<Vec<_>>().join(" ");
    !bare.is_empty() && !NOT_SAID.contains(&bare.as_str())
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
                    outs.extend(ear.hear(&c, EVERY));
                    for o in outs {
                        match o {
                            Out::Write { seq, pcm, early, .. } => {
                                self.writings += 1;
                                self.early += usize::from(early);
                                self.due.push((tick + self.late, seq, (self.says)(pcm.len())));
                            }
                            Out::Draft { text, .. } => self.drafts.push(text),
                            Out::Said { text, .. } => came.push(Came::Said(ear.end, text)),
                            Out::Sentence { pcm, .. } => {
                                came.push(Came::Sentence(ear.end, pcm.len()))
                            }
                        }
                    }
                }
            }
            came
        }
    }

    /// What comes of `parts` with Parakeet's pace and words that may go
    /// on, so only the long pause ends a sentence, as before the early
    /// writing.
    fn hear(ear: &mut OpenEar, parts: &[(f32, f32)]) -> Vec<Came> {
        Writer::new(5, &|_| "Open the settings and".to_string()).hear(ear, parts)
    }

    fn said(text: &'static str) -> impl Fn(usize) -> String {
        move |_| text.to_string()
    }

    /// Where the speech of `parts` ends, the quiet after it the last part.
    fn last_word(parts: &[(f32, f32)]) -> usize {
        let all: f32 = parts[..parts.len() - 1].iter().map(|p| p.1).sum();
        ms((all * 1000.0).round() as usize)
    }

    #[test]
    fn a_breath_inside_a_sentence_does_not_cut_it() {
        let mut ear = OpenEar::new();
        let came = hear(
            &mut ear,
            &[(0.001, 1.0), (0.1, 1.5), (0.001, 0.7), (0.1, 1.0), (0.001, 1.2)],
        );
        let [Came::Said(at, _)] = came.as_slice() else { panic!("{came:?}") };
        assert_eq!(*at, ms(4200) + SENTENCE_PAUSE);
    }

    #[test]
    fn a_pause_ends_one_sentence_and_the_next_is_its_own() {
        let mut ear = OpenEar::new();
        let came = hear(
            &mut ear,
            &[(0.001, 1.0), (0.1, 1.0), (0.001, 1.2), (0.1, 1.0), (0.001, 1.2)],
        );
        assert_eq!(came.len(), 2, "{came:?}");
    }

    #[test]
    fn a_click_or_a_cough_is_not_sent() {
        let mut ear = OpenEar::new();
        let says = said("Stop.");
        let mut w = Writer::new(2, &says);
        assert!(w.hear(&mut ear, &[(0.001, 1.0), (0.2, 0.15), (0.001, 1.5)]).is_empty());
        assert_eq!(w.writings, 0);
        // A cough as long as a short word may be drafted, never said.
        assert!(hear(&mut ear, &[(0.2, 0.25), (0.001, 1.5)]).is_empty());
    }

    #[test]
    fn typing_is_not_speech_and_is_never_written() {
        // A key every 200 ms, each click a chunk loud.
        let keys: Vec<(f32, f32)> = (0..20).flat_map(|_| [(0.2, 0.02), (0.001, 0.18)]).collect();
        let mut ear = OpenEar::new();
        let mut parts = vec![(0.001, 1.0)];
        parts.extend(keys);
        parts.push((0.001, 1.5));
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
        assert!(ear.pcm.len() <= super::super::LEAD + ms(20), "{}", ear.pcm.len());
    }

    #[test]
    fn going_deaf_drops_the_half_sentence() {
        let mut ear = OpenEar::new();
        hear(&mut ear, &[(0.001, 0.5), (0.1, 0.8)]);
        ear.deaf();
        let came = hear(&mut ear, &[(0.001, 1.5)]);
        assert!(came.is_empty());
        assert!(ear.pcm.len() <= super::super::LEAD + ms(20));
    }

    #[test]
    fn a_finished_command_goes_at_the_quick_pause_without_writing_it_again() {
        let parts = [(0.001, 1.0), (0.1, 1.2), (0.001, 1.5)];
        let mut ear = OpenEar::new();
        // Parakeet: about 100 ms a writing.
        let says = said("Open LinkedIn in a new browser window.");
        let mut w = Writer::new(5, &says);
        let came = w.hear(&mut ear, &parts);
        assert_eq!(came.len(), 1, "{came:?}");
        let Came::Said(at, text) = &came[0] else { panic!("{came:?}") };
        assert_eq!(text, "Open LinkedIn in a new browser window.");
        let after = at - last_word(&parts);
        assert!((QUICK_PAUSE..QUICK_PAUSE + ms(40)).contains(&after), "{after}");
        assert_eq!(w.early, 1);
        assert!(!w.drafts.is_empty());
    }

    #[test]
    fn a_sentence_that_may_go_on_waits_the_whole_pause_but_is_written_once() {
        let parts = [(0.001, 1.0), (0.1, 1.2), (0.001, 1.5)];
        let mut ear = OpenEar::new();
        let says = said("Open LinkedIn and");
        let mut w = Writer::new(5, &says);
        let came = w.hear(&mut ear, &parts);
        let [Came::Said(at, _)] = came.as_slice() else { panic!("{came:?}") };
        let after = at - last_word(&parts);
        assert!((SENTENCE_PAUSE..SENTENCE_PAUSE + ms(40)).contains(&after), "{after}");
        assert_eq!(w.early, 1);
    }

    #[test]
    fn speech_after_the_early_writing_throws_it_away() {
        let parts = [(0.001, 1.0), (0.1, 1.0), (0.001, 0.32), (0.1, 1.0), (0.001, 1.5)];
        let mut ear = OpenEar::new();
        // The first writing is short; the one after the breath holds it all.
        let says = |len: usize| {
            if len < ms(2000) {
                "Open LinkedIn.".to_string()
            } else {
                "Open LinkedIn and the inbox.".to_string()
            }
        };
        let mut w = Writer::new(3, &says);
        let came = w.hear(&mut ear, &parts);
        let [Came::Said(_, text)] = came.as_slice() else { panic!("{came:?}") };
        assert_eq!(text, "Open LinkedIn and the inbox.");
        assert_eq!(w.early, 2);
    }

    #[test]
    fn stop_acts_before_any_pause() {
        let parts = [(0.001, 1.0), (0.1, 0.4), (0.001, 1.5)];
        let mut ear = OpenEar::new();
        let says = said("Stop.");
        let mut w = Writer::new(4, &says);
        let came = w.hear(&mut ear, &parts);
        let [Came::Said(at, text)] = came.as_slice() else { panic!("{came:?}") };
        assert_eq!(text, "Stop.");
        let after = at - last_word(&parts);
        assert!(after < EARLY_QUIET, "{after}");
        assert_eq!(w.early, 0);
    }

    #[test]
    fn a_slow_writer_is_waited_for_not_asked_twice() {
        // Whisper: 1.2 s for the sentence, longer than the long pause.
        let parts = [(0.001, 1.0), (0.1, 1.2), (0.001, 2.5)];
        let mut ear = OpenEar::new();
        let says = said("Open the inbox and");
        let mut w = Writer::new(60, &says);
        let came = w.hear(&mut ear, &parts);
        let [Came::Said(at, text)] = came.as_slice() else { panic!("{came:?}") };
        assert_eq!(text, "Open the inbox and");
        let after = at - last_word(&parts);
        assert!(after > SENTENCE_PAUSE && after <= EARLY_QUIET + ms(1300), "{after}");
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
    }
}
