//! The node's own updater: the I/O around `horadric_core::node_update`,
//! which holds its rules and their tests. See docs/plan/bot.md, "Keeping
//! itself up to date".
//!
//! Each round fetches `latest.json`, checks its signature with the
//! release key, and when it offers a newer node downloads the archive,
//! checks its signed hash, unpacks it beside the running binary as
//! `horadric.new` and asks that binary its version. Once no session or
//! task is mid work it keeps the old binary as `horadric.old`, renames
//! the new one over the running one, leaves the old build watching, and
//! restarts through systemd. A new build that does not confirm in time
//! is put back by that watch.

use std::fs;
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use horadric_core::node_update::{self as rules, Offer, OnStart, Pending, Watch};
use horadric_core::release;

use super::Shared;

/// `horadric node update-watch <version> <binary>`: what the old build is
/// left running as after it handed over. Not for a human.
pub const WATCH: &str = "update-watch";

const VERSION: &str = env!("CARGO_PKG_VERSION");

/// How often the watch looks whether the new build confirmed.
const WATCH_EVERY: Duration = Duration::from_secs(10);

/// `latest.json` is a few hundred bytes; this is far past any.
const MAX_MANIFEST: usize = 1024 * 1024;

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn state_dir() -> Result<PathBuf, String> {
    horadric_hooks::state_dir().ok_or_else(|| "no state folder".to_string())
}

/// The binary the unit runs, which is the one replaced.
fn own_exe() -> Result<PathBuf, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    Ok(PathBuf::from(crate::node_wire::live_exe(
        &exe.to_string_lossy(),
    )))
}

/// `exe` with `suffix` added to its name, in its own folder, so a rename
/// between them never crosses a file system.
fn beside(exe: &Path, suffix: &str) -> PathBuf {
    let mut name = exe.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

fn read_pending(dir: &Path) -> Option<Pending> {
    let text = fs::read_to_string(dir.join(rules::PENDING_FILE)).ok()?;
    serde_json::from_str(&text).ok()
}

fn write_atomic(path: &Path, text: &str) -> Result<(), String> {
    let tmp = beside(path, ".tmp");
    fs::write(&tmp, text)
        .and_then(|_| fs::rename(&tmp, path))
        .map_err(|e| format!("{}: {e}", path.display()))
}

fn refuse(dir: &Path, version: &str) {
    let path = dir.join(rules::REFUSED_FILE);
    let text = fs::read_to_string(&path).unwrap_or_default();
    if let Err(e) = write_atomic(&path, &rules::refuse(&text, version)) {
        eprintln!("horadric node: update: {e}");
    }
}

fn run_command(words: &[String]) -> bool {
    Command::new(&words[0])
        .args(&words[1..])
        .stdin(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

/// Called once the node is serving: a build an update just swapped in
/// confirms it, after staying up a while.
pub fn on_start() {
    let Ok(dir) = state_dir() else {
        return;
    };
    let Some(pending) = read_pending(&dir) else {
        return;
    };
    match rules::on_start(&pending, VERSION, now()) {
        OnStart::Confirm => {
            thread::spawn(move || {
                thread::sleep(rules::CONFIRM_AFTER);
                // Only the marker of this update: a rollback may have
                // taken it meanwhile.
                if read_pending(&dir).is_some_and(|p| p.to == VERSION) {
                    let _ = fs::remove_file(dir.join(rules::PENDING_FILE));
                    eprintln!("horadric node: updated from {} to {VERSION}", pending.from);
                }
            });
        }
        OnStart::Drop => {
            let _ = fs::remove_file(dir.join(rules::PENDING_FILE));
        }
        OnStart::Leave => {}
    }
}

/// The updater's thread: a look soon after the start, then every few
/// hours. Only a node systemd runs updates itself, since only then does
/// a restart bring it back.
pub fn run(node: Shared) {
    if !rules::under_systemd(std::env::var("INVOCATION_ID").ok().as_deref()) {
        return;
    }
    let Some(url) = release::manifest_url(
        horadric_hooks::dev(),
        cfg!(debug_assertions),
        std::env::var("HORADRIC_UPDATE_URL").ok().as_deref(),
    ) else {
        return;
    };
    thread::sleep(rules::FIRST_LOOK);
    loop {
        if let Err(e) = round(&node, &url) {
            eprintln!("horadric node: update: {e}");
        }
        thread::sleep(rules::LOOK_EVERY);
    }
}

fn round(node: &Shared, url: &str) -> Result<(), String> {
    let dir = state_dir()?;
    if dir.join(rules::OFF_FILE).exists() {
        return Ok(());
    }
    let Some(offer) = look(url, &dir)? else {
        return Ok(());
    };
    let exe = own_exe()?;
    let new = fetch(url, &offer, &exe, &dir)?;
    eprintln!(
        "horadric node: update: {} is ready, the node restarts once no work runs",
        offer.version
    );
    while !super::quiet(node) {
        thread::sleep(rules::QUIET_EVERY);
        if dir.join(rules::OFF_FILE).exists() {
            let _ = fs::remove_file(&new);
            return Ok(());
        }
    }
    swap(&exe, &new, &offer, &dir)
}

/// What the signed manifest at `url` offers this node.
fn look(url: &str, dir: &Path) -> Result<Option<Offer>, String> {
    let body = horadric_link::http::get(url, MAX_MANIFEST)?;
    let text = String::from_utf8(body).map_err(|_| format!("{url} is not text"))?;
    let signed = release::parse(&text)?;
    let key = release::trusted_key(
        cfg!(debug_assertions),
        std::env::var("HORADRIC_UPDATE_KEY").ok().as_deref(),
    );
    let point = rules::public_point(&key).ok_or("the release key is not a P-256 point")?;
    if !horadric_link::ecdsa::verify(&point, &signed.manifest.signed_bytes(), &signed.signature) {
        return Err(format!("{url} is not signed by the release key"));
    }
    let refused =
        rules::refused(&fs::read_to_string(dir.join(rules::REFUSED_FILE)).unwrap_or_default());
    rules::offer(&signed.manifest, VERSION, &refused)
}

/// Downloads and checks `offer`, and leaves it beside `exe` as
/// `horadric.new`, a binary that runs here and says its version.
fn fetch(url: &str, offer: &Offer, exe: &Path, dir: &Path) -> Result<PathBuf, String> {
    let new = beside(exe, ".new");
    // A binary in a folder this user cannot write is updated by whoever
    // put it there; better to hear so before tens of MB come down.
    fs::write(&new, b"").map_err(|e| {
        format!(
            "cannot write beside {} ({e}): update it by hand",
            exe.display()
        )
    })?;
    let work = dir.join("update");
    let _ = fs::remove_dir_all(&work);
    fs::create_dir_all(&work).map_err(|e| format!("{}: {e}", work.display()))?;
    let _ = fs::set_permissions(&work, fs::Permissions::from_mode(0o700));
    let result = unpack(url, offer, &work, &new, dir);
    let _ = fs::remove_dir_all(&work);
    if result.is_err() {
        let _ = fs::remove_file(&new);
    }
    result.map(|_| new)
}

fn unpack(url: &str, offer: &Offer, work: &Path, new: &Path, dir: &Path) -> Result<(), String> {
    let from = release::download_url(url, &offer.version, rules::TARBALL)
        .ok_or("no address for the archive")?;
    let tarball = work.join(rules::TARBALL);
    horadric_link::http::download(&from, &tarball, rules::MAX_TARBALL, &mut |_, _| {})?;
    let bytes = fs::read(&tarball).map_err(|e| format!("{}: {e}", tarball.display()))?;
    if !rules::hash_matches(&bytes, &offer.sha256) {
        return Err(format!(
            "{} of {} does not match its signed hash",
            rules::TARBALL,
            offer.version
        ));
    }
    drop(bytes);
    // Unpacked only once its hash is the signed one, so tar never reads
    // anything but our own archive.
    let unpacked = Command::new("tar")
        .arg("-xzf")
        .arg(&tarball)
        .arg("-C")
        .arg(work)
        .arg(rules::BINARY)
        .stdin(Stdio::null())
        .status()
        .is_ok_and(|s| s.success());
    if !unpacked {
        return Err(format!("cannot unpack {}", tarball.display()));
    }
    fs::copy(work.join(rules::BINARY), new).map_err(|e| format!("{}: {e}", new.display()))?;
    fs::set_permissions(new, fs::Permissions::from_mode(0o755))
        .map_err(|e| format!("{}: {e}", new.display()))?;
    let said = Command::new(new)
        .arg("--version")
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("{} does not run here: {e}", new.display()))?;
    let text = String::from_utf8_lossy(&said.stdout);
    if rules::version_said(&text) != Some(offer.version.as_str()) {
        // Signed in by mistake, an archive of another build would be
        // offered and taken again at every look.
        refuse(dir, &offer.version);
        return Err(format!(
            "the archive of {} says it is `{}`; not taking it again",
            offer.version,
            text.trim()
        ));
    }
    Ok(())
}

/// Swaps `new` in for `exe`, leaves this build watching, and restarts.
fn swap(exe: &Path, new: &Path, offer: &Offer, dir: &Path) -> Result<(), String> {
    let old = beside(exe, ".old");
    let _ = fs::remove_file(&old);
    fs::hard_link(exe, &old)
        .or_else(|_| fs::copy(exe, &old).map(|_| ()))
        .map_err(|e| format!("cannot keep {} as {}: {e}", exe.display(), old.display()))?;
    let pending = Pending {
        from: VERSION.to_string(),
        to: offer.version.clone(),
        at: now(),
    };
    let text = serde_json::to_string(&pending).map_err(|e| e.to_string())?;
    write_atomic(&dir.join(rules::PENDING_FILE), &text)?;
    if let Err(e) = fs::rename(new, exe) {
        let _ = fs::remove_file(dir.join(rules::PENDING_FILE));
        return Err(format!("cannot put {} in place: {e}", new.display()));
    }
    // The running image, which is the old build whatever the path holds
    // now. It outlives the restart as the session hosts do.
    let watching = Command::new("/proc/self/exe")
        .args(["node", WATCH, offer.version.as_str()])
        .arg(exe)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .spawn();
    if let Err(e) = watching {
        eprintln!(
            "horadric node: update: no watch over {}: {e}",
            offer.version
        );
    }
    eprintln!(
        "horadric node: update: {VERSION} to {}, restarting",
        offer.version
    );
    if !run_command(&rules::restart_command()) {
        super::leave(rules::RESTART_EXIT);
    }
    Ok(())
}

/// `horadric node update-watch <version> <binary>`: waits for the build
/// of `version` to confirm, and puts the old binary back when it does
/// not.
pub fn watch_command(args: &[String]) -> Result<(), String> {
    let [to, exe] = args else {
        return Err(format!("usage: horadric node {WATCH} <version> <binary>"));
    };
    let exe = PathBuf::from(exe);
    let dir = state_dir()?;
    loop {
        thread::sleep(WATCH_EVERY);
        match rules::watch(read_pending(&dir).as_ref(), to, now()) {
            Watch::Wait => {}
            Watch::Taken => return Ok(()),
            Watch::RollBack => return roll_back(&exe, &dir, to),
        }
    }
}

fn roll_back(exe: &Path, dir: &Path, to: &str) -> Result<(), String> {
    let old = beside(exe, ".old");
    fs::rename(&old, exe).map_err(|e| {
        format!(
            "{to} did not come up, and {} cannot be put back: {e}",
            old.display()
        )
    })?;
    refuse(dir, to);
    let _ = fs::remove_file(dir.join(rules::PENDING_FILE));
    eprintln!("horadric node: update: {to} did not come up, back to {VERSION}");
    // A build that failed fast may have used up the unit's restarts.
    run_command(&rules::reset_command());
    if !run_command(&rules::restart_command()) {
        return Err("rolled back, but systemctl could not restart the node".into());
    }
    Ok(())
}

/// `horadric node update [on|off]`: whether this node updates itself,
/// said or changed.
pub fn command(args: &[String]) -> Result<(), String> {
    let dir = state_dir()?;
    let off = dir.join(rules::OFF_FILE);
    match args {
        [] => {
            let state = if off.exists() { "off" } else { "on" };
            println!("horadric node {VERSION}, updating itself: {state}");
            let refused = rules::refused(
                &fs::read_to_string(dir.join(rules::REFUSED_FILE)).unwrap_or_default(),
            );
            if !refused.is_empty() {
                println!("  never taken again: {}", refused.join(", "));
            }
            if let Some(p) = read_pending(&dir) {
                println!("  {} to {} waits to be confirmed", p.from, p.to);
            }
            Ok(())
        }
        [word] if word == "off" => {
            fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
            fs::write(&off, b"").map_err(|e| format!("{}: {e}", off.display()))?;
            println!(
                "This node no longer updates itself. `horadric node update on` turns it back on."
            );
            Ok(())
        }
        [word] if word == "on" => {
            match fs::remove_file(&off) {
                Err(e) if e.kind() != io::ErrorKind::NotFound => {
                    return Err(format!("{}: {e}", off.display()));
                }
                _ => {}
            }
            println!(
                "This node updates itself: it looks at its next start and every {} hours.",
                rules::LOOK_EVERY.as_secs() / 3600
            );
            Ok(())
        }
        _ => Err("usage: horadric node update [on|off]".into()),
    }
}
