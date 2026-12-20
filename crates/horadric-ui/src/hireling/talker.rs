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

/// Keeps the lines for the next app. Through a new file, so a crash
/// leaves the old one whole. A write that fails loses only the carry:
/// what was said is in the lore.
pub(super) fn carry_save(memory: &talk::Memory) {
    let Some(dir) = folder() else {
        return;
    };
    let new = dir.join(format!("{}.new", talk::CARRY_FILE));
    let done = std::fs::write(&new, memory.to_json())
        .and_then(|_| std::fs::rename(&new, dir.join(talk::CARRY_FILE)));
    if let Err(e) = done {
        eprintln!("horadric: the Hireling's carried lines were not kept: {e}");
    }
}

impl App {
    /// Ends Hireling session `id` with its transcript handed to the
    /// memory first. The Stop hook keeps each turn as it ends, but a
    /// session the app ends under a turn (stuck, never taken) or right
    /// after one has no hook left to come, and its last words would be
    /// missing from what the next talker can recall. The memory reads
    /// the file on its own thread, after the process is gone.
    pub(super) fn hireling_end(&mut self, id: &str) {
        let job = self.shared.registry.lock().ok().and_then(|r| {
            let s = r.get(id)?;
            let path =
                horadric_hooks::transcript::path(&s.cwd, s.claude_session_id.as_deref()?)?;
            Some(crate::memory::Keep {
                path,
                cwd: s.cwd.clone(),
            })
        });
        if let Some(job) = job {
            crate::memory::keep(job);
        }
        self.end(id);
    }

    /// Whether session `id` is one of the Hireling's, the talker or the
    /// doer: its project is the Hireling's folder.
    pub(crate) fn hireling_owns(&self, id: &str) -> bool {
        // Not by `folder`, which makes the folder: a make that failed for a
        // moment would take every Hireling rule off its sessions.
        self.project_of(id).is_some_and(|key| is_key(&key))
    }

    /// Starts the talker: hidden, quiet, a Folio with only the takeover
    /// tools, in the Hireling's folder, traced in the rolling turn.
    pub(super) fn hireling_start(&mut self) -> Result<String, String> {
        let dir = folder().ok_or("it has no folder to work in")?;
        // A folder nobody was asked about would stop the session at
        // Claude Code's question, unseen.
        if !crate::accounts::trusted(&dir) {
            if let Err(e) = crate::accounts::trust(&dir) {
                eprintln!("horadric: cannot trust {}: {e}", dir.display());
            }
        }
        let id = self.unique_id(NAME);
        self.start_session(SessionSpec {
            id: Some(id),
            name: Some(NAME.into()),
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
