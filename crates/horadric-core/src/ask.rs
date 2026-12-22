//! What a waiting session asks the human, so a phone can show the question
//! and answer it with a tap. Built from hook payloads only: the tool and
//! its input for a permission, AskUserQuestion's input for a question.

use std::time::SystemTime;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::session::{Phase, WaitReason};

/// The most of a command or a question a phone is sent. A heredoc can run
/// to pages, and a card shows a few lines.
pub const DETAIL_MAX: usize = 2000;

/// Escape, which turns down a permission or leaves a question unanswered
/// on Claude Code's prompt.
const ESC: &str = "\u{1b}";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Kind {
    /// May it run a tool.
    Permission,
    /// AskUserQuestion: pick one of its choices.
    Question,
    /// Anything else it waits on, answered by typing.
    Input,
}

impl Kind {
    pub fn word(&self) -> &'static str {
        match self {
            Kind::Permission => "permission",
            Kind::Question => "question",
            Kind::Input => "input",
        }
    }
}

/// A choice on the agent's prompt, and what to type to pick it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Choice {
    pub label: String,
    pub keys: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Ask {
    pub kind: Kind,
    pub tool: Option<String>,
    /// What it is about: the command, the path, the question.
    pub detail: String,
    pub options: Vec<Choice>,
    /// When it began waiting.
    pub since: SystemTime,
}

impl Ask {
    /// A permission prompt for `tool` given `input`. `always` says Claude
    /// Code offered to stop asking (the hook's `permission_suggestions`),
    /// which puts a second choice between Yes and No.
    pub fn permission(tool: &str, input: Option<&Value>, always: bool, since: SystemTime) -> Ask {
        if tool == "AskUserQuestion" {
            if let Some(q) = input.and_then(|i| Ask::question(i, since)) {
                return q;
            }
        }
        // A plan's prompt has choices of its own, which a phone answers on
        // the terminal.
        let options = if tool == "ExitPlanMode" {
            Vec::new()
        } else {
            let mut o = vec![choice("Yes", "1")];
            if always {
                o.push(choice("Always", "2"));
            }
            o.push(choice("No", ESC));
            o
        };
        Ask {
            kind: Kind::Permission,
            tool: (!tool.is_empty()).then(|| tool.to_string()),
            detail: input.map(|i| detail(tool, i)).unwrap_or_default(),
            options,
            since,
        }
    }

    /// AskUserQuestion's first question, one choice a option, each picked
    /// by its number. Several questions or several answers to one have no
    /// choices: there a digit only ticks a box or answers the first tab, so
    /// the phone answers on the terminal.
    pub fn question(input: &Value, since: SystemTime) -> Option<Ask> {
        let all = input.get("questions")?.as_array()?;
        let q = all.first()?;
        let text = q.get("question").and_then(Value::as_str).unwrap_or("");
        let simple = all.len() == 1 && q.get("multiSelect") != Some(&Value::Bool(true));
        let options = q
            .get("options")
            .and_then(Value::as_array)
            .filter(|_| simple)
            .map(|list| {
                list.iter()
                    .filter_map(|o| o.get("label").and_then(Value::as_str))
                    .enumerate()
                    .map(|(i, label)| choice(label, &(i + 1).to_string()))
                    .collect()
            })
            .unwrap_or_default();
        Some(Ask {
            kind: Kind::Question,
            tool: Some("AskUserQuestion".into()),
            detail: cut(text),
            options,
            since,
        })
    }

    /// Waits for the human to type: a question in its own words, or a
    /// dialog the phone cannot draw.
    pub fn input(detail: &str, since: SystemTime) -> Ask {
        Ask {
            kind: Kind::Input,
            tool: None,
            detail: cut(detail),
            options: Vec::new(),
            since,
        }
    }

    /// Whether a terminal in `phase` shows a prompt that takes keys, so
    /// that text typed there, or the Enter behind it, could choose on it.
    /// A question put in plain words is not one: the reply is typed.
    pub fn takes_keys(phase: &Phase, ask: Option<&Ask>) -> bool {
        match phase {
            Phase::Waiting(WaitReason::Permission | WaitReason::Dialog) => true,
            Phase::Waiting(WaitReason::Input) => ask.is_some_and(|a| a.kind != Kind::Input),
            _ => false,
        }
    }

    /// The choice `text` is and nothing more: its name, its number, or a
    /// yes, a no or an always in English or Danish. None for any other
    /// words, which are a message and must choose nothing.
    pub fn answered_by(&self, text: &str) -> Option<Choice> {
        let said = bare(text);
        if said.is_empty() || self.kind == Kind::Input {
            return None;
        }
        if let Some(c) = (self.options.iter()).find(|c| {
            bare(&c.label) == said || bare(c.label.split('(').next().unwrap_or_default()) == said
        }) {
            return Some(c.clone());
        }
        if let Some(n) = number(&said) {
            return match self.options.get(n - 1) {
                // The number as the prompt itself counts, which may offer a
                // choice the hook did not tell of.
                Some(c) => Some(choice(&c.label, &n.to_string())),
                None if self.options.is_empty() || self.kind == Kind::Permission => {
                    Some(choice(&n.to_string(), &n.to_string()))
                }
                None => None,
            };
        }
        let sense = sense(text)?;
        let mut same = (self.options.iter()).filter(|c| {
            let first = c
                .label
                .split([',', '(', '.', ':'])
                .next()
                .unwrap_or_default();
            self::sense(first) == Some(sense)
        });
        match (same.next(), same.next(), sense) {
            (Some(c), None, _) => Some(c.clone()),
            // A plan's prompt, whose choices no hook tells.
            (None, _, Sense::Yes) if self.unnamed() => Some(choice("Yes", "1")),
            (None, _, Sense::No) if self.unnamed() => Some(choice("No", ESC)),
            _ => None,
        }
    }

    fn unnamed(&self) -> bool {
        self.options.is_empty() && self.kind == Kind::Permission
    }

    /// What is asked and what it can be answered with, to be told on.
    pub fn told(&self) -> String {
        let tool = match (&self.tool, &self.kind) {
            (Some(t), Kind::Permission) => format!("May it use {t}? "),
            _ => String::new(),
        };
        let names: Vec<&str> = self.options.iter().map(|c| c.label.as_str()).collect();
        let choices = match names.is_empty() {
            true => String::new(),
            false => format!(" Choices: {}.", names.join(", ")),
        };
        format!("{tool}{}{choices}", self.detail).trim().to_string()
    }

    /// As a phone is sent it, `since` in Unix seconds.
    pub fn to_json(&self) -> Value {
        let options: Vec<Value> = self
            .options
            .iter()
            .map(|c| json!({"label": c.label, "keys": c.keys}))
            .collect();
        let since = self
            .since
            .duration_since(SystemTime::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        json!({
            "kind": self.kind.word(),
            "tool": self.tool,
            "detail": self.detail,
            "options": options,
            "since": since,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Sense {
    Yes,
    No,
    Always,
}

/// Lower case, with only single spaces between the words.
fn bare(text: &str) -> String {
    let text = text.to_lowercase().replace(['\'', '\u{2019}'], "");
    let words: Vec<&str> = (text.split(|c: char| !c.is_alphanumeric()))
        .filter(|w| !w.is_empty())
        .collect();
    words.join(" ")
}

/// A choice's number, from 1 to 9, alone or with a word that says it is one.
fn number(said: &str) -> Option<usize> {
    let n = said.rsplit_once(' ').map_or(Some(said), |(before, n)| {
        let of = ["option", "choice", "number", "valg", "nummer", "mulighed"];
        of.contains(&before).then_some(n)
    })?;
    n.parse().ok().filter(|n| (1..=9).contains(n))
}

/// Whether `text` says yes, no or always and nothing else: every part of
/// it does, and they agree. "No, use port 80" is more than a no.
pub(crate) fn sense(text: &str) -> Option<Sense> {
    let mut parts = (text.split([',', '.', '!', ';', '\n']))
        .map(bare)
        .filter(|p| !p.is_empty())
        .map(|p| match p.as_str() {
            "yes" | "y" | "yeah" | "yep" | "yup" | "sure" | "ok" | "okay" | "allow" | "approve"
            | "approved" | "go ahead" | "do it" | "yes please" | "please do" | "allow it"
            | "approve it" | "yes go ahead" | "yes do it" | "ja" | "jo" | "jep" | "ja tak"
            | "tillad" | "godkend" | "tillad det" | "godkend det" | "gør det" | "ja gør det" => {
                Some(Sense::Yes)
            }
            "no" | "n" | "nope" | "deny" | "refuse" | "reject" | "decline" | "no thanks"
            | "no thank you" | "dont" | "dont do it" | "nej" | "næ" | "nej tak" | "afvis"
            | "lad være" => Some(Sense::No),
            "always" | "yes always" | "always allow" | "allow always" | "dont ask again"
            | "altid" | "ja altid" | "tillad altid" | "spørg ikke igen" => Some(Sense::Always),
            _ => None,
        });
    let mut sense = parts.next()??;
    for next in parts {
        sense = match (sense, next?) {
            (a, b) if a == b => a,
            // "Yes, always."
            (Sense::Yes, Sense::Always) => Sense::Always,
            _ => return None,
        };
    }
    Some(sense)
}

fn choice(label: &str, keys: &str) -> Choice {
    Choice {
        label: label.to_string(),
        keys: keys.to_string(),
    }
}

/// What a tool's input says a human needs to decide: the command for a
/// shell, the path for an edit, the address for a fetch. A tool this does
/// not know shows its first text field, or the input as JSON.
pub fn detail(tool: &str, input: &Value) -> String {
    let field = |name: &str| input.get(name).and_then(Value::as_str);
    let known = match tool {
        "Bash" | "PowerShell" => field("command"),
        "Edit" | "MultiEdit" | "Write" | "Read" => field("file_path"),
        "NotebookEdit" => field("notebook_path"),
        "ExitPlanMode" => field("plan"),
        "WebFetch" => field("url"),
        "WebSearch" => field("query"),
        "Glob" | "Grep" => field("pattern"),
        "Task" | "Agent" => field("description"),
        _ => None,
    };
    let text = match known {
        Some(t) => t.to_string(),
        None => match input
            .as_object()
            .and_then(|o| o.values().find_map(Value::as_str))
        {
            Some(t) => t.to_string(),
            None if input.is_null() => String::new(),
            None => input.to_string(),
        },
    };
    cut(&text)
}

/// The most of a tool's input [`whole`] gives, in characters: what one
/// answer of a tool may hold.
const WHOLE_MAX: usize = 40_000;

/// All of what a permission prompt is about: the tool and every field of
/// its input, where [`detail`] names only the one a human knows it by.
pub fn whole(tool: &str, input: &Value) -> String {
    let mut out = tool.to_string();
    let plain = |v: &Value| v.as_str().map_or_else(|| v.to_string(), str::to_string);
    match input.as_object() {
        Some(fields) => {
            for (name, v) in fields {
                out.push_str(&format!("\n{name}: {}", plain(v)));
            }
        }
        None if input.is_null() => {}
        None => out.push_str(&format!("\n{}", plain(input))),
    }
    let count = out.chars().count();
    if count <= WHOLE_MAX {
        return out;
    }
    let half = WHOLE_MAX / 2;
    let head: String = out.chars().take(half).collect();
    let tail: String = out.chars().skip(count - half).collect();
    format!(
        "{head}\n[{} characters are left out here and can not be read: say no and ask for smaller \
         steps if they matter]\n{tail}",
        count - 2 * half
    )
}

/// At most [`DETAIL_MAX`] characters, with an ellipsis when cut.
fn cut(text: &str) -> String {
    let text = text.trim();
    match text.char_indices().nth(DETAIL_MAX) {
        Some((at, _)) => format!("{}…", &text[..at]),
        None => text.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t0() -> SystemTime {
        SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_760_000_000)
    }

    #[test]
    fn a_shell_permission_shows_the_command() {
        let a = Ask::permission(
            "Bash",
            Some(&json!({"command": "rm -rf target"})),
            false,
            t0(),
        );
        assert_eq!(a.kind, Kind::Permission);
        assert_eq!(a.tool.as_deref(), Some("Bash"));
        assert_eq!(a.detail, "rm -rf target");
        let keys: Vec<_> = a
            .options
            .iter()
            .map(|c| (c.label.as_str(), c.keys.as_str()))
            .collect();
        assert_eq!(keys, [("Yes", "1"), ("No", "\u{1b}")]);
    }

    #[test]
    fn always_is_offered_only_when_claude_offers_it() {
        let a = Ask::permission("Edit", Some(&json!({"file_path": "src/a.rs"})), true, t0());
        assert_eq!(a.detail, "src/a.rs");
        let labels: Vec<_> = a.options.iter().map(|c| c.label.as_str()).collect();
        assert_eq!(labels, ["Yes", "Always", "No"]);
        assert_eq!(a.options[1].keys, "2");
    }

    #[test]
    fn only_words_that_are_an_answer_choose() {
        let keys = |a: &Ask, said: &str| a.answered_by(said).map(|c| c.keys);
        let may = Ask::permission("Bash", Some(&json!({"command": "ls"})), true, t0());
        for yes in ["Yes.", "ja", "Ja tak!", "Yes, go ahead", "1", "option 1"] {
            assert_eq!(keys(&may, yes).as_deref(), Some("1"), "{yes}");
        }
        for no in ["no", "Nej", "nej tak"] {
            assert_eq!(keys(&may, no).as_deref(), Some(ESC), "{no}");
        }
        for always in ["always", "Ja, altid", "2"] {
            assert_eq!(keys(&may, always).as_deref(), Some("2"), "{always}");
        }
        // The prompt counts its own choices.
        assert_eq!(keys(&may, "3").as_deref(), Some("3"));
        for message in [
            "No, use port 80",
            "Yes, but run the tests first",
            "Also fix the footer",
            "10",
            "",
        ] {
            assert_eq!(keys(&may, message), None, "{message}");
        }
        // Always was not offered.
        let once = Ask::permission("Bash", None, false, t0());
        assert_eq!(keys(&once, "always"), None);
        // A plan's choices are not known.
        let plan = Ask::permission("ExitPlanMode", None, false, t0());
        assert_eq!(keys(&plan, "yes").as_deref(), Some("1"));
        assert_eq!(keys(&plan, "nej").as_deref(), Some(ESC));

        let which = |options: Value| {
            let q = json!({"questions": [{"question": "Which?", "options": options}]});
            Ask::question(&q, t0()).unwrap()
        };
        let color = which(json!([{"label": "Red (Recommended)"}, {"label": "No preference"}]));
        assert_eq!(keys(&color, "red").as_deref(), Some("1"));
        assert_eq!(keys(&color, "2").as_deref(), Some("2"));
        for none in ["no", "yes", "3", "blue"] {
            assert_eq!(keys(&color, none), None, "{none}");
        }
        let go = which(json!([{"label": "Yes, ship it"}, {"label": "Nej"}]));
        assert_eq!(keys(&go, "ja").as_deref(), Some("1"));
        assert_eq!(keys(&go, "no").as_deref(), Some("2"));
    }

    #[test]
    fn a_question_in_plain_words_is_answered_by_typing() {
        let waits = |r| Phase::Waiting(r);
        let words = Ask::input("Which port?", t0());
        assert!(!Ask::takes_keys(&waits(WaitReason::Input), Some(&words)));
        assert!(!Ask::takes_keys(&Phase::Working, None));
        assert!(!Ask::takes_keys(
            &waits(WaitReason::Error("x".into())),
            None
        ));
        assert!(Ask::takes_keys(&waits(WaitReason::Permission), None));
        assert!(Ask::takes_keys(&waits(WaitReason::Dialog), Some(&words)));
        assert_eq!(words.answered_by("yes"), None);
    }

    #[test]
    fn each_tool_shows_what_matters_about_it() {
        assert_eq!(
            detail("Write", &json!({"file_path": "x.md", "content": "big"})),
            "x.md"
        );
        assert_eq!(
            detail("WebFetch", &json!({"url": "https://a.b", "prompt": "p"})),
            "https://a.b"
        );
        assert_eq!(
            detail("NotebookEdit", &json!({"notebook_path": "n.ipynb"})),
            "n.ipynb"
        );
        assert_eq!(
            detail("mcp__x__go", &json!({"n": 1, "to": "there"})),
            "there"
        );
        assert_eq!(detail("mcp__x__go", &json!({"n": 1})), r#"{"n":1}"#);
        assert_eq!(detail("Bash", &Value::Null), "");
    }

    #[test]
    fn a_long_detail_is_cut() {
        let long = "x".repeat(DETAIL_MAX + 10);
        let d = detail("Bash", &json!({ "command": long }));
        assert_eq!(d.chars().count(), DETAIL_MAX + 1);
        assert!(d.ends_with('…'));
    }

    #[test]
    fn a_question_has_a_choice_a_option_picked_by_number() {
        let input = json!({"questions": [
            {"question": "Which colour?", "header": "Colour", "multiSelect": false,
             "options": [{"label": "Red", "description": "warm"}, {"label": "Blue", "description": "cold"}]}
        ]});
        let a = Ask::permission("AskUserQuestion", Some(&input), false, t0());
        assert_eq!(a.kind, Kind::Question);
        assert_eq!(a.detail, "Which colour?");
        let keys: Vec<_> = a
            .options
            .iter()
            .map(|c| (c.label.as_str(), c.keys.as_str()))
            .collect();
        assert_eq!(keys, [("Red", "1"), ("Blue", "2")]);
    }

    #[test]
    fn several_questions_or_answers_are_answered_on_the_terminal() {
        let one = |multi: bool| json!({"question": "Which?", "multiSelect": multi, "options": [{"label": "A"}]});
        let multi = Ask::question(&json!({"questions": [one(true)]}), t0()).unwrap();
        assert_eq!((multi.detail.as_str(), multi.options.len()), ("Which?", 0));
        let two = Ask::question(&json!({"questions": [one(false), one(false)]}), t0()).unwrap();
        assert!(two.options.is_empty());
        assert_eq!(
            Ask::question(&json!({"questions": [one(false)]}), t0())
                .unwrap()
                .options
                .len(),
            1
        );
    }

    #[test]
    fn a_plan_shows_the_plan_and_has_no_yes_or_no() {
        let a = Ask::permission(
            "ExitPlanMode",
            Some(&json!({"plan": "1. Do it"})),
            true,
            t0(),
        );
        assert_eq!((a.detail.as_str(), a.options.len()), ("1. Do it", 0));
    }

    #[test]
    fn a_question_without_questions_is_a_plain_permission() {
        let a = Ask::permission("AskUserQuestion", Some(&json!({})), false, t0());
        assert_eq!(a.kind, Kind::Permission);
    }

    #[test]
    fn the_json_has_every_field() {
        let a = Ask::input("  Which branch?  ", t0());
        assert_eq!(
            a.to_json(),
            json!({"kind": "input", "tool": null, "detail": "Which branch?", "options": [], "since": 1_760_000_000u64})
        );
    }
}
