//! A handed off tile keeps the place it left: when the same session
//! comes back as a brother's, its tile takes that place ([`went`]). The
//! client that shows the tiles keeps the places and their order
//! (`crates/horadric-ui/src/far.rs`).

use std::collections::HashMap;
use std::time::SystemTime;

use crate::afar::{self, Left};
use crate::Registry;

/// A tile to put in a cluster's order: its id, the cluster, the place it
/// takes when nothing stands there, and the tile whose place it takes.
pub type Placed = (String, String, Option<usize>, String);

/// Tile `gone` (session `remote`) went, leaving `left`. When the same
/// session arrived on another brother a moment before, that tile takes
/// its place now, and says where to put it; else the place is kept for
/// it to arrive.
pub fn went(
    r: &mut Registry,
    arrived: &mut HashMap<String, (String, SystemTime)>,
    kept: &mut HashMap<String, Left>,
    remote: &str,
    gone: &str,
    left: Left,
) -> Option<Placed> {
    let early = arrived
        .get(remote)
        .filter(|(id, _)| id != gone)
        .map(|(id, ..)| id.clone());
    if let Some(s) = early.as_deref().and_then(|id| r.get_mut(id)) {
        afar::take_place(s, &left);
        arrived.remove(remote);
        let home = left.home.clone();
        return Some((s.id.clone(), home, left.slot, gone.to_string()));
    }
    kept.insert(remote.to_string(), left);
    None
}
