//! A Folio as plain terminal text, for a viewer that only draws a
//! terminal: the phone's Town Portal. The last blocks of the
//! conversation, tool runs folded to a line each, and an ask that waits
//! with the numbers that answer it, as the CLI's own menu shows them.

use super::{AskState, Block, Ending, Folio, Notice, StepState};

/// How many blocks from the end are shown. A phone reads the end.
const TAIL_BLOCKS: usize = 40;

const DIM: &str = "\x1b[2m";
const BOLD: &str = "\x1b[1m";
const ASK: &str = "\x1b[1;33m";
const RED: &str = "\x1b[31m";
const OFF: &str = "\x1b[0m";

/// The end of the conversation as terminal text, lines ending `\r\n`,
/// with `draft` (what waits in the composer) as the last line.
pub fn plain(folio: &Folio, draft: &str) -> String {
    let mut out = Vec::<String>::new();
    let from = folio.blocks.len().saturating_sub(TAIL_BLOCKS);
    for block in &folio.blocks[from..] {
        match block {
            Block::Prompt(text) => {
                out.push(String::new());
                for line in text.lines() {
                    out.push(format!("{BOLD}> {line}{OFF}"));
                }
            }
            Block::Images(images) => out.push(format!("{DIM}[{} image(s)]{OFF}", images.len())),
            Block::Reply(text) => {
                out.push(String::new());
                out.extend(text.lines().map(String::from));
            }
            Block::Thinking(_) => out.push(format!("{DIM}Thinking…{OFF}")),
            Block::Tools(steps) => {
                for s in steps {
                    let mark = match s.state {
                        StepState::Running => "…",
                        StepState::Done => "✓",
                        StepState::Failed => "✗",
                        StepState::Stopped => "·",
                    };
                    out.push(format!("{DIM}{mark} {} {}{OFF}", s.tool, s.summary));
                }
            }
            Block::Ask {
                summary,
                state: AskState::Waiting,
                tool,
                ..
            } => {
                out.push(String::new());
                out.push(format!("{ASK}Claude wants to use {tool}: {summary}{OFF}"));
                out.push("1. Yes".into());
                out.push("2. Yes, and don't ask again".into());
                out.push("3. No".into());
            }
            Block::Ask {
                tool, summary, state, ..
            } => {
                let said = if *state == AskState::Allowed {
                    "allowed"
                } else {
                    "not allowed"
                };
                out.push(format!("{DIM}{tool} {summary}: {said}{OFF}"));
            }
            Block::Question {
                questions,
                state: AskState::Waiting,
                ..
            } => {
                for q in questions {
                    out.push(String::new());
                    out.push(format!("{ASK}{}{OFF}", q.question));
                    for (i, o) in q.options.iter().enumerate() {
                        out.push(format!("{}. {}", i + 1, o.label));
                    }
                }
            }
            Block::Question {
                questions, answers, ..
            } => {
                for (q, a) in questions.iter().zip(answers) {
                    out.push(format!("{DIM}{} {a}{OFF}", q.question));
                }
            }
            Block::Plan {
                plan,
                state: AskState::Waiting,
                ..
            } => {
                out.push(String::new());
                out.push(format!("{ASK}Claude's plan:{OFF}"));
                out.extend(plan.lines().map(String::from));
                out.push("1. Approve".into());
                out.push("2. Approve, and accept edits".into());
                out.push("3. Keep planning".into());
            }
            Block::Plan { .. } => out.push(format!("{DIM}A plan{OFF}")),
            Block::Footer { ending, .. } => match ending {
                Ending::Done => {}
                Ending::Stopped => out.push(format!("{DIM}Stopped{OFF}")),
                Ending::Failed => out.push(format!("{RED}Ended with an error{OFF}")),
            },
            Block::Notice(n) => {
                let text = match n {
                    Notice::Compacted { .. } => "Compacted".to_string(),
                    Notice::Cleared => "Cleared".to_string(),
                    Notice::Retrying { attempt, error, .. } => {
                        format!("Retrying ({attempt}): {error}")
                    }
                    Notice::CommandOutput(t) | Notice::Refused(t) | Notice::Info(t) => t.clone(),
                    Notice::Limit { kind, status, .. } => {
                        format!("Usage limit {}: {}", kind.replace('_', " "), status.replace('_', " "))
                    }
                    Notice::Failed(why) => format!("{RED}{why}{OFF}"),
                    Notice::Login => "Not logged in: open it in the terminal and run /login".into(),
                };
                out.push(format!("{DIM}{text}{OFF}"));
            }
            Block::Raw(_) => {}
        }
    }
    if folio.busy && folio.pending_asks().is_empty() {
        out.push(format!("{DIM}Working…{OFF}"));
    }
    out.push(String::new());
    out.push(format!("> {}", draft.replace('\n', " ")));
    out.join("\r\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_waiting_ask_shows_the_numbers_that_answer_it() {
        let mut f = Folio::new();
        f.push_prompt("list it");
        let ask = serde_json::json!({"type": "control_request", "request_id": "b1",
            "request": {"subtype": "can_use_tool", "tool_name": "Bash",
                "input": {"command": "ls"}}});
        f.feed(&ask.to_string());
        let text = plain(&f, "half typ");
        assert!(text.contains("> list it"), "{text}");
        assert!(text.contains("Claude wants to use Bash"), "{text}");
        assert!(text.contains("1. Yes\r\n2. Yes, and don't ask again\r\n3. No"));
        assert!(text.ends_with("> half typ"));
        assert!(!text.contains("Working"), "an ask waits on the human");
    }
}
