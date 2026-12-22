//! A bot's finished rounds: which of a cluster's tiles are only the
//! record of a scheduled run that went as it should.
//!
//! A bot that works a schedule leaves one tile a run, for a day. Drawn
//! alike they bury the few that are live, so all but the newest fold into
//! one row. Only what is surely over and asks nothing of the human folds;
//! what a run said is never read to judge whether it mattered.

use std::collections::HashSet;

use crate::afar::Task;
use crate::bot::{Kind, State};
use crate::session::{Phase, Session};

/// When `task` ended, if it is a finished round: started by a schedule,
/// done, and with no branch to review. A sensor's run and one a task
/// queued are not, since something other than the clock called for them.
pub fn finished(task: &Task) -> Option<u64> {
    let reviewed = task.kind == Kind::Branch || !task.branch_url.is_empty();
    (task.by.starts_with("schedule:") && task.state == State::Done && !reviewed).then_some(task.at)
}

/// The row older rounds fold into.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Row {
    /// How many shown tiles stand above it.
    pub at: usize,
    /// How many older rounds it stands for.
    pub count: usize,
    /// They show as tiles under it.
    pub open: bool,
}

impl Row {
    /// What it says. There is no row for a single round.
    pub fn label(&self) -> String {
        format!("{} earlier rounds", self.count)
    }
}

/// A cluster's tiles, parted into those shown and those folded away.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Folding {
    /// The tiles drawn, in their order.
    pub shown: Vec<Session>,
    /// The tiles the row stands for while it is folded, in their order.
    pub folded: Vec<Session>,
    pub row: Option<Row>,
}

/// Folds the older finished rounds of `tiles`. The newest keeps its tile,
/// and so does any in `on_stage`, whose pane the human has open, and any
/// whose session is not at rest. A single older one is left as it is: a
/// row in its place would save nothing. With `unfolded`, the row is there
/// and every tile is shown.
pub fn fold(tiles: Vec<Session>, on_stage: &HashSet<String>, unfolded: bool) -> Folding {
    let over = |s: &Session| {
        s.round
            .filter(|_| matches!(s.phase, Phase::Idle | Phase::Done))
    };
    // The id settles two that ended in the same second, so which is the
    // newest does not change as tiles are moved about.
    let newest = tiles
        .iter()
        .filter_map(|s| Some((over(s)?, s.id.clone())))
        .max()
        .map(|(_, id)| id);
    let older: Vec<bool> = tiles
        .iter()
        .map(|s| {
            over(s).is_some() && newest.as_ref() != Some(&s.id) && !on_stage.contains(&s.id)
        })
        .collect();
    let count = older.iter().filter(|o| **o).count();
    let first = older.iter().position(|o| *o);
    let Some(at) = first.filter(|_| count > 1) else {
        return Folding {
            shown: tiles,
            ..Folding::default()
        };
    };
    let row = Some(Row {
        at,
        count,
        open: unfolded,
    });
    let mut out = Folding {
        row,
        ..Folding::default()
    };
    for (s, older) in tiles.into_iter().zip(older) {
        if older && !unfolded {
            out.folded.push(s);
        } else {
            out.shown.push(s);
        }
    }
    out
}

/// The whole order after the shown tiles were moved to stand as `shown`:
/// each one `all` has that is not among them keeps its own place, so
/// moving a tile does not shuffle the rounds folded away.
pub fn weave(all: &[String], shown: &[String]) -> Vec<String> {
    let mut next = shown.iter();
    let mut out: Vec<String> = all
        .iter()
        .filter_map(|id| match shown.contains(id) {
            true => next.next().cloned(),
            false => Some(id.clone()),
        })
        .collect();
    out.extend(next.cloned());
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::WaitReason;

    fn task(by: &str, state: State) -> Task {
        Task {
            intent: "i1".into(),
            id: String::new(),
            state,
            project: String::new(),
            title: "Morning round".into(),
            branch: String::new(),
            kind: Kind::None,
            files: Vec::new(),
            reply: "Nothing new.".into(),
            reply_cut: false,
            turn: 1,
            by: by.into(),
            at: 100,
            ended: true,
            base: String::new(),
            behind: false,
            branch_url: String::new(),
        }
    }

    fn tile(id: &str, round: Option<u64>) -> Session {
        let mut s = Session::new(id.to_string(), id.to_string(), "");
        s.phase = Phase::Done;
        s.round = round;
        s
    }

    fn ids(v: &[Session]) -> Vec<&str> {
        v.iter().map(|s| s.id.as_str()).collect()
    }

    fn folded(tiles: Vec<Session>) -> Folding {
        fold(tiles, &HashSet::new(), false)
    }

    #[test]
    fn only_a_schedules_done_run_with_no_branch_is_a_finished_round() {
        assert_eq!(finished(&task("schedule:a", State::Done)), Some(100));
        let files = Task {
            kind: Kind::Files,
            ..task("schedule:a", State::Done)
        };
        assert_eq!(finished(&files), Some(100));
        for state in [
            State::Queued,
            State::Starting,
            State::Working,
            State::Waiting,
            State::Failed,
            State::Stopped,
        ] {
            assert_eq!(finished(&task("schedule:a", state)), None, "{state:?}");
        }
        for by in ["sensor:a", "bot:i0", "phone-1", "pc", ""] {
            assert_eq!(finished(&task(by, State::Done)), None, "{by}");
        }
        let branch = Task {
            kind: Kind::Branch,
            ..task("schedule:a", State::Done)
        };
        assert_eq!(finished(&branch), None);
        // Its last turn left no commits, but an earlier one's are up.
        let pushed = Task {
            branch_url: "https://example.com/tree/bot/fix".into(),
            ..task("schedule:a", State::Done)
        };
        assert_eq!(finished(&pushed), None);
    }

    #[test]
    fn the_newest_round_stays_and_the_older_fold_where_the_first_stood() {
        let tiles = vec![
            tile("bot", None),
            tile("r3", Some(30)),
            tile("r1", Some(10)),
            tile("mine", None),
            tile("r2", Some(20)),
        ];
        let f = folded(tiles.clone());
        assert_eq!(ids(&f.shown), ["bot", "r3", "mine"]);
        assert_eq!(ids(&f.folded), ["r1", "r2"]);
        let row = f.row.unwrap();
        assert_eq!((row.at, row.count, row.open), (2, 2, false));
        assert_eq!(row.label(), "2 earlier rounds");
        // Unfolded, each is back in its place under the same row.
        let f = fold(tiles, &HashSet::new(), true);
        assert_eq!(ids(&f.shown), ["bot", "r3", "r1", "mine", "r2"]);
        assert!(f.folded.is_empty());
        let row = f.row.unwrap();
        assert_eq!((row.at, row.count, row.open), (2, 2, true));
    }

    #[test]
    fn a_single_older_round_is_not_folded() {
        let f = folded(vec![tile("r1", Some(10)), tile("r2", Some(20))]);
        assert_eq!(ids(&f.shown), ["r1", "r2"]);
        assert_eq!((f.row, f.folded.len()), (None, 0));
        assert_eq!(folded(Vec::new()), Folding::default());
    }

    #[test]
    fn a_tile_that_is_no_finished_round_never_folds() {
        let mut tiles: Vec<Session> = (1..=4).map(|n| tile(&format!("r{n}"), Some(n))).collect();
        tiles.extend((1..=4).map(|n| tile(&format!("other{n}"), None)));
        let f = folded(tiles);
        assert_eq!(ids(&f.folded), ["r1", "r2", "r3"]);
        assert_eq!(
            ids(&f.shown),
            ["r4", "other1", "other2", "other3", "other4"]
        );
    }

    #[test]
    fn a_round_open_on_the_stage_stays() {
        let tiles: Vec<Session> = (1..=4).map(|n| tile(&format!("r{n}"), Some(n))).collect();
        let on_stage = HashSet::from(["r1".to_string()]);
        let f = fold(tiles, &on_stage, false);
        assert_eq!(ids(&f.shown), ["r1", "r4"]);
        assert_eq!(f.row.map(|r| (r.at, r.count)), Some((1, 2)));
    }

    #[test]
    fn a_round_whose_session_is_not_at_rest_stays() {
        for phase in [
            Phase::Working,
            Phase::Waiting(WaitReason::Input),
            Phase::Paused,
            Phase::Ended,
        ] {
            let mut tiles: Vec<Session> =
                (1..=4).map(|n| tile(&format!("r{n}"), Some(n))).collect();
            tiles[0].phase = phase.clone();
            // Open but idle after its turn is as finished as one gone.
            tiles[1].phase = Phase::Idle;
            let f = folded(tiles);
            assert_eq!(ids(&f.shown), ["r1", "r4"], "{phase:?}");
            assert_eq!(ids(&f.folded), ["r2", "r3"]);
        }
    }

    #[test]
    fn moving_a_shown_tile_leaves_the_folded_where_they_stood() {
        let v = |x: &[&str]| x.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(
            weave(&v(&["a", "r1", "r2", "b", "c"]), &v(&["c", "a", "b"])),
            v(&["c", "r1", "r2", "a", "b"])
        );
        // One that came since is still placed.
        assert_eq!(weave(&v(&["a"]), &v(&["a", "new"])), v(&["a", "new"]));
    }
}
