//! The composer's lists, commands and cards by name, for the Hireling:
//! what a click on the header's button, a `/` command or a card's button
//! does, with the words said back rather than drawn. The composer's draft
//! is the human's and is never touched.

use horadric_core::folio::wire::Act;
use horadric_core::folio::AskState;
use horadric_core::hireling_act::{again, pick_title, titled, Choice, Found};

use super::*;

/// The lists under the header's button, each by the name its lines go
/// under.
const LISTS: [(MenuKind, &str); 5] = [
    (MenuKind::Mode, "Mode"),
    (MenuKind::Model, "Model"),
    (MenuKind::Effort, "Effort"),
    (MenuKind::Tasks, "Tasks"),
    (MenuKind::Settings, ""),
];

/// Every line a chat offers under its header and in its `/` list, and
/// what each is.
fn entries(chat: &Chat) -> Vec<(Choice, MenuKind, Item)> {
    let mut out: Vec<(String, MenuKind, Item)> = Vec::new();
    // A list a command opened comes first: it waits for its pick.
    if let Some(m) = chat.input.menu.as_ref().filter(|m| m.kind == MenuKind::Choice) {
        out.extend(m.items.iter().map(|i| (i.label.clone(), m.kind, i.clone())));
    }
    for (kind, under) in LISTS {
        for item in picker_items(chat, kind) {
            // Those rows only open the lists above.
            if kind == MenuKind::Settings
                && matches!(item.value.as_str(), "mode" | "model" | "effort" | "tasks")
            {
                continue;
            }
            let path = match under {
                "" => item.label.clone(),
                under => format!("{under} > {}", item.label),
            };
            out.push((path, kind, item));
        }
    }
    for (name, detail) in picker::NATIVE {
        let item = Item {
            label: format!("/{name}"),
            detail: detail.to_string(),
            value: name.to_string(),
            ..Default::default()
        };
        out.push((item.label.clone(), MenuKind::Slash, item));
    }
    (out.into_iter().enumerate())
        .map(|(id, (path, kind, item))| {
            let choice = Choice {
                id: Some(id),
                path,
                detail: item.detail.clone(),
                checked: item.current,
            };
            (choice, kind, item)
        })
        .collect()
}

/// The lines session `id`'s chat offers, by name.
pub fn lines(id: &str) -> Vec<Choice> {
    with(id, |chat| {
        chat.input.ensure(id);
        entries(chat).into_iter().map(|(c, ..)| c).collect()
    })
    .unwrap_or_default()
}

/// Picks the line `found` of [`lines`], and says what came of it.
pub fn pick_named(id: &str, found: &Found) -> Result<String, String> {
    let done = with(id, |chat| {
        chat.input.ensure(id);
        let all = entries(chat);
        let choices: Vec<Choice> = all.iter().map(|(c, ..)| c.clone()).collect();
        let found = again(&choices, found)?;
        let (_, kind, item) = &all[found.id];
        if *kind == MenuKind::Slash {
            let name = item.value.clone();
            return run_command(chat, &format!("/{name}"));
        }
        chat.input.notice = None;
        chat.input.menu = Some(Menu::new(*kind, vec![item.clone()], 0));
        pick(chat, How::Click);
        Ok(came_of(chat, &format!("Picked \"{}\".", found.path)))
    });
    redraw(id);
    done.unwrap_or_else(|| Err("That session is no chat.".into()))
}

/// Runs `text` in session `id`'s chat: a `/` command, or with `!` a shell
/// command.
pub fn command(id: &str, text: &str) -> Result<String, String> {
    let done = with(id, |chat| {
        chat.input.ensure(id);
        run_command(chat, text.trim())
    });
    redraw(id);
    done.unwrap_or_else(|| Err("That session is no chat.".into()))
}

fn run_command(chat: &mut Chat, text: &str) -> Result<String, String> {
    if chat.loading.is_some() || chat.to_terminal {
        return Err("The chat is still loading, or going on in a terminal.".into());
    }
    if let Some(run) = shell_command(text) {
        let run = run.to_string();
        super::super::slash::run_shell(chat, &run);
        return Ok(format!("Running {run} there; its output shows in the chat."));
    }
    let text = match text.starts_with('/') {
        true => text.to_string(),
        false => format!("/{text}"),
    };
    if text == "/" {
        return Err("Say the command in text, such as /export.".into());
    }
    if let Some(name) = native_command(&text) {
        // The composer is the human's: a command that would put its own
        // name there to be typed on is asked for its words instead.
        let bare = text.split_whitespace().nth(1).is_none();
        match name {
            "add-dir" if bare => return Err("/add-dir needs the folder after it.".into()),
            "history" | "resume" => {
                return Err("An earlier conversation is under the project's History.".into())
            }
            _ => {}
        }
        run_native(chat, name, &text);
        return Ok(came_of(chat, &format!("Ran {text}.")));
    }
    match prompt(chat, &text, From::Human) {
        true => Ok(format!("Sent {text}.")),
        false => Err("The chat can not take it now: its Claude is not running.".into()),
    }
}

/// `done`, with what the chat said and the list it opened.
fn came_of(chat: &Chat, done: &str) -> String {
    let mut out = done.to_string();
    if let Some(said) = &chat.input.notice {
        out.push_str(&format!(" It says: {said}"));
    }
    if let Some(m) = chat.input.menu.as_ref().filter(|m| m.kind == MenuKind::Choice) {
        let rows: Vec<String> = (m.items.iter().take(40))
            .map(|i| match i.detail.is_empty() {
                true => i.label.clone(),
                false => format!("{} ({})", i.label, i.detail),
            })
            .collect();
        out.push_str(&format!(
            " It lists, each to be picked as an action of its own: {}.",
            rows.join(", ")
        ));
    }
    out
}

/// Session `id`'s chat goes back to before a prompt: the one that holds
/// `said`, or that many back, one when it says nothing.
pub fn go_back(id: &str, said: &str) -> Result<String, String> {
    let block = with(id, |chat| {
        let prompts: Vec<(usize, &str)> = (chat.folio.blocks.iter().enumerate())
            .filter_map(|(i, b)| match b {
                Block::Prompt(t) => Some((i, t.as_str())),
                _ => None,
            })
            .collect();
        if prompts.is_empty() {
            return Err("The chat has no prompt to go back to.".to_string());
        }
        let back = match said {
            "" => Some(1),
            said => said.split_whitespace().find_map(|w| w.parse::<usize>().ok()),
        };
        let at = match back {
            Some(n) if n >= 1 && n <= prompts.len() => prompts.len() - n,
            Some(_) => return Err(format!("The chat shows {} prompts.", prompts.len())),
            None => pick_title(&titled(prompts.iter().map(|(_, t)| *t)), said)?,
        };
        if !chat.between_turns() {
            return Err("That can be done once Claude rests: stop the turn first.".into());
        }
        let first: String = prompts[at].1.chars().take(80).collect();
        Ok((prompts[at].0, first))
    });
    let (block, first) = block.unwrap_or_else(|| Err("That session is no chat.".into()))?;
    rewind_to(id, block);
    Ok(format!("Rewound to before \"{first}\", its files too."))
}

/// What a chat waits on the human for.
pub enum Waits {
    /// To use a tool, with what for.
    Permission { req: String, what: String },
    Plan { req: String },
    Question { req: String, asks: Vec<Asked> },
    /// The folder to be trusted before it starts.
    Trust,
}

/// One question of a card, with its options.
pub struct Asked {
    pub question: String,
    pub options: Vec<String>,
    pub several: bool,
}

/// The oldest thing session `id`'s chat waits on.
pub fn waits(id: &str) -> Option<Waits> {
    with(id, |chat| {
        if chat.pending.is_some() {
            return Some(Waits::Trust);
        }
        let first = chat.folio.pending_asks().first()?.to_string();
        chat.folio.blocks.iter().find_map(|b| match b {
            Block::Ask { request_id, tool, summary, state: AskState::Waiting, .. }
                if *request_id == first =>
            {
                Some(Waits::Permission {
                    req: first.clone(),
                    what: format!("{tool}: {}", summary.chars().take(200).collect::<String>()),
                })
            }
            Block::Plan { request_id, state: AskState::Waiting, .. } if *request_id == first => {
                Some(Waits::Plan { req: first.clone() })
            }
            Block::Question { request_id, questions, state: AskState::Waiting, .. }
                if *request_id == first =>
            {
                let asks = questions.iter().map(|q| Asked {
                    question: q.question.clone(),
                    options: q.options.iter().map(|o| o.label.clone()).collect(),
                    several: q.multi_select,
                });
                Some(Waits::Question { req: first.clone(), asks: asks.collect() })
            }
            _ => None,
        })
    })
    .flatten()
}

/// Allows or refuses what session `id`'s chat waits on, as its card's
/// buttons do.
pub fn answer_card(id: &str, reply: Card, text: &str) -> Result<String, String> {
    let text = text.to_string();
    let (act, said) = match (waits(id), reply) {
        (None, _) => return Err("It waits on nothing.".into()),
        (Some(Waits::Trust), Card::Refuse) => {
            return Err("It waits for its folder to be trusted. End the session to refuse.".into())
        }
        (Some(Waits::Trust), _) => {
            super::super::trust_folder(id);
            redraw(id);
            return Ok("Trusted its folder.".into());
        }
        (Some(Waits::Permission { req, what }), reply) => {
            let (reply, said) = match reply {
                Card::Allow => ("allow", "Allowed"),
                Card::Always => ("always", "Always allowed"),
                Card::Refuse => ("deny", "Refused"),
            };
            (Act::Answer { req, reply: reply.into(), text }, format!("{said} {what}."))
        }
        (Some(Waits::Plan { req }), reply) => {
            let (how, said) = match reply {
                Card::Allow => ("approve", "Approved its plan."),
                Card::Always => ("approve_edits", "Approved its plan, edits accepted too."),
                Card::Refuse => ("keep", "Sent its plan back."),
            };
            (Act::Plan { req, how: how.into(), text }, said.to_string())
        }
        (Some(Waits::Question { req, .. }), Card::Refuse) => {
            let act = Act::Pick { req, answers: Vec::new(), decline: true };
            (act, "Declined its question.".to_string())
        }
        (Some(Waits::Question { asks, .. }), _) => return Err(asked(&asks)),
    };
    super::super::afar::act(id, &act).map(|()| said)
}

/// Which button of a card.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Card {
    Allow,
    Always,
    Refuse,
}

/// The questions, for the Hireling to answer or read out.
fn asked(asks: &[Asked]) -> String {
    let all: Vec<String> = (asks.iter())
        .map(|a| {
            let several = if a.several { ", one or more" } else { "" };
            format!("\"{}\" ({}{several})", a.question, a.options.join(", "))
        })
        .collect();
    format!("It asks: {}. Answer with Answer its question and answers.", all.join("; "))
}

/// Answers the question session `id`'s chat waits on, one of `answers`
/// for each part of it: an option by name, several with commas where it
/// takes several, or words of one's own.
pub fn answer_question(id: &str, answers: &[String]) -> Result<String, String> {
    let (req, asks) = match waits(id) {
        Some(Waits::Question { req, asks }) => (req, asks),
        Some(_) => return Err("It waits on a yes or no, not on a question.".into()),
        None => return Err("It asks nothing now.".into()),
    };
    if answers.len() != asks.len() || answers.iter().any(|a| a.trim().is_empty()) {
        return Err(asked(&asks));
    }
    let picks: Vec<Vec<String>> =
        asks.iter().zip(answers).map(|(q, said)| picked(q, said)).collect();
    let said: Vec<String> = (asks.iter().zip(&picks))
        .map(|(q, p)| format!("\"{}\" with {}", q.question, p.join(", ")))
        .collect();
    let act = Act::Pick { req, answers: picks, decline: false };
    super::super::afar::act(id, &act)?;
    Ok(format!("Answered {}.", said.join("; ")))
}

/// `said` as options of `q` where it names them, else as it stands: the
/// card has a field for that too.
fn picked(q: &Asked, said: &str) -> Vec<String> {
    let options = titled(q.options.iter().map(String::as_str));
    let one = |s: &str| pick_title(&options, s).ok().map(|i| q.options[i].clone());
    if let Some(o) = one(said) {
        return vec![o];
    }
    let parts: Option<Vec<String>> = said.split(',').map(|p| one(p.trim())).collect();
    match parts.filter(|_| q.several) {
        Some(parts) => parts,
        None => vec![said.trim().to_string()],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_answer_is_an_option_or_the_words_said() {
        let q = |several| Asked {
            question: "Which?".into(),
            options: vec!["Blue (Recommended)".into(), "Red".into()],
            several,
        };
        assert_eq!(picked(&q(false), "blue"), ["Blue (Recommended)"]);
        assert_eq!(picked(&q(false), "neither of them"), ["neither of them"]);
        assert_eq!(picked(&q(true), "red, blue"), ["Red", "Blue (Recommended)"]);
    }
}
