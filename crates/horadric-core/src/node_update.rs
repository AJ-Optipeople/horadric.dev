//! How a Linux node keeps itself up to date: the rules, with no I/O.
//!
//! A node is a long running systemd user service, so it looks for a
//! release itself, on start and every few hours, and needs no timer unit
//! or cron job. It trusts what the Windows updater trusts: `latest.json`,
//! signed with the one release key, now also carrying the SHA-256 of
//! [`TARBALL`]. It swaps the binary only when no session or task is mid
//! work, restarts through systemd, and puts the old binary back by itself
//! when the new one does not confirm it came up.

use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::bot::State;
use crate::release::{self, Manifest};
use crate::Phase;

/// The release asset a node is built into, as `release-linux.yml` packs
/// it and `install.sh` downloads it.
pub const TARBALL: &str = "Horadric-linux-x86_64.tar.gz";

/// The one file in [`TARBALL`].
pub const BINARY: &str = "horadric";

/// The first look after a start: late enough that a node restarting in a
/// crash loop does not fetch a release each time, early enough that a
/// restart is how a human says "update now".
pub const FIRST_LOOK: Duration = Duration::from_secs(2 * 60);

/// Between looks. A release a day at most, so a few hours keeps a bot no
/// more than an afternoon behind without asking GitHub often.
pub const LOOK_EVERY: Duration = Duration::from_secs(6 * 60 * 60);

/// How often a node with an update in hand looks whether it may restart.
pub const QUIET_EVERY: Duration = Duration::from_secs(60);

/// How long a new build must stay up before it confirms the update.
pub const CONFIRM_AFTER: Duration = Duration::from_secs(60);

/// How long the old build waits for that before putting itself back.
/// Well past [`CONFIRM_AFTER`] and the unit's restart delay together.
pub const ROLLBACK_AFTER: Duration = Duration::from_secs(5 * 60);

/// A node is one static binary of tens of MB; more than this is not one.
pub const MAX_TARBALL: u64 = 256 * 1024 * 1024;

/// In the node's state folder: there, the node never updates itself.
pub const OFF_FILE: &str = "node-update-off";

/// In the node's state folder: versions that were rolled back or did not
/// say their own version, one per line, never tried again.
pub const REFUSED_FILE: &str = "node-update-refused";

/// In the node's state folder while an update waits to be confirmed.
pub const PENDING_FILE: &str = "node-update-pending.json";

/// What the unit's main process exits with when `systemctl` could not
/// restart it: a failure, so `Restart=on-failure` starts it again.
pub const RESTART_EXIT: i32 = 75;

/// A release this node should take.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Offer {
    pub version: String,
    /// Of [`TARBALL`], lowercase hex.
    pub sha256: String,
}

/// What a signed `manifest` offers a node at version `current`. None when
/// it is not newer, or is one that failed here before. An error when it
/// is newer but carries no node, which a release published before its
/// Linux build was signed in does.
pub fn offer(
    manifest: &Manifest,
    current: &str,
    refused: &[String],
) -> Result<Option<Offer>, String> {
    if !release::is_update(&manifest.version, current) || refused.contains(&manifest.version) {
        return Ok(None);
    }
    let file = manifest
        .file(TARBALL)
        .ok_or_else(|| format!("release {} has no signed {TARBALL} yet", manifest.version))?;
    Ok(Some(Offer {
        version: manifest.version.clone(),
        sha256: file.sha256.clone(),
    }))
}

/// The release key in the form a P-256 verifier takes: the uncompressed
/// point, `04 || x || y`. None for anything but a whole point.
pub fn public_point(key: &str) -> Option<Vec<u8>> {
    let xy = release::base64_decode(key)?;
    if xy.len() != release::PUBLIC_KEY_LEN {
        return None;
    }
    let mut point = vec![4];
    point.extend(xy);
    Some(point)
}

/// Whether `bytes` are what the manifest gave `sha256` for.
pub fn hash_matches(bytes: &[u8], sha256: &str) -> bool {
    release::hex(&crate::portal::sha256(bytes)) == sha256
}

/// The version in what `horadric --version` printed, `horadric 0.48.1
/// (commit)`. A new binary must say the version it was offered as, so a
/// stale archive signed in by mistake is refused rather than taken over
/// and over.
pub fn version_said(out: &str) -> Option<&str> {
    let rest = out.trim().strip_prefix("horadric ")?;
    let version = rest.split_whitespace().next()?;
    release::parse_version(version).map(|_| version)
}

/// Whether the node may restart now without cutting work off. The
/// session hosts outlive a restart, but a hook posted while the node is
/// down is lost, and the bot fails a task it finds starting at boot
/// rather than run it twice. So: no session working or waiting on its
/// human, no task active, and none queued unless the bot is held, when
/// it would not start one anyway.
pub fn quiet<'a>(phases: impl IntoIterator<Item = &'a Phase>, tasks: &[State], held: bool) -> bool {
    let busy = phases
        .into_iter()
        .any(|p| matches!(p, Phase::Working | Phase::Waiting(_)));
    let active = tasks.iter().any(|s| s.active());
    let queued = !held && tasks.contains(&State::Queued);
    !busy && !active && !queued
}

/// The versions [`REFUSED_FILE`] holds.
pub fn refused(text: &str) -> Vec<String> {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(str::to_string)
        .collect()
}

/// [`REFUSED_FILE`] with `version` in it.
pub fn refuse(text: &str, version: &str) -> String {
    let mut list = refused(text);
    if !list.iter().any(|v| v == version) {
        list.push(version.to_string());
    }
    list.join("\n") + "\n"
}

/// An update swapped in and not yet confirmed by the build it swapped in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pending {
    pub from: String,
    pub to: String,
    /// Unix seconds, when the swap was made.
    pub at: u64,
}

/// What the old build, left watching after it handed over, does next.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Watch {
    Wait,
    /// The new build confirmed, or a later update took over: nothing to do.
    Taken,
    /// Put the old binary back and restart.
    RollBack,
}

/// The watch over the update to `to`, given what [`PENDING_FILE`] holds.
pub fn watch(pending: Option<&Pending>, to: &str, now: u64) -> Watch {
    match pending {
        Some(p) if p.to == to => {
            if now >= p.at.saturating_add(ROLLBACK_AFTER.as_secs()) {
                Watch::RollBack
            } else {
                Watch::Wait
            }
        }
        _ => Watch::Taken,
    }
}

/// What a node at version `own` does at start with an update pending.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OnStart {
    /// It is the new build: confirm after [`CONFIRM_AFTER`] up.
    Confirm,
    /// Nobody can still be watching it (the machine rebooted meanwhile):
    /// forget it.
    Drop,
    /// The old build's watch may still be running: leave it to that.
    Leave,
}

pub fn on_start(pending: &Pending, own: &str, now: u64) -> OnStart {
    if pending.to == own {
        OnStart::Confirm
    } else if now >= pending.at.saturating_add(2 * ROLLBACK_AFTER.as_secs()) {
        OnStart::Drop
    } else {
        OnStart::Leave
    }
}

/// Whether this process is a systemd service, from `INVOCATION_ID`,
/// which systemd sets for every unit it starts. Only then can a restart
/// bring it back, so only then does a node update itself.
pub fn under_systemd(invocation_id: Option<&str>) -> bool {
    invocation_id.is_some_and(|id| !id.trim().is_empty())
}

/// What restarts the node's unit without waiting for the stop, which
/// would be waiting on itself.
pub fn restart_command() -> Vec<String> {
    [
        "systemctl",
        "--user",
        "--no-block",
        "restart",
        crate::node::UNIT,
    ]
    .map(String::from)
    .to_vec()
}

/// What clears a unit systemd gave up on after the new build failed to
/// start too often, so the rollback's restart is not refused.
pub fn reset_command() -> Vec<String> {
    ["systemctl", "--user", "reset-failed", crate::node::UNIT]
        .map(String::from)
        .to_vec()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::release::File;
    use crate::WaitReason;

    fn manifest(version: &str, with_tarball: bool) -> Manifest {
        let mut files = vec![File {
            name: "horadric.exe".into(),
            sha256: "a".repeat(64),
        }];
        if with_tarball {
            files.push(File {
                name: TARBALL.into(),
                sha256: "b".repeat(64),
            });
        }
        Manifest {
            version: version.into(),
            notes: String::new(),
            files,
        }
    }

    #[test]
    fn only_a_newer_release_with_a_node_is_offered() {
        let m = manifest("0.49.0", true);
        assert_eq!(
            offer(&m, "0.48.1", &[]),
            Ok(Some(Offer {
                version: "0.49.0".into(),
                sha256: "b".repeat(64)
            }))
        );
        assert_eq!(offer(&m, "0.49.0", &[]), Ok(None));
        assert_eq!(offer(&m, "0.50.0", &[]), Ok(None));
        assert_eq!(offer(&m, "junk", &[]), Ok(None));
        assert_eq!(offer(&m, "0.48.1", &["0.49.0".into()]), Ok(None));
        assert!(offer(&manifest("0.49.0", false), "0.48.1", &[]).is_err());
        assert_eq!(offer(&manifest("0.48.0", false), "0.48.1", &[]), Ok(None));
    }

    #[test]
    fn the_release_key_is_an_uncompressed_point() {
        let point = public_point(release::PUBLIC_KEY).unwrap();
        assert_eq!(point.len(), 65);
        assert_eq!(point[0], 4);
        assert_eq!(public_point(&release::base64_encode(&[1u8; 63])), None);
        assert_eq!(public_point("not base64!"), None);
    }

    #[test]
    fn a_tarball_matches_only_its_own_hash() {
        // SHA-256 of "abc", from FIPS 180-2.
        let abc = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        assert!(hash_matches(b"abc", abc));
        assert!(!hash_matches(b"abd", abc));
        assert!(!hash_matches(b"abc", &abc.to_uppercase()));
    }

    #[test]
    fn the_version_is_read_from_what_the_binary_says() {
        assert_eq!(version_said("horadric 0.48.1 (f10fd665)\n"), Some("0.48.1"));
        assert_eq!(version_said("horadric 0.49.0"), Some("0.49.0"));
        assert_eq!(version_said("horadric junk (x)"), None);
        assert_eq!(version_said("something 0.49.0"), None);
        assert_eq!(version_said(""), None);
    }

    #[test]
    fn work_in_progress_holds_the_restart() {
        let idle = [Phase::Idle, Phase::Done, Phase::Paused, Phase::Ended];
        assert!(quiet(&idle, &[], false));
        assert!(quiet(
            &idle,
            &[State::Done, State::Failed, State::Stopped],
            false
        ));
        assert!(!quiet(&[Phase::Idle, Phase::Working], &[], false));
        assert!(!quiet(
            &[Phase::Waiting(WaitReason::Permission)],
            &[],
            false
        ));
        for active in [State::Starting, State::Working, State::Waiting] {
            assert!(!quiet(&idle, &[active], false), "{active:?}");
            assert!(!quiet(&idle, &[active], true), "{active:?}");
        }
        // A queued task starts the moment a place frees, unless held.
        assert!(!quiet(&idle, &[State::Queued], false));
        assert!(quiet(&idle, &[State::Queued], true));
    }

    #[test]
    fn refused_versions_are_kept_once_each() {
        assert_eq!(refused(""), Vec::<String>::new());
        let text = refuse("", "0.49.0");
        assert_eq!(text, "0.49.0\n");
        let text = refuse(&text, "0.49.0");
        assert_eq!(refused(&text), vec!["0.49.0"]);
        let text = refuse(&text, "0.49.1");
        assert_eq!(refused(&text), vec!["0.49.0", "0.49.1"]);
        assert_eq!(refused(" 0.1.0 \n\n"), vec!["0.1.0"]);
    }

    fn pending(at: u64) -> Pending {
        Pending {
            from: "0.48.1".into(),
            to: "0.49.0".into(),
            at,
        }
    }

    #[test]
    fn the_watch_rolls_back_only_an_unconfirmed_update_past_its_time() {
        let p = pending(1000);
        let limit = 1000 + ROLLBACK_AFTER.as_secs();
        assert_eq!(watch(Some(&p), "0.49.0", 1000), Watch::Wait);
        assert_eq!(watch(Some(&p), "0.49.0", limit - 1), Watch::Wait);
        assert_eq!(watch(Some(&p), "0.49.0", limit), Watch::RollBack);
        assert_eq!(watch(None, "0.49.0", limit), Watch::Taken);
        // A later update's marker is not this watch's to undo.
        assert_eq!(watch(Some(&p), "0.48.9", limit), Watch::Taken);
    }

    #[test]
    fn a_start_confirms_only_its_own_update() {
        let p = pending(1000);
        assert_eq!(on_start(&p, "0.49.0", 1000), OnStart::Confirm);
        assert_eq!(on_start(&p, "0.48.1", 1000), OnStart::Leave);
        let stale = 1000 + 2 * ROLLBACK_AFTER.as_secs();
        assert_eq!(on_start(&p, "0.48.1", stale), OnStart::Drop);
        assert!(CONFIRM_AFTER < ROLLBACK_AFTER);
    }

    #[test]
    fn a_pending_update_round_trips() {
        let p = pending(7);
        let text = serde_json::to_string(&p).unwrap();
        assert_eq!(serde_json::from_str::<Pending>(&text).unwrap(), p);
    }

    #[test]
    fn only_a_service_updates_itself() {
        assert!(under_systemd(Some("3f1c")));
        assert!(!under_systemd(Some(" ")));
        assert!(!under_systemd(None));
    }

    #[test]
    fn the_restart_does_not_wait_on_itself() {
        assert_eq!(
            restart_command().join(" "),
            "systemctl --user --no-block restart horadric.service"
        );
        assert_eq!(
            reset_command().join(" "),
            "systemctl --user reset-failed horadric.service"
        );
    }
}
