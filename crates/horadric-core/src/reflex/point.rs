//! Pointing and numbers: what the human asks to be shown on the screen
//! without anything being done to a program.
//!
//! "Where is the export button?" is answered by a frame round the button,
//! and "show numbers" puts a number beside each control of the window in
//! front, so "click 7" or just "7" reaches a button that has no name.
//! Neither sends any input, so nothing here is judged for risk: a frame
//! round Delete deletes nothing. The click a number then leads to is an
//! ordinary click, judged where clicks are.
//!
//! A number is only a number while the badges are up. "Click 7" with none
//! on screen is the calculator's 7, so [`number`] is asked by the app
//! only then, and [`super::parse`] never reads a sentence as one.

use super::{articles, is, starts, strip_lead, strip_tail, target, words_of, Command, Word};
use super::{CLICK, FILLER};

/// Asks where something is. What follows is its name.
pub(super) const WHERE: &[&[&str]] = &[
    &["where", "is"],
    &["wheres"],
    &["where", "are"],
    &["where", "do", "i", "find"],
    &["where", "can", "i", "find"],
    &["where", "would", "i", "find"],
    &["point", "to"],
    &["point", "at"],
    &["point", "out"],
    &["point", "me", "to"],
    &["hvor", "er"],
    &["hvor", "ligger"],
    &["hvor", "sidder"],
    &["hvor", "finder", "jeg"],
    &["hvor", "kan", "jeg", "finde"],
    &["peg", "på"],
    &["peg", "hen", "på"],
    &["peg", "ud"],
];

/// The same asked the long way round, with the verb after the name:
/// "show me where the export button is".
pub(super) const WHERE_LONG: &[&[&str]] = &[
    &["show", "me", "where"],
    &["tell", "me", "where"],
    &["vis", "mig", "hvor"],
    &["fortæl", "mig", "hvor"],
];

/// What ends a question asked the long way round.
const IS: &[&str] = &["is", "are", "er", "ligger", "sidder"];

/// "Show me X": pointed at when X is a control one presses, gone to when
/// it is a place (a folder, a tab, a link), see [`super::decide_with`].
pub(super) const SHOW: &[&[&str]] = &[&["show", "me"], &["vis", "mig"]];

/// Puts the numbers up.
pub(super) const NUMBERS_ON: &[&[&str]] = &[
    &["show", "numbers"],
    &["show", "the", "numbers"],
    &["show", "me", "numbers"],
    &["show", "me", "the", "numbers"],
    &["numbers", "on"],
    &["number", "everything"],
    &["number", "the", "buttons"],
    &["vis", "tal"],
    &["vis", "tallene"],
    &["vis", "numre"],
    &["vis", "numrene"],
    &["vis", "mig", "tal"],
    &["vis", "mig", "tallene"],
    &["vis", "mig", "numre"],
    &["vis", "mig", "numrene"],
    &["sæt", "tal", "på"],
    &["sæt", "numre", "på"],
];

/// Takes them down.
pub(super) const NUMBERS_OFF: &[&[&str]] = &[
    &["hide", "numbers"],
    &["hide", "the", "numbers"],
    &["remove", "numbers"],
    &["remove", "the", "numbers"],
    &["numbers", "off"],
    &["no", "numbers"],
    &["skjul", "tal"],
    &["skjul", "tallene"],
    &["skjul", "numre"],
    &["skjul", "numrene"],
    &["fjern", "tal"],
    &["fjern", "tallene"],
    &["fjern", "numre"],
    &["fjern", "numrene"],
    &["tal", "fra"],
    &["numre", "fra"],
];

/// The command `ws` says among these, None when it says none. `ws` is a
/// sentence's words with what is said before and after a command off.
pub(super) fn parse(ws: &[Word]) -> Option<Command> {
    if NUMBERS_ON.iter().any(|p| is(ws, p)) {
        return Some(Command::Numbers(true));
    }
    if NUMBERS_OFF.iter().any(|p| is(ws, p)) {
        return Some(Command::Numbers(false));
    }
    if let Some(p) = WHERE_LONG.iter().find(|p| starts(ws, p)) {
        let mut rest = &ws[p.len()..];
        // "Show me where is X" and "show me where X is" ask the same.
        if rest.first().is_some_and(|w| IS.contains(&w.w.as_str())) {
            rest = &rest[1..];
        } else if rest.last().is_some_and(|w| IS.contains(&w.w.as_str())) {
            rest = &rest[..rest.len() - 1];
        }
        return target(rest).map(Command::Point);
    }
    if let Some(p) = WHERE.iter().find(|p| starts(ws, p)) {
        return target(&ws[p.len()..]).map(Command::Point);
    }
    if let Some(p) = SHOW.iter().find(|p| starts(ws, p)) {
        return target(&ws[p.len()..]).map(Command::Show);
    }
    None
}

/// Said before a number and meaning the same as the number alone.
const NUMBER_WORD: &[&str] = &["number", "nummer", "nr", "no", "tal", "tallet"];

/// The most a badge shows, and so the most a sentence can mean.
pub const MOST: u32 = 99;

const UNITS: &[(&str, u32)] = &[
    ("one", 1),
    ("two", 2),
    ("three", 3),
    ("four", 4),
    ("five", 5),
    ("six", 6),
    ("seven", 7),
    ("eight", 8),
    ("nine", 9),
    ("en", 1),
    ("et", 1),
    ("een", 1),
    ("to", 2),
    ("tre", 3),
    ("fire", 4),
    ("fem", 5),
    ("seks", 6),
    ("syv", 7),
    ("otte", 8),
    ("ni", 9),
];

const TEENS: &[(&str, u32)] = &[
    ("ten", 10),
    ("eleven", 11),
    ("twelve", 12),
    ("thirteen", 13),
    ("fourteen", 14),
    ("fifteen", 15),
    ("sixteen", 16),
    ("seventeen", 17),
    ("eighteen", 18),
    ("nineteen", 19),
    ("ti", 10),
    ("elleve", 11),
    ("tolv", 12),
    ("tretten", 13),
    ("fjorten", 14),
    ("femten", 15),
    ("seksten", 16),
    ("sytten", 17),
    ("atten", 18),
    ("nitten", 19),
];

const TENS: &[(&str, u32)] = &[
    ("twenty", 20),
    ("thirty", 30),
    ("forty", 40),
    ("fourty", 40),
    ("fifty", 50),
    ("sixty", 60),
    ("seventy", 70),
    ("eighty", 80),
    ("ninety", 90),
    ("tyve", 20),
    ("tredive", 30),
    ("fyrre", 40),
    ("halvtreds", 50),
    ("tres", 60),
    ("halvfjerds", 70),
    ("firs", 80),
    ("halvfems", 90),
];

fn of(table: &[(&str, u32)], w: &str) -> Option<u32> {
    table.iter().find(|(said, _)| *said == w).map(|(_, n)| *n)
}

/// The number `ws` is, all of it: digits, or the words for it in English
/// ("twenty one") or Danish ("enogtyve", "en og tyve").
fn spoken(ws: &[&str]) -> Option<u32> {
    let n = match ws {
        [w] if w.chars().all(|c| c.is_ascii_digit()) => w.parse().ok()?,
        [w] => of(UNITS, w)
            .or_else(|| of(TEENS, w))
            .or_else(|| of(TENS, w))
            .or_else(|| {
                // Danish says the unit first, in one word.
                let (unit, tens) = w.split_once("og")?;
                Some(of(UNITS, unit)? + of(TENS, tens)?)
            })?,
        [tens, unit] => of(TENS, tens)? + of(UNITS, unit)?,
        [unit, "og", tens] => of(UNITS, unit)? + of(TENS, tens)?,
        _ => return None,
    };
    (1..=MOST).contains(&n).then_some(n)
}

/// The number `text` says and nothing else, alone or after a word for
/// clicking: "7", "seven", "click 7", "tryk på nummer syv". None for
/// anything more, so "7 emails from Anna" stays a sentence.
///
/// Asked only while the numbers are up: without them "click 7" is the
/// button called 7.
pub fn number(text: &str) -> Option<u32> {
    let kept: Vec<Word> = words_of(text)
        .into_iter()
        .filter(|w| !FILLER.contains(&w.w.as_str()))
        .collect();
    let mut ws = strip_tail(strip_lead(&kept));
    if let Some(p) = CLICK.iter().find(|p| starts(ws, p) && ws.len() > p.len()) {
        ws = articles(&ws[p.len()..]);
    }
    if ws.len() > 1 && NUMBER_WORD.contains(&ws[0].w.as_str()) {
        ws = &ws[1..];
    }
    let plain: Vec<&str> = ws.iter().map(|w| w.w.as_str()).collect();
    spoken(&plain)
}

/// What the human is told when the number they said is on no badge.
pub fn no_such_number(n: u32) -> String {
    format!("There is no {n} on screen. Say show numbers to number it again.")
}

#[cfg(test)]
mod tests {
    use super::super::{decide, parse as parse_text, told, Act, Element, Front, Refused, RoleHint};
    use super::*;

    fn el(name: &str, role: &str) -> Element {
        Element {
            name: name.into(),
            role: role.into(),
            ref_id: Some(format!("e{}", name.len())),
            enabled: true,
            on_screen: true,
        }
    }

    fn front(elements: Vec<Element>) -> Front {
        Front {
            title: "Report - Acme Studio".into(),
            elements,
            ..Front::default()
        }
    }

    fn pointed(text: &str) -> Option<(Vec<String>, Option<RoleHint>)> {
        match parse_text(text)? {
            Command::Point(t) => Some((t.names, t.role)),
            _ => None,
        }
    }

    #[test]
    fn asking_where_something_is_points_at_it() {
        for (text, name) in [
            ("where is save", "save"),
            ("Where is Save?", "save"),
            ("Where's the Save As command?", "save as command"),
            ("where are the settings", "settings"),
            ("where do I find the settings", "settings"),
            ("point to the settings", "settings"),
            ("Point at Settings.", "settings"),
            ("can you point out the settings please", "settings"),
            ("show me where the settings are", "settings"),
            ("show me where is settings", "settings"),
            ("hvor er indstillinger", "indstillinger"),
            ("Hvor er Indstillinger?", "indstillinger"),
            ("hvor finder jeg indstillinger", "indstillinger"),
            ("peg på indstillinger", "indstillinger"),
            ("vis mig hvor indstillinger er", "indstillinger"),
        ] {
            assert_eq!(
                pointed(text).map(|(names, _)| names),
                Some(vec![name.to_string()]),
                "{text}"
            );
        }
    }

    #[test]
    fn a_role_said_with_the_name_is_kept_for_the_match() {
        assert_eq!(
            pointed("where is the export button"),
            Some((vec!["export".into()], Some(RoleHint::Button)))
        );
        assert_eq!(
            pointed("point to the search field"),
            Some((vec!["search".into()], Some(RoleHint::Field)))
        );
        assert_eq!(
            pointed("hvor er eksport knappen"),
            Some((vec!["eksport".into()], Some(RoleHint::Button)))
        );
    }

    #[test]
    fn a_question_with_no_name_or_two_acts_is_no_point() {
        for text in [
            "where is",
            "where is the button",
            "point to",
            "where is save and click it",
            "where is the report I wrote for the board meeting last week",
            "where were we",
        ] {
            assert_eq!(pointed(text), None, "{text}");
        }
    }

    #[test]
    fn show_me_is_its_own_command() {
        assert!(matches!(parse_text("show me Save"), Some(Command::Show(_))));
        assert!(matches!(parse_text("vis mig Gem"), Some(Command::Show(_))));
        // The plain Danish "vis" still opens.
        assert!(matches!(parse_text("vis kladder"), Some(Command::Open(_))));
    }

    #[test]
    fn a_point_takes_one_match_of_any_role_enabled_or_not() {
        let mut save = el("Save", "Button");
        save.enabled = false;
        let f = front(vec![
            el("Search", "Edit"),
            save,
            el("Export to PDF", "MenuItem"),
        ]);
        let point = |text: &str| decide(&parse_text(text).unwrap(), &f, &[]);
        // Disabled and called a risky word: it is only shown.
        assert_eq!(point("where is save"), Ok(Act::Point { element: 1 }));
        assert_eq!(
            point("point to the search field"),
            Ok(Act::Point { element: 0 })
        );
        // A part of a name is enough to point by, when one name holds it.
        assert_eq!(point("where is export"), Ok(Act::Point { element: 2 }));
        assert_eq!(point("where is print"), Err(Refused::NoTarget));
    }

    #[test]
    fn two_matches_go_to_the_talker_unless_the_role_said_leaves_one() {
        let f = front(vec![
            el("Export", "Button"),
            el("Export", "MenuItem"),
            el("Open file", "Button"),
            el("Open folder", "Button"),
        ]);
        let point = |text: &str| decide(&parse_text(text).unwrap(), &f, &[]);
        assert_eq!(point("where is export"), Err(Refused::Ambiguous(2)));
        assert_eq!(
            point("where is the export button"),
            Ok(Act::Point { element: 0 })
        );
        assert_eq!(point("where is open"), Err(Refused::Ambiguous(2)));
    }

    #[test]
    fn an_element_off_screen_is_not_pointed_at() {
        let mut far = el("Archive", "Button");
        far.on_screen = false;
        let f = front(vec![far]);
        assert_eq!(
            decide(&parse_text("where is archive").unwrap(), &f, &[]),
            Err(Refused::NoTarget)
        );
    }

    #[test]
    fn show_me_points_at_a_control_and_goes_to_a_place() {
        let f = front(vec![
            el("Save", "Button"),
            el("Drafts", "TreeItem"),
            el("Report.docx", "ListItem"),
            el("Billing", "TabItem"),
        ]);
        let show = |text: &str| decide(&parse_text(text).unwrap(), &f, &[]);
        assert_eq!(show("show me Save"), Ok(Act::Point { element: 0 }));
        assert_eq!(
            show("show me drafts"),
            Ok(Act::Click {
                element: 1,
                double: false
            })
        );
        assert_eq!(
            show("show me report.docx"),
            Ok(Act::Click {
                element: 2,
                double: true
            })
        );
        assert_eq!(
            show("vis mig billing"),
            Ok(Act::Click {
                element: 3,
                double: false
            })
        );
        assert_eq!(show("show me the invoice"), Err(Refused::NoTarget));
    }

    #[test]
    fn the_numbers_go_up_and_down_by_name() {
        for text in [
            "show numbers",
            "Show numbers.",
            "show the numbers",
            "can you show me the numbers please",
            "vis tal",
            "Vis numre.",
            "vis tallene",
        ] {
            assert_eq!(parse_text(text), Some(Command::Numbers(true)), "{text}");
        }
        for text in [
            "hide numbers",
            "Hide the numbers.",
            "skjul tal",
            "fjern numrene",
        ] {
            assert_eq!(parse_text(text), Some(Command::Numbers(false)), "{text}");
        }
        assert_eq!(
            decide(&Command::Numbers(true), &Front::default(), &[]),
            Ok(Act::Numbers(true))
        );
    }

    #[test]
    fn a_number_is_read_alone_or_after_a_click() {
        for (text, n) in [
            ("7", 7),
            ("7.", 7),
            ("Seven.", 7),
            ("click 7", 7),
            ("Click on 12.", 12),
            ("press 7", 7),
            ("click number 7", 7),
            ("number seven please", 7),
            ("klik 7", 7),
            ("klik på 7", 7),
            ("tryk 7", 7),
            ("tryk på nummer syv", 7),
            ("syv", 7),
            ("twenty one", 21),
            ("twenty-one", 21),
            ("enogtyve", 21),
            ("en og tyve", 21),
            ("fyrre", 40),
            ("48", 48),
            ("um, 3", 3),
        ] {
            assert_eq!(number(text), Some(n), "{text}");
        }
    }

    #[test]
    fn a_sentence_that_only_holds_a_number_is_not_one() {
        for text in [
            "",
            "0",
            "100",
            "7 emails from Anna",
            "click 7 and then 8",
            "click reply",
            "open 7",
            "scroll down",
            "seven eleven",
            "number",
            "click",
            "3.5",
        ] {
            assert_eq!(number(text), None, "{text}");
        }
    }

    #[test]
    fn the_talker_is_told_that_nothing_was_clicked() {
        let els = vec![el("Save", "Button")];
        let line = told(&Act::Point { element: 0 }, &els, &[], "Acme");
        assert_eq!(
            line,
            "done by reflex: framed Save on screen to show where it is, without clicking it in \
             Acme"
        );
        assert!(told(&Act::Numbers(true), &els, &[], "Acme").contains("numbered"));
    }
}
