//! Doing by name what a menu, a button or a shortcut in Horadric does:
//! the pure half of `acting.rs` in `horadric-ui`, which answers the menus
//! and questions for the Hireling while the click's own function runs.
//!
//! Names come from a voice, so they are matched loosely, but a name that
//! fits two things is never settled by a guess: the answer says which
//! there are, and the Hireling asks for one of them.

/// How many names an answer gives when a name was not found.
const NAMED: usize = 40;
/// How much of a dialog's text an answer repeats, in characters.
const TEXT_MOST: usize = 600;

/// `s` as it is compared: lower case words with punctuation as spaces.
/// An apostrophe is dropped, so "Talker's" and "talkers" are one, and
/// "point" between numbers is how a voice says the dot.
pub fn plain(s: &str) -> String {
    let spaced: String = s
        .chars()
        .filter(|c| !matches!(c, '\'' | '\u{2019}'))
        .flat_map(char::to_lowercase)
        .map(|c| if c.is_alphanumeric() { c } else { ' ' })
        .collect();
    let words: Vec<&str> = spaced.split_whitespace().collect();
    let number = |w: Option<&&str>| w.is_some_and(|w| w.bytes().all(|b| b.is_ascii_digit()));
    let mut out: Vec<&str> = Vec::with_capacity(words.len());
    for (i, w) in words.iter().enumerate() {
        let dot = matches!(*w, "point" | "punkt" | "komma")
            && i > 0
            && number(words.get(i - 1))
            && number(words.get(i + 1));
        if !dot {
            out.push(w);
        }
    }
    out.join(" ")
}

/// Whether every word of `few` is among the words of `many`, a plural s
/// aside. Both as [`plain`] gives them.
pub(crate) fn holds_words(many: &str, few: &str) -> bool {
    let stem = |w: &str| match w.len() {
        0..=3 => w.to_string(),
        _ => w.trim_end_matches('s').to_string(),
    };
    let many: Vec<String> = many.split(' ').map(stem).collect();
    !few.is_empty() && few.split(' ').all(|w| many.contains(&stem(w)))
}

/// A line of a menu, as the app's own menus are made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Line {
    Action {
        id: usize,
        /// With what stands right aligned after a tab.
        label: String,
        checked: bool,
    },
    /// Shown but not to be picked: a heading, or what cannot be done now.
    Disabled(String),
    Separator,
    Submenu(String, Vec<Line>),
}

/// A line of a menu with the way down to it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice {
    /// None for a line that can not be picked.
    pub id: Option<usize>,
    /// "Other PCs > The bot > Join".
    pub path: String,
    /// What stood after the tab: a shortcut, a folder, a count.
    pub detail: String,
    /// Ticked, so picking it most often turns it off.
    pub checked: bool,
}

impl Choice {
    /// The line's own name, without the way down to it.
    fn label(&self) -> &str {
        self.path.rsplit(" > ").next().unwrap_or(&self.path)
    }
}

/// Every line of a menu and its submenus, in order. Lines that read the
/// same are numbered, so that each can be named.
pub fn flatten(lines: &[Line]) -> Vec<Choice> {
    let mut out: Vec<Choice> = Vec::new();
    walk(lines, "", &mut out);
    for i in 0..out.len() {
        let same = |c: &Choice| c.id.is_some() && c.detail == out[i].detail;
        let twins = out[..i]
            .iter()
            .filter(|c| same(c) && (c.path == out[i].path || twin_of(&c.path, &out[i].path)))
            .count();
        if twins > 0 && out[i].id.is_some() {
            out[i].path = format!("{} ({})", out[i].path, twins + 1);
        }
    }
    out
}

/// Whether `path` is `of` with a twin's number after it.
fn twin_of(path: &str, of: &str) -> bool {
    path.strip_prefix(of)
        .and_then(|r| r.strip_prefix(" ("))
        .and_then(|r| r.strip_suffix(')'))
        .is_some_and(|n| n.parse::<usize>().is_ok())
}

fn walk(lines: &[Line], under: &str, out: &mut Vec<Choice>) {
    let split = |label: &str| match label.split_once('\t') {
        Some((a, b)) => (a.trim().to_string(), b.trim().to_string()),
        None => (label.trim().to_string(), String::new()),
    };
    let path = |name: &str| match under {
        "" => name.to_string(),
        _ => format!("{under} > {name}"),
    };
    for line in lines {
        match line {
            Line::Separator => {}
            Line::Submenu(label, inner) => walk(inner, &path(&split(label).0), out),
            Line::Disabled(label) => {
                let (name, detail) = split(label);
                out.push(Choice {
                    id: None,
                    path: path(&name),
                    detail,
                    checked: false,
                });
            }
            Line::Action { id, label, checked } => {
                let (name, detail) = split(label);
                out.push(Choice {
                    id: Some(*id),
                    path: path(&name),
                    detail,
                    checked: *checked,
                });
            }
        }
    }
}

/// A line found by name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub id: usize,
    pub path: String,
    pub checked: bool,
    /// What the name went on with past this line, for the next menu or
    /// question: "Cast > Fix the clock" picks Cast, which asks where.
    pub rest: Option<String>,
}

/// How a name may fit a line, surest first.
const STRICT: [fn(&Choice, &str) -> bool; 3] = [
    |c, w| plain(&c.path) == w || plain(&format!("{} {}", c.path, c.detail)) == w,
    |c, w| plain(c.label()) == w || plain(&format!("{} {}", c.label(), c.detail)) == w,
    |c, w| plain(&c.path).ends_with(&format!(" {w}")) && w.starts_with(&parent_tail(c)),
];
const LOOSE: [fn(&Choice, &str) -> bool; 2] = [
    |c, w| plain(c.label()).starts_with(&format!("{w} ")),
    |c, w| holds_words(&plain(&format!("{} {}", c.path, c.detail)), w),
];

/// The submenu a line stands in, so that "The bot > Join" may leave out
/// what is above, while the end of a label alone names nothing.
fn parent_tail(c: &Choice) -> String {
    let mut parts = c.path.rsplit(" > ");
    parts.next();
    parts.next().map(plain).unwrap_or_else(|| "\0".into())
}

/// The line `wanted` names. Err says why none, with the lines there are.
pub fn pick_line(choices: &[Choice], wanted: &str) -> Result<Found, String> {
    let whole = plain(wanted);
    if whole.is_empty() {
        return Err(format!("Name one of: {}.", names(choices.iter())));
    }
    if let Some(found) = fit(choices, wanted, &whole, &STRICT)? {
        return Ok(found);
    }
    let parts: Vec<&str> = wanted.split('>').map(str::trim).collect();
    for n in (1..parts.len()).rev() {
        let head = plain(&parts[..n].join(" "));
        if head.is_empty() {
            continue;
        }
        if let Some(found) = fit(choices, &parts[..n].join(" > "), &head, &STRICT)? {
            let rest = parts[n..].join(" > ");
            return Ok(Found {
                rest: (!rest.is_empty()).then_some(rest),
                ..found
            });
        }
    }
    if let Some(found) = fit(choices, wanted, &whole, &LOOSE)? {
        return Ok(found);
    }
    // A submenu named by itself opens nothing: say what is in it.
    let top = plain(parts[0]);
    let inside: Vec<&Choice> = choices
        .iter()
        .filter(|c| {
            let mut above: Vec<&str> = c.path.split(" > ").collect();
            above.pop();
            above.iter().any(|a| plain(a) == top)
        })
        .collect();
    Err(match inside.is_empty() {
        true => format!(
            "There is no \"{wanted}\" here. There is: {}.",
            names(choices.iter())
        ),
        false => format!("\"{}\" holds: {}.", parts[0], names(inside.into_iter())),
    })
}

/// The one line `w` fits by the first of `ways` that fits any. Err when
/// it fits several, or only lines that can not be picked.
fn fit(
    choices: &[Choice],
    wanted: &str,
    w: &str,
    ways: &[fn(&Choice, &str) -> bool],
) -> Result<Option<Found>, String> {
    let mut dead = false;
    for way in ways {
        let hits: Vec<&Choice> = choices.iter().filter(|c| way(c, w)).collect();
        let live: Vec<(&Choice, usize)> = hits
            .iter()
            .filter_map(|c| c.id.map(|id| (*c, id)))
            .collect();
        match live.as_slice() {
            [] => dead |= !hits.is_empty(),
            [(c, id)] => {
                return Ok(Some(Found {
                    id: *id,
                    path: c.path.clone(),
                    checked: c.checked,
                    rest: None,
                }))
            }
            several => {
                return Err(format!(
                    "\"{wanted}\" could be: {}.",
                    names(several.iter().map(|(c, _)| *c))
                ))
            }
        }
    }
    match dead {
        true => Err(format!("\"{wanted}\" is there but can not be picked now.")),
        false => Ok(None),
    }
}

/// The lines that can be picked, by name, for an answer.
fn names<'a>(choices: impl Iterator<Item = &'a Choice>) -> String {
    let all: Vec<String> = choices
        .filter(|c| c.id.is_some())
        .map(|c| match c.detail.is_empty() {
            true => c.path.clone(),
            false => format!("{} ({})", c.path, c.detail),
        })
        .collect();
    listed(&all)
}

fn listed(all: &[String]) -> String {
    match all.len() {
        0 => "nothing".into(),
        n if n > NAMED => format!("{}, and {} more", all[..NAMED].join(", "), n - NAMED),
        _ => all.join(", "),
    }
}

/// The buttons that go back rather than ahead, as [`plain`] reads them.
const BACK: [&str; 9] = [
    "cancel",
    "not now",
    "keep",
    "keep it",
    "refuse",
    "leave it running",
    "done",
    "no",
    "nej",
];

/// The button that goes ahead: the first that does not back out. Not the
/// one Enter presses, which is often Cancel. None when all back out.
pub fn yes_button<S: AsRef<str>>(buttons: &[S]) -> Option<usize> {
    buttons
        .iter()
        .position(|b| !BACK.contains(&plain(b.as_ref()).as_str()))
}

/// The button `said` names, or for a bare yes or no the one that goes
/// ahead or back. None when it names none, or several.
pub fn find_button<S: AsRef<str>>(buttons: &[S], said: &str) -> Option<usize> {
    let w = plain(said);
    if w.is_empty() {
        return None;
    }
    let ways: [fn(&str, &str) -> bool; 3] = [
        |b, w| b == w,
        |b, w| b.starts_with(&format!("{w} ")),
        holds_words,
    ];
    for way in ways {
        let hits: Vec<usize> = (0..buttons.len())
            .filter(|&i| way(&plain(buttons[i].as_ref()), &w))
            .collect();
        match hits.as_slice() {
            [] => {}
            [one] => return Some(*one),
            _ => return None,
        }
    }
    match w.as_str() {
        "yes" | "ja" | "ok" => yes_button(buttons),
        "no" | "nej" => buttons
            .iter()
            .position(|b| BACK.contains(&plain(b.as_ref()).as_str())),
        _ => None,
    }
}

/// What became of one menu or question on the way, for the answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// A menu line was picked. `was_on` when it was ticked, so it most
    /// likely turned something off.
    Picked { line: String, was_on: bool },
    /// The menu has no such line: nothing was done.
    Missed(String),
    /// A question was answered with these words, None for a secret.
    Typed { title: String, with: Option<String> },
    /// A question or a menu was closed with no answer: call again with it.
    Unanswered {
        title: String,
        prompt: String,
        /// Some of what it takes.
        offers: Vec<String>,
        /// Why the answer given was not taken.
        why: Option<String>,
    },
    /// A dialog's button was pressed.
    Pressed {
        title: String,
        text: String,
        button: String,
        /// The other buttons, which `answers` could have named.
        others: Vec<String>,
    },
}

/// Whether what was asked for is not done yet: its line was not found, or
/// a question went unanswered.
pub fn unfinished(steps: &[Step]) -> bool {
    steps
        .iter()
        .any(|s| matches!(s, Step::Missed(_) | Step::Unanswered { .. }))
}

/// What happened, in the words the Hireling is answered with.
pub fn says(steps: &[Step]) -> String {
    let lines: Vec<String> = steps
        .iter()
        .map(|s| match s {
            Step::Picked { line, was_on: true } => format!("Picked \"{line}\", which was on."),
            Step::Picked { line, .. } => format!("Picked \"{line}\"."),
            Step::Missed(why) => why.clone(),
            Step::Typed {
                title,
                with: Some(w),
            } => format!("Answered \"{title}\" with \"{w}\"."),
            Step::Typed { title, with: None } => format!("Answered \"{title}\"."),
            Step::Unanswered {
                title,
                prompt,
                offers,
                why,
            } => {
                let mut out = format!("Not done: \"{title}\" needs an answer.");
                for more in [prompt, why.as_ref().unwrap_or(&String::new())] {
                    if !more.is_empty() {
                        out.push_str(&format!(" {}", more.trim_end()));
                        if !out.ends_with(['.', '?', '!', ':']) {
                            out.push('.');
                        }
                    }
                }
                if !offers.is_empty() {
                    out.push_str(&format!(" It takes: {}.", listed(offers)));
                }
                out.push_str(" Call again with it.");
                out
            }
            Step::Pressed {
                title,
                text,
                button,
                others,
            } => {
                let mut out = format!("\"{title}\": {}", cut(text));
                match others.is_empty() {
                    true => {}
                    false => out.push_str(&format!(
                        " Pressed \"{button}\"; it also had {}.",
                        listed(others)
                    )),
                }
                out
            }
        })
        .collect();
    match lines.is_empty() {
        true => "Done, nothing was asked.".into(),
        false => lines.join("\n"),
    }
}

fn cut(text: &str) -> String {
    match text.char_indices().nth(TEXT_MOST) {
        Some((at, _)) => format!("{}\u{2026}", &text[..at]),
        None => text.to_string(),
    }
}

/// Something Horadric does that no menu offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Deed {
    Show,
    Fold,
    Park,
    Swap,
    Zoom,
    FontBigger,
    FontSmaller,
    FontReset,
    Find,
    GoTo,
    OpenFile,
    OpenForge,
    Rewind,
    AddFolder,
    SlashCommand,
    StopTurn,
    Approve,
    Refuse,
    AnswerQuestion,
    SuggestQuests,
    CloseSanctuary,
}

/// The deeds with no menu: each by its name and what it needs beside it.
pub const ACTS: &[(Deed, &str, &str)] = &[
    (Deed::Show, "Show on the stage", "session"),
    (Deed::Fold, "Fold or unfold the tiles", "project"),
    (Deed::Park, "Park or bring back", "session"),
    (Deed::Swap, "Swap panes", "session, text: the other session"),
    (Deed::Zoom, "Zoom the pane", "session"),
    (Deed::FontBigger, "Bigger text", ""),
    (Deed::FontSmaller, "Smaller text", ""),
    (Deed::FontReset, "Normal text size", ""),
    (Deed::Find, "Find in the session", "session, text"),
    (Deed::GoTo, "Go to an address", "project, text: the address"),
    (Deed::OpenFile, "Open a file", "project, text: its path"),
    (Deed::OpenForge, "Open the Forge", "project"),
    (Deed::Rewind, "Rewind the chat", "session, text: how many prompts"),
    (Deed::AddFolder, "Add a folder to the chat", "session, text: the folder"),
    (Deed::SlashCommand, "Run a chat command", "session, text: the command"),
    (Deed::StopTurn, "Stop the turn", "session"),
    (Deed::Approve, "Allow what it asks", "session"),
    (Deed::Refuse, "Refuse what it asks", "session"),
    (Deed::AnswerQuestion, "Answer its question", "session, answers"),
    (Deed::SuggestQuests, "Suggest quests", "project"),
    (Deed::CloseSanctuary, "Close the Arcane Sanctuary", "project"),
];

/// The deed `said` names, by the same rules as a menu's line.
pub fn pick_act(said: &str) -> Result<Deed, String> {
    let lines: Vec<Line> = ACTS
        .iter()
        .enumerate()
        .map(|(id, (_, name, _))| Line::Action {
            id,
            label: name.to_string(),
            checked: false,
        })
        .collect();
    pick_line(&flatten(&lines), said).map(|f| ACTS[f.id].0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn act(id: usize, label: &str) -> Line {
        Line::Action {
            id,
            label: label.into(),
            checked: false,
        }
    }

    fn tray() -> Vec<Choice> {
        flatten(&[
            Line::Submenu(
                "New session".into(),
                vec![
                    act(10, "site\tC:\\work"),
                    act(11, "site\tC:\\play"),
                    Line::Separator,
                    act(12, "Choose a folder\u{2026}"),
                ],
            ),
            Line::Submenu(
                "Other PCs".into(),
                vec![
                    Line::Disabled("Signed in".into()),
                    Line::Submenu("The bot".into(), vec![act(20, "Join a bot\u{2026}")]),
                    act(21, "Sign out"),
                ],
            ),
            Line::Action {
                id: 30,
                label: "Fog".into(),
                checked: true,
            },
            Line::Disabled("Update".into()),
            act(31, "End all sessions\u{2026}"),
            act(32, "Reload\tF5"),
        ])
    }

    #[test]
    fn a_menu_is_flat_with_the_way_down_to_each_line() {
        let all = tray();
        assert_eq!(all[0].path, "New session > site");
        assert_eq!(all[0].detail, "C:\\work");
        assert!(all
            .iter()
            .any(|c| c.path == "Other PCs > The bot > Join a bot\u{2026}" && c.id == Some(20)));
        assert!(all.iter().any(|c| c.path == "Update" && c.id.is_none()));
    }

    #[test]
    fn lines_that_read_the_same_are_numbered() {
        let all = flatten(&[act(1, "Stop fixer"), act(2, "Stop fixer"), act(3, "Stop fixer")]);
        let paths: Vec<&str> = all.iter().map(|c| c.path.as_str()).collect();
        assert_eq!(paths, ["Stop fixer", "Stop fixer (2)", "Stop fixer (3)"]);
        assert_eq!(pick_line(&all, "stop fixer 2").unwrap().id, 2);
        assert_eq!(pick_line(&all, "stop fixer").unwrap().id, 1);
    }

    #[test]
    fn a_line_is_found_by_its_path_its_name_or_its_words() {
        let all = tray();
        for (said, id) in [
            ("Other PCs > The bot > Join a bot", 20),
            ("the bot > join a bot", 20),
            ("sign out", 21),
            ("New session > site C:\\play", 11),
            ("reload", 32),
            ("Reload F5", 32),
            ("end all", 31),
            ("all sessions end", 31),
            ("choose a folder", 12),
        ] {
            assert_eq!(pick_line(&all, said).map(|f| f.id), Ok(id), "{said}");
        }
        assert!(pick_line(&all, "fog").unwrap().checked);
    }

    #[test]
    fn a_name_that_does_not_settle_it_is_answered_with_the_lines() {
        let all = tray();
        let two = pick_line(&all, "site").unwrap_err();
        assert!(two.contains("C:\\work") && two.contains("C:\\play"), "{two}");
        let held = pick_line(&all, "Other PCs").unwrap_err();
        assert!(held.contains("Sign out") && !held.contains("Fog"), "{held}");
        assert!(pick_line(&all, "update").unwrap_err().contains("not be picked"));
        assert!(pick_line(&all, "make coffee").unwrap_err().contains("Reload"));
        assert!(pick_line(&all, " ... ").is_err());
        // Part of a word is no word: Disarm is not Arm.
        assert!(pick_line(&flatten(&[act(1, "Disarm")]), "arm").is_err());
    }

    #[test]
    fn a_path_past_the_line_is_kept_for_the_next_menu() {
        let stone = flatten(&[act(1, "Cast"), act(2, "Cast once on this PC")]);
        let f = pick_line(&stone, "Cast > Fix the clock").unwrap();
        assert_eq!((f.id, f.rest.as_deref()), (1, Some("Fix the clock")));
        assert_eq!(pick_line(&stone, "cast").unwrap().rest, None);
    }

    /// Every set of buttons the app's own dialogs have, with the one that
    /// goes ahead.
    const BUTTONS: &[(&[&str], Option<usize>)] = &[
        (&["OK"], Some(0)),
        (&["Close"], Some(0)),
        (&["Keep running", "Stop them", "Cancel"], Some(0)),
        (&["Cancel", "End"], Some(1)),
        (&["End", "Cancel"], Some(0)),
        (&["Update now", "Not now"], Some(0)),
        (&["Forget everywhere", "Cancel"], Some(0)),
        (&["Cast out", "Cancel"], Some(0)),
        (
            &["End, leave it running", "End and switch it off", "Cancel"],
            Some(0),
        ),
        (
            &["Close, leave them running", "Close and switch them off", "Cancel"],
            Some(0),
        ),
        (&["Remove", "Keep"], Some(0)),
        (&["Close", "Keep"], Some(0)),
        (&["Not now", "Arm"], Some(1)),
        (&["Not now", "Take it"], Some(1)),
        (&["Not now", "Arm in the cloud"], Some(1)),
        (&["Clone", "Pick a folder", "Refuse"], Some(0)),
        (&["Pick a folder", "Refuse"], Some(0)),
        (&["Not now", "Cast"], Some(1)),
        (&["Not now", "Switch off"], Some(1)),
        (&["Not now", "It is off"], Some(1)),
        (&["Not now", "It was not armed"], Some(1)),
        (&["Leave it running", "Switch off"], Some(1)),
        (&["Keep it", "Remove"], Some(1)),
        (&["Merge", "Not now"], Some(0)),
        (&["Accept", "Edit quest", "Not now"], Some(0)),
        (&["Accept again", "Edit quest", "Not now"], Some(0)),
        (&["Delete", "Keep it"], Some(0)),
        (&["Approve", "Cancel"], Some(0)),
        (&["Let it ship public", "Cancel"], Some(0)),
        (&["Rename", "Cancel"], Some(0)),
        (&["Rename", "Remove", "Cancel"], Some(0)),
        (&["Log in", "Cancel"], Some(0)),
        (&["Log in", "Use the projects' login", "Cancel"], Some(0)),
        (&["Restart them", "Cancel"], Some(0)),
        (&["Rename", "Delete", "Keep"], Some(0)),
        (&["Delete it", "Keep it"], Some(0)),
        (&["Forget them too", "Cancel"], Some(0)),
        (&["Add a folder", "Done"], Some(0)),
        (&["Add a folder", "Remove one", "Done"], Some(0)),
        (&["Log in", "Keep"], Some(0)),
        (&["Log in", "Remove", "Keep"], Some(0)),
        (&["Who is it", "Log in", "Remove", "Keep"], Some(0)),
        (&["Cancel"], None),
    ];

    #[test]
    fn the_button_that_goes_ahead_is_found_in_every_dialog() {
        for (buttons, yes) in BUTTONS {
            assert_eq!(yes_button(buttons), *yes, "{buttons:?}");
        }
    }

    #[test]
    fn a_button_is_found_by_name() {
        for (buttons, _) in BUTTONS {
            for (i, b) in buttons.iter().enumerate() {
                assert_eq!(find_button(buttons, b), Some(i), "{b}");
            }
        }
        let close = ["End, leave them running", "End and switch them off", "Cancel"];
        assert_eq!(find_button(&close, "switch off"), Some(1));
        assert_eq!(find_button(&close, "end"), None);
        assert_eq!(find_button(&close, "no"), Some(2));
        assert_eq!(find_button(&["Not now", "Arm"], "yes"), Some(1));
        assert_eq!(find_button(&close, "Fix the clock"), None);
    }

    #[test]
    fn the_answer_says_what_happened_and_what_it_needs() {
        let steps = [
            Step::Picked {
                line: "Rename".into(),
                was_on: false,
            },
            Step::Unanswered {
                title: "Rename session".into(),
                prompt: "Leave it empty and Claude names it again.".into(),
                offers: Vec::new(),
                why: None,
            },
        ];
        assert!(unfinished(&steps));
        assert_eq!(
            says(&steps),
            "Picked \"Rename\".\nNot done: \"Rename session\" needs an answer. Leave it empty \
             and Claude names it again. Call again with it."
        );
        let secret = [Step::Typed {
            title: "Restore".into(),
            with: None,
        }];
        assert!(!unfinished(&secret));
        assert_eq!(says(&secret), "Answered \"Restore\".");
    }

    #[test]
    fn every_deed_is_found_by_its_own_name() {
        for (deed, name, _) in ACTS {
            assert_eq!(pick_act(name), Ok(*deed), "{name}");
        }
        assert_eq!(pick_act("zoom"), Ok(Deed::Zoom));
        assert_eq!(pick_act("rewind"), Ok(Deed::Rewind));
    }
}
