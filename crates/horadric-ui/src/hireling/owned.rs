//! Which sessions are the Hireling's: those this app started as its
//! talker, its doer or a goal's brain, and no other.
//!
//! The folder a session works in and the name it has say nothing of it:
//! any session can have one started in the Hireling's folder, named as its
//! talker, and what the Hireling does is asked about by nobody. So the app
//! writes each id down as it starts one, and goes by that alone. Kept in a
//! file of its own, since the hosts outlive the app across a reload.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

/// The file, in the state folder.
const FILE: &str = "hireling-sessions.json";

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
        true
    }

    fn drop(&mut self, id: &str) -> bool {
        let before = self.0.len();
        self.0.retain(|o| o != id);
        self.0.len() != before
    }

    /// Leaves only the ids of `running`: one that went away by itself had
    /// nobody to take its id off.
    fn keep_running(&mut self, running: &[String]) {
        self.0.retain(|o| running.contains(o));
    }
}

/// None until the file was read.
static OWNED: Mutex<Option<Owned>> = Mutex::new(None);

/// There was no file yet: the app before this one was a build that knew the
/// Hireling's sessions by their folder.
static FIRST: AtomicBool = AtomicBool::new(false);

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
        let file = file();
        FIRST.store(
            file.as_ref().is_some_and(|f| !f.exists()),
            Ordering::Release,
        );
        let text = file.and_then(|f| std::fs::read_to_string(f).ok());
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

/// Why no session may start in `dir` as `id`: the Hireling's folder is its
/// alone. None for its own sessions there, and anywhere else.
pub(crate) fn no_start(dir: &Path, id: &str) -> Option<String> {
    refused(super::is_folder(dir), owns(id))
}

fn refused(home: bool, owned: bool) -> Option<String> {
    (home && !owned).then(|| "that folder is the Hireling's own, and no project".to_string())
}

/// Takes in session `id`, found running in `dir` after a
/// reload. Once, right after the build that began this list, the talker,
/// the doer and the brains the build before it left are written down, so
/// what they work on goes on.
pub(crate) fn met(id: &str, dir: &Path) {
    // Reads the file, which says whether there was one.
    if owns(id) || !super::is_folder(dir) || !FIRST.load(Ordering::Acquire) {
        return;
    }
    if super::talker::is_talker(id) || super::doer::is_doer(id) || super::goals::is_brain(id) {
        own(id);
    }
}

/// Every session a reload left is met: from now on only the app's own word
/// counts, and an id no host runs under is dropped. By the hosts and not by
/// the sessions attached to, since one that would not attach is alive yet.
pub(crate) fn all_met() {
    let running = horadric_pty::headless_host::Hosted::list(&horadric_hooks::instance());
    with(|o| {
        FIRST.store(false, Ordering::Release);
        o.keep_running(&running);
        save(o);
    });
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
    fn only_the_hirelings_own_start_in_its_folder() {
        assert!(refused(true, false).is_some());
        assert!(refused(true, true).is_none());
        assert!(refused(false, false).is_none());
        assert!(refused(false, true).is_none());
    }

    #[test]
    fn the_ids_read_back_and_only_the_dead_are_dropped() {
        let mut o = Owned::default();
        for n in 0..200 {
            o.add(&format!("Hireling-{n}"));
        }
        // However many came after, one still alive keeps its id.
        assert!(o.has("Hireling-0"));
        let running = ["Hireling-0", "Hireling-7", "fix-it-3"].map(String::from);
        o.keep_running(&running);
        assert_eq!(o.0, ["Hireling-0", "Hireling-7"]);
        let text = serde_json::to_string(&o.0).unwrap();
        assert_eq!(Owned::parse(&text), o);
        assert_eq!(Owned::parse("not json"), Owned::default());
    }
}
