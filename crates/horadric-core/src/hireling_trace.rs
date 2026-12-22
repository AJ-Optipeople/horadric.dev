//! The Hireling's trace: a timestamp for every stage of a spoken or typed
//! command, from the chord to the click, so the speed work in
//! docs/plan/skydive.md is measured, not estimated (its step 0).
//!
//! The stages are in three processes (the app, the session's host and
//! `horadric mcp`), so each writes its own lines to one shared file,
//! `hireling-trace.jsonl` in the state folder, and they are joined
//! afterwards by the turn they carry. The clock is the wall clock with
//! microseconds: `SystemTime::now` is `GetSystemTimePreciseAsFileTime` on
//! Windows, which lines up across processes where a per process counter
//! does not.
//!
//! The lines name tools and stages, never a window's title or what was
//! typed, and are kept a day ([`KEEP`]).

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};

/// The trace's file in the state folder.
pub const FILE: &str = "hireling-trace.jsonl";

/// The turn a session's processes mark with. Set by the app on a session
/// it traces, and inherited by its host, claude and `horadric mcp`.
pub const TURN_ENV: &str = "HORADRIC_TURN";

/// The file to write to, set by the app beside [`TURN_ENV`], so a process
/// whose state folder could differ (a dev instance's) still writes the
/// app's.
pub const FILE_ENV: &str = "HORADRIC_TRACE";

/// How long a line is kept, in microseconds: a day, as the trail is.
pub const KEEP: u64 = 24 * 3600 * 1_000_000;

/// One stage reached.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mark {
    /// Microseconds since 1970.
    pub at: u64,
    pub turn: String,
    /// Which process: `app`, `host` or `mcp`.
    pub proc: String,
    pub stage: String,
    /// A size, in bytes unless the note says otherwise.
    pub n: Option<u64>,
    /// A tool's name, an op, a count of elements. Never a window's title.
    pub note: String,
}

/// One line of the file.
pub fn line(m: &Mark) -> String {
    let mut v = json!({ "t": m.at, "turn": m.turn, "proc": m.proc, "stage": m.stage });
    if let Some(n) = m.n {
        v["n"] = json!(n);
    }
    if !m.note.is_empty() {
        v["note"] = json!(m.note);
    }
    v.to_string()
}

/// A line read back, None for one that is not a mark.
pub fn parse(line: &str) -> Option<Mark> {
    let v: Value = serde_json::from_str(line.trim()).ok()?;
    Some(Mark {
        at: v["t"].as_u64()?,
        turn: v["turn"].as_str()?.to_string(),
        proc: v["proc"].as_str().unwrap_or_default().to_string(),
        stage: v["stage"].as_str()?.to_string(),
        n: v["n"].as_u64(),
        note: v["note"].as_str().unwrap_or_default().to_string(),
    })
}

/// One turn's marks, oldest first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Turn {
    pub id: String,
    pub marks: Vec<Mark>,
}

impl Turn {
    /// From its first mark to its last, in microseconds.
    pub fn span(&self) -> u64 {
        match (self.marks.first(), self.marks.last()) {
            (Some(a), Some(b)) => b.at.saturating_sub(a.at),
            _ => 0,
        }
    }
}

/// The marks of `text` joined into turns, each in time order, the turns
/// by their first mark, the last `most` of them.
pub fn turns(text: &str, most: usize) -> Vec<Turn> {
    let mut all: Vec<Turn> = Vec::new();
    for m in text.lines().filter_map(parse) {
        match all.iter_mut().find(|t| t.id == m.turn) {
            Some(t) => t.marks.push(m),
            None => all.push(Turn {
                id: m.turn.clone(),
                marks: vec![m],
            }),
        }
    }
    for t in &mut all {
        // Stable: two marks in the same microsecond keep the order written.
        t.marks.sort_by_key(|m| m.at);
    }
    all.sort_by_key(|t| t.marks.first().map_or(0, |m| m.at));
    let skip = all.len().saturating_sub(most);
    all.split_off(skip)
}

fn secs(us: u64) -> String {
    format!("{}.{:03}", us / 1_000_000, (us % 1_000_000) / 1000)
}

/// The time of day of `us`, in UTC, as `10:31:02`.
fn clock(us: u64) -> String {
    let s = (us / 1_000_000) % 86_400;
    format!("{:02}:{:02}:{:02}", s / 3600, (s / 60) % 60, s % 60)
}

/// The turns as tables of gaps, then where the time went over all of
/// them: each gap is put on the stage that ends it.
pub fn table(turns: &[Turn]) -> String {
    if turns.is_empty() {
        return "No turns traced yet.\n".to_string();
    }
    let mut out = String::new();
    // Stage, total of the gaps that end in it, how many, in first seen order.
    let mut spent: Vec<(String, u64, u64)> = Vec::new();
    let mut whole = 0u64;
    for t in turns {
        let Some(first) = t.marks.first() else {
            continue;
        };
        out.push_str(&format!(
            "turn {}  {} UTC  {} marks  {} s\n",
            t.id,
            clock(first.at),
            t.marks.len(),
            secs(t.span())
        ));
        out.push_str("        at       gap  proc  stage                     n  note\n");
        let mut last = first.at;
        for m in &t.marks {
            let gap = m.at.saturating_sub(last);
            last = m.at;
            let n = m.n.map(|n| n.to_string()).unwrap_or_default();
            out.push_str(&format!(
                "{:>10} {:>9}  {:<4}  {:<20} {:>6}  {}\n",
                secs(m.at - first.at),
                secs(gap),
                m.proc,
                m.stage,
                n,
                m.note
            ));
            match spent.iter_mut().find(|(s, _, _)| *s == m.stage) {
                Some(e) => {
                    e.1 += gap;
                    e.2 += 1;
                }
                None => spent.push((m.stage.clone(), gap, 1)),
            }
        }
        whole += t.span();
        out.push('\n');
    }
    out.push_str(&format!(
        "where the time went, {} turns, {} s in all\n",
        turns.len(),
        secs(whole)
    ));
    out.push_str("stage                    times     total   share\n");
    spent.sort_by_key(|e| std::cmp::Reverse(e.1));
    for (stage, total, times) in spent {
        let share = if whole == 0 {
            0.0
        } else {
            total as f64 * 100.0 / whole as f64
        };
        out.push_str(&format!(
            "{stage:<22} {times:>7} {:>9} {share:>6.1}%\n",
            secs(total)
        ));
    }
    let ahead = Ahead::of(turns);
    if ahead.sent > 0 {
        out.push_str(&format!(
            "thinking ahead: {} sent, {} confirmed, {} wasted\n",
            ahead.sent, ahead.confirmed, ahead.wasted
        ));
    }
    out
}

/// The stage marked when a sentence goes to the talker before its pause
/// is over (see [`crate::hireling_ahead`]), `n` the words' length.
pub const AHEAD_SENT: &str = "ahead.sent";

/// The talker's first word or tool of such a turn, kept unseen: `n` the
/// ms since it went, which is the round trip the pause covered.
pub const AHEAD_FIRST: &str = "ahead.first";

/// The pause ended on the same words and the turn went live: `n` the ms
/// it had run by then, which is what thinking ahead saved.
pub const AHEAD_CONFIRMED: &str = "ahead.confirmed";

/// The human went on and the turn was cut: `n` the ms it ran for nothing,
/// the note why and how many were cut this run.
pub const AHEAD_WASTED: &str = "ahead.wasted";

/// The prompt's hook was answered: `n` the ms it was held for what the
/// memory recalls, the note what came of it. `claude` starts on the model
/// only then, so this is most of what lies before `claude.init`.
pub const RECALL: &str = "prompt.recall";

/// Where a heard sentence came from ([`crate::hireling_said`]): the note
/// is the verdict, the output device's kind and whether the Hireling's
/// voice sounded, `n` the percent of its speech the PC sounded under.
pub const SAID: &str = "said";

/// The human spoke while the Hireling's voice did, and the voice was cut:
/// `n` the ms of speech heard by then.
pub const BARGE: &str = "barge.in";

/// The open microphone's echo canceller, which lets the human cut the
/// voice through speakers: the note says which of Windows' cancellers it
/// opened on, or why there is none and the microphone is deaf while the
/// voice speaks there. Marked as the microphone opens and when the
/// canceller fails, in a turn of its own.
pub const ECHO: &str = "echo";

/// How the turns sent ahead of their pause ended, over `turns`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Ahead {
    pub sent: u64,
    pub confirmed: u64,
    /// Turns of the talker that were cut: tokens and a stop for nothing.
    pub wasted: u64,
}

impl Ahead {
    pub fn of(turns: &[Turn]) -> Ahead {
        let count = |stage: &str| {
            (turns.iter().flat_map(|t| &t.marks))
                .filter(|m| m.stage == stage)
                .count() as u64
        };
        Ahead {
            sent: count(AHEAD_SENT),
            confirmed: count(AHEAD_CONFIRMED),
            wasted: count(AHEAD_WASTED),
        }
    }
}

/// The lines of `text` no older than [`KEEP`] before `now`, None when
/// none is too old, so the file is written again only when it must be.
pub fn kept(text: &str, now: u64) -> Option<String> {
    let cutoff = now.saturating_sub(KEEP);
    let young = |l: &&str| parse(l).is_some_and(|m| m.at >= cutoff);
    if text
        .lines()
        .filter(|l| !l.trim().is_empty())
        .all(|l| young(&l))
    {
        return None;
    }
    let mut out: String = text.lines().filter(young).collect::<Vec<_>>().join("\n");
    if !out.is_empty() {
        out.push('\n');
    }
    Some(out)
}

/// What a stream-json line from headless claude means for the trace.
/// Holds whether the message being streamed has shown its first token,
/// and its first word of text, which thinking comes before.
#[derive(Debug, Default)]
pub struct Stream {
    streaming: bool,
    first_seen: bool,
    text_seen: bool,
}

/// What a message that starts says of its delay: the model it is from,
/// and how much of its prompt came from the cache and how much was read
/// anew, in tokens. A cold cache is a slow first token.
fn started(message: &Value) -> String {
    let u = &message["usage"];
    let n = |k: &str| u[k].as_u64().unwrap_or(0);
    let anew = n("input_tokens") + n("cache_creation_input_tokens");
    let Some(model) = message["model"].as_str() else {
        return String::new();
    };
    format!(
        "{model}, {} cached, {anew} new",
        n("cache_read_input_tokens")
    )
}

impl Stream {
    /// The stages `v` reaches, with a note each: none for most lines.
    pub fn see(&mut self, v: &Value) -> Vec<(&'static str, String)> {
        let mut out = Vec::new();
        match v["type"].as_str().unwrap_or_default() {
            "system" if v["subtype"] == "init" => {
                let model = v["model"].as_str().unwrap_or_default();
                out.push(("claude.init", model.to_string()));
            }
            "stream_event" => {
                let e = &v["event"];
                match e["type"].as_str().unwrap_or_default() {
                    "message_start" => {
                        self.streaming = true;
                        self.first_seen = false;
                        self.text_seen = false;
                        out.push(("model.start", started(&e["message"])));
                    }
                    "content_block_start" if e["content_block"]["type"] == "tool_use" => {
                        let name = e["content_block"]["name"].as_str().unwrap_or_default();
                        out.push(("model.tool_use", name.to_string()));
                    }
                    "content_block_delta" if self.streaming => {
                        let kind = e["delta"]["type"].as_str().unwrap_or_default();
                        if !self.first_seen {
                            self.first_seen = true;
                            out.push(("model.first_token", kind.to_string()));
                        }
                        if kind == "text_delta" && !self.text_seen {
                            self.text_seen = true;
                            out.push(("model.first_text", String::new()));
                        }
                    }
                    "message_stop" => {
                        self.streaming = false;
                        out.push(("model.stop", String::new()));
                    }
                    _ => {}
                }
            }
            "assistant" => {
                let content = v["message"]["content"].as_array();
                for c in content.into_iter().flatten() {
                    if c["type"] == "tool_use" {
                        let name = c["name"].as_str().unwrap_or_default();
                        out.push(("tool_use.emitted", name.to_string()));
                    }
                }
            }
            "user" => {
                let content = v["message"]["content"].as_array();
                let results = content
                    .into_iter()
                    .flatten()
                    .filter(|c| c["type"] == "tool_result")
                    .count();
                if results > 0 {
                    out.push(("tool_result", String::new()));
                }
            }
            "result" => {
                let sub = v["subtype"].as_str().unwrap_or_default();
                out.push(("turn.end", sub.to_string()));
            }
            _ => {}
        }
        out
    }
}

/// Whether a line sent to claude's stdin is a prompt, not an answer to a
/// question or an interrupt.
pub fn is_prompt(line: &str) -> bool {
    serde_json::from_str::<Value>(line)
        .is_ok_and(|v| v["type"] == "user" && v["message"]["content"].is_string())
}

/// A new turn's id, from the time it began and who began it.
pub fn new_turn(proc: &str, at: u64) -> String {
    format!("{proc}-{at:x}")
}

/// Microseconds since 1970.
pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_micros() as u64)
}

// The writing, the one part with a file: a process opens the trace once
// with `init` and marks after that; before it, or without a state folder,
// a mark does nothing.

struct Out {
    proc: &'static str,
    file: File,
}

static OUT: Mutex<Option<Out>> = Mutex::new(None);

/// The turn this process marks in when it is not told one: the app's
/// dictation, the mcp's tool call.
static CURRENT: Mutex<Option<String>> = Mutex::new(None);

/// Where the trace goes: [`FILE_ENV`] when set, else [`FILE`] in `dir`.
pub fn path(dir: Option<&Path>) -> Option<PathBuf> {
    match std::env::var_os(FILE_ENV).filter(|p| !p.is_empty()) {
        Some(p) => Some(PathBuf::from(p)),
        None => dir.map(|d| d.join(FILE)),
    }
}

/// Opens the trace for process `proc`, dropping lines older than a day
/// first. Errors are swallowed: a trace that cannot be written must never
/// stop the work it measures.
pub fn init(proc: &'static str, dir: Option<&Path>) {
    if let Some(path) = path(dir) {
        init_at(proc, &path);
    }
}

/// [`init`] with the file named outright.
pub fn init_at(proc: &'static str, path: &Path) {
    if let Ok(text) = std::fs::read_to_string(path) {
        if let Some(young) = kept(&text, now()) {
            let _ = std::fs::write(path, young);
        }
    }
    let file = OpenOptions::new().create(true).append(true).open(path);
    if let (Ok(file), Ok(mut out)) = (file, OUT.lock()) {
        *out = Some(Out { proc, file });
    }
}

/// What a rolling turn starts with: the rest is the file that holds the
/// turn now. A session the app keeps warm (the Hireling's talker) has one
/// environment for all its prompts, yet each prompt is a turn of its own,
/// so its processes are given the file and read the turn at each mark.
pub const ROLLING: char = '@';

/// The rolling turn that reads `file`, for [`TURN_ENV`].
pub fn rolling(file: &Path) -> String {
    format!("{ROLLING}{}", file.display())
}

/// Starts turn `turn` in the rolling turn's `file`. Before the prompt
/// goes, so every mark of the prompt's is in it.
pub fn roll(file: &Path, turn: &str) -> std::io::Result<()> {
    std::fs::write(file, turn)
}

/// The turn `turn` stands for now: itself, or for a rolling one what its
/// file holds, empty when it holds nothing.
pub fn resolved(turn: &str) -> std::borrow::Cow<'_, str> {
    match turn.strip_prefix(ROLLING) {
        Some(file) => std::borrow::Cow::Owned(
            std::fs::read_to_string(file)
                .map(|t| t.trim().to_string())
                .unwrap_or_default(),
        ),
        None => std::borrow::Cow::Borrowed(turn),
    }
}

/// Marks `stage` in turn `turn`.
pub fn mark(turn: &str, stage: &str, n: Option<u64>, note: &str) {
    let turn = resolved(turn);
    let turn = turn.as_ref();
    if turn.is_empty() {
        return;
    }
    let at = now();
    let Ok(mut out) = OUT.lock() else { return };
    let Some(o) = out.as_mut() else { return };
    let m = Mark {
        at,
        turn: turn.to_string(),
        proc: o.proc.to_string(),
        stage: stage.to_string(),
        n,
        note: note.to_string(),
    };
    // One write per line, so lines from three processes never interleave.
    let _ = o.file.write_all(format!("{}\n", line(&m)).as_bytes());
}

/// The turn marks go to unless told otherwise, None for none.
pub fn set_current(turn: Option<String>) {
    if let Ok(mut c) = CURRENT.lock() {
        *c = turn;
    }
}

pub fn current() -> Option<String> {
    CURRENT.lock().ok().and_then(|c| c.clone())
}

/// Turn `turn` is over in this process: marks after it, an ordinary
/// dictation's, are no longer counted in it. A newer turn set since
/// stays.
pub fn end_current(turn: &str) {
    if let Ok(mut c) = CURRENT.lock() {
        if c.as_deref() == Some(turn) {
            *c = None;
        }
    }
}

/// Marks `stage` in the current turn, if there is one.
pub fn mark_here(stage: &str, n: Option<u64>, note: &str) {
    if let Some(turn) = current() {
        mark(&turn, stage, n, note);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(at: u64, turn: &str, proc: &str, stage: &str) -> String {
        line(&Mark {
            at,
            turn: turn.into(),
            proc: proc.into(),
            stage: stage.into(),
            n: None,
            note: String::new(),
        })
    }

    #[test]
    fn hireling_trace_counts_the_turns_sent_ahead_and_the_wasted_ones() {
        // One sentence cut once and then confirmed, one confirmed at once.
        let text = [
            m(1_000_000, "a", "app", AHEAD_SENT),
            m(1_400_000, "a", "app", AHEAD_WASTED),
            m(2_000_000, "a", "app", AHEAD_SENT),
            m(2_900_000, "a", "app", AHEAD_FIRST),
            m(3_000_000, "a", "app", AHEAD_CONFIRMED),
            m(9_000_000, "b", "app", AHEAD_SENT),
            m(9_800_000, "b", "app", AHEAD_CONFIRMED),
        ]
        .join("\n");
        let all = turns(&text, 10);
        let ahead = Ahead::of(&all);
        assert_eq!((ahead.sent, ahead.confirmed, ahead.wasted), (3, 2, 1));
        assert!(table(&all).contains("thinking ahead: 3 sent, 2 confirmed, 1 wasted"));
        // No line for a trace with no such turn.
        let plain = turns(&m(1, "c", "app", "chord.down"), 10);
        assert!(!table(&plain).contains("thinking ahead"));
    }

    #[test]
    fn hireling_trace_joins_three_processes_by_turn_and_keeps_a_day() {
        // Written out of order, as three processes do.
        let text = [
            m(1_000_000, "a", "app", "chord.down"),
            m(5_000_000, "b", "app", "chord.down"),
            m(3_500_000, "a", "mcp", "mcp.call"),
            m(2_000_000, "a", "host", "prompt.sent"),
            "not a mark".to_string(),
            m(6_000_000, "b", "host", "prompt.sent"),
        ]
        .join("\n");
        let all = turns(&text, 10);
        assert_eq!(all.len(), 2);
        assert_eq!(all[0].id, "a");
        let stages: Vec<&str> = all[0].marks.iter().map(|m| m.stage.as_str()).collect();
        assert_eq!(stages, ["chord.down", "prompt.sent", "mcp.call"]);
        assert_eq!(all[0].span(), 2_500_000);
        assert_eq!(turns(&text, 1)[0].id, "b");

        let shown = table(&all);
        assert!(shown.contains("turn a"));
        assert!(shown.contains("     1.000     1.000  host  prompt.sent"));
        assert!(shown.contains("where the time went, 2 turns, 3.500 s in all"));

        let mut with_note = parse(&m(7, "c", "mcp", "snapshot.end")).unwrap();
        with_note.n = Some(1234);
        with_note.note = "80 elements".into();
        assert_eq!(parse(&line(&with_note)), Some(with_note));

        let day = KEEP;
        // A line that is no mark goes at the first cleaning.
        let clean = kept(&text, day).unwrap();
        assert_eq!(clean.lines().count(), 5);
        assert_eq!(kept(&clean, day), None);
        let young = kept(&clean, day + 3_000_000).unwrap();
        assert_eq!(young.lines().count(), 3);
        assert!(young.ends_with('\n'));
    }

    #[test]
    fn hireling_trace_reads_the_stages_of_a_stream() {
        let mut s = Stream::default();
        let see = |s: &mut Stream, v: Value| s.see(&v);
        assert_eq!(
            see(
                &mut s,
                json!({"type": "system", "subtype": "init", "model": "m-1"})
            ),
            [("claude.init", "m-1".to_string())]
        );
        let start = json!({"type": "stream_event", "event": {"type": "message_start",
            "message": {"model": "m-1", "usage": {"input_tokens": 4,
                "cache_read_input_tokens": 900, "cache_creation_input_tokens": 50}}}});
        assert_eq!(
            see(&mut s, start.clone()),
            [("model.start", "m-1, 900 cached, 54 new".to_string())]
        );
        let delta = |kind: &str| json!({"type": "stream_event", "event": {"type": "content_block_delta", "delta": {"type": kind}}});
        assert_eq!(
            see(&mut s, delta("thinking_delta")),
            [("model.first_token", "thinking_delta".to_string())]
        );
        assert_eq!(
            see(&mut s, delta("text_delta")),
            [("model.first_text", String::new())]
        );
        // The next message has its own first token and first text.
        see(&mut s, start);
        let delta = delta("text_delta");
        assert_eq!(see(&mut s, delta.clone()).len(), 2);
        assert!(see(&mut s, delta).is_empty());
        let tool = json!({"type": "assistant", "message": {"content": [
            {"type": "text", "text": "ok"},
            {"type": "tool_use", "name": "mcp__horadric__takeover_click"}
        ]}});
        assert_eq!(
            see(&mut s, tool),
            [(
                "tool_use.emitted",
                "mcp__horadric__takeover_click".to_string()
            )]
        );
        let result = json!({"type": "user", "message": {"content": [{"type": "tool_result"}]}});
        assert_eq!(see(&mut s, result)[0].0, "tool_result");
        assert!(is_prompt(
            r#"{"type":"user","message":{"role":"user","content":"hi"}}"#
        ));
        assert!(!is_prompt(r#"{"type":"control_response"}"#));
    }

    #[test]
    fn a_rolling_turn_is_what_its_file_holds_at_each_mark() {
        let dir = std::env::temp_dir().join(format!("horadric-rolling-{}", now()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("turn");
        let turn = rolling(&file);
        assert_eq!(resolved(&turn), "");
        roll(&file, "app-1").unwrap();
        assert_eq!(resolved(&turn), "app-1");
        roll(&file, "app-2").unwrap();
        assert_eq!(resolved(&turn), "app-2");
        assert_eq!(resolved("call-3"), "call-3");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_turn_that_ended_is_no_longer_marked_in_but_a_newer_one_is() {
        set_current(Some("app-1".into()));
        end_current("app-1");
        assert_eq!(current(), None);
        set_current(Some("app-2".into()));
        end_current("app-1");
        assert_eq!(current().as_deref(), Some("app-2"));
        set_current(None);
    }
}
