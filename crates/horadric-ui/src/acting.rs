//! The Hireling's hand on Horadric's own menus and questions.
//!
//! While a script is armed, the menus, dialogs, questions and folder
//! pickers of this thread do not open: they are answered from the script,
//! so the click's own function runs to its end as if the human had picked.
//! With none armed nothing here has any effect.
//!
//! Only what the act itself asks may be answered. The act runs from start
//! to end without the message loop, so a question another session or a
//! timer raises comes after it. Where a real loop runs all the same, for
//! a question put aside or the Vault's queue, [`aside`] puts the script
//! away while it does.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};

use horadric_core::hireling_act::{self as act, Choice, Line, Step};

use crate::ask::{self, Ask, Reply};
use crate::dialog::Dialog;
use crate::field::Field;
use crate::menu::Item;

/// How many menus and questions one act may be answered. A question asked
/// again until it is answered well would otherwise never end.
const MOST: usize = 20;

/// What the Hireling answers with. No Debug: an answer may be a secret.
#[derive(Default)]
pub(crate) struct Script {
    /// The first menu's line, a path such as "Other PCs > Sign out". None
    /// when the act opens no menu, or only ones `answers` names lines for.
    pub action: Option<String>,
    /// That line, already found in the same menu.
    pub line: Option<act::Found>,
    /// What the first question or folder picker is answered with. Some
    /// and empty is an answer too: it gives a session's naming back.
    pub text: Option<String>,
    /// The notes of the first question that takes notes.
    pub notes: Option<String>,
    /// Everything after that, each used once: a later menu's line, a
    /// dialog's button, the next question's text.
    pub answers: Vec<String>,
}

struct Live {
    /// Only the first menu's lines are wanted, and nothing is done.
    listing: bool,
    lines: Option<Vec<Choice>>,
    action: Option<String>,
    line: Option<act::Found>,
    text: Option<String>,
    notes: Option<String>,
    answers: VecDeque<String>,
    steps: Vec<Step>,
    later: VecDeque<Box<dyn FnOnce()>>,
    left: usize,
}

thread_local! {
    static LIVE: RefCell<Option<Live>> = const { RefCell::new(None) };
}

/// What was armed before, put back when dropped, so neither an early
/// return nor a panic leaves a script armed.
struct Before(Option<Live>);

impl Before {
    fn arm(live: Option<Live>) -> Before {
        Before(LIVE.with(|l| l.replace(live)))
    }
}

impl Drop for Before {
    fn drop(&mut self) {
        let before = self.0.take();
        let done = LIVE.with(|l| l.replace(before));
        drop(done);
    }
}

fn live<R>(f: impl FnOnce(&mut Live) -> R) -> Option<R> {
    LIVE.with(|l| l.borrow_mut().as_mut().map(f))
}

/// Runs `click`, a click's own function, with its menus and questions
/// answered by `script`, and gives what became of each. Call it outside
/// the app's borrow. [`act::says`] words the answer.
pub(crate) fn run(script: Script, click: impl FnOnce()) -> Vec<Step> {
    let _before = Before::arm(Some(Live {
        listing: false,
        lines: None,
        action: script.action,
        line: script.line,
        text: script.text,
        notes: script.notes,
        answers: script.answers.into(),
        steps: Vec::new(),
        later: VecDeque::new(),
        left: MOST,
    }));
    click();
    while let Some(next) = live(|l| l.later.pop_front()).flatten() {
        next();
    }
    live(|l| std::mem::take(&mut l.steps)).unwrap_or_default()
}

/// The lines of the menu `click` opens, picking none. Only for a function
/// that does nothing before its menu and nothing when it is dismissed.
/// Empty when it opened none.
pub(crate) fn list(click: impl FnOnce()) -> Vec<Choice> {
    let _before = Before::arm(Some(Live {
        listing: true,
        lines: None,
        action: None,
        line: None,
        text: None,
        notes: None,
        answers: VecDeque::new(),
        steps: Vec::new(),
        later: VecDeque::new(),
        left: MOST,
    }));
    click();
    live(|l| l.lines.take()).flatten().unwrap_or_default()
}

/// Runs `f` with no script armed: for what others ask, and around any
/// real message loop.
pub(crate) fn aside<R>(f: impl FnOnce() -> R) -> R {
    let _before = Before::arm(None);
    f()
}

/// Whether a script answers this thread's menus and questions now.
pub(crate) fn armed() -> bool {
    LIVE.with(|l| l.borrow().is_some())
}

/// Keeps a notice the act raised, for its answer: a failure is often told
/// nowhere else.
pub(crate) fn told(title: &str, text: &str) {
    live(|l| {
        l.steps.push(Step::Told {
            title: title.trim_end_matches('.').into(),
            text: text.into(),
        })
    });
}

/// Whether only a menu's lines are wanted, so nothing may be done.
pub(crate) fn listing() -> bool {
    live(|l| l.listing).unwrap_or(false)
}

/// Keeps `f`, a question that waits for the app to be free, until the
/// click's function has returned, still answered by the script. For a
/// caller that found one [`armed`]; without one `f` is dropped.
pub(crate) fn later(f: impl FnOnce() + 'static) {
    let f: Box<dyn FnOnce()> = Box::new(f);
    let left = live(|l| match l.listing {
        true => Some(f),
        false => {
            l.later.push_back(f);
            None
        }
    });
    // Dropped here, outside the borrow.
    drop(left);
}

fn step(s: Step) {
    live(|l| l.steps.push(s));
}

/// Whether one more thing may be answered.
fn go_on() -> bool {
    live(|l| {
        let on = !l.listing && l.left > 0;
        l.left = l.left.saturating_sub(1);
        on
    })
    .unwrap_or(false)
}

/// The first answer not used that `fits`, which is then used.
fn answer<R>(fits: impl Fn(&str) -> Option<R>) -> Option<R> {
    live(|l| {
        let (i, r) = (l.answers.iter().enumerate()).find_map(|(i, a)| Some((i, fits(a)?)))?;
        l.answers.remove(i);
        Some(r)
    })
    .flatten()
}

/// The words for a question: the script's text, then its answers in turn.
fn words() -> Option<String> {
    live(|l| l.text.take().or_else(|| l.answers.pop_front())).flatten()
}

fn line(item: &Item) -> Line {
    match item {
        Item::Action {
            id, label, checked, ..
        } => Line::Action {
            id: *id,
            label: label.clone(),
            checked: *checked,
        },
        Item::Disabled(label) => Line::Disabled(label.clone()),
        Item::Separator => Line::Separator,
        Item::Submenu(label, items) => {
            Line::Submenu(label.clone(), items.iter().map(line).collect())
        }
    }
}

/// The lines of a menu, as they are named.
pub(crate) fn choices(items: &[Item]) -> Vec<Choice> {
    act::flatten(&items.iter().map(line).collect::<Vec<_>>())
}

/// The script's pick from a menu, None with no script armed.
pub(crate) fn menu(items: &[Item]) -> Option<Option<usize>> {
    if !armed() {
        return None;
    }
    let choices = choices(items);
    if listing() {
        live(|l| {
            l.lines.get_or_insert(choices);
        });
        return Some(None);
    }
    if !go_on() {
        return Some(None);
    }
    let first = live(|l| (l.line.take(), l.action.take())).unwrap_or_default();
    let named = match first {
        (Some(found), _) => Some(act::again(&choices, &found)),
        (None, Some(wanted)) => Some(act::pick_line(&choices, &wanted)),
        (None, None) => None,
    };
    let found = match named {
        Some(named) => match named {
            Ok(found) => Some(found),
            Err(why) => {
                step(Step::Missed(why));
                return Some(None);
            }
        },
        None => answer(|a| act::pick_line(&choices, a).ok()),
    };
    let Some(found) = found else {
        let title = match items.first() {
            Some(Item::Disabled(said)) => said.clone(),
            _ => "Which one?".into(),
        };
        step(Step::Unanswered {
            title,
            prompt: String::new(),
            offers: (choices.into_iter())
                .filter(|c| c.id.is_some())
                .map(|c| c.path)
                .collect(),
            why: None,
        });
        return Some(None);
    };
    live(|l| {
        if let Some(rest) = found.rest {
            l.answers.push_front(rest);
        }
        l.steps.push(Step::Picked {
            line: found.path,
            was_on: found.checked,
        });
    });
    Some(Some(found.id))
}

/// The script's button for a dialog, None with no script armed: the one
/// an answer names, or with none given the one that goes ahead. An answer
/// that fits no button leaves the dialog open: it may have been a no.
pub(crate) fn dialog(d: &Dialog) -> Option<Option<usize>> {
    if !armed() {
        return None;
    }
    if !go_on() {
        return Some(None);
    }
    let named = answer(|a| act::find_button(d.buttons, a)).or_else(|| {
        // What was meant for a question may be the answer here.
        live(|l| {
            let at = act::find_button(d.buttons, l.text.as_ref()?)?;
            l.text = None;
            Some(at)
        })
        .flatten()
    });
    let yes = act::yes_button(d.buttons);
    let ends = yes.is_some_and(|i| act::ends(d.buttons[i]));
    let unread = live(|l| !l.answers.is_empty() || ends && l.text.is_some()).unwrap_or(false);
    let pressed = named.or(yes.filter(|_| !unread));
    let Some(at) = pressed else {
        step(Step::Unanswered {
            title: d.title.into(),
            prompt: d.text.into(),
            offers: d.buttons.iter().map(|b| b.to_string()).collect(),
            why: unread.then(|| "The answer given is none of its buttons.".into()),
        });
        return Some(None);
    };
    step(Step::Pressed {
        title: d.title.into(),
        text: d.text.into(),
        button: d.buttons[at].into(),
        others: (d.buttons.iter().enumerate())
            .filter(|(i, _)| *i != at)
            .map(|(_, b)| b.to_string())
            .collect(),
    });
    Some(Some(at))
}

/// The script's answer to a question whose notes start as `notes`, None
/// with no script armed. One it has no words for, or whose check refuses
/// them, is cancelled and kept as a step.
pub(crate) fn ask(a: &Ask, notes: &str) -> Option<Reply> {
    if !armed() {
        return None;
    }
    if !go_on() {
        return Some(Reply::Cancelled);
    }
    let new_notes = match a.notes {
        true => live(|l| l.notes.take()).flatten(),
        false => None,
    };
    // New notes alone leave the title as it is.
    let given = words()
        .or_else(|| (new_notes.is_some() && !a.initial.is_empty()).then(|| a.initial.to_string()));
    let settled = match given {
        None => Err(None),
        Some(text) => settle(a, &text).and_then(|text| match &new_notes {
            Some(n) if n.chars().count() > ask::MAX_NOTES => Err(Some(format!(
                "The notes are longer than {} characters.",
                ask::MAX_NOTES
            ))),
            _ => Ok(text),
        }),
    };
    let text = match settled {
        Ok(text) => text,
        Err(why) => {
            let mut prompt = a.prompt.to_string();
            if !a.secret && !a.initial.is_empty() {
                prompt.push_str(&format!(" It says \"{}\" now.", a.initial));
            }
            step(Step::Unanswered {
                title: a.title.into(),
                prompt,
                offers: match a.pick {
                    Some(p) => (p.suggest)("").into_iter().map(|s| s.label).collect(),
                    None => Vec::new(),
                },
                why,
            });
            return Some(Reply::Cancelled);
        }
    };
    step(Step::Typed {
        title: a.title.into(),
        with: (!a.secret).then(|| text.clone()),
    });
    let notes = match (a.notes, new_notes) {
        (true, Some(n)) => Field::new(&n, true, ask::MAX_NOTES).text,
        (true, None) => notes.to_string(),
        (false, _) => String::new(),
    };
    Some(Reply::Answered(ask::Answer {
        text,
        notes,
        browse: false,
    }))
}

/// The secret `text` stands for: what is on the clipboard when it says so,
/// so that a secret need not be said, nor pass through the model. Err says
/// why it can not be one, never with any of it.
pub(crate) fn secret(text: &str) -> Result<String, String> {
    if !matches!(
        act::plain(text).as_str(),
        "clipboard" | "the clipboard" | "from the clipboard"
    ) {
        return ask::secret_paste(text, ask::MAX_SECRET);
    }
    let mut copied = (crate::clipboard::get_text())
        .filter(|t| !t.trim().is_empty())
        .ok_or("The clipboard is empty or holds no text, so nothing was taken from it.")?;
    let taken = ask::secret_paste(&copied, ask::MAX_SECRET);
    crate::field::zero(&mut copied);
    taken
}

/// `text` as the question's field would hold it and Enter would take it.
/// Err says why not, and for a secret never with any of it.
pub(crate) fn settle(a: &Ask, text: &str) -> Result<String, Option<String>> {
    if a.secret {
        return secret(text).map_err(Some);
    }
    if text.chars().count() > ask::MAX_LEN {
        let more = if a.notes {
            " Put the rest in notes."
        } else {
            ""
        };
        return Err(Some(format!(
            "That is longer than {} characters.{more}",
            ask::MAX_LEN
        )));
    }
    let text = Field::new(text, false, ask::MAX_LEN).text;
    let Some(pick) = a.pick else {
        return Ok(text);
    };
    let near = (pick.suggest)(&text);
    let same = |s: &&ask::Suggestion| {
        [&s.value, &s.label]
            .iter()
            .any(|v| v.trim().eq_ignore_ascii_case(text.trim()))
    };
    // By hand Enter takes the first suggestion. The Hireling does not see
    // the list, so it gets one only when no other fits.
    let taken = match (near.iter().find(same), near.as_slice()) {
        (Some(s), _) => s.value.clone(),
        (None, [one]) if !pick.paths => one.value.clone(),
        _ => text,
    };
    match (pick.check)(&taken) {
        None => Ok(taken),
        Some(why) if near.is_empty() => Err(Some(why)),
        Some(why) => {
            let near: Vec<String> = near.into_iter().map(|s| s.label).collect();
            Err(Some(format!("{why}. Near it: {}", near.join(", "))))
        }
    }
}

/// The script's folder for a picker with this title, None with no script
/// armed.
pub(crate) fn folder(title: &str) -> Option<Option<PathBuf>> {
    if !armed() {
        return None;
    }
    if !go_on() {
        return Some(None);
    }
    let dir = words().map(|w| path(&w));
    Some(match dir {
        Some(dir) if dir.is_dir() => {
            step(Step::Typed {
                title: title.into(),
                with: Some(dir.display().to_string()),
            });
            Some(dir)
        }
        other => {
            step(Step::Unanswered {
                title: title.into(),
                prompt: "A folder's path.".into(),
                offers: Vec::new(),
                why: other.map(|d| format!("There is no folder {}", d.display())),
            });
            None
        }
    })
}

/// The script's file for a save dialog that starts at `start`, None with
/// no script armed. With no words it is `start` itself, as Enter would
/// have it, unless a file is there already.
pub(crate) fn save_file(start: &Path) -> Option<Option<PathBuf>> {
    const TITLE: &str = "Save as";
    if !armed() {
        return None;
    }
    if !go_on() {
        return Some(None);
    }
    let given = words().map(|w| path(&w));
    let named = given.is_some();
    let mut out = match given {
        Some(p) if p.is_dir() => p.join(start.file_name().unwrap_or_default()),
        // A bare name goes beside the file, as in the dialog.
        Some(p) => start.parent().map_or(p.clone(), |dir| dir.join(&p)),
        None => start.to_path_buf(),
    };
    if let Some(ext) = start.extension() {
        if !(out.extension()).is_some_and(|e| e.eq_ignore_ascii_case(ext)) {
            let mut whole = out.into_os_string();
            whole.push(".");
            whole.push(ext);
            out = whole.into();
        }
    }
    let why = if !out.parent().is_some_and(Path::is_dir) {
        Some(format!("There is no folder for {}", out.display()))
    } else if !named && out.exists() {
        Some(format!("{} is there already", out.display()))
    } else {
        None
    };
    Some(match why {
        Some(why) => {
            step(Step::Unanswered {
                title: TITLE.into(),
                prompt: "A file's path. A file there is replaced.".into(),
                offers: Vec::new(),
                why: Some(why),
            });
            None
        }
        None => {
            step(Step::Typed {
                title: TITLE.into(),
                with: Some(out.display().to_string()),
            });
            Some(out)
        }
    })
}

fn path(said: &str) -> PathBuf {
    let home = std::env::var("USERPROFILE").ok();
    let said = said.trim().trim_matches('"');
    crate::paths::expand(said, home.as_deref()).into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ask::{Pick, Suggestion};
    use crate::dialog::Tone;
    use crate::menu::popup;
    use std::cell::Cell;
    use std::rc::Rc;

    fn items() -> Vec<Item> {
        vec![
            Item::action(1, "Rename\u{2026}"),
            Item::Submenu("More".into(), vec![Item::action(2, "End session")]),
        ]
    }

    fn script(action: &str, text: Option<&str>, answers: &[&str]) -> Script {
        Script {
            action: (!action.is_empty()).then(|| action.to_string()),
            line: None,
            text: text.map(str::to_string),
            notes: None,
            answers: answers.iter().map(|a| a.to_string()).collect(),
        }
    }

    fn question<'a>(title: &'a str, secret: bool, pick: Option<&'a Pick<'a>>) -> Ask<'a> {
        Ask {
            title,
            prompt: "What?",
            initial: "",
            placeholder: "",
            verb: "go",
            notes: false,
            secret,
            pick,
        }
    }

    fn text(a: &Ask) -> Option<String> {
        match ask(a, "").expect("armed") {
            Reply::Answered(a) => Some(a.text),
            _ => None,
        }
    }

    fn press(buttons: &[&str]) -> Option<usize> {
        dialog(&Dialog {
            tone: Tone::Question,
            title: "Sure?",
            text: "Really",
            buttons,
            default: 0,
            check: None,
        })
        .expect("armed")
    }

    #[test]
    fn with_no_script_nothing_is_answered() {
        assert!(!armed() && !listing());
        assert!(menu(&items()).is_none());
        assert!(ask(&question("Name", false, None), "").is_none());
        assert!(folder("Where").is_none());
        assert!(save_file(Path::new("a.pdf")).is_none());
        assert_eq!(popup(&items()), None);
    }

    #[test]
    fn listing_gives_the_first_menus_lines_and_does_nothing() {
        let ran = Rc::new(Cell::new(false));
        let r = Rc::clone(&ran);
        let lines = list(move || {
            assert_eq!(popup(&items()), None);
            assert_eq!(popup(&[Item::action(9, "Other")]), None);
            assert_eq!(press(&["OK"]), None);
            assert_eq!(text(&question("Name", false, None)), None);
            later(move || r.set(true));
        });
        let paths: Vec<_> = lines.iter().map(|c| c.path.as_str()).collect();
        assert_eq!(paths, ["Rename\u{2026}", "More > End session"]);
        assert!(!ran.get() && !armed());
    }

    #[test]
    fn a_script_answers_each_menu_and_question_in_turn() {
        let steps = run(
            script("rename", Some("Fixer"), &["Remove", "Cast", "again"]),
            || {
                assert_eq!(popup(&items()), Some(1));
                assert_eq!(
                    text(&question("Name", false, None)).as_deref(),
                    Some("Fixer")
                );
                assert_eq!(press(&["Rename", "Remove", "Keep"]), Some(1));
                assert_eq!(press(&["Not now", "Cast"]), Some(1));
                assert_eq!(
                    text(&question("Name", false, None)).as_deref(),
                    Some("again")
                );
                assert_eq!(text(&question("Name", false, None)), None);
            },
        );
        assert_eq!(steps.len(), 6);
        assert!(act::unfinished(&steps));
        assert!(!armed());
    }

    #[test]
    fn a_line_past_the_first_menu_answers_the_next() {
        let steps = run(script("rename > the second", None, &[]), || {
            assert_eq!(popup(&items()), Some(1));
            assert_eq!(
                popup(&[Item::action(1, "First"), Item::action(2, "The second")]),
                Some(2)
            );
            assert_eq!(popup(&items()), None);
        });
        assert!(matches!(steps.last(), Some(Step::Unanswered { .. })));
    }

    #[test]
    fn an_answer_no_button_has_leaves_the_dialog_open() {
        for (answers, pressed) in [
            (&["cancel"][..], Some(1)),
            (&["nej tak"], Some(1)),
            (&["what does it delete"], None),
            (&[], Some(0)),
        ] {
            run(script("", None, answers), || {
                assert_eq!(press(&["Delete", "Keep it"]), pressed, "{answers:?}");
            });
        }
        // A no in the wrong place is a no all the same.
        run(script("", Some("no"), &[]), || {
            assert_eq!(press(&["Delete", "Keep it"]), Some(1))
        });
        run(script("", Some("hmm"), &[]), || {
            assert_eq!(press(&["Delete", "Keep it"]), None)
        });
    }

    #[test]
    fn a_question_asked_until_it_is_answered_well_ends() {
        // As the backup's new passphrase asks: from the start on each slip.
        let mut asked = 0;
        let steps = run(script("", Some("short"), &["short"]), || loop {
            asked += 1;
            match text(&question("Passphrase", true, None)) {
                Some(t) if t.len() >= 8 => break,
                Some(_) => {}
                None => break,
            }
        });
        assert_eq!(asked, 3);
        assert!(!act::says(&steps).contains("short"));
    }

    #[test]
    fn dialogs_that_never_end_are_dismissed_at_last() {
        run(script("", None, &[]), || {
            while press(&["Try again", "Cancel"]).is_some() {}
        });
    }

    #[test]
    fn what_others_ask_is_never_answered_and_the_script_goes_on_after() {
        run(script("rename", Some("Fixer"), &[]), || {
            aside(|| {
                assert!(!armed());
                assert!(menu(&items()).is_none());
                assert!(ask(&question("Vault", true, None), "").is_none());
            });
            assert_eq!(popup(&items()), Some(1));
        });
    }

    #[test]
    fn what_waits_for_the_app_runs_after_the_click_and_is_answered() {
        let got = Rc::new(RefCell::new(None));
        let g = Rc::clone(&got);
        run(script("rename", Some("Do it"), &[]), move || {
            later(move || *g.borrow_mut() = text(&question("Task", false, None)));
            assert_eq!(popup(&items()), Some(1));
        });
        assert_eq!(got.borrow().as_deref(), Some("Do it"));
    }

    #[test]
    fn a_panic_leaves_nothing_armed() {
        let quiet = std::panic::catch_unwind(|| run(script("rename", None, &[]), || panic!("no")));
        assert!(quiet.is_err() && !armed());
    }

    #[test]
    fn a_picked_answer_is_the_one_meant_or_none() {
        let names = ["web-one", "web-two", "db"];
        let suggest = |t: &str| {
            (names.iter())
                .filter(|n| n.contains(&t.to_lowercase()))
                .map(|n| Suggestion {
                    label: n.to_string(),
                    detail: String::new(),
                    value: n.to_string(),
                })
                .collect()
        };
        let check = |t: &str| (!names.contains(&t)).then(|| "Pick one".to_string());
        let pick = Pick {
            suggest: &suggest,
            check: &check,
            browse: false,
            glyph: ' ',
            paths: false,
        };
        let q = question("Host", false, Some(&pick));
        assert_eq!(settle(&q, "DB").as_deref(), Ok("db"));
        assert_eq!(settle(&q, "two").as_deref(), Ok("web-two"));
        let why = settle(&q, "web").unwrap_err().unwrap();
        assert!(why.contains("web-one, web-two"), "{why}");
        assert!(settle(&q, "mail").is_err());
    }

    #[test]
    fn new_notes_alone_keep_the_title() {
        let s = Script {
            notes: Some("why".into()),
            ..Script::default()
        };
        run(s, || {
            let q = Ask {
                initial: "Fix",
                notes: true,
                ..question("Edit quest", false, None)
            };
            let Some(Reply::Answered(a)) = ask(&q, "old") else {
                panic!("not answered");
            };
            assert_eq!((a.text.as_str(), a.notes.as_str()), ("Fix", "why"));
        });
    }
}
