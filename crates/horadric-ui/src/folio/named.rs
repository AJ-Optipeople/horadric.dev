//! A chat's cards by name, for the Hireling: comments on the lines of an
//! edit it proposes, the edit changed before it is let through, an MCP
//! server's form, and the buttons beside each MCP server.

use horadric_core::folio::{edit_text, AskState, Block, ElicitAction, FileEdit, Reply};

use super::comments::{self, DiffRow};
use super::mcp::{self, Do};
use super::{answer_with, redraw, select, with, Chat};

/// The most of an edit's text or lines an answer repeats, in characters.
const SHOWN: usize = 6000;

const NO_EDIT: &str = "It proposes no edit now.";

/// The oldest edit session `key`'s chat waits on: its request, tool and
/// input.
fn edit_of(c: &Chat) -> Option<(String, String, serde_json::Value)> {
    c.folio.blocks.iter().find_map(|b| match b {
        Block::Ask {
            request_id,
            tool,
            input,
            state: AskState::Waiting,
            ..
        } if FileEdit::from_input(tool, input).is_some() => {
            Some((request_id.clone(), tool.clone(), input.clone()))
        }
        _ => None,
    })
}

fn waits_still(key: &str, req: &str) -> bool {
    with(key, |c| {
        c.folio.blocks.iter().any(|b| match b {
            Block::Ask {
                request_id,
                state: AskState::Waiting,
                ..
            } => request_id == req,
            Block::Elicitation(e) => e.state == AskState::Waiting && e.request_id == req,
            _ => false,
        })
    })
    .unwrap_or(true)
}

/// `done` when the chat no longer waits on `req`, else what went wrong.
fn went(key: &str, req: &str, done: String) -> Result<String, String> {
    match waits_still(key, req) {
        false => Ok(done),
        true => Err("The answer did not arrive: its Claude is not running.".into()),
    }
}

fn cut(text: &str) -> String {
    match text.char_indices().nth(SHOWN) {
        Some((at, _)) => format!("{}\n(cut here)", &text[..at]),
        None => text.to_string(),
    }
}

/// Sends the edit session `key`'s chat proposes back with comments on its
/// lines, each "42: words" or "42 to 44: words", and `also` as the reason.
/// Comments the human left on it go along.
pub fn comment_edit(key: &str, said: &[String], also: &str) -> Result<String, String> {
    let (req, edit) = with(key, |c| {
        let (req, tool, input) = edit_of(c)?;
        Some((req, FileEdit::from_input(&tool, &input)?))
    })
    .flatten()
    .ok_or(NO_EDIT)?;
    let rows = comments::diff_rows(&edit);
    let made = comments::read(&rows, said).map_err(|why| {
        format!(
            "Nothing was sent: {why} Its lines are:\n{}",
            numbered(&rows)
        )
    })?;
    let n = made.len();
    select::send_back(key, &req, made, also);
    let s = if n == 1 { "" } else { "s" };
    went(
        key,
        &req,
        format!(
            "Sent the edit to {} back with {n} comment{s}.",
            edit.file_name()
        ),
    )
}

fn numbered(rows: &[DiffRow]) -> String {
    cut(&comments::numbered(rows))
}

/// Lets the edit session `key`'s chat proposes through with `text` as what
/// it writes. With no text it says what it would write now.
pub fn change_edit(key: &str, text: Option<&str>) -> Result<String, String> {
    let (req, tool, input) = with(key, |c| edit_of(c)).flatten().ok_or(NO_EDIT)?;
    let wrote = edit_text(&tool, &input)
        .ok_or("That edit makes several changes. Send it back with comments instead.")?;
    let name = FileEdit::from_input(&tool, &input).map(|e| e.file_name().to_string());
    let name = name.unwrap_or_default();
    let Some(text) = text else {
        return Err(format!(
            "Nothing was changed: say in text all it is to write to {name} in place of this:\n{}",
            cut(&wrote)
        ));
    };
    answer_with(key, |f| f.reply(&req, Reply::Change(text)));
    went(
        key,
        &req,
        format!("Let the edit to {name} through with the text given."),
    )
}

/// Answers the MCP form `req` of session `key`'s chat with `answers`, or
/// opens the page it asks to have opened.
pub(super) fn accept_form(key: &str, req: &str, answers: &[String]) -> Result<String, String> {
    let e = with(key, |c| mcp::elicitation_of(c, req).cloned()).flatten();
    let e = e.ok_or("That form is gone.")?;
    if e.url.is_some() {
        mcp::act(key, Do::Open(req.to_string()));
        return went(
            key,
            req,
            format!("Opened the page {} asks for in the browser.", e.server),
        );
    }
    let content = e
        .filled(answers)
        .map_err(|why| format!("{why} {}", e.asks()))?;
    answer_with(key, |f| {
        f.answer_elicitation(req, ElicitAction::Accept, Some(content))
    });
    redraw(key);
    went(key, req, format!("Sent the form of {}.", e.server))
}

pub(super) fn decline_form(key: &str, req: &str) -> Result<String, String> {
    mcp::act(key, Do::Decline(req.to_string()));
    went(key, req, "Declined its form.".into())
}

/// The buttons beside each MCP server of a chat, each by its name and
/// what it is for, whichever of them the card shows at the moment.
pub(super) fn servers(c: &Chat) -> Vec<(String, String, Do)> {
    let mut out = Vec::new();
    if c.ended || c.hosted.is_none() {
        return out;
    }
    let trouble = !c.folio.mcp_notice().is_empty();
    for m in c.folio.mcp.servers.iter().filter(|m| !m.busy && !m.removed) {
        let name = || m.name.clone();
        let mut add = |does: &str, d: Do| {
            // With the server's name in the line itself: "remove" alone
            // is said of other things.
            let line = does.replace("{}", &m.name);
            out.push((format!("MCP servers > {line}"), m.status.clone(), d));
        };
        match (&m.sign_in, m.status.as_str()) {
            (Some(url), _) => {
                add("Stop the sign-in to {}", Do::StopSignIn(name()));
                if !url.is_empty() {
                    add("Open the sign-in page of {}", Do::Page(name()));
                }
            }
            (None, "needs-auth") if m.can_sign_in() && !m.sign_in_failed => {
                add("Sign in to {}", Do::SignIn(name()))
            }
            (None, "needs-auth") => add("Sign in to {} in the terminal", Do::Terminal),
            (None, "disabled") => add("Enable {}", Do::Toggle(name(), true)),
            _ => {}
        }
        if !matches!(m.status.as_str(), "disabled" | "needs-auth") {
            add("Reconnect {}", Do::Reconnect(name()));
        }
        if m.status != "disabled" {
            add("Turn off {} everywhere", Do::Toggle(name(), false));
        }
        if m.removal().is_some() {
            add("Remove {}", Do::Remove(name()));
        }
    }
    if trouble {
        let away = "Put the line about MCP servers away";
        out.push((away.into(), String::new(), Do::Dismiss));
    }
    out
}

/// Presses the button `path` of [`servers`], and says what follows.
pub(super) fn press(key: &str, path: &str, d: Do) -> String {
    let next = match &d {
        Do::SignIn(_) => " Its page opens in the browser, where the sign-in is finished.",
        Do::Remove(_) => " It takes a moment; /mcp shows how it went.",
        _ => "",
    };
    mcp::act(key, d);
    format!("Pressed \"{path}\".{next}")
}
