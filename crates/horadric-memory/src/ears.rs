//! Which model dictation listens with: Parakeet ([`crate::parakeet`]) for
//! English where its runtime is beside Horadric, Whisper
//! ([`crate::speech`]) for the rest and as the fallback. Danish stays on
//! Whisper, which hears it better than Parakeet does.
//!
//! Dictation asks [`pick`] at the start of each recording and holds one
//! [`Ears`] between recordings, the same way it held one Whisper before.

use std::path::{Path, PathBuf};

use crate::parakeet;
use crate::speech::{self, Model};

/// The engine picked in Settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Engine {
    /// Parakeet for English once its model is on disk, Whisper otherwise,
    /// so nobody is made to wait on a new 670 MB fetch they did not ask
    /// for. The UI fetches it in the background meanwhile.
    #[default]
    Auto,
    /// Parakeet for English, fetching it if need be.
    Parakeet,
    Whisper,
}

impl Engine {
    pub const ALL: [Engine; 3] = [Engine::Auto, Engine::Parakeet, Engine::Whisper];

    /// Its name in the saved settings.
    pub fn name(self) -> &'static str {
        match self {
            Engine::Auto => "auto",
            Engine::Parakeet => "parakeet",
            Engine::Whisper => "whisper",
        }
    }

    pub fn from_name(name: &str) -> Option<Engine> {
        Engine::ALL.into_iter().find(|e| e.name() == name)
    }
}

/// The model to listen with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Which {
    Whisper(Model),
    Parakeet,
}

/// What `engine` means for `language` (Whisper's two letters), with
/// `whisper` the Whisper model picked, given whether Parakeet's runtime
/// is here and its model fetched.
pub fn choose(
    engine: Engine,
    whisper: Model,
    language: &str,
    runtime: bool,
    fetched: bool,
) -> Which {
    let parakeet = language == "en"
        && runtime
        && match engine {
            Engine::Auto => fetched,
            Engine::Parakeet => true,
            Engine::Whisper => false,
        };
    if parakeet {
        Which::Parakeet
    } else {
        Which::Whisper(whisper)
    }
}

/// [`choose`], looking at this machine and the models in `models`.
pub fn pick(engine: Engine, whisper: Model, language: &str, models: &Path) -> Which {
    choose(
        engine,
        whisper,
        language,
        parakeet::has_runtime(),
        parakeet::is_fetched(models),
    )
}

impl Which {
    pub fn is_parakeet(self) -> bool {
        self == Which::Parakeet
    }

    pub fn download_size(self) -> usize {
        match self {
            Which::Whisper(m) => m.download_size(),
            Which::Parakeet => parakeet::download_size(),
        }
    }

    pub fn fetched_bytes(self, models: &Path) -> usize {
        match self {
            Which::Whisper(m) => m.fetched_bytes(models),
            Which::Parakeet => parakeet::fetched_bytes(models),
        }
    }

    pub fn is_fetched(self, models: &Path) -> bool {
        self.fetched_bytes(models) == self.download_size()
    }

    /// The folder the model loads from, fetching whatever is missing.
    pub fn ensure(
        self,
        models: &Path,
        fetch: impl Fn(&str, usize) -> Result<Vec<u8>, String>,
    ) -> Result<PathBuf, String> {
        match self {
            Which::Whisper(m) => m.ensure(models, fetch),
            Which::Parakeet => parakeet::ensure(models, fetch),
        }
    }

    /// The model in `dir`, as [`Which::ensure`] gave it.
    pub fn load(self, dir: &Path) -> Result<Ears, String> {
        match self {
            Which::Whisper(_) => speech::Listener::load(dir).map(|l| Ears::Whisper(Box::new(l))),
            Which::Parakeet => parakeet::Listener::load(dir).map(|l| Ears::Parakeet(Box::new(l))),
        }
    }
}

/// A loaded model, either kind.
pub enum Ears {
    Whisper(Box<speech::Listener>),
    Parakeet(Box<parakeet::Listener>),
}

impl Ears {
    /// Whisper's [`speech::Listener::set_language`]. Parakeet hears the
    /// language it is spoken, and is only asked for English.
    pub fn set_language(&mut self, code: &str) -> Result<(), String> {
        match self {
            Ears::Whisper(l) => l.set_language(code),
            Ears::Parakeet(_) => Ok(()),
        }
    }

    /// Whisper's [`speech::Listener::set_translate`]. Parakeet only writes
    /// what it hears, and is never picked while translating.
    pub fn set_translate(&mut self, translate: bool) -> Result<(), String> {
        match self {
            Ears::Whisper(l) => l.set_translate(translate),
            Ears::Parakeet(_) => Ok(()),
        }
    }

    /// What was said in `pcm`, beginning with the settled words `start`.
    /// Whisper reads `prompt` as what came before; Parakeet takes none.
    pub fn transcribe_from(
        &mut self,
        pcm: &[f32],
        prompt: &str,
        start: &str,
    ) -> Result<String, String> {
        match self {
            Ears::Whisper(l) => l.transcribe_from(pcm, prompt, start),
            Ears::Parakeet(l) => l.transcribe_from(pcm, start),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn english_goes_to_parakeet_only_where_it_can_run() {
        let w = Which::Whisper(Model::SmallEn);
        let c = |e, lang, runtime, fetched| choose(e, Model::SmallEn, lang, runtime, fetched);
        assert_eq!(c(Engine::Auto, "en", true, true), Which::Parakeet);
        assert_eq!(
            c(Engine::Auto, "en", true, false),
            w,
            "auto never starts a fetch"
        );
        assert_eq!(c(Engine::Auto, "en", false, true), w);
        assert_eq!(c(Engine::Parakeet, "en", true, false), Which::Parakeet);
        assert_eq!(
            c(Engine::Parakeet, "en", false, true),
            w,
            "no runtime, no Parakeet"
        );
        assert_eq!(c(Engine::Whisper, "en", true, true), w);
        assert_eq!(
            c(Engine::Parakeet, "da", true, true),
            w,
            "Danish stays on Whisper"
        );
        assert_eq!(c(Engine::Auto, "da", true, true), w);
    }

    #[test]
    fn engines_keep_their_saved_names() {
        for e in Engine::ALL {
            assert_eq!(Engine::from_name(e.name()), Some(e));
        }
        assert_eq!(Engine::from_name("x"), None);
    }
}
