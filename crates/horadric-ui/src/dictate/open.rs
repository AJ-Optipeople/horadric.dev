//! The Hireling's open microphone: while its orb is up and the orb's mic
//! switch is on, it listens all the time, and each sentence the human
//! says, ended by a pause, is written down and said to the Hireling
//! (decided 2026-12-15: "When I open the Hireling, it should just always
//! listen unless I mute.").
//!
//! It is dictation's ear and writer ([`super::Ear`], [`super::writer`]),
//! with three differences. A sentence ends at a longer pause
//! ([`SENTENCE_PAUSE`]). Nothing goes to Whisper unless it sounds like
//! speech ([`sounds_like_speech`]), so the room, the keyboard and a cough
//! cost no CPU and no model call. And it hears nothing while the
//! Hireling's own voice speaks, while a dictation records elsewhere, and
//! while the PC is locked: what is heard then is dropped, not kept for
//! later.
//!
//! Nothing heard is kept: a sentence's samples live until Whisper wrote
//! them, and only its words go on.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use horadric_core::hireling_trace as trace;

use super::{ms, Ear, Job};

/// The quiet that ends a sentence. Longer than dictation's 600 ms
/// ([`super::PAUSE`]), since each phrase here is a whole command: a breath
/// or a moment's thought inside a sentence runs 300 to 700 ms, and cut
/// there the Hireling would act on half of it. Not much longer, since the
/// reply waits this long after the human stops.
const SENTENCE_PAUSE: usize = ms(900);

/// Less speech than this in a phrase is a cough, a click or a word in
/// passing, never a command: dropped before Whisper.
const MIN_SPEECH: usize = ms(300);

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

/// Closes the microphone. What it heard and Whisper still writes is not
/// said.
pub fn stop() {
    let stop = RUNNING.lock().ok().and_then(|mut r| r.take());
    if let Some(stop) = stop {
        GEN.fetch_add(1, Ordering::AcqRel);
        stop.store(true, Ordering::Release);
    }
    HEARING.store(false, Ordering::Release);
}

/// Whether speech is being heard this moment.
pub fn hearing() -> bool {
    HEARING.load(Ordering::Acquire)
}

/// The PC locked or unlocked. Locked, the microphone stays open but hears
/// nothing, and a sentence written since is not said.
pub fn set_locked(locked: bool) {
    LOCKED.store(locked, Ordering::Release);
}

/// What Whisper wrote of a sentence from listening `gen`, on the writer's
/// thread: said to the Hireling while that listening is still the one.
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

/// The listening thread: the microphone until `stop`, opened again after
/// a failure and after dictation's longest recording, each sentence sent
/// to the writer as it ends.
fn listen(gen: u64, stop: &AtomicBool) {
    let mut ear = OpenEar::new();
    let mut failed = false;
    super::tick(true);
    while !stop.load(Ordering::Acquire) {
        let heard = super::record(stop, &mut |chunk: &[f32]| {
            if crate::voice::speaking() || super::recording() || LOCKED.load(Ordering::Acquire) {
                ear.deaf();
                HEARING.store(false, Ordering::Release);
                return false;
            }
            if let Some(pcm) = ear.hear(chunk) {
                // Heard a sentence's pause after its last word, which is
                // what the tally times the reply from.
                let turn = trace::new_turn("app", trace::now());
                trace::mark(&turn, "speech.end", Some(pcm.len() as u64), "open");
                let _ = super::writer().send(Job::Sentence {
                    gen,
                    pcm,
                    turn: Some(turn),
                });
            }
            HEARING.store(ear.voiced(), Ordering::Release);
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
    super::tick(false);
}

/// Dictation's [`Ear`] over a microphone that never closes: only the
/// phrase being heard and the lead before it are kept, so an hour open
/// holds no more than one sentence. Pure, so it is tested without a
/// microphone.
struct OpenEar {
    ear: Ear,
    /// The samples from `base` on.
    pcm: Vec<f32>,
    base: usize,
    /// Samples heard in all.
    end: usize,
}

impl OpenEar {
    fn new() -> Self {
        OpenEar {
            ear: Ear::with_pause(SENTENCE_PAUSE),
            pcm: Vec::new(),
            base: 0,
            end: 0,
        }
    }

    /// `chunk` came in: the sentence it ended, if it ended one that
    /// sounds like speech.
    fn hear(&mut self, chunk: &[f32]) -> Option<Vec<f32>> {
        let at = self.end;
        self.pcm.extend_from_slice(chunk);
        self.end += chunk.len();
        let said = self.ear.hear(at, chunk).and_then(|phrase| {
            let (speech, span) = self.ear.cut_speech;
            sounds_like_speech(speech, span)
                .then(|| self.pcm[phrase.start - self.base..phrase.end - self.base].to_vec())
        });
        // The ear never goes back before its phrase's start.
        let keep = self.ear.start.clamp(self.base, self.end);
        self.pcm.drain(..keep - self.base);
        self.base = keep;
        said
    }

    /// Heard nothing this moment: a phrase begun is dropped whole, since
    /// half a sentence is no command.
    fn deaf(&mut self) {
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
    speech >= MIN_SPEECH && speech * 10 >= span * SPEECH_SHARE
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

    /// `secs` of a tone `loud` RMS, in 20 ms chunks as WASAPI gives them.
    fn sound(loud: f32, secs: f32) -> Vec<Vec<f32>> {
        let amp = loud * std::f32::consts::SQRT_2;
        let n = (secs * super::super::RATE as f32) as usize;
        let all: Vec<f32> = (0..n).map(|i| (i as f32 * 0.3).sin() * amp).collect();
        all.chunks(ms(20)).map(<[f32]>::to_vec).collect()
    }

    /// The sentences `ear` hears in `parts`, by their length in samples.
    fn hear(ear: &mut OpenEar, parts: &[(f32, f32)]) -> Vec<usize> {
        let mut said = Vec::new();
        for &(loud, secs) in parts {
            for c in sound(loud, secs) {
                said.extend(ear.hear(&c).map(|p| p.len()));
            }
        }
        said
    }

    #[test]
    fn a_breath_inside_a_sentence_does_not_cut_it() {
        let mut ear = OpenEar::new();
        let said = hear(
            &mut ear,
            &[(0.001, 1.0), (0.1, 1.5), (0.001, 0.7), (0.1, 1.0), (0.001, 1.2)],
        );
        assert_eq!(said.len(), 1, "{said:?}");
        assert!(said[0] >= ms(3200), "{said:?}");
    }

    #[test]
    fn a_pause_ends_one_sentence_and_the_next_is_its_own() {
        let mut ear = OpenEar::new();
        let said = hear(
            &mut ear,
            &[(0.001, 1.0), (0.1, 1.0), (0.001, 1.2), (0.1, 1.0), (0.001, 1.2)],
        );
        assert_eq!(said.len(), 2, "{said:?}");
    }

    #[test]
    fn a_click_or_a_cough_is_not_sent() {
        let mut ear = OpenEar::new();
        assert!(hear(&mut ear, &[(0.001, 1.0), (0.2, 0.2), (0.001, 1.5)]).is_empty());
    }

    #[test]
    fn typing_is_not_speech() {
        // A key every 200 ms, each click a chunk loud.
        let keys: Vec<(f32, f32)> = (0..20).flat_map(|_| [(0.2, 0.02), (0.001, 0.18)]).collect();
        let mut ear = OpenEar::new();
        let mut parts = vec![(0.001, 1.0)];
        parts.extend(keys);
        parts.push((0.001, 1.5));
        assert!(hear(&mut ear, &parts).is_empty());
        assert!(!sounds_like_speech(ms(800), ms(4000)));
        assert!(sounds_like_speech(ms(800), ms(1200)));
    }

    #[test]
    fn an_hour_of_quiet_keeps_nothing() {
        let mut ear = OpenEar::new();
        hear(&mut ear, &[(0.001, 30.0)]);
        assert!(ear.pcm.len() <= super::super::LEAD + ms(20), "{}", ear.pcm.len());
    }

    #[test]
    fn going_deaf_drops_the_half_sentence() {
        let mut ear = OpenEar::new();
        hear(&mut ear, &[(0.001, 0.5), (0.1, 0.8)]);
        ear.deaf();
        let said = hear(&mut ear, &[(0.001, 1.5)]);
        assert!(said.is_empty());
        assert!(ear.pcm.len() <= super::super::LEAD + ms(20));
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
