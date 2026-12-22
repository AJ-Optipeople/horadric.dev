//! The prompts a session's terminal shows and has not had answered, the
//! one on the screen first. Kept until the tool call each is about ends:
//! with two tools at once, or a subagent beside the main loop, a hook of
//! one says nothing about the prompt of the other, and text typed at a
//! prompt taken for gone would choose on it.

use std::time::SystemTime;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::ask::{whole, Ask, Kind};
use crate::event::HookEvent;
use crate::session::{waiting_on, Phase, WaitReason};

/// How many calls under way are remembered, for a prompt to know which is
/// its own.
const CALLS: usize = 64;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Prompt {
    pub ask: Ask,
    /// All it is about ([`crate::ask::whole`]), empty where no hook told.
    #[serde(default)]
    pub whole: String,
    /// What the tile says meanwhile.
    pub line: String,
    pub tool: Option<String>,
    /// The subagent that asks, None for the main loop.
    agent: Option<String>,
    /// Its tool call: the id where a hook told it, and its input's hash.
    call: Option<String>,
    input: Option<u64>,
    /// An MCP server's form, which no tool call ends.
    dialog: bool,
    /// The app's own word for a Folio, whose hooks say it once more.
    from_app: bool,
    /// Answered here; its tool still runs.
    answered: bool,
    /// A Tab at a permission opens a field for words, digits among them.
    amended: bool,
}

impl Prompt {
    pub fn phase(&self) -> Phase {
        Phase::Waiting(match self.dialog {
            true => WaitReason::Dialog,
            false => WaitReason::Permission,
        })
    }

    pub fn of_main(&self) -> bool {
        self.agent.is_none()
    }

    /// What tells a permission prompt from every other, for an answer to
    /// name the one it was made for: its tool call's id, else when it came
    /// up. None for one nobody may answer unseen: a question, a plan, a
    /// form, one whose call no hook told, and one the human has a field
    /// open on, where the key for yes would only be typed.
    pub fn id(&self) -> Option<String> {
        if self.dialog || self.answered || self.amended || self.vague() || !self.plain() {
            return None;
        }
        Some(self.call.clone().unwrap_or_else(|| {
            let at = self.ask.since.duration_since(SystemTime::UNIX_EPOCH);
            format!("at-{}", at.map_or(0, |d| d.as_millis()))
        }))
    }

    /// Only a notification told of it, so nothing says which call it is.
    fn vague(&self) -> bool {
        !self.dialog && self.call.is_none() && self.input.is_none() && !self.from_app
    }

    /// Whether `e`, a tool call's end, is the end of this one's.
    fn ends_with(&self, e: &HookEvent) -> bool {
        if self.dialog {
            return false;
        }
        if self.vague() && self.tool.is_none() {
            return true;
        }
        if let (Some(a), Some(b)) = (&self.call, &e.tool_use_id) {
            return a == b;
        }
        let Some(tool) = &e.tool_name else {
            return agent(e) == self.agent;
        };
        // An answered question comes back with the answers in its input.
        let same_input = match (self.input, e.tool_input.as_ref().map(hash)) {
            (Some(a), Some(b)) => a == b || tool == "AskUserQuestion",
            _ => true,
        };
        (agent(e) == self.agent || self.vague() || self.from_app)
            && self.tool.as_ref() == Some(tool)
            && same_input
    }

    /// Whether the keys `bytes`, typed at it by hand, answer it. Only a
    /// permission's digits and Enter do: a question's may tick a box or
    /// open a field, and its tool ends at once when it is answered.
    fn settled_by(&mut self, bytes: &[u8]) -> bool {
        match bytes {
            b"\x1b" | b"\x03" | b"\x1b[27u" => true,
            b"\r" | b"\x1b[13u" => self.plain(),
            b"\t" => {
                self.amended = true;
                false
            }
            [b'1'..=b'9'] => self.plain() && !self.amended,
            _ => false,
        }
    }

    fn plain(&self) -> bool {
        self.ask.kind == Kind::Permission && !self.ask.options.is_empty()
    }
}

#[derive(Debug, Clone, PartialEq)]
struct Call {
    id: String,
    agent: Option<String>,
    tool: Option<String>,
    input: Option<u64>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Prompts {
    list: Vec<Prompt>,
    calls: Vec<Call>,
}

fn hash(input: &Value) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    input.to_string().hash(&mut h);
    h.finish()
}

fn agent(e: &HookEvent) -> Option<String> {
    e.agent_id.clone().filter(|a| !a.is_empty())
}

impl Prompts {
    /// The one on the screen.
    pub fn showing(&self) -> Option<&Prompt> {
        self.list.iter().find(|p| !p.answered)
    }

    /// Every prompt not answered yet, to be saved.
    pub fn open(&self) -> Vec<Prompt> {
        self.list.iter().filter(|p| !p.answered).cloned().collect()
    }

    pub fn restore(&mut self, open: Vec<Prompt>) {
        self.list = open;
    }

    pub fn clear(&mut self) {
        self.list.clear();
        self.calls.clear();
    }

    /// The one on the screen was answered. Its tool may still run for
    /// long, so it stays known, but asks nothing more.
    pub fn answered(&mut self) -> bool {
        let front = self.list.iter_mut().find(|p| !p.answered);
        front.map(|p| p.answered = true).is_some()
    }

    /// Keys typed at the terminal by hand. True when they answered it.
    pub fn typed(&mut self, bytes: &[u8]) -> bool {
        let front = self.list.iter_mut().find(|p| !p.answered);
        front.is_some_and(|p| p.settled_by(bytes)) && self.answered()
    }

    /// Drops those before the one that asks for `tool` with `input`. True
    /// when that was any.
    pub fn begin_at(&mut self, tool: &str, input: &Value) -> bool {
        let input = Some(hash(input));
        let is = |p: &Prompt| !p.answered && p.input == input && p.tool.as_deref() == Some(tool);
        match self.list.iter().position(is) {
            Some(i) => self.list.drain(..i).count() > 0,
            None => false,
        }
    }

    fn end_of(&mut self, agent: &Option<String>) {
        self.list.retain(|p| p.agent != *agent);
        self.calls.retain(|c| c.agent != *agent);
    }

    /// Takes in a hook, a subagent's too. `kind` is what the subagent it
    /// comes from is called.
    pub fn hear(&mut self, e: &HookEvent, kind: Option<&str>, now: SystemTime) {
        let who = agent(e);
        // The app says it of a session whose stream it reads, which knows
        // of every prompt.
        let from_app = e.session_id.is_empty();
        match e.hook_event_name.as_str() {
            "PreToolUse" if from_app => self.clear(),
            "PreToolUse" => {
                self.list.retain(|p| !p.vague());
                if let Some(id) = &e.tool_use_id {
                    if self.calls.len() >= CALLS {
                        self.calls.remove(0);
                    }
                    self.calls.push(Call {
                        id: id.clone(),
                        agent: who,
                        tool: e.tool_name.clone(),
                        input: e.tool_input.as_ref().map(hash),
                    });
                }
            }
            "PostToolUse" | "PostToolUseFailure" | "PermissionDenied" => {
                self.list.retain(|p| !p.ends_with(e));
                if let Some(id) = &e.tool_use_id {
                    self.calls.retain(|c| c.id != *id);
                }
            }
            "PermissionRequest" => self.asks(e, kind, now),
            "SubagentStop" if who.is_some() => self.end_of(&who),
            "Stop" | "StopFailure" | "UserPromptSubmit" | "Interrupt" | "StopCancelled"
                if who.is_none() =>
            {
                match from_app {
                    true => self.clear(),
                    false => self.end_of(&None),
                }
                // A form belongs to no one's call.
                self.list.retain(|p| !p.dialog);
            }
            "SessionStart" if e.source.as_deref() == Some("compact") => {}
            "SessionStart" | "SessionEnd" | HookEvent::REGISTER | HookEvent::PAUSE => self.clear(),
            HookEvent::AGENTS => {
                let over = |id: &str| {
                    e.agents.iter().flatten().any(|a| {
                        a.agent_id == id
                            && matches!(a.status.as_str(), "completed" | "failed" | "killed")
                    })
                };
                self.list.retain(|p| !p.agent.as_deref().is_some_and(over));
            }
            "Notification" => {
                if let Some("elicitation_complete" | "elicitation_response") =
                    e.notification_type.as_deref()
                {
                    self.list.retain(|p| !p.dialog);
                }
            }
            _ => {}
        }
    }

    fn asks(&mut self, e: &HookEvent, kind: Option<&str>, now: SystemTime) {
        let who = agent(e);
        let tool = e.tool_name.clone();
        let input = e.tool_input.as_ref().map(hash);
        let from_app = e.session_id.is_empty();
        let call = e.tool_use_id.clone().or_else(|| {
            let taken = |c: &Call| self.list.iter().any(|p| p.call.as_ref() == Some(&c.id));
            (self.calls.iter())
                .find(|c| c.agent == who && c.tool == tool && c.input == input && !taken(c))
                .map(|c| c.id.clone())
        });
        let always = (e.permission_suggestions.as_ref())
            .and_then(Value::as_array)
            .is_some_and(|s| !s.is_empty());
        let name = tool.as_deref().unwrap_or_default();
        let line = match kind {
            Some(k) => format!("{k} {}", waiting_on(name)),
            None => waiting_on(name),
        };
        let new = Prompt {
            ask: Ask::permission(name, e.tool_input.as_ref(), always, now),
            whole: (e.tool_input.as_ref()).map_or_else(String::new, |i| whole(name, i)),
            line,
            tool,
            agent: who,
            call,
            input,
            dialog: false,
            from_app,
            answered: false,
            amended: false,
        };
        // Told twice: by a notification first, or by the app and a hook.
        let same = |p: &Prompt| {
            !p.dialog
                && !p.answered
                && (p.vague() && p.tool.as_ref().is_none_or(|t| Some(t) == new.tool.as_ref())
                    || (p.from_app || from_app) && p.tool == new.tool && p.input == new.input)
        };
        match self.list.iter().position(same) {
            Some(i) if from_app => {
                // The stream's oldest ask is the one on its card.
                self.list.drain(..i);
            }
            Some(i) => self.list[i] = new,
            None => {
                if from_app {
                    self.list.clear();
                }
                self.list.push(new);
            }
        }
    }

    /// A notification told of a prompt, which most often a
    /// `PermissionRequest` did first. `ask` None makes a permission's.
    pub fn notified(&mut self, tool: Option<&str>, line: String, ask: Ask, dialog: bool) {
        // One comes late too, after its prompt was answered.
        let known = self.list.iter().any(|p| p.dialog == dialog);
        if known {
            return;
        }
        self.list.push(Prompt {
            ask,
            whole: String::new(),
            line,
            tool: tool.map(str::to_string),
            agent: None,
            call: None,
            input: None,
            dialog,
            from_app: false,
            answered: false,
            amended: false,
        });
    }
}

/// Whether a terminal attached to again surely shows no prompt.
/// `mid_turn` is what its transcript says, `agents` that it has some at
/// work, `rested` that it was at rest when the state was last written. A
/// turn over in the transcript has no call left to ask about; one never
/// begun has none either, but a transcript that can not be read says
/// nothing.
pub fn at_rest(mid_turn: Option<bool>, agents: bool, rested: bool) -> bool {
    !agents && mid_turn.map_or(rested, |m| !m)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn e(name: &str, agent: &str, tool: &str, id: &str, input: &str) -> HookEvent {
        HookEvent {
            session_id: "c1".into(),
            hook_event_name: name.into(),
            agent_id: (!agent.is_empty()).then(|| agent.into()),
            tool_name: (!tool.is_empty()).then(|| tool.into()),
            tool_use_id: (!id.is_empty()).then(|| id.into()),
            tool_input: (!input.is_empty()).then(|| json!({ "command": input })),
            ..HookEvent::synthetic(name)
        }
    }

    fn heard(all: &[HookEvent]) -> Prompts {
        let mut p = Prompts::default();
        for e in all {
            p.hear(e, None, SystemTime::now());
        }
        p
    }

    fn detail(p: &Prompts) -> Option<&str> {
        p.showing().map(|p| p.ask.detail.as_str())
    }

    #[test]
    fn a_prompt_stands_until_its_own_call_ends() {
        let mut p = heard(&[
            e("PreToolUse", "", "Bash", "a", "rm"),
            e("PreToolUse", "", "Bash", "b", "ls"),
            e("PermissionRequest", "", "Bash", "", "rm"),
            e("PostToolUse", "", "Bash", "b", "ls"),
            e("PreToolUse", "", "Read", "c", "x"),
            e("PostToolUseFailure", "", "Read", "c", "x"),
        ]);
        assert_eq!(detail(&p), Some("rm"));
        p.hear(
            &e("PostToolUse", "", "Bash", "a", "rm"),
            None,
            SystemTime::now(),
        );
        assert_eq!(detail(&p), None);
    }

    #[test]
    fn two_prompts_show_one_after_the_other() {
        let now = SystemTime::now();
        let mut p = heard(&[
            e("PermissionRequest", "", "Bash", "", "rm"),
            e("PermissionRequest", "s1", "Bash", "", "mv"),
        ]);
        assert_eq!(detail(&p), Some("rm"));
        assert!(p.answered());
        assert_eq!(detail(&p), Some("mv"));
        // The main loop's turn over, the subagent's prompt still stands.
        p.hear(&e("Stop", "", "", "", ""), None, now);
        assert_eq!(detail(&p), Some("mv"));
        p.hear(&e("SubagentStop", "s1", "", "", ""), None, now);
        assert_eq!(detail(&p), None);
    }

    #[test]
    fn one_answered_does_not_come_back_with_a_late_notification() {
        let mut p = heard(&[e("PermissionRequest", "", "Bash", "", "rm")]);
        p.answered();
        let ask = Ask::permission("Bash", None, false, SystemTime::now());
        p.notified(None, "x".into(), ask, false);
        assert!(p.showing().is_none());
    }

    #[test]
    fn keys_by_hand_answer_a_permission_and_no_draft_does() {
        let may = || heard(&[e("PermissionRequest", "", "Bash", "", "rm")]);
        for key in [&b"1"[..], b"\r", b"\x1b", b"\x03"] {
            assert!(may().typed(key), "{key:?}");
        }
        for key in [&b"\x1b[A"[..], b"a", b"\x1b[200~1\x1b[201~"] {
            assert!(!may().typed(key), "{key:?}");
        }
        let mut p = may();
        p.typed(b"\t");
        assert!(!p.typed(b"1") && p.typed(b"\r"));
    }

    #[test]
    fn a_permission_is_known_by_its_call_and_told_whole() {
        let id = |p: &Prompts| p.showing().and_then(Prompt::id);
        let mut p = heard(&[
            e("PreToolUse", "", "Bash", "a", "rm"),
            e("PermissionRequest", "", "Bash", "", "rm"),
            e("PreToolUse", "s1", "Bash", "b", "rm"),
            e("PermissionRequest", "s1", "Bash", "", "rm"),
        ]);
        assert_eq!(id(&p).as_deref(), Some("a"));
        assert_eq!(p.showing().unwrap().whole, "Bash\ncommand: rm");
        p.answered();
        // The subagent's, the same command and yet another prompt.
        assert_eq!(id(&p).as_deref(), Some("b"));
        // The human opened its field for words, so it is theirs.
        p.typed(b"\t");
        assert_eq!(id(&p), None);

        let p = heard(&[e("PermissionRequest", "", "Bash", "", "rm")]);
        assert!(id(&p).unwrap().starts_with("at-"));
        assert_eq!(
            id(&heard(&[e(
                "PermissionRequest",
                "",
                "ExitPlanMode",
                "",
                "x"
            )])),
            None
        );
        // Only a notification told of it: nobody knows the command.
        let mut p = Prompts::default();
        let ask = Ask::permission("Bash", None, false, SystemTime::now());
        p.notified(Some("Bash"), "x".into(), ask, false);
        assert_eq!(id(&p), None);
    }

    #[test]
    fn a_reload_knows_a_terminal_at_rest_only_by_a_sure_sign() {
        assert!(at_rest(Some(false), false, false));
        assert!(at_rest(None, false, true));
        assert!(!at_rest(None, false, false));
        assert!(!at_rest(Some(true), false, true));
        assert!(!at_rest(Some(false), true, true));
    }
}
