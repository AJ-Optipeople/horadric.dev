//! A node whose sessions run as another user (the bot's machine, see
//! `bot/`) never runs git and never reads a file in that user's folders
//! as itself. That user writes the config, the attributes and the hooks
//! git obeys, and the links a read would follow, so as the node's own
//! user git would run that user's programs with the node's keys in reach
//! and a read would follow a link to them. Every such call goes through
//! a root owned wrapper run as that user ([`Apart`]), where what it runs
//! is that user's own doing.
//!
//! Set once as such a node starts. On every other machine nothing is set
//! and git runs and files are read here, as always.

use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::OnceLock;

/// How the folders of the user the sessions run as are reached.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Apart {
    /// What runs a program as that user: sudo, with `-n` so a rule that
    /// does not allow it fails at once.
    pub sudo: String,
    pub user: String,
    /// `git-as-bot DIR [git args]`.
    pub git: String,
    /// `read-as-bot DIR PATH MAX`, `--list DIR` and `--names DIR`.
    pub read: String,
}

static APART: OnceLock<Apart> = OnceLock::new();

/// Makes every git and every read below go through `apart`. Once: a node
/// is set so as it starts and never changes its mind.
pub fn set(apart: Apart) {
    let _ = APART.set(apart);
}

/// Whether the sessions here run as another user.
pub fn on() -> bool {
    APART.get().is_some()
}

impl Apart {
    /// The command line, sudo's first, that runs `wrapper` with `args` as
    /// the sessions' user.
    pub fn line(&self, wrapper: &str, args: &[&str]) -> Vec<String> {
        let mut line = vec![
            self.sudo.clone(),
            "-n".to_string(),
            "-u".to_string(),
            self.user.clone(),
            wrapper.to_string(),
        ];
        line.extend(args.iter().map(|a| a.to_string()));
        line
    }

    fn command(&self, wrapper: &str, args: &[&str]) -> Command {
        let line = self.line(wrapper, args);
        let mut cmd = Command::new(&line[0]);
        // sudo starts where the node is, never in a folder of the other
        // user's, which the wrapper enters itself.
        cmd.args(&line[1..]).current_dir("/").stdin(Stdio::null());
        cmd
    }
}

/// git in `dir`, the git arguments still to be added: as this user, or
/// through the wrapper on a node whose sessions run as another. The
/// wrapper takes `--no-optional-locks` and then the verb, never another
/// option before it.
pub fn git(dir: &Path) -> Command {
    match APART.get() {
        Some(a) => a.command(&a.git, &[&dir.to_string_lossy()]),
        None => {
            let mut cmd = Command::new("git");
            cmd.current_dir(dir);
            cmd
        }
    }
}

/// Up to `max` bytes of the file `path` below `dir`, None when it cannot
/// be read. Through the wrapper, a link that leads out of the other
/// user's home is not followed.
pub fn read(dir: &Path, path: &str, max: u64) -> Option<Vec<u8>> {
    use std::io::Read;
    match APART.get() {
        Some(a) => {
            let max = max.to_string();
            let out = a
                .command(&a.read, &[&dir.to_string_lossy(), path, &max])
                .stderr(Stdio::null())
                .output()
                .ok()?;
            out.status.success().then_some(out.stdout)
        }
        None => {
            let mut bytes = Vec::new();
            std::fs::File::open(dir.join(path))
                .and_then(|f| f.take(max).read_to_end(&mut bytes))
                .ok()?;
            Some(bytes)
        }
    }
}

/// What the wrapper's `--list` printed: `size path`, each ended by a NUL.
pub fn parse_list(out: &[u8]) -> Vec<(String, u64)> {
    out.split(|&b| b == 0)
        .filter_map(|entry| {
            let entry = String::from_utf8_lossy(entry);
            let (size, path) = entry.split_once(' ')?;
            let size = size.parse().ok()?;
            (!path.is_empty()).then(|| (path.to_string(), size))
        })
        .collect()
}

/// Every file below `dir` with its size, links not followed, through the
/// wrapper. None on a node whose sessions are its own user's, where the
/// caller reads the folder itself.
pub fn list(dir: &Path) -> Option<Vec<(String, u64)>> {
    let a = APART.get()?;
    let out = a
        .command(&a.read, &["--list", &dir.to_string_lossy()])
        .stderr(Stdio::null())
        .output()
        .ok()?;
    Some(if out.status.success() {
        parse_list(&out.stdout)
    } else {
        Vec::new()
    })
}

/// The names in `dir`, through the wrapper, as [`list`].
pub fn names(dir: &Path) -> Option<Vec<String>> {
    let a = APART.get()?;
    let out = a
        .command(&a.read, &["--names", &dir.to_string_lossy()])
        .stderr(Stdio::null())
        .output()
        .ok()?;
    Some(if out.status.success() {
        crate::gitfiles::parse_list(&out.stdout)
    } else {
        Vec::new()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_wrapper_runs_as_the_user_through_sudo_that_never_asks() {
        let a = Apart {
            sudo: "/usr/bin/sudo".into(),
            user: "bot".into(),
            git: "/usr/local/lib/horadric-bot/git-as-bot".into(),
            read: "/usr/local/lib/horadric-bot/read-as-bot".into(),
        };
        assert_eq!(
            a.line(&a.git, &["/home/bot/work/x", "status"]),
            [
                "/usr/bin/sudo",
                "-n",
                "-u",
                "bot",
                "/usr/local/lib/horadric-bot/git-as-bot",
                "/home/bot/work/x",
                "status"
            ]
        );
    }

    #[test]
    fn a_listing_reads_sizes_and_paths_with_spaces() {
        let out = b"12 a.txt\x000 sub/b c.md\x00bad\x00x y\x00";
        assert_eq!(
            parse_list(out),
            [("a.txt".to_string(), 12), ("sub/b c.md".to_string(), 0)]
        );
    }
}
