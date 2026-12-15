//! Where the human left the orb on each monitor, kept in `orb.json` in
//! the state folder: by the monitor's device name, the offset from its
//! work area's top left. Only a drag writes it, so a monitor never dragged
//! on keeps the corner clear of the window in front.

use std::collections::BTreeMap;
use std::path::PathBuf;

type Spots = BTreeMap<String, (i32, i32)>;

fn path() -> Option<PathBuf> {
    crate::store::dir().map(|d| d.join("orb.json"))
}

fn load() -> Spots {
    path()
        .and_then(|p| std::fs::read(p).ok())
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

/// The offset the orb was left at on `monitor`.
pub fn get(monitor: &str) -> Option<(i32, i32)> {
    load().get(monitor).copied()
}

pub fn set(monitor: &str, offset: (i32, i32)) {
    let Some(path) = path() else {
        return;
    };
    let mut spots = load();
    spots.insert(monitor.to_string(), offset);
    if let Ok(json) = serde_json::to_vec_pretty(&spots) {
        if let Err(e) = std::fs::write(&path, json) {
            eprintln!("horadric: orb place: {e}");
        }
    }
}
