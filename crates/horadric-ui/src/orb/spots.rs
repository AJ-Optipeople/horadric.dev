//! Where the human last left the orb, kept in `orb.json` in the state
//! folder: the monitor's device name and the offset from its work area's
//! top left. One place, not one per monitor (decided 2026-12-15), so the
//! orb opens where it was last left and the human can predict it. Only a
//! drag writes it, so until the first drag it opens at the bottom middle
//! of the primary monitor.

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Spot {
    pub monitor: String,
    pub offset: (i32, i32),
}

/// Before 2026-12-15 the file held a place per monitor. Those came from
/// drags too, so they are read and kept.
#[derive(Deserialize)]
#[serde(untagged)]
enum Stored {
    Last(Spot),
    PerMonitor(BTreeMap<String, (i32, i32)>),
}

fn path() -> Option<PathBuf> {
    crate::store::dir().map(|d| d.join("orb.json"))
}

/// The file cannot tell which of several old per monitor places was the
/// last, so the primary's wins: the human asked for the orb on the
/// primary.
fn read(bytes: &[u8], primary: &str) -> Option<Spot> {
    match serde_json::from_slice(bytes).ok()? {
        Stored::Last(spot) => Some(spot),
        Stored::PerMonitor(all) => all
            .get_key_value(primary)
            .or_else(|| all.iter().next())
            .map(|(monitor, offset)| Spot {
                monitor: monitor.clone(),
                offset: *offset,
            }),
    }
}

/// Where the human last left the orb, `primary` the primary monitor's
/// device name.
pub fn last(primary: &str) -> Option<Spot> {
    let bytes = std::fs::read(path()?).ok()?;
    read(&bytes, primary)
}

pub fn set(monitor: &str, offset: (i32, i32)) {
    let Some(path) = path() else {
        return;
    };
    let spot = Spot {
        monitor: monitor.to_string(),
        offset,
    };
    if let Ok(json) = serde_json::to_vec_pretty(&spot) {
        if let Err(e) = std::fs::write(&path, json) {
            eprintln!("horadric: orb place: {e}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ONE: &str = r"\\.\DISPLAY1";
    const TWO: &str = r"\\.\DISPLAY2";

    #[test]
    fn the_last_place_is_read_back() {
        let json = serde_json::to_vec(&Spot {
            monitor: TWO.into(),
            offset: (10, 20),
        })
        .unwrap();
        assert_eq!(
            read(&json, ONE),
            Some(Spot {
                monitor: TWO.into(),
                offset: (10, 20)
            })
        );
    }

    #[test]
    fn an_old_place_per_monitor_is_kept_the_primary_first() {
        let both = br#"{"\\\\.\\DISPLAY1": [1, 2], "\\\\.\\DISPLAY2": [3, 4]}"#;
        assert_eq!(read(both, TWO).unwrap().offset, (3, 4));
        assert_eq!(read(both, ONE).unwrap().offset, (1, 2));
        // Only dragged on the secondary: that drag still wins.
        let second = br#"{"\\\\.\\DISPLAY2": [3, 4]}"#;
        assert_eq!(read(second, ONE).unwrap().monitor, TWO);
    }

    #[test]
    fn a_broken_or_empty_file_is_no_place() {
        assert_eq!(read(b"{}", ONE), None);
        assert_eq!(read(b"not json", ONE), None);
    }
}
