//! What the later experiments of docs/plan/skydive.md count in a traced
//! turn, beside the gaps `hireling_trace::table` shows: model calls (step
//! 7), snapshot calls and the bytes of what changed (step 8), reflex hits
//! (step 10), and the times from the end of speech to the final text, the
//! first token, the first audio and the first action (steps 1, 9, 10, 11).
//!
//! It reads stages by name, and a stage nobody marks yet counts as none,
//! so the columns fill in as the steps that mark them are built:
//!
//! - `model.start`: one model call.
//! - `mcp.call` with a note ending in `snapshot`: one snapshot call.
//! - `input.sent`: one action reached the program, whoever sent it (a
//!   tool, a step of `takeover_do`, a reflex).
//! - `reflex.match`: one command a reflex took. A sentence a reflex looked
//!   at and gave back to the talker is `reflex.miss`, not counted.
//! - `ride.end` (after an action) and `ride.front.end` (with a sentence):
//!   their `n` is bytes of the screen told to the model, as is the `n` of
//!   any stage holding `diff` and of `changes.told`. A read that failed
//!   has no `n` and adds nothing.
//! - `chord.up` or `speech.end`, `text.final`, `model.first_token`,
//!   `voice.first_audio`: the times, each the first after the end of
//!   speech, which is the chord let go, or the pause that ended a
//!   sentence the orb's open microphone heard.

use crate::hireling_bench::median;
use crate::hireling_trace::Turn;

/// One turn counted.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Tally {
    pub models: u64,
    pub snapshots: u64,
    pub actions: u64,
    pub reflexes: u64,
    pub diff_bytes: u64,
    /// From the end of speech, in microseconds.
    pub to_text: Option<u64>,
    pub to_token: Option<u64>,
    pub to_audio: Option<u64>,
    pub to_action: Option<u64>,
}

/// Whether stage `s` says how many bytes of the screen the model was told.
fn told_screen(s: &str) -> bool {
    matches!(s, "ride.end" | "ride.front.end" | "changes.told") || s.contains("diff")
}

pub fn tally(turn: &Turn) -> Tally {
    let mut t = Tally::default();
    let up = (turn.marks.iter())
        .find(|m| m.stage == "chord.up" || m.stage == "speech.end")
        .map(|m| m.at);
    let after = |stage: &str| {
        let up = up?;
        turn.marks
            .iter()
            .find(|m| m.stage == stage && m.at >= up)
            .map(|m| m.at - up)
    };
    for m in &turn.marks {
        match m.stage.as_str() {
            "model.start" => t.models += 1,
            "mcp.call" if m.note.ends_with("snapshot") => t.snapshots += 1,
            "input.sent" => t.actions += 1,
            "reflex.match" => t.reflexes += 1,
            s if told_screen(s) => t.diff_bytes += m.n.unwrap_or(0),
            _ => {}
        }
    }
    t.to_text = after("text.final");
    t.to_token = after("model.first_token");
    t.to_audio = after("voice.first_audio");
    t.to_action = after("input.sent");
    t
}

fn secs(us: Option<u64>) -> String {
    us.map_or("-".into(), |us| {
        format!("{}.{:03}", us / 1_000_000, (us % 1_000_000) / 1000)
    })
}

/// The turns counted, one line each, then the median of every column
/// over the turns that have it.
pub fn table(turns: &[Turn]) -> String {
    if turns.is_empty() {
        return String::new();
    }
    let all: Vec<Tally> = turns.iter().map(tally).collect();
    let mut out = String::from(
        "counted, times from chord up in s\n\
         turn                    models  snaps  acts  reflex  diff B   text  token  audio    act\n",
    );
    let row = |name: &str, nums: [String; 5], times: [Option<u64>; 4]| {
        let [m, s, a, r, d] = nums;
        let [x, y, z, w] = times.map(secs);
        format!("{name:<22} {m:>7} {s:>6} {a:>5} {r:>7} {d:>7} {x:>6} {y:>6} {z:>6} {w:>6}\n")
    };
    for (turn, t) in turns.iter().zip(&all) {
        let id: String = turn.id.chars().take(22).collect();
        let nums =
            [t.models, t.snapshots, t.actions, t.reflexes, t.diff_bytes].map(|n| n.to_string());
        out.push_str(&row(
            &id,
            nums,
            [t.to_text, t.to_token, t.to_audio, t.to_action],
        ));
    }
    let med = |f: fn(&Tally) -> Option<u64>| {
        let v: Vec<u64> = all.iter().filter_map(f).collect();
        median(&v)
    };
    let count = |f: fn(&Tally) -> u64| {
        let v: Vec<u64> = all.iter().map(f).collect();
        median(&v).unwrap_or(0).to_string()
    };
    let nums = [
        count(|t| t.models),
        count(|t| t.snapshots),
        count(|t| t.actions),
        count(|t| t.reflexes),
        count(|t| t.diff_bytes),
    ];
    let times = [
        med(|t| t.to_text),
        med(|t| t.to_token),
        med(|t| t.to_audio),
        med(|t| t.to_action),
    ];
    out.push_str(&row("median", nums, times));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hireling_trace::Mark;

    fn mark(at: u64, stage: &str, n: Option<u64>, note: &str) -> Mark {
        Mark {
            at,
            turn: "t".into(),
            proc: "app".into(),
            stage: stage.into(),
            n,
            note: note.into(),
        }
    }

    #[test]
    fn hireling_tally_counts_what_later_steps_mark_and_times_from_chord_up() {
        let turn = Turn {
            id: "t".into(),
            marks: vec![
                mark(0, "chord.down", None, ""),
                // Before the chord is up: not the action the speech asked for.
                mark(100, "input.sent", None, "click"),
                mark(1_000_000, "chord.up", None, ""),
                mark(1_200_000, "text.final", None, ""),
                mark(1_300_000, "reflex.match", None, ""),
                mark(1_500_000, "model.start", None, ""),
                mark(2_500_000, "model.first_token", None, "text_delta"),
                mark(2_700_000, "voice.first_audio", None, ""),
                mark(
                    3_000_000,
                    "mcp.call",
                    None,
                    "mcp__horadric__takeover_snapshot",
                ),
                mark(3_100_000, "mcp.call", None, "mcp__horadric__takeover_click"),
                mark(3_200_000, "changes.told", Some(300), ""),
                mark(3_300_000, "model.diff", Some(40), ""),
                mark(3_310_000, "ride.end", Some(500), "bytes"),
                mark(3_320_000, "ride.end", None, "not read"),
                mark(3_330_000, "ride.front.end", Some(60), "bytes"),
                mark(3_340_000, "reflex.miss", None, "not granted"),
                mark(3_400_000, "input.sent", None, "click"),
                mark(3_500_000, "model.start", None, ""),
            ],
        };
        let t = tally(&turn);
        assert_eq!(
            t,
            Tally {
                models: 2,
                snapshots: 1,
                actions: 2,
                reflexes: 1,
                diff_bytes: 900,
                to_text: Some(200_000),
                to_token: Some(1_500_000),
                to_audio: Some(1_700_000),
                to_action: Some(2_400_000),
            }
        );
        // A turn with no chord, as the bench's are, has counts but no times.
        let bare = Turn {
            id: "b".into(),
            marks: vec![mark(5, "input.sent", None, "")],
        };
        assert_eq!(tally(&bare).to_action, None);
        // The open microphone's sentence is timed from its pause.
        let open = Turn {
            id: "o".into(),
            marks: vec![
                mark(1_000_000, "speech.end", Some(16_000), "open"),
                mark(1_400_000, "text.final", None, ""),
            ],
        };
        assert_eq!(tally(&open).to_text, Some(400_000));
        let shown = table(&[turn, bare]);
        assert!(shown.contains("median"));
        assert!(shown.lines().nth(2).unwrap().contains("1.500"));
    }
}
