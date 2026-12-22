//! The model that hears whether the human is done speaking
//! ([`horadric_memory::turn`]), for the open ears: on a thread of its own,
//! so it neither waits for the words being written down nor holds them up.
//! An ear asks a breath after each last word ([`ask`]) and takes the
//! answers up as it hears on ([`take`]). It never waits for one: with no
//! model, or a slow one, the pause is what the words make it.
//!
//! The model is 9 MB and comes in the background the first time an ear
//! opens. Without ONNX Runtime beside Horadric there is none.

use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Mutex, OnceLock};
use std::thread;

use horadric_memory::parakeet;
use horadric_memory::turn::{self, Judge};

/// A turn to judge: whose listening it is, the ear's number for it, and
/// its sound.
struct Ask {
    gen: u64,
    seq: u64,
    pcm: Vec<f32>,
}

/// How likely the turn asked as `seq` is over.
struct Answer {
    gen: u64,
    seq: u64,
    over: f32,
}

/// None where there is no runtime to run it on.
static JUDGE: OnceLock<Option<Sender<Ask>>> = OnceLock::new();
static ANSWERS: Mutex<Vec<Answer>> = Mutex::new(Vec::new());

/// Loads the model, fetched first if it is not here, once a run.
pub(super) fn prepare() {
    JUDGE.get_or_init(|| {
        let models = super::models().filter(|_| parakeet::has_runtime())?;
        let (tx, rx) = mpsc::channel();
        let spawned = thread::Builder::new()
            .name("turn-judge".into())
            .spawn(move || {
                let judge = turn::ensure(&models, crate::net::get).and_then(|d| Judge::load(&d));
                // Tried again at the next start, not at every breath.
                if let Err(e) = judge.and_then(|j| judge_all(j, &rx)) {
                    eprintln!("horadric: the end of a turn is judged by its words alone: {e}");
                }
            });
        spawned.is_ok().then_some(tx)
    });
}

/// Asks about `pcm`, the turn listening `gen` hears, as `seq`. Its answer
/// may never come.
pub(super) fn ask(gen: u64, seq: u64, pcm: Vec<f32>) {
    if let Some(Some(tx)) = JUDGE.get() {
        let _ = tx.send(Ask { gen, seq, pcm });
    }
}

/// The answers for listening `gen` since the last time, as (seq, how
/// likely the turn is over).
pub(super) fn take(gen: u64) -> Vec<(u64, f32)> {
    let Ok(mut all) = ANSWERS.lock() else {
        return Vec::new();
    };
    let (ours, others): (Vec<Answer>, _) = std::mem::take(&mut *all)
        .into_iter()
        .partition(|a| a.gen == gen);
    *all = others;
    ours.into_iter().map(|a| (a.seq, a.over)).collect()
}

/// Judges what is asked until the model fails, which it is not trusted
/// after.
fn judge_all(mut judge: Judge, rx: &Receiver<Ask>) -> Result<(), String> {
    while let Ok(mut ask) = rx.recv() {
        // Behind, only the newest is still wanted.
        while let Ok(newer) = rx.try_recv() {
            ask = newer;
        }
        let over = judge.finished(&ask.pcm)?;
        if let Ok(mut all) = ANSWERS.lock() {
            // One whose listening ended is never taken: a handful is plenty.
            if all.len() >= 8 {
                all.remove(0);
            }
            all.push(Answer {
                gen: ask.gen,
                seq: ask.seq,
                over,
            });
        }
    }
    Ok(())
}
