//! The Hireling's ear on a phone that talks with it through Town Portal
//! (`crate::app::hireling::phone` has the session). The orb's ear, the
//! same [`OpenEar`] and the same writer, fed the phone's microphone in
//! place of the PC's: what it hears is said to the Hireling as the orb's
//! sentences are, through [`super::heard`].
//!
//! It leaves out what the orb's ear does about the PC's own sound. The
//! browser cancels the phone's echo of the voice it plays, so there is no
//! canceller to pick ([`super::Through`]), no leftover to learn and no
//! meter of the PC's output: the PC is silent while a phone talks, and
//! what it plays says nothing of whose words a phone heard. Nor is it
//! deaf while the PC is locked, which is when a phone is talked to most,
//! nor while a dictation records at the PC, which is someone else's.
//!
//! Its listenings are told from the orb's by [`PHONE`] in their number,
//! so the writer, which hands back only a listening's number, needs to
//! know nothing of phones.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, SyncSender};
use std::sync::Mutex;
use std::thread;
use std::time::Duration;

use horadric_core::hireling_said::Sample;

use super::super::{draft_every, listening_with, models, ms};
use super::{act, pace, take_turns, OpenEar, Turns, Written, ACTING, ASKED};

/// The bit that marks a listening as the phone's.
const PHONE: u64 = 1 << 63;

/// The phone sends 40 ms at a time; the ear is handed 10 ms pieces, as a
/// WASAPI microphone hands over, so the fall of a voice is judged as
/// finely as at the PC.
const PIECE: usize = ms(10);

/// No sound from the phone this long, and the ear is told of quiet: a
/// sentence must end when the phone's microphone stops mid pause, and the
/// writer's answers are taken up meanwhile.
const LULL: Duration = Duration::from_millis(100);

/// How much of the phone's sound may wait for the ear: two seconds of
/// 40 ms pieces. Past it pieces are dropped rather than heard late.
const BACKLOG: usize = 50;

/// The phone's listening now, moved on at each start and stop.
static GEN: AtomicU64 = AtomicU64::new(PHONE);
/// Where the phone's sound goes while its ear listens.
static FEED: Mutex<Option<SyncSender<Vec<i16>>>> = Mutex::new(None);
/// What the writer gave back, for the ear's thread to take up.
static WRITTEN: Mutex<Vec<Written>> = Mutex::new(Vec::new());

/// A sentence is being said into the phone.
static HEARING: AtomicBool = AtomicBool::new(false);

/// Whether a sentence is being said into the phone this moment.
pub fn hearing() -> bool {
    HEARING.load(Ordering::Acquire)
}

/// Whether listening `gen` is the phone's.
pub(super) fn owns(gen: u64) -> bool {
    gen & PHONE != 0
}

/// Whether what listening `gen` heard is still to be said.
pub(super) fn live(gen: u64) -> bool {
    gen == GEN.load(Ordering::Acquire)
}

/// Starts listening to the phone, unless it is already. False when the
/// speech model is not on this machine yet.
pub fn start() -> bool {
    let fetched = models().is_some_and(|m| listening_with().is_fetched(&m));
    if !fetched {
        return false;
    }
    let Ok(mut feed) = FEED.lock() else {
        return false;
    };
    if feed.is_some() {
        return true;
    }
    let (tx, rx) = mpsc::sync_channel(BACKLOG);
    let gen = GEN.fetch_add(1, Ordering::AcqRel) + 1;
    let spawned = thread::Builder::new()
        .name("phone-ear".into())
        .spawn(move || listen(gen, rx));
    if spawned.is_ok() {
        *feed = Some(tx);
    }
    spawned.is_ok()
}

/// Stops listening to the phone. What it heard and the model still writes
/// is not said.
pub fn stop() {
    let feed = FEED.lock().ok().and_then(|mut f| f.take());
    if feed.is_some() {
        GEN.fetch_add(1, Ordering::AcqRel);
    }
    if let Ok(mut w) = WRITTEN.lock() {
        w.clear();
    }
}

/// The phone's microphone: 16 bit mono at 16 kHz, from any thread.
pub fn hear(pcm: Vec<i16>) {
    if let Some(tx) = FEED.lock().ok().and_then(|f| f.clone()) {
        let _ = tx.try_send(pcm);
    }
}

/// What the model wrote of a draft or an early writing of the phone's.
pub(super) fn written(gen: u64, seq: u64, text: Result<String, String>, took: Duration) {
    if !live(gen) {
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

/// The words being said so far, for the phone to show.
pub(super) fn draft(text: String) {
    crate::app::hireling::phone::heard_draft(&text);
}

/// The ear's thread, until [`stop`] lets go of its feed.
fn listen(gen: u64, rx: Receiver<Vec<i16>>) {
    let mut ear = OpenEar::new();
    let mut turns = Turns::default();
    super::turn::prepare();
    let quiet = vec![0.0f32; ms(LULL.as_millis() as usize)];
    loop {
        let sound: Vec<f32> = match rx.recv_timeout(LULL) {
            Ok(pcm) => pcm.iter().map(|s| f32::from(*s) / 32768.0).collect(),
            Err(RecvTimeoutError::Timeout) if ear.voiced() => quiet.clone(),
            Err(RecvTimeoutError::Timeout) => Vec::new(),
            Err(RecvTimeoutError::Disconnected) => break,
        };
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
        let every = ms(draft_every().as_millis() as usize);
        for piece in sound.chunks(PIECE) {
            // Private: nothing the phone hears is the PC's, and its own
            // voice is no echo, so speech over it cuts it at once.
            ear.set_output(Sample::Private, crate::voice::speaking(), false);
            outs.extend(ear.hear(piece, every));
        }
        HEARING.store(ear.voiced(), Ordering::Release);
        for out in outs {
            act(gen, out, &mut turns, None, false);
        }
    }
    HEARING.store(false, Ordering::Release);
}
