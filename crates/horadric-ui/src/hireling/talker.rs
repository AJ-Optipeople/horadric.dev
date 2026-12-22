//! Starting the talker: its folder, its flags and its environment.
//!
//! The app knows a Hireling session by its folder, `hireling` in the
//! state folder, as it knows the companion's by `companion`. The session
//! can not change the folder it was started in, so it can not opt out of
//! the rules hung on it. The doer works in the same folder and is under
//! the same rules; the talker is told from it by its name.
//!
//! The folder is the Hireling's home, its memory and its rules, and never
//! a project (decided 2026-12-15): its sessions belong to the orb. They are
//! hidden in the registry (`Registry::hide`), so no tile, cluster, count,
//! notification or saved state has them, and the folder is never a recent
//! project. The orb's Show puts one on the stage when the human asks.

use std::path::{Path, PathBuf};

use horadric_core::hireling_talk as talk;
use horadric_core::hireling_trace as trace;

use super::super::{App, SessionSpec, Workplace};
use crate::project::folder_key;

/// What the talker's tile is called, and its id is made from.
const NAME: &str = "Hireling";

/// The Hireling's folder, made when missing.
pub(crate) fn folder() -> Option<PathBuf> {
    let dir = horadric_hooks::state_dir()?.join(talk::FOLDER);
    std::fs::create_dir_all(&dir).ok()?;
    Some(dir)
}

/// Whether `dir` is the Hireling's folder, by its project key as
/// [`App::hireling_owns`] goes by a session's.
pub(crate) fn is_folder(dir: &Path) -> bool {
    is_key(&folder_key(&dir.to_string_lossy()))
}

/// Whether project key `key` is the Hireling's folder: the rule the hook
/// listener knows its sessions by too ([`talk::is_folder`]).
fn is_key(key: &str) -> bool {
    horadric_hooks::state_dir().is_some_and(|state| talk::is_folder(key, &state))
}

/// Whether session `id` is the talker, not the doer beside it.
pub(crate) fn is_talker(id: &str) -> bool {
    horadric_core::session::made_from(id, NAME)
}

/// The file the talker's rolling turn is read from.
pub(crate) fn turn_file() -> Option<PathBuf> {
    Some(horadric_hooks::state_dir()?.join(talk::TURN_FILE))
}

/// The rolling turn its processes are given, which reads [`turn_file`].
pub(crate) fn rolling_turn() -> Option<String> {
    turn_file().map(|f| trace::rolling(&f))
}

/// The lines a fresh talker is told, as the app that ran before left
/// them: a reload or a restart carries on from them. Empty when there is
/// no file or it does not read.
pub(super) fn carry_load() -> talk::Memory {
    let text = horadric_hooks::state_dir()
        .and_then(|d| std::fs::read_to_string(d.join(talk::FOLDER).join(talk::CARRY_FILE)).ok());
    talk::Memory::from_json(text.as_deref().unwrap_or(""))
}

/// Keeps the lines for the next app. A write that fails loses only the
/// carry: what was said is in the lore.
pub(super) fn carry_save(memory: &talk::Memory) {
    if let Err(e) = keep_file(talk::CARRY_FILE, &memory.to_json()) {
        eprintln!("horadric: the Hireling's carried lines were not kept: {e}");
    }
}

/// Writes `text` as file `name` of the Hireling's folder. Through a new
/// file, so a crash leaves the old one whole.
fn keep_file(name: &str, text: &str) -> std::io::Result<()> {
    let dir = folder().ok_or(std::io::ErrorKind::NotFound)?;
    let new = dir.join(format!("{name}.new"));
    std::fs::write(&new, text)?;
    std::fs::rename(&new, dir.join(name))
}

/// The talker before the one now, as the app that ran before left it.
/// None when there is none to go back to.
pub(super) fn before_load() -> Option<talk::Before> {
    let file = horadric_hooks::state_dir()?
        .join(talk::FOLDER)
        .join(talk::BEFORE_FILE);
    talk::Before::from_json(&std::fs::read_to_string(file).ok()?)
}

/// Keeps which talker came before, or with None that none did: a file
/// left behind would take the human back to a thread they cleared.
pub(super) fn before_save(before: Option<&talk::Before>) {
    let done = match before {
        Some(b) => keep_file(talk::BEFORE_FILE, &b.to_json()),
        None => match folder() {
            Some(dir) => match std::fs::remove_file(dir.join(talk::BEFORE_FILE)) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
                _ => Ok(()),
            },
            None => Ok(()),
        },
    };
    if let Err(e) = done {
        eprintln!("horadric: the Hireling's earlier thread was not kept: {e}");
    }
}

/// Whether the transcript of conversation `session` of the Hireling's is
/// still on disk, so the CLI can carry it on.
pub(super) fn has_transcript(session: &str) -> bool {
    horadric_hooks::state_dir().is_some_and(|d| {
        let dir = d.join(talk::FOLDER);
        horadric_hooks::transcript::path(&dir.to_string_lossy(), session).is_some()
    })
}

impl App {
    /// Ends Hireling session `id`, the talker or the doer, with its
    /// transcript handed to the memory first ([`App::hireling_keep`]).
    /// Every end of a talker by the app goes through here, so what a
    /// talker asked for itself never outlives it
    /// ([`super::talker_ended`]).
    pub(super) fn hireling_end(&mut self, id: &str) {
        self.hireling_keep(id);
        self.end(id);
        super::owned::disown(id);
        if is_talker(id) && !super::doer::is_doer(id) {
            super::talker_ended();
        }
    }

    /// Hands the transcript of Hireling session `id` to the memory. The
    /// Stop hook keeps each turn as it ends, but a session the app ends
    /// under a turn (stuck, never taken) or right after one, or one that
    /// went away by itself, has no hook left to come, and its last words
    /// would be missing from what the next talker can recall. The memory
    /// reads the file on its own thread, after the process is gone.
    pub(super) fn hireling_keep(&mut self, id: &str) {
        let job = self.shared.registry.lock().ok().and_then(|r| {
            let s = r.get(id)?;
            let path = horadric_hooks::transcript::path(&s.cwd, s.claude_session_id.as_deref()?)?;
            Some(crate::memory::Keep {
                path,
                cwd: s.cwd.clone(),
            })
        });
        if let Some(job) = job {
            crate::memory::keep(job);
        }
    }

    /// The Claude Code conversation Hireling session `id` holds, once it
    /// is known: what going back to it resumes.
    pub(super) fn hireling_conversation(&self, id: &str) -> Option<String> {
        crate::folio::conversation(id).or_else(|| {
            let r = self.shared.registry.lock().ok()?;
            r.get(id)?.claude_session_id.clone()
        })
    }

    /// Whether session `id` is one of the Hireling's, the talker or the
    /// doer: its project is the Hireling's folder.
    pub(crate) fn hireling_owns(&self, id: &str) -> bool {
        // Not by `folder`, which makes the folder: a make that failed for a
        // moment would take every Hireling rule off its sessions.
        self.project_of(id).is_some_and(|key| is_key(&key))
    }

    /// Starts the talker: hidden, quiet, a Folio with only the takeover
    /// tools, in the Hireling's folder, traced in the rolling turn. With
    /// `resume` it carries on that conversation of an earlier talker.
    pub(super) fn hireling_start(&mut self, resume: Option<String>) -> Result<String, String> {
        let dir = folder().ok_or("it has no folder to work in")?;
        // A folder nobody was asked about would stop the session at
        // Claude Code's question, unseen.
        if !crate::accounts::trusted(&dir) {
            if let Err(e) = crate::accounts::trust(&dir) {
                eprintln!("horadric: cannot trust {}: {e}", dir.display());
            }
        }
        let id = self.unique_id(NAME);
        super::own(&id);
        self.start_session(SessionSpec {
            id: Some(id),
            name: Some(NAME.into()),
            resume,
            // The talker's fence on its setting's model, with the hand
            // over to the doer allowed.
            args: horadric_core::hireling_models::talker_args(
                &super::doer::talker_model(),
                &horadric_hooks::install::enabled_plugins(),
            ),
            place: Workplace::Here,
            chat: true,
            show: false,
            quiet: true,
            trace: rolling_turn(),
            ..SessionSpec::new(dir, true)
        })
    }
}

/// Drops from the saved state what an earlier build kept of the
/// Hireling as a project: its sessions, which would come back as tiles,
/// and its folder as a cluster, a column's place or a recent project.
pub(crate) fn forget_saved(saved: &mut horadric_core::SavedState) {
    let Some(ours) = horadric_hooks::state_dir().map(|d| d.join(talk::FOLDER)) else {
        return;
    };
    let key = folder_key(&ours.to_string_lossy());
    let is_ours = |dir: &str| !dir.is_empty() && folder_key(dir) == key;
    saved.sessions.retain(|s| !is_ours(&s.cwd));
    saved.clusters.retain(|c| c.key != key);
    saved.recent.retain(|r| !is_ours(r));
    saved.closed.retain(|k| *k != key);
    for column in &mut saved.columns {
        column.retain(|k| *k != key);
    }
}

/// What a Hireling session's process gets in its environment beside a
/// session's own, by the folder it starts in: nothing for any other.
pub(crate) fn env_for(dir: &Path) -> Vec<(String, String)> {
    match is_folder(dir) {
        true => talk::env(),
        false => Vec::new(),
    }
}
