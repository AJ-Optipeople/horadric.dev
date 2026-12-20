//! Replacing a file Claude Code owns (`.claude.json`, its settings) whole.
//!
//! The new text is written beside the file and renamed over it, so Claude
//! Code never reads half a file. Each write gets a temp name of its own: with
//! one shared name, two writers at once (resumed sessions trusting their
//! folders on start, the old bridge cleanup) could rename a temp file the
//! other was still writing over the user's whole config.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard};

static CONFIG: Mutex<()> = Mutex::new(());

/// Held across a read, change and write of `.claude.json`, so two of
/// Horadric's own writers cannot each read the old file and one drop the
/// other's change. claude.exe is outside it; the writers re-read for that.
pub fn lock_config() -> MutexGuard<'static, ()> {
    // A writer that panicked left no half state behind the lock: the file
    // on disk is either the old one or the new one.
    CONFIG.lock().unwrap_or_else(|e| e.into_inner())
}

fn temp_beside(path: &Path) -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(format!(".horadric-{}-{n}.tmp", std::process::id()));
    path.with_file_name(name)
}

/// Writes `bytes` beside `path` and renames them over it, but only if
/// `unchanged` still says yes once they are written; Ok(false) when it did
/// not. The temp file is never left behind.
pub fn replace_if(
    path: &Path,
    bytes: &[u8],
    unchanged: impl FnOnce() -> bool,
) -> io::Result<bool> {
    let tmp = temp_beside(path);
    let done = fs::write(&tmp, bytes).and_then(|()| {
        if !unchanged() {
            return Ok(false);
        }
        fs::rename(&tmp, path).map(|()| true)
    });
    if !matches!(done, Ok(true)) {
        let _ = fs::remove_file(&tmp);
    }
    done
}

/// Writes `bytes` beside `path` and renames them over it.
pub fn replace(path: &Path, bytes: &[u8]) -> io::Result<()> {
    replace_if(path, bytes, || true).map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replaces_and_leaves_no_temp_either_way() {
        let dir = std::env::temp_dir().join(format!("horadric-claude-file-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join(".claude.json");
        fs::write(&path, "old").unwrap();
        assert!(!replace_if(&path, b"new", || false).unwrap());
        assert_eq!(fs::read_to_string(&path).unwrap(), "old");
        replace(&path, b"new").unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "new");
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
        assert_ne!(temp_beside(&path), temp_beside(&path));
        let _ = fs::remove_dir_all(&dir);
    }
}
