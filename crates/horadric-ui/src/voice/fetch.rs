//! Phonon's model fetched on first use, the way Parakeet's is
//! (`dictate::ahead`): in the background, once a run, every file checked
//! against its pinned hash before it is placed
//! ([`horadric_memory::models`]). Windows' voice speaks until it is all
//! here. The Engine row under Hireling in Settings says how far it is.

use std::cell::Cell;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use std::thread;

use horadric_memory::{parakeet, phonon};

/// How the fetch stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum State {
    /// Not started this run: not wanted, or not yet asked.
    Idle,
    /// Bytes of the model here so far.
    Fetching(usize),
    /// Why it stopped. Tried again at the next start, not before, so a
    /// broken link does not pull 160 MB over and over.
    Failed(String),
    Done,
}

static STATE: Mutex<State> = Mutex::new(State::Idle);
static FETCHED: AtomicUsize = AtomicUsize::new(0);

pub fn state() -> State {
    match STATE.lock().map(|s| s.clone()) {
        Ok(State::Fetching(_)) => State::Fetching(FETCHED.load(Ordering::Relaxed)),
        Ok(s) => s,
        Err(_) => State::Idle,
    }
}

pub fn models() -> Option<PathBuf> {
    Some(horadric_hooks::state_dir()?.join("models"))
}

/// The model is on disk and ONNX Runtime beside Horadric, so Phonon can
/// be loaded.
pub fn present() -> bool {
    parakeet::has_runtime() && models().is_some_and(|m| phonon::is_fetched(&m))
}

/// Starts the fetch if Phonon could run here and its model is not here
/// yet, once a run. Asked when the voice is first wanted.
pub fn consider() {
    let Some(models) = models() else {
        return;
    };
    if !parakeet::has_runtime() || phonon::is_fetched(&models) {
        return;
    }
    match STATE.lock() {
        Ok(mut s) if *s == State::Idle => *s = State::Fetching(0),
        _ => return,
    }
    thread::spawn(move || {
        let now = match fetch(&models, &|got| FETCHED.store(got, Ordering::Relaxed)) {
            Ok(_) => State::Done,
            Err(e) => {
                eprintln!("horadric: Phonon not fetched: {e}");
                State::Failed(e)
            }
        };
        if let Ok(mut s) = STATE.lock() {
            *s = now;
        }
    });
}

/// Fetches what is missing now, telling `got` the bytes here so far: for
/// `horadric hireling say`, which waits for it.
pub fn fetch(models: &std::path::Path, got: &dyn Fn(usize)) -> Result<PathBuf, String> {
    let done = Cell::new(phonon::fetched_bytes(models));
    got(done.get());
    phonon::ensure(models, |url, limit| {
        let base = done.get();
        let body = crate::net::get_counting(url, limit, &|n| got(base + n));
        done.set(base + limit);
        body
    })
}
