//! Which sessions are the Hireling's: those this app started as its
//! talker, its doer or a goal's brain, and no other.
//!
//! The folder a session works in and the name it has say nothing of it:
//! any session can have one started in the Hireling's folder, named as its
//! talker, and what the Hireling does is asked about by nobody. So the app
//! writes each id down as it starts one, and goes by that alone. Kept in a
//! file of its own, since the hosts outlive the app across a reload.

use std::path::PathBuf;
use std::sync::Mutex;

/// The file, in the state folder.
const FILE: &str = "hireling-sessions.json";

/// The most ids kept. A session that went away by itself leaves its id,
/// and only a few of them ever run at a time.
const MOST: usize = 64;

/// The ids, the newest last.
#[derive(Debug, Default, PartialEq)]
struct Owned(Vec<String>);

impl Owned {
    fn parse(text: &str) -> Owned {
        Owned(serde_json::from_str(text).unwrap_or_default())
    }

    fn has(&self, id: &str) -> bool {
        self.0.iter().any(|o| o == id)
    }

    /// Whether anything changed, as [`Owned::drop`] says.
    fn add(&mut self, id: &str) -> bool {
        if id.is_empty() || self.has(id) {
            return false;
        }
        self.0.push(id.to_string());
        let over = self.0.len().saturating_sub(MOST);
        self.0.drain(..over);
        true
    }

    fn drop(&mut self, id: &str) -> bool {
        let before = self.0.len();
        self.0.retain(|o| o != id);
        self.0.len() != before
    }
}

/// None until the file was read.
static OWNED: Mutex<Option<Owned>> = Mutex::new(None);

/// None in a test, which must not touch the state of the Horadric that
/// runs it.
fn file() -> Option<PathBuf> {
    match cfg!(test) {
        true => None,
        false => Some(horadric_hooks::state_dir()?.join(FILE)),
    }
}

fn with<R>(f: impl FnOnce(&mut Owned) -> R) -> R {
    let mut owned = OWNED.lock().unwrap_or_else(|e| e.into_inner());
    f(owned.get_or_insert_with(|| {
        let text = file().and_then(|f| std::fs::read_to_string(f).ok());
        Owned::parse(&text.unwrap_or_default())
    }))
}

fn save(owned: &Owned) {
    let Some(file) = file() else {
        return;
    };
    // Through a new file, so a crash leaves the old one whole.
    let new = file.with_extension("json.new");
    let text = serde_json::to_string(&owned.0).unwrap_or_default();
    if let Err(e) = std::fs::write(&new, text).and_then(|()| std::fs::rename(&new, &file)) {
        eprintln!("horadric: which sessions are the Hireling's was not kept: {e}");
    }
}

/// Session `id` is the Hireling's: said by the app itself, right before it
/// starts the session as the talker, the doer or a goal's brain, and never
/// of an id another session named. Kept across a reload, and safe to say
/// twice.
pub(crate) fn own(id: &str) {
    with(|o| {
        if o.add(id) {
            save(o);
        }
    });
}

/// Session `id` is not the Hireling's any more: it ended, or another
/// session starts under its id, which counts seconds of a day and so comes
/// back.
pub(crate) fn disown(id: &str) {
    with(|o| {
        if o.drop(id) {
            save(o);
        }
    });
}

/// Whether this app, or the one before a reload, started session `id` as
/// one of the Hireling's.
pub(crate) fn owns(id: &str) -> bool {
    with(|o| o.has(id))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_id_the_app_wrote_down_is_the_hirelings() {
        let mut o = Owned::default();
        assert!(!o.has("Hireling-51234"));
        assert!(o.add("Hireling-51234"));
        assert!(!o.add("Hireling-51234"), "said twice, written once");
        assert!(o.has("Hireling-51234"));
        // A name alike is no claim.
        assert!(!o.has("Hireling-51234-2") && !o.has("Hireling"));
        assert!(!o.add(""));
        assert!(o.drop("Hireling-51234") && !o.has("Hireling-51234"));
        assert!(!o.drop("Hireling-51234"));
    }

    #[test]
    fn the_ids_read_back_and_the_oldest_go_first() {
        let mut o = Owned::default();
        for n in 0..MOST + 2 {
            o.add(&format!("Hireling-{n}"));
        }
        assert_eq!(o.0.len(), MOST);
        assert!(!o.has("Hireling-1") && o.has("Hireling-2"));
        let text = serde_json::to_string(&o.0).unwrap();
        assert_eq!(Owned::parse(&text), o);
        assert_eq!(Owned::parse("not json"), Owned::default());
    }
}
