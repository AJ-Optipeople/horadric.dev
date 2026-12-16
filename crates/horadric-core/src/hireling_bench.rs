//! The Hireling's bench: what `horadric hireling bench` makes of the
//! trace of its fixed run (docs/plan/skydive.md, step 0's experiment and
//! step 5's before and after). Each action of the run is one turn of the
//! trace; here it becomes the time spent in each stage, those become
//! medians, and two named runs become a table of what changed.
//!
//! Pure, so the arithmetic every later claim is read off is tested; the
//! run itself, which drives Notepad and Calc, is in the binary.

use serde::{Deserialize, Serialize};

use crate::hireling_trace::Turn;

/// One action of a run and where its time went.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Action {
    /// `click` or `type`.
    pub kind: String,
    pub ok: bool,
    /// What the engine answered, so two runs can be held against each
    /// other for whether the faster one still saw the same.
    pub said: String,
    /// From the turn's first mark to its last, in microseconds.
    pub total: u64,
    /// Each stage's share of `total`, in first seen order: every gap is
    /// put on the stage that ends it, so these add up to `total`.
    pub stages: Vec<(String, u64)>,
}

/// A whole run, kept under its name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Run {
    pub name: String,
    /// Microseconds since 1970, when it began.
    pub at: u64,
    pub actions: Vec<Action>,
}

/// The action that `turn` traced.
pub fn action(kind: &str, ok: bool, said: &str, turn: &Turn) -> Action {
    let mut stages: Vec<(String, u64)> = Vec::new();
    let mut last = turn.marks.first().map_or(0, |m| m.at);
    for m in &turn.marks {
        let gap = m.at.saturating_sub(last);
        last = m.at;
        match stages.iter_mut().find(|(s, _)| *s == m.stage) {
            Some(e) => e.1 += gap,
            None => stages.push((m.stage.clone(), gap)),
        }
    }
    Action {
        kind: kind.to_string(),
        ok,
        said: said.to_string(),
        total: turn.span(),
        stages,
    }
}

/// The middle value, the mean of the two middle ones for an even count.
pub fn median(values: &[u64]) -> Option<u64> {
    let mut v = values.to_vec();
    v.sort_unstable();
    let n = v.len();
    match n {
        0 => None,
        _ if n % 2 == 1 => Some(v[n / 2]),
        _ => Some((v[n / 2 - 1] + v[n / 2]) / 2),
    }
}

/// Per stage, its median over `actions` (an action that never reached
/// it counts as 0 there, so a stage seen once does not look typical) and
/// its share of all their time, in percent. Then the median total.
pub struct Summary {
    pub stages: Vec<(String, u64, f64)>,
    pub total: Option<u64>,
    pub count: usize,
    pub failed: usize,
}

pub fn summary(actions: &[&Action]) -> Summary {
    let mut names: Vec<&str> = Vec::new();
    for a in actions {
        for (s, _) in &a.stages {
            if !names.contains(&s.as_str()) {
                names.push(s);
            }
        }
    }
    let whole: u64 = actions.iter().map(|a| a.total).sum();
    let spent = |a: &Action, s: &str| a.stages.iter().find(|(n, _)| n == s).map_or(0, |e| e.1);
    let stages = names
        .iter()
        .map(|s| {
            let each: Vec<u64> = actions.iter().map(|a| spent(a, s)).collect();
            let share = if whole == 0 {
                0.0
            } else {
                each.iter().sum::<u64>() as f64 * 100.0 / whole as f64
            };
            (s.to_string(), median(&each).unwrap_or(0), share)
        })
        .collect();
    let totals: Vec<u64> = actions.iter().map(|a| a.total).collect();
    Summary {
        stages,
        total: median(&totals),
        count: actions.len(),
        failed: actions.iter().filter(|a| !a.ok).count(),
    }
}

/// The kinds a run is told in: each kind of action, then all of them.
fn kinds(runs: &[&Run]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for r in runs {
        for a in &r.actions {
            if !out.contains(&a.kind) {
                out.push(a.kind.clone());
            }
        }
    }
    out.push("all".into());
    out
}

fn of_kind<'a>(run: &'a Run, kind: &str) -> Vec<&'a Action> {
    run.actions
        .iter()
        .filter(|a| kind == "all" || a.kind == kind)
        .collect()
}

/// Microseconds as milliseconds with one decimal.
fn ms(us: u64) -> String {
    format!("{}.{}", us / 1000, (us % 1000) / 100)
}

/// A run as tables: per kind of action, each stage's median and share,
/// then the median time an action took from the call to its result.
pub fn report(run: &Run) -> String {
    let mut out = format!("bench {:?}, {} actions\n", run.name, run.actions.len());
    for kind in kinds(&[run]) {
        let s = summary(&of_kind(run, &kind));
        out.push_str(&format!(
            "\n{kind}: {} actions, {} failed\nstage                   median ms   share\n",
            s.count, s.failed
        ));
        for (stage, med, share) in &s.stages {
            out.push_str(&format!("{stage:<22} {:>10} {share:>6.1}%\n", ms(*med)));
        }
        let total = s.total.map_or("-".into(), ms);
        out.push_str(&format!("{:<22} {total:>10}\n", "per action"));
    }
    out
}

/// Two runs side by side, `a` before and `b` after: each stage's median
/// in both and the change, per kind of action, then how many actions
/// said the same in both (step 5 asks that a faster click still reports
/// every dialog it opened).
pub fn compare(a: &Run, b: &Run) -> String {
    let mut out = format!("{:?} against {:?}\n", a.name, b.name);
    let change = |x: Option<u64>, y: Option<u64>| match (x, y) {
        (Some(x), Some(y)) => {
            let d = y as i64 - x as i64;
            let sign = if d < 0 { "-" } else { "+" };
            let pct = if x == 0 {
                String::new()
            } else {
                format!(" {:+.0}%", d as f64 * 100.0 / x as f64)
            };
            format!("{sign}{}{pct}", ms(d.unsigned_abs()))
        }
        _ => "-".into(),
    };
    let shown = |v: Option<u64>| v.map_or("-".into(), ms);
    for kind in kinds(&[a, b]) {
        let (sa, sb) = (summary(&of_kind(a, &kind)), summary(&of_kind(b, &kind)));
        out.push_str(&format!(
            "\n{kind}: {} and {} actions, {} and {} failed\n\
             stage                     before      after   change\n",
            sa.count, sb.count, sa.failed, sb.failed
        ));
        let mut names: Vec<&str> = sa.stages.iter().map(|s| s.0.as_str()).collect();
        for s in &sb.stages {
            if !names.contains(&s.0.as_str()) {
                names.push(&s.0);
            }
        }
        let med = |s: &Summary, n: &str| s.stages.iter().find(|e| e.0 == n).map(|e| e.1);
        for n in names {
            let (x, y) = (med(&sa, n), med(&sb, n));
            out.push_str(&format!(
                "{n:<22} {:>10} {:>10}   {}\n",
                shown(x),
                shown(y),
                change(x, y)
            ));
        }
        out.push_str(&format!(
            "{:<22} {:>10} {:>10}   {}\n",
            "per action",
            shown(sa.total),
            shown(sb.total),
            change(sa.total, sb.total)
        ));
    }
    let pairs = a.actions.iter().zip(&b.actions);
    let same = pairs.clone().filter(|(x, y)| x.said == y.said).count();
    out.push_str(&format!(
        "\nsaid the same: {same} of {} actions\n",
        pairs.count()
    ));
    out
}

/// One step of the fixed run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// Click Calc's button with this automation id, which is the same in
    /// every language Windows speaks.
    Click(String),
    /// Type this into Notepad's document.
    Type(String),
}

/// The fixed run the plan names: 20 clicks in Calc and 10 typings in
/// Notepad, two clicks then a typing, so every third action brings the
/// other program forward as a real session's work does. The sum keeps
/// Calc's display changing, so a click that did nothing shows. The words
/// are plain, so no typing is asked as risky.
pub fn script() -> Vec<Step> {
    const WORDS: [&str; 10] = [
        "alpha ", "bravo ", "charlie ", "delta ", "echo ", "foxtrot ", "golf ", "hotel ", "india ",
        "juliett ",
    ];
    let mut out = Vec::new();
    for (i, word) in WORDS.iter().enumerate() {
        out.push(Step::Click(format!("num{}Button", (i + 1) % 10)));
        let op = if i == WORDS.len() - 1 {
            "equalButton"
        } else {
            "plusButton"
        };
        out.push(Step::Click(op.into()));
        out.push(Step::Type(word.to_string()));
    }
    out
}

/// What to type into, read off a snapshot's text (`takeover::node_line`):
/// the first document or edit field, by its automation id when it has
/// one, since a name changes with the language, else by its name.
pub fn field_in(tree: &str) -> Option<String> {
    tree.lines().find_map(|l| {
        let rest = l.trim_start().strip_prefix("- ")?;
        let (control, rest) = rest.split_once(' ')?;
        if !matches!(control, "Document" | "Edit") {
            return None;
        }
        // The id comes after the value, which could hold " id=" itself.
        if let Some(i) = rest.rfind(" id=") {
            let id: String = rest[i + 4..].chars().take_while(|c| *c != ' ').collect();
            if !id.is_empty() {
                return Some(id);
            }
        }
        let quoted = rest.strip_prefix('"')?;
        let end = quoted.find('"')?;
        Some(quoted[..end].to_string()).filter(|n| !n.is_empty())
    })
}

/// Whether `name` may name a kept run: it becomes a file name.
pub fn fit_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 40
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hireling_trace::Mark;

    fn turn(gaps: &[(&str, u64)]) -> Turn {
        let mut at = 1_000;
        let marks = gaps
            .iter()
            .map(|(stage, gap)| {
                at += gap;
                Mark {
                    at,
                    turn: "t".into(),
                    proc: "mcp".into(),
                    stage: stage.to_string(),
                    n: None,
                    note: String::new(),
                }
            })
            .collect();
        Turn {
            id: "t".into(),
            marks,
        }
    }

    #[test]
    fn hireling_bench_medians_add_a_stage_seen_twice_and_count_a_missing_one_as_none() {
        assert_eq!(median(&[]), None);
        assert_eq!(median(&[5, 1, 3]), Some(3));
        assert_eq!(median(&[4, 1, 3, 2]), Some(2));

        let a = action(
            "click",
            true,
            "Clicked",
            &turn(&[
                ("mcp.call", 0),
                ("app.ask", 100),
                ("app.answer", 2_000),
                ("app.ask", 50),
                ("app.answer", 30),
                ("mcp.result", 20),
            ]),
        );
        assert_eq!(a.total, 2_200);
        assert_eq!(
            a.stages,
            [
                ("mcp.call".to_string(), 0),
                ("app.ask".to_string(), 150),
                ("app.answer".to_string(), 2_030),
                ("mcp.result".to_string(), 20)
            ]
        );
        let b = action(
            "click",
            false,
            "no",
            &turn(&[("mcp.call", 0), ("mcp.result", 600)]),
        );
        let c = action(
            "type",
            true,
            "Typed",
            &turn(&[("mcp.call", 0), ("input.sent", 400), ("mcp.result", 100)]),
        );
        let s = summary(&[&a, &b, &c]);
        assert_eq!((s.count, s.failed, s.total), (3, 1, Some(600)));
        let answer = s.stages.iter().find(|e| e.0 == "app.answer").unwrap();
        // Reached by one action of three: its median is none of the time.
        assert_eq!(answer.1, 0);
        assert!((answer.2 - 2_030.0 * 100.0 / 3_300.0).abs() < 1e-9);
        let shares: f64 = s.stages.iter().map(|e| e.2).sum();
        assert!((shares - 100.0).abs() < 1e-9);
    }

    #[test]
    fn hireling_bench_compares_two_runs_by_kind_and_by_what_they_said() {
        let click = |total: u64, said: &str| Action {
            kind: "click".into(),
            ok: true,
            said: said.into(),
            total,
            stages: vec![
                ("settled".into(), total / 2),
                ("mcp.result".into(), total / 2),
            ],
        };
        let before = Run {
            name: "before".into(),
            at: 0,
            actions: vec![click(3_000_000, "a"), click(3_000_000, "b")],
        };
        let mut after = before.clone();
        after.name = "after".into();
        after.actions = vec![click(400_000, "a"), click(400_000, "c")];
        let shown = compare(&before, &after);
        assert!(shown.contains("\"before\" against \"after\""));
        assert!(shown.contains("per action                 3000.0      400.0   -2600.0 -87%"));
        assert!(shown.contains("settled                    1500.0      200.0   -1300.0 -87%"));
        assert!(shown.contains("said the same: 1 of 2 actions"));
        assert!(report(&before).contains("click: 2 actions, 0 failed"));

        let kept = serde_json::to_string(&before).unwrap();
        assert_eq!(serde_json::from_str::<Run>(&kept).unwrap(), before);
        let steps = script();
        let clicks = steps.iter().filter(|s| matches!(s, Step::Click(_))).count();
        assert_eq!((clicks, steps.len() - clicks), (20, 10));
        assert_eq!(steps[18], Step::Click("num7Button".into()));
        assert_eq!(steps[28], Step::Click("equalButton".into()));

        let tree = "Window \"Untitled - Notepad\" id=5, notepad.exe\n\
                    - MenuItem \"Edit\" id=Edit [ref=e1]\n\
                    \x20 - Document \"Text editor\" value=\"x id=no\" id=RichEditBox at 0,0 9x9 [ref=e2]";
        assert_eq!(field_in(tree).as_deref(), Some("RichEditBox"));
        assert_eq!(
            field_in("- Edit \"Text Editor\" [ref=e0]").as_deref(),
            Some("Text Editor")
        );
        assert_eq!(field_in("- Button \"OK\" [ref=e0]"), None);

        assert!(fit_name("before-5"));
        assert!(!fit_name("../x"));
        assert!(!fit_name(""));
    }
}
