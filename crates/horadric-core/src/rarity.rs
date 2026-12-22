//! How a session ended, in Diablo's item colours: what it changed, whether
//! the tests passed after, and whether its work landed on the main branch.
//! Heard from the tool hooks, never read off the terminal. The UI prints
//! the key's name in the colour, so it lives apart from the phase (light,
//! in the lamp) and the project (accent, on the cluster).

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::event::HookEvent;

/// The colour a session's name takes, from least to most.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Rarity {
    /// White: it changed nothing.
    Normal,
    /// Blue: it changed files.
    Magic,
    /// Yellow: it changed files and the tests passed after the last change.
    Rare,
    /// Green: one of a batch, items the runner held at once, that changed
    /// something.
    Set,
    /// Gold: what it committed is on the main branch.
    Unique,
}

/// What a session has done that decides its rarity. Saved, since a
/// session paused by a restart ended the same way it did before.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Loot {
    /// A tool that writes files ran without failing.
    #[serde(default)]
    pub changed: bool,
    /// How the last test run since the last change went, None when none
    /// ran since.
    #[serde(default)]
    pub tests: Option<bool>,
    /// A `git commit` or `git merge` went through.
    #[serde(default)]
    pub committed: bool,
    /// Its branch was, when last looked at, in what the main tree has
    /// checked out. Only looked at once it committed.
    #[serde(default)]
    pub landed: bool,
    /// Started by the runner as one of several items held at once.
    #[serde(default)]
    pub batch: bool,
    /// The tool use ids of background Bash, PowerShell, Agent and Monitor
    /// calls whose ending `<task-notification>` has not come back in a
    /// prompt yet, empty for a call whose hook gave none. Kept across
    /// turns: the work outlives the turn that started it. By id, since a
    /// notification about other work (a Monitor's stream ending, an agent
    /// that stopped for its own background work) must end only its own.
    /// Saved under a new name: the old one held a count.
    #[serde(default, rename = "background")]
    pub outstanding: Vec<String>,
    /// The agents among them. What ends an agent, its `SubagentStop` or a
    /// Folio's stream, names it by its own id, never by the call's.
    #[serde(default)]
    pub sent: Vec<Sent>,
    /// A ScheduleWakeup call is waiting, until the next prompt.
    #[serde(default)]
    pub waiting: bool,
}

/// An agent sent to the background.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sent {
    pub agent: String,
    /// The tool use id of the call that sent it, or that resumed it, as
    /// `outstanding` has it.
    pub call: String,
    /// It sent work of its own to the background. It then stops to wait on
    /// that and wakes again, so its `SubagentStop` is not its end.
    #[serde(default)]
    pub nests: bool,
}

/// What a notification says ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ended {
    /// The tool use id of the call that sent it, empty where none is
    /// quoted: an agent that waited on work of its own names only itself
    /// when it ends at last.
    pub call: String,
    /// Its task id, which for an agent is the agent's own.
    pub task: String,
}

/// The work that the `<task-notification>` blocks in a prompt say ended.
/// Hooks say when background work starts but not when it ends; the
/// notification that wakes the session is the only word of it. An agent
/// that stopped while work of its own still runs is reported as completed
/// with a note that it may resume, so it has not ended. One "stopped" was
/// cut off with the process that ran it.
pub fn ended_tasks(prompt: &str) -> Vec<Ended> {
    let tag = |chunk: &str, name: &str| -> Option<String> {
        let rest = chunk.split(&format!("<{name}>")).nth(1)?;
        Some(rest.split(&format!("</{name}>")).next()?.trim().to_string())
    };
    prompt
        .split("<task-notification>")
        .skip(1)
        .map(|chunk| chunk.split("</task-notification>").next().unwrap_or(chunk))
        .filter(|chunk| {
            tag(chunk, "status").is_some_and(|s| {
                matches!(s.as_str(), "completed" | "failed" | "killed" | "stopped")
            })
        })
        .filter(|chunk| {
            !tag(chunk, "summary")
                .is_some_and(|s| s.ends_with("waiting on its own background work"))
        })
        .map(|chunk| Ended {
            call: tag(chunk, "tool-use-id").unwrap_or_default(),
            task: tag(chunk, "task-id").unwrap_or_default(),
        })
        .collect()
}

/// Whether a tool call that returned left work running behind it: sent to
/// the background, a Monitor, or a command moved there when it ran past
/// its timeout. An Agent call may go there with nothing in its input to
/// say so, and then only the response tells. So does a message that woke a
/// finished agent, which goes to work again there.
fn backgrounded(tool: &str, input: Option<&Value>, response: Option<&Value>) -> bool {
    tool == "Monitor"
        || input
            .and_then(|i| i.get("run_in_background"))
            .and_then(Value::as_bool)
            == Some(true)
        || response.is_some_and(|r| {
            r.get("backgroundTaskId").is_some_and(|v| !v.is_null())
                || r.get("isAsync").and_then(Value::as_bool) == Some(true)
                || r.get("status").and_then(Value::as_str) == Some("async_launched")
                || agent_of(r, "resumedAgentId").is_some()
        })
}

fn agent_of<'a>(response: &'a Value, key: &str) -> Option<&'a str> {
    (response.get(key).and_then(Value::as_str)).filter(|id| !id.is_empty())
}

/// The tools that write files. A shell command may too, which the
/// worktree's diff catches where there is one.
pub const WRITERS: [&str; 4] = ["Edit", "Write", "MultiEdit", "NotebookEdit"];

impl Loot {
    /// Takes in a tool that finished, well or not. Subagents count: what
    /// they change is the session's work.
    pub fn hear(&mut self, event: &HookEvent) {
        match event.hook_event_name.as_str() {
            "UserPromptSubmit" if !event.is_subagent() => {
                self.waiting = false;
                for over in ended_tasks(event.user_prompt.as_deref().unwrap_or_default()) {
                    // By the agent only where no call is quoted: a late
                    // word on its first run must not end the one it was
                    // resumed for.
                    if over.call.is_empty() && self.sent.iter().any(|s| s.agent == over.task) {
                        self.end_agents(|s| s.agent == over.task);
                        continue;
                    }
                    // A notification for work not heard starting ends one
                    // whose hook gave no id, if there is one.
                    let at = self.outstanding.iter().position(|o| *o == over.call);
                    let at = at.or_else(|| self.outstanding.iter().position(String::is_empty));
                    if let Some(at) = at {
                        let call = self.outstanding.remove(at);
                        self.sent.retain(|s| s.call != call);
                    }
                }
                return;
            }
            // An agent that ends mid turn may be told of inside that turn,
            // with no prompt to end it here.
            "SubagentStop" => {
                let id = event.agent_id.as_deref().unwrap_or_default();
                self.end_agents(|s| s.agent == id && !s.nests);
                return;
            }
            // A new process knows of none of the old one's work. A
            // compaction is the same process, its work still running.
            "SessionStart"
                if !event.is_subagent() && event.source.as_deref() != Some("compact") =>
            {
                self.waiting = false;
                self.forget_work();
                return;
            }
            _ => {}
        }
        let ok = match event.hook_event_name.as_str() {
            "PostToolUse" => true,
            "PostToolUseFailure" => false,
            _ => return,
        };
        let Some(tool) = event.tool_name.as_deref() else {
            return;
        };
        // The wakeup's own prompt is what ends its wait, or a call that
        // takes it back.
        if tool == "ScheduleWakeup" {
            if ok {
                let stop = (event.tool_input.as_ref()).and_then(|i| i.get("stop"));
                self.waiting = stop.and_then(Value::as_bool) != Some(true);
            }
            return;
        }
        if WRITERS.contains(&tool) {
            if ok {
                self.changed = true;
                self.tests = None;
            }
            return;
        }
        // One stopped mid turn may be told of inside that turn, with no
        // prompt to end it here.
        if tool == "TaskStop" {
            let stopped = (event.tool_response.as_ref()).and_then(|r| agent_of(r, "task_id"));
            if let Some(id) = stopped.filter(|_| ok) {
                self.end_agents(|s| s.agent == id);
            }
            return;
        }
        // One sent to the background reports back at once, before it ran.
        // A subagent's own is the subagent's to wait on: its notification
        // never reaches the session's prompt, and the agent itself is
        // counted.
        if backgrounded(
            tool,
            event.tool_input.as_ref(),
            event.tool_response.as_ref(),
        ) {
            if !ok {
                return;
            }
            if let Some(by) = event.agent_id.as_deref().filter(|id| !id.is_empty()) {
                for s in self.sent.iter_mut().filter(|s| s.agent == by) {
                    s.nests = true;
                }
                return;
            }
            let call = event.tool_use_id.clone().unwrap_or_default();
            let agent = (event.tool_response.as_ref())
                .and_then(|r| agent_of(r, "agentId").or_else(|| agent_of(r, "resumedAgentId")));
            if let Some(agent) = agent.filter(|_| !call.is_empty()) {
                self.sent.push(Sent {
                    agent: agent.to_string(),
                    call: call.clone(),
                    nests: false,
                });
            }
            self.outstanding.push(call);
            return;
        }
        let Some(input) = event.tool_input.as_ref() else {
            return;
        };
        let Some(command) = input.get("command").and_then(Value::as_str) else {
            return;
        };
        if runs_tests(command) {
            self.tests = Some(ok);
        }
        if ok && commits(command) {
            self.committed = true;
        }
    }

    /// Lets go of the agents that are not among `running`, the ids of all
    /// that run. Other background work is not the list's to end.
    pub fn agents_running(&mut self, running: &[(String, String)]) {
        self.end_agents(|s| !running.iter().any(|(id, _)| *id == s.agent));
    }

    /// Nothing sent to the background runs any more.
    pub fn forget_work(&mut self) {
        self.outstanding.clear();
        self.sent.clear();
    }

    fn end_agents(&mut self, ended: impl Fn(&Sent) -> bool) {
        let outstanding = &mut self.outstanding;
        self.sent.retain(|s| {
            let over = ended(s);
            if over {
                outstanding.retain(|call| *call != s.call);
            }
            !over
        });
    }

    /// Whether the session has work of its own still running, from this
    /// turn or an earlier one, a Monitor among it, or sleeps on a wakeup: a stop is
    /// then a wait, which a nudge would only interrupt.
    pub fn waiting_on_own_work(&self) -> bool {
        !self.outstanding.is_empty() || self.waiting
    }

    /// Whether git should be asked if its work landed.
    pub fn may_land(&self) -> bool {
        self.committed
    }
}

/// The rarity of a session with `loot`, whose worktree has something
/// changed or committed when `diff` is true. Landing beats being one of a
/// batch, since landing is what the batch was for.
pub fn rarity(loot: &Loot, diff: bool) -> Rarity {
    let changed = loot.changed || loot.committed || diff;
    if !changed {
        Rarity::Normal
    } else if loot.landed {
        Rarity::Unique
    } else if loot.batch {
        Rarity::Set
    } else if loot.tests == Some(true) {
        Rarity::Rare
    } else {
        Rarity::Magic
    }
}

/// The simple commands of a command line, each as its words with any
/// `NAME=value` in front dropped. Quotes are not understood, which at
/// worst splits a quoted `&&` and finds nothing in the halves.
fn simple_commands(line: &str) -> Vec<Vec<&str>> {
    line.split(['&', '|', ';', '\n', '(', ')', '{', '}'])
        .map(|part| {
            part.split_whitespace()
                .skip_while(|w| w.contains('=') && !w.starts_with('-'))
                .collect::<Vec<_>>()
        })
        .filter(|words| !words.is_empty())
        .collect()
}

/// A program's name without its folder, `.exe` or case.
fn program(word: &str) -> String {
    let name = word.rsplit(['/', '\\']).next().unwrap_or(word);
    let name = name.to_lowercase();
    name.strip_suffix(".exe").unwrap_or(&name).to_string()
}

/// One simple command of a line, and how the shell comes to it.
#[derive(Debug, Default)]
struct Command {
    /// Its words, with the quotes round them gone.
    words: Vec<String>,
    /// It reads what the one before it prints.
    piped: bool,
    /// The shell goes on without waiting for it, a single `&` after it.
    let_go: bool,
}

/// The commands of a Bash or PowerShell line. Unlike [`simple_commands`]
/// it knows quotes, since a path or an argument may hold a separator.
fn commands(line: &str) -> Vec<Command> {
    let mut out: Vec<Command> = Vec::new();
    let mut now = Command::default();
    let mut word: Option<String> = None;
    let mut chars = line.chars().peekable();
    let mut last = ' ';
    while let Some(c) = chars.next() {
        let before = std::mem::replace(&mut last, c);
        match c {
            '\'' | '"' => {
                let w = word.get_or_insert_with(String::new);
                while let Some(q) = chars.next() {
                    match q {
                        _ if q == c => break,
                        '\\' if c == '"' && chars.peek() == Some(&'"') => {
                            w.extend(chars.next());
                        }
                        _ => w.push(q),
                    }
                }
            }
            '#' if word.is_none() => while chars.next_if(|n| *n != '\n').is_some() {},
            // `2>&1` and `&>file` send output on; they start nothing.
            '&' if before == '>' || chars.peek() == Some(&'>') => {
                word.get_or_insert_with(String::new).push(c);
            }
            '&' | '|' | ';' | '\n' | '(' | ')' => {
                now.words.extend(word.take());
                let twice = matches!(c, '&' | '|') && chars.next_if_eq(&c).is_some();
                if c == '&' && !twice && before == ')' {
                    // A whole group is let go, its last command with it.
                    if let Some(group) = out.last_mut() {
                        group.let_go = true;
                    }
                }
                let started = !now.words.is_empty();
                if started {
                    // PowerShell's `&` in front of a program has nothing
                    // before it, so it lets go of nothing.
                    now.let_go = c == '&' && !twice;
                    out.push(std::mem::take(&mut now));
                }
                if started || !matches!(c, '&' | '\n') {
                    now.piped = c == '|' && !twice;
                }
            }
            // A line carried on over the next, in Bash and in PowerShell.
            '\\' | '`' if matches!(chars.peek(), Some('\n' | '\r')) => {
                chars.next_if_eq(&'\r');
                chars.next();
                now.words.extend(word.take());
            }
            c if c.is_whitespace() => {
                if before == ')' {
                    last = before;
                }
                now.words.extend(word.take());
            }
            c => word.get_or_insert_with(String::new).push(c),
        }
    }
    now.words.extend(word);
    if !now.words.is_empty() {
        out.push(now);
    }
    out
}

/// Whether a command sent to the background ends by itself, so its session
/// waits on it: one run through `horadric heavy`, which never holds a
/// server or a watcher, or a plain cargo build, test or check. Anything
/// not known for certain does not, since a server taken for a build would
/// leave its session at work for good.
pub fn ends_by_itself(line: &str) -> bool {
    let all = commands(line);
    // What comes before had to end for the build to be reached, and what
    // the build is piped into ends with it.
    let Some(at) = all.iter().rposition(|c| builds(&c.words)) else {
        return false;
    };
    let starts_more = all.iter().any(|c| c.let_go);
    let loops = all.iter().any(|c| c.words[0] == "while");
    let mut piped = true;
    let ends = all[at + 1..].iter().all(|c| {
        piped &= c.piped;
        piped || only_tells(&c.words)
    });
    ends && !starts_more && !loops
}

/// A command's words from its program on: a shell's keywords, variables
/// set for it, where a group's output goes, and a `timeout` round it are
/// not the program.
fn from_program(words: &[String]) -> &[String] {
    let mut rest = words;
    while let Some(w) = rest.first() {
        let skip = match w.as_str() {
            "if" | "then" | "else" | "do" | "done" | "fi" | "{" | "}" | "!" | "time" | "env" => 1,
            "timeout" => {
                let mut n = 1;
                while let Some(o) = rest.get(n).filter(|o| o.starts_with('-')) {
                    n += 1 + usize::from(matches!(o.as_str(), "-k" | "-s"));
                }
                n + 1
            }
            w if w.ends_with('>') => 2,
            w if w.contains(">&") || w.starts_with('>') => 1,
            w if w.contains('=') && !w.starts_with('-') => 1,
            _ => break,
        };
        rest = rest.get(skip..).unwrap_or_default();
    }
    rest
}

fn builds(words: &[String]) -> bool {
    let words = from_program(words);
    let Some(first) = words.first() else {
        return false;
    };
    let cargo = |words: &[String]| -> Option<String> {
        (words.first().is_some_and(|w| program(w) == "cargo")).then(|| {
            (words[1..].iter())
                .find(|w| !w.starts_with(['+', '-']))
                .cloned()
                .unwrap_or_default()
        })
    };
    // Its path is long, so it is often put in a variable first.
    let horadric = program(first) == "horadric" || first.starts_with('$');
    if horadric && words.get(1).is_some_and(|w| w == "heavy") {
        let rest = &words[2..];
        let rest = rest.strip_prefix(&["--".to_string()]).unwrap_or(rest);
        return cargo(from_program(rest))
            .is_none_or(|c| !matches!(c.as_str(), "run" | "r" | "watch"));
    }
    cargo(words).is_some_and(|c| {
        matches!(
            c.as_str(),
            "build" | "b" | "test" | "t" | "check" | "c" | "nextest"
        )
    })
}

/// A command that looks at or says how the build went, and ends.
fn only_tells(words: &[String]) -> bool {
    let words = from_program(words);
    let Some(first) = words.first() else {
        return true;
    };
    // PowerShell prints a text or a variable that stands alone. One that
    // may name a program, by a path or in a variable, is not taken for it.
    if words.len() == 1 {
        let text = first.contains(' ') && !first.contains(['/', '\\']);
        if text || first.eq_ignore_ascii_case("$LASTEXITCODE") {
            return true;
        }
    }
    let follows = words[1..]
        .iter()
        .any(|w| matches!(w.to_lowercase().as_str(), "-f" | "--follow" | "-wait"));
    !follows
        && matches!(
            program(first).as_str(),
            "echo"
                | "printf"
                | "cat"
                | "head"
                | "tail"
                | "grep"
                | "sed"
                | "wc"
                | "ls"
                | "cd"
                | "date"
                | "exit"
                | "true"
                | "git"
                | "get-content"
                | "select-string"
                | "write-output"
                | "write-host"
        )
}

/// Whether a shell command line runs a test suite.
pub fn runs_tests(line: &str) -> bool {
    simple_commands(line).iter().any(|words| {
        let first = program(words[0]);
        let second = words.get(1).map(|w| w.to_lowercase()).unwrap_or_default();
        let third = words.get(2).map(|w| w.to_lowercase()).unwrap_or_default();
        match first.as_str() {
            "pytest" | "jest" | "vitest" | "rspec" | "phpunit" | "ctest" | "tox" | "nox" => true,
            "cargo" => matches!(second.as_str(), "test" | "nextest"),
            "npm" | "pnpm" | "yarn" | "bun" | "deno" => {
                second == "test" || second == "t" || (second == "run" && third.starts_with("test"))
            }
            "npx" | "pnpx" | "bunx" => matches!(second.as_str(), "jest" | "vitest" | "playwright"),
            "go" | "dotnet" | "mvn" | "gradle" | "gradlew" | "make" | "swift" | "mix" => {
                second == "test"
            }
            "python" | "python3" | "py" => {
                second == "-m" && matches!(third.as_str(), "pytest" | "unittest")
            }
            _ => false,
        }
    })
}

/// Whether a shell command line commits or merges with git. Options
/// before the subcommand, `-C <dir>` and `-c <key=value>`, are skipped.
pub fn commits(line: &str) -> bool {
    simple_commands(line).iter().any(|words| {
        if program(words[0]) != "git" {
            return false;
        }
        let mut rest = words[1..].iter();
        while let Some(w) = rest.next() {
            match *w {
                "-C" | "-c" | "--git-dir" | "--work-tree" => {
                    rest.next();
                }
                w if w.starts_with('-') => {}
                w => return matches!(w, "commit" | "merge"),
            }
        }
        false
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn tool(hook: &str, name: &str, input: Value) -> HookEvent {
        HookEvent {
            tool_name: Some(name.into()),
            tool_input: Some(input),
            ..HookEvent::synthetic(hook)
        }
    }

    fn bash(hook: &str, command: &str) -> HookEvent {
        tool(hook, "Bash", json!({ "command": command }))
    }

    #[test]
    fn a_command_through_heavy_ends_by_itself_however_it_is_called() {
        for line in [
            "horadric heavy -- cargo test -p horadric-core rarity",
            "C:/Users/me/AppData/Local/Programs/Horadric/horadric.exe heavy -- npm test",
            r#""C:\Program Files\Horadric\horadric.exe" heavy -- cargo build --release"#,
            r#"& "C:\Program Files\Horadric\horadric.exe" heavy -- cargo test"#,
            "cd \"C:/my repo\" && horadric heavy -- cargo test > out.txt 2>&1; echo \"core $?\"; tail -30 out.txt",
            "Set-Location C:\\repo; & horadric heavy -- cargo test | Select-Object -Last 20",
            "SHELL_TIMEOUT=180 timeout 600 horadric heavy -- sh -c \"npm run lint && npm test\" 2>&1 | tail -15",
            "H=/c/x/horadric.exe\n# the tests; run & wait\n\"$H\" heavy -- cargo test",
            "horadric heavy -- cargo test 2>&1 | tail -40; date -u",
            "& horadric heavy -- cargo test; \"exit $LASTEXITCODE\"",
            "horadric heavy -- cargo test *> out.txt; $LASTEXITCODE",
            "(cargo test -p a rarity; cargo test -p b folio) > out.txt 2>&1; grep result out.txt",
            "cd repo && \\\n  horadric heavy -- \\\r\n  cargo test -p a \\\n  rarity",
            "horadric heavy -- `\r\n  cargo test",
            "timeout -k 5 600 cargo test",
            "timeout --kill-after=5 -s KILL 600 horadric heavy -- npm test",
            "git status && if horadric heavy -- cargo test; then echo ok; fi",
        ] {
            assert!(ends_by_itself(line), "{line}");
        }
    }

    #[test]
    fn a_plain_cargo_build_test_or_check_ends_by_itself() {
        for line in [
            "cargo build --release",
            "cargo +nightly test -p x 2>&1 | tail -5",
            "cd x && cargo check",
        ] {
            assert!(ends_by_itself(line), "{line}");
        }
    }

    #[test]
    fn a_server_a_watcher_or_a_stranger_does_not_end_by_itself() {
        for line in [
            "",
            "npm run dev",
            "cargo run",
            "cargo watch -x test",
            "horadric heavy -- cargo run",
            "horadric app",
            "tail -f build.log",
            "sleep 600",
            "echo \"horadric heavy -- cargo test\"",
            "grep 'horadric heavy' log; npm run dev",
            // A build with a server started beside it, or after it.
            "npm run dev & horadric heavy -- cargo test",
            "cargo build && ./target/debug/server",
            "cargo build; npm run dev",
            "cargo test; tail -f log",
            "cargo build | tail -3 && npm start",
            "while true; do cargo test; sleep 5; done",
            "(npm run dev) & cargo test",
            "cargo build; \"C:/my apps/server.exe\"",
            "cargo build; $server",
            "timeout -k 5 600 npm run dev",
        ] {
            assert!(!ends_by_itself(line), "{line}");
        }
    }

    #[test]
    fn nothing_done_is_normal() {
        assert_eq!(rarity(&Loot::default(), false), Rarity::Normal);
    }

    #[test]
    fn an_edit_is_magic_and_tests_after_it_are_rare() {
        let mut l = Loot::default();
        l.hear(&tool("PostToolUse", "Edit", json!({ "file_path": "a.rs" })));
        assert_eq!(rarity(&l, false), Rarity::Magic);
        l.hear(&bash(
            "PostToolUse",
            "cargo fmt --all && cargo test --workspace",
        ));
        assert_eq!(rarity(&l, false), Rarity::Rare);
    }

    #[test]
    fn an_edit_after_the_tests_needs_them_again() {
        let mut l = Loot::default();
        l.hear(&tool("PostToolUse", "Write", json!({})));
        l.hear(&bash("PostToolUse", "npm test"));
        l.hear(&tool("PostToolUse", "Edit", json!({})));
        assert_eq!(rarity(&l, false), Rarity::Magic);
    }

    #[test]
    fn failing_tests_are_not_rare() {
        let mut l = Loot::default();
        l.hear(&tool("PostToolUse", "Edit", json!({})));
        l.hear(&bash("PostToolUse", "pytest"));
        l.hear(&bash("PostToolUseFailure", "pytest -x"));
        assert_eq!(rarity(&l, false), Rarity::Magic);
    }

    #[test]
    fn a_failed_edit_changes_nothing() {
        let mut l = Loot::default();
        l.hear(&tool("PostToolUseFailure", "Edit", json!({})));
        l.hear(&tool("PreToolUse", "Write", json!({})));
        assert_eq!(rarity(&l, false), Rarity::Normal);
    }

    fn background_bash() -> HookEvent {
        tool(
            "PostToolUse",
            "Bash",
            json!({ "command": "sleep 60", "run_in_background": true }),
        )
    }

    fn with_id(event: HookEvent, id: &str) -> HookEvent {
        HookEvent {
            tool_use_id: Some(id.into()),
            ..event
        }
    }

    fn ended(id: &str, summary: &str) -> String {
        format!(
            "<task-notification>
<task-id>x</task-id>
<tool-use-id>{id}</tool-use-id>
             <status>completed</status>
<summary>{summary}</summary>
</task-notification>
"
        )
    }

    fn prompt(text: &str) -> HookEvent {
        HookEvent {
            user_prompt: Some(text.into()),
            ..HookEvent::synthetic("UserPromptSubmit")
        }
    }

    fn done(n: usize) -> String {
        "<task-notification><status>completed</status></task-notification>
"
        .repeat(n)
    }

    #[test]
    fn a_stop_with_background_work_running_is_a_wait() {
        let mut l = Loot::default();
        l.hear(&background_bash());
        l.hear(&tool("Stop", "", json!({})));
        assert!(l.waiting_on_own_work());
    }

    #[test]
    fn work_from_an_earlier_turn_still_counts() {
        let mut l = Loot::default();
        l.hear(&background_bash());
        l.hear(&tool(
            "PostToolUse",
            "Agent",
            json!({ "prompt": "review", "run_in_background": true }),
        ));
        l.hear(&tool("Stop", "", json!({})));
        // The checks end and wake it; the review agent still runs.
        l.hear(&prompt(&done(1)));
        l.hear(&tool("Stop", "", json!({})));
        assert!(l.waiting_on_own_work());
        l.hear(&prompt(&done(1)));
        l.hear(&tool("Stop", "", json!({})));
        assert!(!l.waiting_on_own_work());
    }

    #[test]
    fn a_human_prompt_ends_nothing() {
        let mut l = Loot::default();
        l.hear(&background_bash());
        l.hear(&prompt("carry on"));
        assert!(l.waiting_on_own_work());
    }

    #[test]
    fn a_wakeup_waits_until_the_next_prompt() {
        let mut l = Loot::default();
        l.hear(&tool(
            "PostToolUse",
            "ScheduleWakeup",
            json!({ "delaySeconds": 60 }),
        ));
        l.hear(&tool("Stop", "", json!({})));
        assert!(l.waiting_on_own_work());
        l.hear(&prompt("woke"));
        assert!(!l.waiting_on_own_work());
    }

    #[test]
    fn a_wakeup_taken_back_is_no_wait() {
        let mut l = Loot::default();
        let wakeup = |input: Value| tool("PostToolUse", "ScheduleWakeup", input);
        l.hear(&wakeup(json!({ "delaySeconds": 60, "stop": false })));
        assert!(l.waiting_on_own_work());
        l.hear(&wakeup(json!({ "stop": true })));
        assert!(!l.waiting_on_own_work());
    }

    #[test]
    fn a_monitor_waits_through_its_events_until_its_stream_ends() {
        let mut l = Loot::default();
        l.hear(&with_id(
            tool(
                "PostToolUse",
                "Monitor",
                json!({ "command": "tail -f log" }),
            ),
            "toolu_m",
        ));
        // An event wakes the session; the monitor still watches.
        l.hear(&prompt(
            "<task-notification>
<task-id>b1</task-id>
<summary>Monitor event: \"x\"</summary>
<event>line</event>
</task-notification>",
        ));
        l.hear(&tool("Stop", "", json!({})));
        assert!(l.waiting_on_own_work());
        l.hear(&prompt(&ended("toolu_m", "Monitor \"x\" stream ended")));
        assert!(!l.waiting_on_own_work());
    }

    #[test]
    fn a_monitor_ending_does_not_end_a_check_still_running() {
        let mut l = Loot::default();
        l.hear(&with_id(background_bash(), "toolu_check"));
        l.hear(&prompt(&ended("toolu_other", "Monitor \"x\" stream ended")));
        assert!(l.waiting_on_own_work());
        l.hear(&prompt(&ended("toolu_check", "Background command done")));
        assert!(!l.waiting_on_own_work());
    }

    #[test]
    fn an_agent_waiting_on_its_own_work_has_not_ended() {
        let mut l = Loot::default();
        l.hear(&with_id(
            tool(
                "PostToolUse",
                "Agent",
                json!({ "prompt": "build", "run_in_background": true }),
            ),
            "toolu_a",
        ));
        let waits = "Agent \"Build\" is waiting on its own background work";
        l.hear(&prompt(&ended("toolu_a", waits)));
        assert!(l.waiting_on_own_work());
        l.hear(&prompt(&ended("toolu_a", "Agent \"Build\" completed")));
        assert!(!l.waiting_on_own_work());
    }

    #[test]
    fn a_command_moved_to_the_background_on_its_timeout_counts() {
        let mut l = Loot::default();
        l.hear(&HookEvent {
            tool_response: Some(json!({ "stdout": "", "backgroundTaskId": "b7" })),
            ..with_id(bash("PostToolUse", "horadric heavy cargo test"), "toolu_t")
        });
        l.hear(&tool("Stop", "", json!({})));
        assert!(l.waiting_on_own_work());
        // Its tests have not run yet either.
        assert_eq!(l.tests, None);
    }

    /// An Agent call that says nothing of the background, as it returns.
    fn launched(agent: &str, call: &str) -> HookEvent {
        HookEvent {
            tool_response: Some(json!({ "status": "async_launched", "agentId": agent })),
            ..with_id(tool("PostToolUse", "Agent", json!({ "prompt": "x" })), call)
        }
    }

    fn by(agent: &str, event: HookEvent) -> HookEvent {
        HookEvent {
            agent_id: Some(agent.into()),
            ..event
        }
    }

    #[test]
    fn an_agent_sent_to_the_background_unasked_is_a_wait_until_it_ends() {
        let mut l = Loot::default();
        l.hear(&launched("a1", "toolu_a"));
        l.hear(&tool("Stop", "", json!({})));
        assert!(l.waiting_on_own_work());
        l.hear(&prompt(&ended("toolu_a", "Agent \"x\" finished")));
        assert!(!l.waiting_on_own_work());
        assert!(l.sent.is_empty());

        // The other marker, and one that ran in the foreground.
        l.hear(&HookEvent {
            tool_response: Some(json!({ "isAsync": true })),
            ..launched("a2", "toolu_b")
        });
        assert!(l.waiting_on_own_work());
        let mut l = Loot::default();
        l.hear(&HookEvent {
            tool_response: Some(json!({ "status": "completed", "agentId": "a3" })),
            ..launched("a3", "toolu_c")
        });
        assert!(!l.waiting_on_own_work());
    }

    #[test]
    fn an_agents_own_stop_ends_it_and_nothing_else() {
        let mut l = Loot::default();
        l.hear(&with_id(background_bash(), "toolu_dev"));
        l.hear(&launched("a1", "toolu_a"));
        l.hear(&by("someone", HookEvent::synthetic("SubagentStop")));
        assert_eq!(l.outstanding, ["toolu_dev", "toolu_a"]);
        l.hear(&by("a1", HookEvent::synthetic("SubagentStop")));
        assert_eq!(l.outstanding, ["toolu_dev"]);
    }

    /// A notification that names only the agent, as Claude Code's do once
    /// the agent has waited on work of its own.
    fn told_of(agent: &str, status: &str, summary: &str) -> HookEvent {
        prompt(&format!(
            "<task-notification>\n<task-id>{agent}</task-id>\n<output-file>x</output-file>\n\
             <status>{status}</status>\n<summary>{summary}</summary>\n</task-notification>"
        ))
    }

    #[test]
    fn an_agent_that_waited_on_its_own_work_ends_by_its_own_id() {
        let waits = "Agent \"x\" is waiting on its own background work";
        let mut l = Loot::default();
        l.hear(&with_id(background_bash(), "toolu_dev"));
        l.hear(&launched("a1", "toolu_a"));
        l.hear(&by("a1", with_id(background_bash(), "toolu_nested")));
        l.hear(&by("a1", HookEvent::synthetic("SubagentStop")));
        l.hear(&prompt(&ended("toolu_a", waits)));
        l.hear(&told_of("a1", "completed", waits));
        assert_eq!(l.outstanding, ["toolu_dev", "toolu_a"]);
        l.hear(&by("a1", HookEvent::synthetic("SubagentStop")));
        l.hear(&told_of("a1", "completed", "Agent \"x\" finished"));
        assert_eq!(l.outstanding, ["toolu_dev"]);
        assert!(l.sent.is_empty());
    }

    #[test]
    fn work_cut_off_with_its_process_is_over() {
        let mut l = Loot::default();
        l.hear(&launched("a1", "toolu_a"));
        l.hear(&told_of(
            "a1",
            "stopped",
            "Background agent \"x\" didn't finish",
        ));
        assert!(!l.waiting_on_own_work());
    }

    fn messaged(response: Value, call: &str) -> HookEvent {
        HookEvent {
            tool_response: Some(response),
            ..with_id(
                tool("PostToolUse", "SendMessage", json!({ "to": "a1" })),
                call,
            )
        }
    }

    #[test]
    fn a_message_that_wakes_an_agent_sends_it_out_again() {
        let mut l = Loot::default();
        l.hear(&launched("a1", "toolu_a"));
        l.hear(&by("a1", HookEvent::synthetic("SubagentStop")));
        // Queued for one still at work, or sent to another session.
        l.hear(&messaged(
            json!({ "success": true, "queuedForAgent": true }),
            "toolu_q",
        ));
        assert!(!l.waiting_on_own_work());
        l.hear(&messaged(
            json!({ "success": true, "resumedAgentId": "a1" }),
            "toolu_m",
        ));
        assert!(l.waiting_on_own_work());
        // Its first run's word comes late.
        l.hear(&prompt(&ended("toolu_a", "Agent \"x\" finished")));
        assert!(l.waiting_on_own_work());
        l.hear(&prompt(&ended("toolu_m", "Agent \"x\" finished")));
        assert!(!l.waiting_on_own_work());
    }

    #[test]
    fn an_agent_stopped_by_its_session_is_over() {
        let stop = |hook: &str, id: &str| HookEvent {
            tool_response: Some(json!({ "task_id": id, "task_type": "local_agent" })),
            ..tool(hook, "TaskStop", json!({ "task_id": id }))
        };
        let mut l = Loot::default();
        l.hear(&launched("a1", "toolu_a"));
        l.hear(&launched("a2", "toolu_b"));
        l.hear(&stop("PostToolUse", "a1"));
        l.hear(&stop("PostToolUseFailure", "a2"));
        assert_eq!(l.outstanding, ["toolu_b"]);
    }

    #[test]
    fn an_agent_with_work_of_its_own_outlives_its_stop() {
        let mut l = Loot::default();
        l.hear(&launched("a1", "toolu_a"));
        l.hear(&by("a1", launched("a2", "toolu_nested")));
        l.hear(&by("a1", HookEvent::synthetic("SubagentStop")));
        assert_eq!(l.outstanding, ["toolu_a"]);
        l.hear(&prompt(&ended("toolu_a", "Agent \"x\" finished")));
        assert!(!l.waiting_on_own_work());
    }

    #[test]
    fn a_subagents_background_work_is_not_the_sessions() {
        let mut l = Loot::default();
        l.hear(&HookEvent {
            agent_id: Some("sub".into()),
            ..with_id(background_bash(), "toolu_sub")
        });
        l.hear(&HookEvent {
            tool_response: Some(json!({ "backgroundTaskId": null })),
            ..bash("PostToolUse", "ls")
        });
        assert!(!l.waiting_on_own_work());
    }

    #[test]
    fn a_compaction_keeps_the_work_running() {
        let mut l = Loot::default();
        l.hear(&background_bash());
        l.hear(&HookEvent {
            source: Some("compact".into()),
            ..HookEvent::synthetic("SessionStart")
        });
        assert!(l.waiting_on_own_work());
    }

    #[test]
    fn a_count_saved_by_the_old_build_still_loads() {
        let l: Loot = serde_json::from_str(r#"{ "changed": true, "outstanding": 2 }"#).unwrap();
        assert!(l.changed && l.outstanding.is_empty());
        // A tomb's `finished`, from before the tombs were removed.
        let l: Loot = serde_json::from_str(r#"{ "batch": true, "finished": true }"#).unwrap();
        assert!(l.batch);
    }

    #[test]
    fn more_ended_than_started_stays_at_nothing() {
        let mut l = Loot::default();
        l.hear(&prompt(&done(3)));
        assert!(l.outstanding.is_empty());
    }

    #[test]
    fn only_completed_failed_or_killed_notifications_end_work() {
        let text = "<task-notification><tool-use-id>a</tool-use-id><status>running</status></task-notification>            <task-notification><tool-use-id>b</tool-use-id><status>failed</status></task-notification>            <task-notification><status>completed</status></task-notification>";
        let calls: Vec<String> = ended_tasks(text).into_iter().map(|e| e.call).collect();
        assert_eq!(calls, vec!["b".to_string(), String::new()]);
        assert!(ended_tasks("no notice here").is_empty());
    }

    #[test]
    fn a_new_process_forgets_old_work() {
        let mut l = Loot::default();
        l.hear(&background_bash());
        l.hear(&HookEvent::synthetic("SessionStart"));
        assert!(!l.waiting_on_own_work());
    }

    #[test]
    fn a_stop_without_background_work_is_not_a_wait() {
        let mut l = Loot::default();
        l.hear(&tool("Stop", "", json!({})));
        assert!(!l.waiting_on_own_work());
    }

    #[test]
    fn tests_sent_to_the_background_have_not_run() {
        let mut l = Loot::default();
        l.hear(&tool(
            "PostToolUse",
            "Bash",
            json!({ "command": "cargo test", "run_in_background": true }),
        ));
        assert_eq!(l.tests, None);
    }

    #[test]
    fn a_worktree_diff_counts_as_a_change() {
        let mut l = Loot::default();
        assert_eq!(rarity(&l, true), Rarity::Magic);
        l.tests = Some(true);
        assert_eq!(rarity(&l, true), Rarity::Rare);
    }

    #[test]
    fn landed_is_unique_and_beats_a_batch() {
        let mut l = Loot::default();
        l.hear(&bash("PostToolUse", "git -C ../main merge --ff-only item"));
        assert!(l.may_land());
        l.batch = true;
        assert_eq!(rarity(&l, false), Rarity::Set);
        l.landed = true;
        assert_eq!(rarity(&l, false), Rarity::Unique);
    }

    #[test]
    fn a_batch_that_changed_nothing_stays_normal() {
        let l = Loot {
            batch: true,
            ..Loot::default()
        };
        assert_eq!(rarity(&l, false), Rarity::Normal);
    }

    #[test]
    fn a_failed_commit_is_not_a_commit() {
        let mut l = Loot::default();
        l.hear(&bash("PostToolUseFailure", "git commit -m x"));
        assert!(!l.may_land());
    }

    #[test]
    fn test_commands_are_recognised() {
        for yes in [
            "cargo test",
            "cargo nextest run",
            "RUST_LOG=1 cargo test -p core",
            "cd app && npm run test:unit",
            "pnpm test",
            "yarn t",
            "npx vitest run",
            "python -m pytest tests",
            "C:\\Python\\python.exe -m unittest",
            "go test ./...",
            "dotnet test",
            "./gradlew test",
            "make test",
            "cargo clippy; cargo test",
        ] {
            assert!(runs_tests(yes), "{yes}");
        }
        for no in [
            "cargo build",
            "npm install",
            "echo test",
            "git commit -m 'cargo test'",
            "ls tests",
            "cargo fmt --all",
        ] {
            assert!(!runs_tests(no), "{no}");
        }
    }

    #[test]
    fn commits_and_merges_are_recognised() {
        assert!(commits("git commit -m 'x'"));
        assert!(commits("git add -A && git commit -q -m x"));
        assert!(commits("git -C C:/repo merge --ff-only rarity"));
        assert!(commits("git -c user.name=x commit"));
        assert!(!commits("git status"));
        assert!(!commits("git log --grep commit"));
        assert!(!commits("echo git commit"));
    }

    #[test]
    fn loot_reads_back_from_nothing() {
        let l: Loot = serde_json::from_str("{}").unwrap();
        assert_eq!(l, Loot::default());
    }
}
