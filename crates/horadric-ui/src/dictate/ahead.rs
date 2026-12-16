//! Parakeet fetched ahead for "Automatic": where its runtime is beside
//! Horadric and English is spoken, its 670 MB model comes in the
//! background, once a run, and dictation moves over to it at the next
//! recording after it is all here and matched its hashes
//! ([`horadric_memory::models`] places no file that did not). Whisper
//! listens until then, so nobody waits on it. The Engine row in
//! Settings, under Dictation, says where it is ([`state`]).
//!
//! No check for a metered connection: Horadric has none for any of its
//! models, Whisper's included, and this fetch keeps to the same rules.

use std::cell::Cell;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use std::thread;

use horadric_memory::ears::Engine;
use horadric_memory::parakeet;

/// How the fetch ahead stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum State {
    /// Not started this run: not wanted, or not yet asked.
    Idle,
    /// Bytes of the model here so far.
    Fetching(usize),
    /// Why it stopped. Tried again at the next start, not before, so a
    /// broken link does not pull 670 MB over and over.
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

/// Whether to fetch ahead, given the settings and this machine.
pub fn wanted(engine: Engine, language: &str, runtime: bool, fetched: bool) -> bool {
    engine == Engine::Auto && language == "en" && runtime && !fetched
}

/// Starts the fetch if it is [`wanted`] and has not run this time. Asked
/// whenever the engine or the voice is set, at start and from Settings.
pub fn consider() {
    let Some(models) = super::models() else {
        return;
    };
    let language = super::voice().engine_language();
    if !wanted(
        super::engine(),
        language,
        parakeet::has_runtime(),
        parakeet::is_fetched(&models),
    ) {
        return;
    }
    match STATE.lock() {
        Ok(mut s) if *s == State::Idle => *s = State::Fetching(0),
        _ => return,
    }
    thread::spawn(move || {
        let total = parakeet::download_size();
        let done = Cell::new(parakeet::fetched_bytes(&models));
        FETCHED.store(done.get(), Ordering::Relaxed);
        let got = parakeet::ensure(&models, |url, limit| {
            let base = done.get();
            let body = crate::net::get_counting(url, limit, &|n| {
                FETCHED.store(base + n, Ordering::Relaxed);
            });
            done.set(base + limit);
            body
        });
        let now = match got {
            Ok(_) => {
                FETCHED.store(total, Ordering::Relaxed);
                State::Done
            }
            Err(e) => {
                eprintln!("horadric: Parakeet not fetched ahead: {e}");
                State::Failed(e)
            }
        };
        if let Ok(mut s) = STATE.lock() {
            *s = now;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_automatic_english_with_a_runtime_fetches_ahead() {
        assert!(wanted(Engine::Auto, "en", true, false));
        assert!(!wanted(Engine::Auto, "en", true, true), "already here");
        assert!(!wanted(Engine::Auto, "en", false, false), "no runtime");
        assert!(
            !wanted(Engine::Auto, "da", true, false),
            "Danish stays on Whisper"
        );
        assert!(!wanted(Engine::Whisper, "en", true, false));
        // Picking Parakeet fetches at its first recording, with the bar.
        assert!(!wanted(Engine::Parakeet, "en", true, false));
    }
}
