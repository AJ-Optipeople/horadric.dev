//! What the Folio's view says of a block in words, the same on the
//! desktop and on a phone: a run of tool steps as one line, a step's line
//! in parts, a turn's footer, thinking folded, an ask's title. Kept here,
//! without a window, so the Town Portal sends the very lines the desktop
//! draws rather than a second copy of the rules in JavaScript.

use std::path::Path;

use super::{Ending, ResultKind, Step, StepState};

/// How a run of tool steps stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunState {
    Running,
    /// Its turn ended with a step still running.
    Stopped,
    /// Every step done, this many of them failed.
    Done(usize),
}

pub fn run_state(steps: &[Step]) -> RunState {
    let any = |state| steps.iter().any(|s| s.state == state);
    if any(StepState::Running) {
        return RunState::Running;
    }
    if any(StepState::Stopped) {
        return RunState::Stopped;
    }
    let failed = steps.iter().filter(|s| s.state == StepState::Failed);
    RunState::Done(failed.count())
}

/// What kind of work a tool does, for counting a run's steps together.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Kind {
    Read,
    Ran,
    Edited,
    Searched,
    WebSearched,
    Fetched,
    Agent,
    Plan,
    Other(String),
}

fn kind(tool: &str) -> Kind {
    match tool {
        "Read" | "NotebookRead" => Kind::Read,
        "Bash" | "PowerShell" | "BashOutput" | "KillShell" => Kind::Ran,
        "Edit" | "MultiEdit" | "Write" | "NotebookEdit" => Kind::Edited,
        "Grep" | "Glob" | "LS" | "ToolSearch" => Kind::Searched,
        "WebFetch" => Kind::Fetched,
        "WebSearch" => Kind::WebSearched,
        "Task" | "Agent" => Kind::Agent,
        "TodoWrite" => Kind::Plan,
        // An MCP tool reads better by its own last part.
        t => Kind::Other(t.rsplit("__").next().unwrap_or(t).to_string()),
    }
}

fn plural(n: usize, one: &str, many: &str) -> String {
    if n == 1 {
        format!("1 {one}")
    } else {
        format!("{n} {many}")
    }
}

fn times(n: usize) -> &'static str {
    match n {
        1 => "once",
        2 => "twice",
        _ => "",
    }
}

/// The file a step was about, by its name alone, when its summary is a path.
fn file_name(summary: &str) -> Option<String> {
    let s = summary.trim();
    if s.is_empty() || s.contains(' ') {
        return None;
    }
    Some(Path::new(s).file_name()?.to_string_lossy().into_owned())
}

/// A run of tool steps as one line, kinds in the order they first came:
/// "Read 3 files · Ran 1 command · Edited pane.rs".
pub fn run_summary(steps: &[Step]) -> String {
    let mut kinds: Vec<(Kind, Vec<&Step>)> = Vec::new();
    for s in steps {
        let k = kind(&s.tool);
        match kinds.iter_mut().find(|(seen, _)| *seen == k) {
            Some((_, list)) => list.push(s),
            None => kinds.push((k, vec![s])),
        }
    }
    let parts: Vec<String> = kinds
        .iter()
        .map(|(k, list)| {
            let n = list.len();
            let one = (n == 1).then(|| file_name(&list[0].summary)).flatten();
            match k {
                Kind::Read => match one {
                    Some(f) => format!("Read {f}"),
                    None => format!("Read {}", plural(n, "file", "files")),
                },
                Kind::Ran => format!("Ran {}", plural(n, "command", "commands")),
                Kind::Edited => match one {
                    Some(f) => format!("Edited {f}"),
                    None => format!("Edited {}", plural(n, "file", "files")),
                },
                Kind::Searched => match times(n) {
                    "" => format!("Searched {n} times"),
                    t => format!("Searched {t}"),
                },
                Kind::WebSearched => match times(n) {
                    "" => format!("Searched the web {n} times"),
                    _ if n == 1 => "Searched the web".to_string(),
                    t => format!("Searched the web {t}"),
                },
                Kind::Fetched => format!("Fetched {}", plural(n, "page", "pages")),
                Kind::Agent => format!("Ran {}", plural(n, "agent", "agents")),
                Kind::Plan => "Updated the plan".to_string(),
                Kind::Other(name) => match times(n) {
                    "" => format!("Used {name} {n} times"),
                    _ if n == 1 => format!("Used {name}"),
                    t => format!("Used {name} {t}"),
                },
            }
        })
        .collect();
    parts.join(" \u{b7} ")
}

/// How a mark on a step's line reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    /// Something went wrong: a nonzero exit.
    Error,
    /// A plain state: stopped, in the background.
    Quiet,
}

/// One step's line, in parts: a small tag before it (an MCP server), the
/// words, a faint note at the right (a count, a duration) and the marks
/// beside it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StepLine {
    pub tag: Option<String>,
    pub label: String,
    pub meta: String,
    pub pills: Vec<(String, Tone)>,
}

/// What a step's line says, from its result once it came and from its
/// input before.
pub fn step_line(step: &Step) -> StepLine {
    let mut line = StepLine {
        label: if step.summary.is_empty() {
            step.tool.clone()
        } else {
            format!("{}  {}", step.tool, step.summary)
        },
        ..StepLine::default()
    };
    let kind = step.result.as_ref().map(|r| &r.kind);
    match step.tool.as_str() {
        "Read" => {
            if let Some(ResultKind::Read(r)) = kind {
                let name = file_name(&r.path).unwrap_or_else(|| r.path.clone());
                line.label = format!("Read {name}, {}", r.range_label());
            } else if let Some(name) = file_name(&step.summary) {
                line.label = format!("Read {name}");
            }
        }
        "Grep" => {
            if let Some(ResultKind::Grep(g)) = kind {
                line.meta = grep_count(g.matches, g.files.len(), &g.mode);
            }
        }
        "Glob" => {
            if let Some(ResultKind::Glob(g)) = kind {
                line.meta = match g.total.max(g.files.len()) {
                    0 => "No files".to_string(),
                    n => plural(n, "file", "files"),
                };
            }
        }
        "Bash" | "PowerShell" => {
            let said = step.input["description"]
                .as_str()
                .unwrap_or_default()
                .trim();
            if !said.is_empty() {
                line.label = said.to_string();
            }
            if let Some(ResultKind::Shell(r)) = kind {
                if r.interrupted {
                    line.pills.push(("interrupted".into(), Tone::Quiet));
                } else if let Some(ms) = r.timed_out_ms {
                    let say = format!("background after {}", duration(ms));
                    line.pills.push((say, Tone::Quiet));
                } else if r.background.is_some() {
                    line.pills.push(("in background".into(), Tone::Quiet));
                }
                if let Some(code) = r.exit_code.filter(|&c| c != 0) {
                    line.pills.push((format!("exit {code}"), Tone::Error));
                }
            }
            if let (Some(a), Some(b)) = (step.began, step.ended) {
                // A moment is not worth a word.
                if b >= a + 1000 {
                    line.meta = duration(b - a);
                }
            }
        }
        "WebSearch" => {
            let query = step.input["query"].as_str().unwrap_or(&step.summary);
            line.label = format!("Searched the web  {}", query.trim());
            if let Some(ResultKind::WebSearch(w)) = kind {
                line.meta = match w.links.len() {
                    0 => "No results".to_string(),
                    n => plural(n, "result", "results"),
                };
            }
        }
        "WebFetch" => {
            if let Some(url) = step.input["url"].as_str() {
                line.label = format!("Fetched {}", domain(url));
            }
        }
        t => {
            if let Some((server, tool)) = mcp_parts(t) {
                line.tag = Some(server.to_string());
                line.label = if step.summary.is_empty() {
                    tool.to_string()
                } else {
                    format!("{tool}  {}", step.summary)
                };
            }
        }
    }
    line
}

/// A Grep's count in words: "12 matches in 4 files", "3 files".
pub fn grep_count(matches: Option<usize>, files: usize, mode: &str) -> String {
    let lines = mode != "files_with_matches";
    match (matches, files) {
        (Some(0), _) | (None, 0) => "No matches".to_string(),
        (Some(m), f) if lines && f > 1 => {
            let (m, f) = (plural(m, "match", "matches"), plural(f, "file", "files"));
            format!("{m} in {f}")
        }
        (Some(m), _) if lines => plural(m, "match", "matches"),
        (_, f) => plural(f, "file", "files"),
    }
}

/// How long something took, short: "0.4 s", "12 s", "2 min 5 s".
pub fn duration(ms: u64) -> String {
    if ms < 10_000 {
        return format!("{:.1} s", ms as f64 / 1000.0);
    }
    let secs = (ms + 500) / 1000;
    if secs < 60 {
        format!("{secs} s")
    } else if secs.is_multiple_of(60) {
        format!("{} min", secs / 60)
    } else {
        format!("{} min {} s", secs / 60, secs % 60)
    }
}

/// A URL's host without its `www.`, or the URL when it has none.
pub fn domain(url: &str) -> String {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let host = rest.split(['/', '?', '#']).next().unwrap_or(rest);
    let host = host.rsplit('@').next().unwrap_or(host);
    let host = host.strip_prefix("www.").unwrap_or(host);
    if host.is_empty() || host.contains(' ') {
        url.to_string()
    } else {
        host.to_string()
    }
}

/// An MCP tool's server and tool, from `mcp__server__tool`.
pub fn mcp_parts(tool: &str) -> Option<(&str, &str)> {
    let rest = tool.strip_prefix("mcp__")?;
    let (server, name) = rest.split_once("__")?;
    // Connectors come as `claude_ai_Slack`: the prefix says nothing.
    let server = server.strip_prefix("claude_ai_").unwrap_or(server);
    (!server.is_empty() && !name.is_empty()).then_some((server, name))
}

/// A turn's footer: how it ended and how long it took. No dollars: on a
/// subscription the API price is not what the human pays.
pub fn footer_line(duration_ms: u64, ending: Ending) -> String {
    let secs = duration_ms as f64 / 1000.0;
    let time = if secs < 60.0 {
        format!("{secs:.1} s")
    } else {
        let whole = secs.round() as u64;
        format!("{} min {} s", whole / 60, whole % 60)
    };
    match ending {
        Ending::Done => time,
        Ending::Stopped => format!("Stopped \u{b7} {time}"),
        Ending::Failed => format!("Ended with an error \u{b7} {time}"),
    }
}

/// Thinking folded to one line: its first words that say anything.
pub fn thinking_line(text: &str) -> String {
    let first = text
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("");
    if first.is_empty() {
        "Thinking".to_string()
    } else {
        format!("Thinking \u{b7} {first}")
    }
}

/// What an ask's card says Claude wants.
pub fn ask_title(tool: &str) -> String {
    match kind(tool) {
        Kind::Ran => "Run a command?".to_string(),
        Kind::Edited => "Change a file?".to_string(),
        Kind::Read => "Read a file?".to_string(),
        Kind::Fetched | Kind::WebSearched => "Go online?".to_string(),
        Kind::Other(name) => format!("Use {name}?"),
        _ => format!("Use {tool}?"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn step(tool: &str, summary: &str, ok: Option<bool>) -> Step {
        Step {
            id: format!("{tool}{summary}"),
            tool: tool.to_string(),
            summary: summary.to_string(),
            state: match ok {
                None => StepState::Running,
                Some(true) => StepState::Done,
                Some(false) => StepState::Failed,
            },
            input: serde_json::Value::Null,
            edit: None,
            lane: None,
            output: String::new(),
            result: None,
            images: Vec::new(),
            began: None,
            ended: None,
        }
    }

    #[test]
    fn a_run_counts_each_kind_in_the_order_it_came() {
        let steps = [
            step("Read", "src/a.rs", Some(true)),
            step("Bash", "cargo test", Some(true)),
            step("Read", "src/b.rs", Some(true)),
            step("Read", "src/c.rs", Some(true)),
        ];
        assert_eq!(run_summary(&steps), "Read 3 files \u{b7} Ran 1 command");
    }

    #[test]
    fn one_file_is_named_and_searches_are_counted_in_words() {
        let steps = [
            step("Edit", "crates/ui/src/pane.rs", Some(true)),
            step("Grep", "fn paint", Some(true)),
            step("Glob", "**/*.rs", Some(true)),
        ];
        assert_eq!(run_summary(&steps), "Edited pane.rs \u{b7} Searched twice");
        let three = [
            step("Grep", "a", None),
            step("Grep", "b", None),
            step("Grep", "c", None),
        ];
        assert_eq!(run_summary(&three), "Searched 3 times");
    }

    #[test]
    fn an_mcp_tool_goes_by_its_own_name() {
        let steps = [step("mcp__horadric__lore_recall", "", Some(true))];
        assert_eq!(run_summary(&steps), "Used lore_recall");
        assert_eq!(ask_title("mcp__horadric__lore_note"), "Use lore_note?");
        assert_eq!(ask_title("Bash"), "Run a command?");
    }

    #[test]
    fn a_run_is_running_until_every_step_is_done_and_counts_failures() {
        let mut steps = vec![step("Bash", "x", Some(false)), step("Read", "y", None)];
        assert_eq!(run_state(&steps), RunState::Running);
        steps[1].state = StepState::Stopped;
        assert_eq!(run_state(&steps), RunState::Stopped);
        steps[1].state = StepState::Done;
        assert_eq!(run_state(&steps), RunState::Done(1));
    }

    #[test]
    fn the_footer_says_how_it_ended_and_the_time() {
        assert_eq!(footer_line(4321, Ending::Done), "4.3 s");
        assert_eq!(footer_line(125_000, Ending::Done), "2 min 5 s");
        assert_eq!(
            footer_line(900, Ending::Failed),
            "Ended with an error \u{b7} 0.9 s"
        );
        assert_eq!(footer_line(5180, Ending::Stopped), "Stopped \u{b7} 5.2 s");
    }

    #[test]
    fn thinking_folds_to_its_first_line_that_says_something() {
        assert_eq!(
            thinking_line("\n  The user wants a test.\nThen more."),
            "Thinking \u{b7} The user wants a test."
        );
        assert_eq!(thinking_line("  \n"), "Thinking");
    }

    #[test]
    fn a_step_line_says_what_its_result_found() {
        use super::super::{GrepResult, ReadResult, ShellResult, ToolResult};
        let mut read = step("Read", "C:/x/src/markdown.rs", Some(true));
        read.result = Some(ToolResult {
            kind: ResultKind::Read(ReadResult {
                path: "C:/x/src/markdown.rs".into(),
                start: 163,
                lines: vec![String::new(); 118],
                total: Some(900),
                cut: false,
            }),
            ..ToolResult::default()
        });
        assert_eq!(step_line(&read).label, "Read markdown.rs, lines 163 to 280");
        let mut grep = step("Grep", "fn paint", Some(true));
        grep.result = Some(ToolResult {
            kind: ResultKind::Grep(GrepResult {
                mode: "content".into(),
                files: vec![Default::default(); 4],
                matches: Some(12),
                ..GrepResult::default()
            }),
            ..ToolResult::default()
        });
        let line = step_line(&grep);
        assert_eq!(line.label, "Grep  fn paint");
        assert_eq!(line.meta, "12 matches in 4 files");
        let mut bash = step("Bash", "cargo test", Some(false));
        bash.input = serde_json::json!({"command": "cargo test", "description": "Run the tests"});
        bash.began = Some(1_000);
        bash.ended = Some(13_400);
        bash.result = Some(ToolResult {
            kind: ResultKind::Shell(ShellResult {
                exit_code: Some(101),
                ..ShellResult::default()
            }),
            ..ToolResult::default()
        });
        let line = step_line(&bash);
        assert_eq!(line.label, "Run the tests");
        assert_eq!(line.meta, "12 s");
        assert_eq!(line.pills, [("exit 101".to_string(), Tone::Error)]);
        let line = step_line(&step("mcp__claude_ai_Slack__send_message", "", Some(true)));
        assert_eq!(line.tag.as_deref(), Some("Slack"));
        assert_eq!(line.label, "send_message");
    }

    #[test]
    fn grep_counts_read_as_words() {
        assert_eq!(grep_count(Some(12), 4, "content"), "12 matches in 4 files");
        assert_eq!(grep_count(Some(1), 1, "content"), "1 match");
        assert_eq!(grep_count(None, 3, "files_with_matches"), "3 files");
        assert_eq!(grep_count(Some(0), 0, "content"), "No matches");
        assert_eq!(grep_count(None, 0, "files_with_matches"), "No matches");
    }

    #[test]
    fn durations_and_domains_are_short() {
        assert_eq!(duration(400), "0.4 s");
        assert_eq!(duration(12_400), "12 s");
        assert_eq!(duration(125_000), "2 min 5 s");
        assert_eq!(duration(120_000), "2 min");
        assert_eq!(domain("https://www.docs.rs/serde/latest"), "docs.rs");
        assert_eq!(
            domain("http://user@example.com:8080?q=1"),
            "example.com:8080"
        );
        assert_eq!(domain("not a url"), "not a url");
    }

    #[test]
    fn a_web_search_counts_on_its_own() {
        let steps = [
            step("WebSearch", "rust", Some(true)),
            step("WebFetch", "u", Some(true)),
        ];
        assert_eq!(
            run_summary(&steps),
            "Searched the web \u{b7} Fetched 1 page"
        );
    }
}
