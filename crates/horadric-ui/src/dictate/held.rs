//! The Hireling's ear while its talk key is held (decided 2026-12-20,
//! docs/plan/skydive.md, Push to talk): the microphone opens as the key
//! goes down ([`press`]) and the sentence ends as it comes up
//! ([`release`]), straight to the writer and on to the Hireling. No pause
//! is scored and none waited out: the human said when they were done.
//!
//! The microphone is not kept open between uses, though that would make
//! the first syllable surer: Windows would show the microphone in use all
//! the time, and a Bluetooth headset with its microphone open drops all of
//! the PC's sound to call quality, game and music too. Instead it opens on
//! the press, which takes a few tens of ms on a wired microphone, well
//! under the time from pressing a key to the first word, and is traced as
//! `talk.mic` so that is known, not hoped. Once open it stays open
//! [`LINGER`] after the key comes up, keeping only the last [`PRE_ROLL`]
//! of what it hears, which goes in front of the next press's sound: a
//! word begun a moment before the key, in the talk that follows, is kept.
//! Nothing heard is written down or kept past that unless the key is held.
//!
//! A sentence goes on as the human's own ([`keyed`]): the key proves they
//! meant to speak to the Hireling, the speakers playing or not. What the
//! PC played under the speech is still measured as the open ear does it,
//! since over the speakers the sentence is less sure than typed.
//!
//! While the PC sounds through speakers the key's sentence is heard
//! through Windows' echo canceller, as the open ear hears ([`Through`],
//! decided 2026-12-21), so a video's words are taken out before anything
//! is written down. The plain stream is buffered while the canceller
//! opens and the first turn is always heard plain, so the first word is
//! never lost to its start. A headset and a quiet room keep the plain
//! stream. Where there is no canceller, or it stalls, the room is heard
//! as it is and the sentence goes on marked so ([`keyed`]).
//!
//! The Hireling's own voice is cut as the key goes down (the talk key's
//! thread does it), so nobody talks over it.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use horadric_core::hireling_said::{self as said, keyed, Over, Sample};
use horadric_core::hireling_trace as trace;
use horadric_memory::{pieces, speech};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};

use super::open::{handed, Fed, Hears, Through};
use super::output::Output;
use super::{ms, Job, OVER_FLOOR, VOICE};

/// What the microphone heard just before a press, put in front of its
/// sound: the human often begins the word as the key goes down.
const PRE_ROLL: usize = ms(300);

/// The microphone stays open this long after the key came up, for the
/// next press to find it warm. Past it, it closes.
const LINGER: Duration = Duration::from_secs(20);

/// Heard this much past the key's up: the human lets go on the last
/// syllable, not after it, and the writer wants its tail to end a word.
const AFTER_UP: usize = ms(120);

/// Less speech than this in all that was held is no sentence: a breath,
/// the click of the button. Shorter than the open ear's, since the key
/// says the human meant it: "no" and "yes" are short.
const MIN_SPEECH: usize = ms(150);

/// This many times the room's loudness may be speech ([`Speech::maybe`]).
const MAYBE_OVER: f32 = 1.5;

/// A press with less speech than [`MIN_SPEECH`] is still sent when held
/// longer than this, the key let go of included: a soft voice under loud
/// music may never stand clear of the room's floor, and the writer
/// decides. Shorter is a tap of the key.
const TAP: usize = ms(450);

/// What the talk key's thread hands the ear's.
#[derive(Default)]
struct Ctl {
    /// A press began: its number and trace turn, and when.
    press: Option<(u64, String, Instant)>,
    /// That press ended: its number and whether to send it.
    release: Option<(u64, bool)>,
}

static CTL: Mutex<Ctl> = Mutex::new(Ctl {
    press: None,
    release: None,
});
/// The presses so far, so a release finds its own press.
static PRESS: AtomicU64 = AtomicU64::new(0);
/// Moved on when the microphone is closed for good (muted, switched
/// off): what the writer still writes of a sentence before is not said.
static EPOCH: AtomicU64 = AtomicU64::new(0);
/// The stop flag of the ear's thread while it runs.
static RUNNING: Mutex<Option<Arc<AtomicBool>>> = Mutex::new(None);
static HEARING: AtomicBool = AtomicBool::new(false);
static HELD: AtomicBool = AtomicBool::new(false);
/// A sentence is with the writer.
static WRITING: AtomicBool = AtomicBool::new(false);
static LEVEL: AtomicU32 = AtomicU32::new(0);
/// When the key went down, or anything that may be speech was last heard
/// since.
static HEARD_AT: Mutex<Option<Instant>> = Mutex::new(None);

/// Whether the speech model is on this machine. It is never fetched
/// unasked: hundreds of megabytes.
pub fn ready() -> bool {
    super::models().is_some_and(|m| super::listening_with().is_fetched(&m))
}

/// Loads the speech model now, if it is here, so the first sentence does
/// not wait on it: the Hireling is to be ready the moment Horadric runs.
pub fn prepare() {
    if ready() {
        let _ = super::writer().send(Job::Prepare(super::NO_PANE));
    }
}

/// The talk key went down, its sentence traced in `turn`: the microphone
/// opens, or takes what it hears from now if it is open. False when there
/// is no speech model to write it with.
pub fn press(turn: &str) -> bool {
    if !ready() {
        return false;
    }
    let n = PRESS.fetch_add(1, Ordering::AcqRel) + 1;
    HELD.store(true, Ordering::Release);
    heard_now();
    let Ok(mut running) = RUNNING.lock() else {
        return false;
    };
    if let Ok(mut c) = CTL.lock() {
        c.press = Some((n, turn.to_string(), Instant::now()));
        c.release = None;
    }
    if running.is_none() {
        let stop = Arc::new(AtomicBool::new(false));
        let s = stop.clone();
        let spawned = thread::Builder::new()
            .name("hireling-held-ear".into())
            .spawn(move || listen(&s));
        if spawned.is_err() {
            return false;
        }
        *running = Some(stop);
    }
    true
}

/// The talk key came up: what was held is sent, if `send`, else dropped.
pub fn release(send: bool) {
    HELD.store(false, Ordering::Release);
    let n = PRESS.load(Ordering::Acquire);
    if let Ok(mut c) = CTL.lock() {
        c.release = Some((n, send));
    }
}

/// Closes the microphone now, and what is still being held or written is
/// not said: muted, or the talk key no longer watched.
pub fn close() {
    EPOCH.fetch_add(1, Ordering::AcqRel);
    HELD.store(false, Ordering::Release);
    if let Some(stop) = RUNNING.lock().ok().and_then(|mut r| r.take()) {
        stop.store(true, Ordering::Release);
    }
    if let Ok(mut c) = CTL.lock() {
        *c = Ctl::default();
    }
    HEARING.store(false, Ordering::Release);
    LEVEL.store(0, Ordering::Relaxed);
}

/// Whether the key is held now.
pub fn held() -> bool {
    HELD.load(Ordering::Acquire)
}

/// Whether speech is heard this moment, with the key held.
pub fn hearing() -> bool {
    HEARING.load(Ordering::Acquire)
}

fn heard_now() {
    if let Ok(mut at) = HEARD_AT.lock() {
        *at = Some(Instant::now());
    }
}

/// How long the held key has heard no speech, for a key whose up was
/// missed.
pub fn quiet_ms() -> u64 {
    let at = HEARD_AT.lock().ok().and_then(|at| *at);
    at.map_or(u64::MAX, |at| at.elapsed().as_millis() as u64)
}

/// How loud what is held is this moment, 0 to 1.
pub fn level() -> f32 {
    f32::from_bits(LEVEL.load(Ordering::Relaxed))
}

/// Whether a sentence let go of is still with the writer, for the cube
/// to stay up until it comes.
pub fn writing() -> bool {
    WRITING.load(Ordering::Acquire)
}

/// What was held of one press.
struct Take {
    n: u64,
    turn: String,
    pcm: Vec<f32>,
    /// Of it, how much went to the writer ahead, in whole pieces.
    ahead: usize,
    /// Speech heard in it, in samples.
    speech: usize,
    /// Where the press began in `pcm`, past what was heard before it.
    pressed: usize,
    /// What the PC played under it.
    over: Over,
    /// Whether the canceller came up when the microphone last opened, and
    /// how long that took in ms.
    echo: Option<(bool, u64)>,
    /// The key came up: send or not, once the sound reaches this length.
    ends: Option<(usize, bool)>,
}

impl Take {
    /// The next whole piece the writer can have while the human speaks
    /// on. There is no longest press: what was said is written as it
    /// grows, so letting go after minutes waits no longer than after one.
    fn piece(&mut self) -> Option<Vec<f32>> {
        let rest = &self.pcm[self.ahead..];
        let piece = rest[..pieces::cut(rest)?].to_vec();
        self.ahead += piece.len();
        Some(piece)
    }

    /// Whether all of it is heard: only the key coming up says so.
    fn done(&self) -> bool {
        self.ends.is_some_and(|(at, _)| self.pcm.len() >= at)
    }
}

/// The room's loudness and whether a chunk is speech over it, as
/// dictation's ear judges it: the floor falls at once to a quieter
/// stretch and rises slowly, so speech never lifts it far.
#[derive(Default)]
struct Speech {
    floor: Option<f32>,
}

impl Speech {
    fn voiced(&mut self, chunk: &[f32]) -> bool {
        let rms = speech::loudness(chunk);
        let floor = match self.floor {
            Some(f) if rms > f => f + (rms - f) * 0.002,
            _ => rms,
        };
        self.floor = Some(floor);
        rms > VOICE.max(floor * OVER_FLOOR)
    }

    /// Whether the chunk just judged may be speech at all, over music the
    /// PC plays too, which lifts the floor: enough to know the human is
    /// not done.
    fn maybe(&self, chunk: &[f32]) -> bool {
        speech::loudness(chunk) > VOICE.max(self.floor.unwrap_or(0.0) * MAYBE_OVER)
    }
}

/// The ear's thread: the microphone, opened again should it fail mid
/// press, until [`LINGER`] past the last press or [`close`].
fn listen(stop: &AtomicBool) {
    // For the output's meter, which lives across the recordings below.
    // SAFETY: paired with the CoUninitialize at the end of this thread.
    let com = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok();
    let mut output = Output::new();
    let mut take: Option<Take> = None;
    let mut ring: VecDeque<f32> = VecDeque::with_capacity(PRE_ROLL);
    let mut room = Speech::default();
    loop {
        let mut idle_since = Instant::now();
        let mut picks = Through::default();
        let mut fed = Fed::default();
        // The plain stream ran while the canceller opened, and the
        // canceller holds nothing of that time.
        let mut opening = true;
        let got = super::record_both(stop, true, None, &mut |plain: &[f32], cancelled| {
            let (covered, away) = output.as_mut().map_or((0.0, 0.0), Output::elsewhere);
            let mix = said::with_covered(
                output.as_mut().map_or(Sample::Unknown, Output::sample),
                covered,
            );
            // The voice is cut as the key goes down but counts as speaking
            // a moment after: held, nothing is dropped as its echo.
            let speaking = crate::voice::speaking() && !held();
            let picked = picks.pick(mix, speaking, plain.len(), handed(plain, cancelled));
            let hears = match std::mem::take(&mut opening) {
                true => Hears::Plain,
                false => picked,
            };
            let through = hears == Hears::Cancelled;
            let chunk = fed.take(hears, speaking, plain, cancelled.unwrap_or(&[]));
            let chunk: &[f32] = &chunk;
            if chunk.is_empty() {
                return false;
            }
            let (press, release) = CTL
                .lock()
                .map(|mut c| (c.press.take(), c.release.take()))
                .unwrap_or_default();
            if let Some((n, turn, at)) = press {
                let opened = at.elapsed().as_millis() as u64;
                let pre = ring.len();
                trace::mark(
                    &turn,
                    "talk.mic",
                    Some(opened),
                    &format!("{} ms before", pre * 1000 / ms(1000)),
                );
                take = Some(Take {
                    n,
                    turn,
                    pcm: ring.drain(..).collect(),
                    ahead: 0,
                    speech: 0,
                    pressed: pre,
                    over: Over::default(),
                    echo: super::echo_opened(),
                    ends: None,
                });
            }
            let Some(t) = take.as_mut() else {
                // Between presses only the last moment is kept.
                room.voiced(chunk);
                ring.extend(chunk.iter().copied());
                let over = ring.len().saturating_sub(PRE_ROLL);
                ring.drain(..over);
                return idle_since.elapsed() >= LINGER;
            };
            if let Some((n, send)) = release {
                if n == t.n && t.ends.is_none() {
                    t.ends = Some((t.pcm.len() + chunk.len() + AFTER_UP, send));
                }
            }
            t.pcm.extend_from_slice(chunk);
            let voiced = room.voiced(chunk);
            if room.maybe(chunk) {
                heard_now();
            }
            if voiced {
                t.speech += chunk.len();
            }
            // All of a press is meant as speech, whether a soft voice over
            // loud music clears the room's floor or not.
            let others = output.as_mut().and_then(Output::others);
            t.over.add_heard(
                said::apart(mix, others),
                through,
                away,
                (chunk.len() * 1000 / ms(1000)) as u64,
            );
            HEARING.store(voiced, Ordering::Release);
            LEVEL.store(super::open::loudness(chunk).to_bits(), Ordering::Relaxed);
            if let Some(pcm) = t.piece() {
                let _ = super::writer().send(Job::Ahead { pcm });
            }
            if t.done() {
                if let Some(t) = take.take() {
                    finish(t);
                }
                HEARING.store(false, Ordering::Release);
                LEVEL.store(0, Ordering::Relaxed);
                idle_since = Instant::now();
            }
            false
        });
        if let Err(e) = got {
            take = None;
            crate::app::hireling::ear_failed(e);
            thread::sleep(Duration::from_millis(500));
        }
        // Gone quiet past the linger, or closed: the thread ends, unless a
        // press came meanwhile. Decided under the lock `press` starts a
        // thread under, so a press never finds a thread that is leaving.
        let Ok(mut running) = RUNNING.lock() else {
            break;
        };
        let pending = CTL.lock().is_ok_and(|c| c.press.is_some());
        if stop.load(Ordering::Acquire) || (!pending && take.is_none()) {
            if !stop.load(Ordering::Acquire) {
                *running = None;
            }
            break;
        }
    }
    HEARING.store(false, Ordering::Release);
    LEVEL.store(0, Ordering::Relaxed);
    drop(output);
    if com {
        // SAFETY: pairs with the CoInitializeEx at the top.
        unsafe { CoUninitialize() };
    }
}

/// A press is over: what it held goes to the writer, unless it was a tap
/// or held no speech.
fn finish(t: Take) {
    let send = t.ends.is_some_and(|(_, send)| send);
    if !send {
        return;
    }
    if tapped(t.speech, t.pcm.len() - t.pressed) {
        let heard = (t.speech * 1000 / ms(1000)) as u64;
        trace::mark(&t.turn, "dropped", Some(heard), "talk key, a tap");
        return;
    }
    let from = keyed(&t.over);
    trace::mark(&t.turn, "speech.end", Some(t.pcm.len() as u64), "talk key");
    let echo = match t.echo {
        Some((true, ms)) => format!("canceller opened in {ms} ms"),
        Some((false, _)) => "no canceller".to_string(),
        None => "canceller not tried".to_string(),
    };
    let note = format!("{}, talk key; {}, {echo}", said::word(from), t.over.path());
    trace::mark(&t.turn, trace::SAID, Some(t.over.percent()), &note);
    WRITING.store(true, Ordering::Release);
    let _ = super::writer().send(Job::Held {
        epoch: EPOCH.load(Ordering::Acquire),
        pcm: t.pcm,
        turn: t.turn,
        said: from,
    });
}

/// Whether a press of `held` samples, `speech` of them heard as speech,
/// was only a tap of the key: nothing else is dropped.
fn tapped(speech: usize, held: usize) -> bool {
    speech < MIN_SPEECH && held < TAP
}

/// What the writer made of a held sentence, on its thread: said to the
/// Hireling unless the microphone was closed for good since.
pub(super) fn heard(epoch: u64, text: Result<String, String>, turn: String, from: said::Said) {
    WRITING.store(false, Ordering::Release);
    if epoch != EPOCH.load(Ordering::Acquire) {
        trace::mark(&turn, "dropped", None, "talk key closed");
        return;
    }
    match text {
        Ok(text) if super::open::keyed_words(&text) => {
            crate::app::hireling::heard_open(text, Some(turn), from)
        }
        Ok(_) => trace::mark(&turn, "dropped", None, "no words"),
        Err(e) => crate::app::hireling::ear_failed(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_press_of_ten_minutes_is_heard_whole() {
        let mut t = Take {
            n: 1,
            turn: String::new(),
            pcm: Vec::new(),
            ahead: 0,
            speech: 0,
            pressed: 0,
            over: Over::default(),
            echo: None,
            ends: None,
        };
        let mut went = Vec::new();
        let all: Vec<f32> = (0..ms(600_000)).map(|i| i as f32).collect();
        for chunk in all.chunks(ms(20)) {
            t.pcm.extend_from_slice(chunk);
            assert!(!t.done());
            went.extend(t.piece().unwrap_or_default());
        }
        // Nothing dropped, nothing twice, little left for the end.
        assert!(t.pcm == all && went == all[..t.ahead]);
        assert!(all.len() - t.ahead <= pieces::LONGEST);
        t.ends = Some((t.pcm.len(), true));
        assert!(t.done());
    }

    #[test]
    fn a_held_key_loses_no_speech_the_floor_missed_only_a_tap() {
        // A soft voice under loud music: no chunk clears the floor.
        assert!(!tapped(0, ms(2000)));
        assert!(!tapped(ms(150), ms(300)));
        // A click of the key with the let go after it.
        assert!(tapped(0, ms(100) + AFTER_UP));
    }
}
