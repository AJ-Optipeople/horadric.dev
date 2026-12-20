//! Whether a half heard sentence is a whole command already, so the
//! reflex can run after a breath and not after the whole pause
//! (docs/plan/skydive.md, step 12).
//!
//! The open microphone writes a sentence down a quarter second after
//! speech stops, while the pause that would end it still runs. A reflex
//! asks no model, so the pause is all of its latency: for a command that
//! is plainly whole it is cut to [`QUIET_MS`].
//!
//! The price of being wrong is an act on half a sentence ("scroll down"
//! run before "to the comments and click Reply" was said), so every rule
//! here leans to waiting:
//!
//! - Only commands with no name in them: a way to scroll, a tab to the
//!   side, back and forward, zoom, the volume. "Click", "open", "go to",
//!   "type", "search" and "switch to" all take words after them, and their
//!   target may be half said.
//! - Only what the other way undoes at once. Closing, pasting, cutting,
//!   undoing, reloading and pressing the button called Next can lose
//!   something, so they wait out the pause like any sentence.
//! - Never one word: "back", "next" and "louder" begin too many sentences.
//! - Never words another known phrasing begins with and means otherwise
//!   by ("next" before "next tab").
//! - Never what the risk rules name ([`risk::commit_word`], [`risky`]),
//!   and never words the pause's own judge hears as unfinished
//!   ([`hush`]): a comma, "and", "the", a filler at the end.

use super::everyday::{self, Deed};
use super::{is, risky, starts, strip_lead, strip_tail, words_of, Command, Word, FILLER};
use crate::hireling_hush::{hush, Hush};
use crate::hireling_risk as risk;

/// The quiet after which a command that is [`complete`] is run, in ms.
/// Above the gaps between the words of one command, below the breath
/// between two sentences.
pub const QUIET_MS: u32 = 300;

/// What a command comes to, for telling two phrasings of one apart from
/// two commands.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Meant {
    Plain(Command),
    Everyday(everyday::Command),
}

fn meant(text: &str) -> Option<Meant> {
    // The same order as the app tries them in.
    everyday::parse(text)
        .map(Meant::Everyday)
        .or_else(|| super::parse(text).map(Meant::Plain))
}

/// Whether `m` names nothing and is undone by its own opposite.
fn harmless(m: &Meant) -> bool {
    match m {
        // The numbers name nothing and the other word takes them away.
        // Asking where something is names it, and the name may go on, so
        // pointing waits out the pause.
        Meant::Plain(c) => matches!(c, Command::Scroll(_) | Command::Back | Command::Numbers(_)),
        Meant::Everyday(everyday::Command::Window(d)) => matches!(
            d,
            Deed::NextTab
                | Deed::PreviousTab
                | Deed::Forward
                | Deed::ZoomIn
                | Deed::ZoomOut
                | Deed::VolumeUp
                | Deed::VolumeDown
                | Deed::Mute
        ),
        Meant::Everyday(_) => false,
    }
}

/// Every phrasing either grammar knows word for word: the whole commands
/// and the verbs that open one.
fn phrasings() -> impl Iterator<Item = &'static [&'static str]> {
    let plain = [
        super::STOP,
        super::BACK,
        super::NEXT,
        super::PREVIOUS,
        super::CLOSE,
        super::CLICK,
        super::OPEN,
        super::TYPE,
        super::SWITCH,
        super::point::WHERE,
        super::point::WHERE_LONG,
        super::point::SHOW,
        super::point::NUMBERS_ON,
        super::point::NUMBERS_OFF,
        everyday::PRESS,
        everyday::SEARCH_WEB,
        everyday::SEARCH,
        everyday::START,
    ];
    plain
        .into_iter()
        .flat_map(|list| list.iter().copied())
        .chain(
            everyday::DEEDS
                .iter()
                .flat_map(|(_, said)| said.iter().copied()),
        )
        .chain(everyday::SITE_VERBS.iter().map(|(p, _)| *p))
}

/// Whether a known phrasing goes on from `ws` and means something else
/// than `m`: then the words may be its first half.
fn begins_another(ws: &[Word], m: &Meant) -> bool {
    phrasings()
        .filter(|p| p.len() > ws.len() && p.iter().zip(ws).all(|(a, b)| *a == b.w))
        .any(|p| meant(&p.join(" ")).as_ref() != Some(m))
}

/// The words of `text` a command is read from: fillers out, what is said
/// before and after a command off.
fn bare(text: &str) -> Vec<Word> {
    let kept: Vec<Word> = words_of(text)
        .into_iter()
        .filter(|w| !FILLER.contains(&w.w.as_str()))
        .collect();
    strip_tail(strip_lead(&kept)).to_vec()
}

/// Whether `text`, a sentence as written down so far, is a whole command
/// that is safe to run before the pause that would end it is over. Says
/// nothing of whether it can be done: the reflex finds that out as ever.
pub fn complete(text: &str) -> bool {
    let text = text.trim();
    // "Stop" has a way of its own, with no pause at all.
    if !matches!(hush(text, false), Hush::Done(done) if done >= 1.0) {
        return false;
    }
    if risk::commit_word(text).is_some() || risky(text).is_some() {
        return false;
    }
    let Some(m) = meant(text).filter(harmless) else {
        return false;
    };
    let ws = bare(text);
    // A scroll is the one grammar that takes loose words ("scroll down a
    // bit"), so its verb alone is not looked up among the phrasings.
    let verb_only = is(&ws, &["scroll"]) || starts(&ws, &["scroll", "the"]) && ws.len() == 2;
    ws.len() >= 2 && !verb_only && !begins_another(&ws, &m)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whole_harmless_commands_run_early() {
        for text in [
            "scroll down",
            "Scroll down.",
            "Scroll up a bit.",
            "page down",
            "Can you scroll down please?",
            "rul ned",
            "Rul lidt op.",
            "next tab",
            "Go to the next tab.",
            "previous tab",
            "næste fane",
            "go back",
            "Go back.",
            "gå tilbage",
            "zoom in",
            "Zoom out a bit.",
            "volume up",
            "Turn the volume down.",
            "skru op",
            "mute the sound",
        ] {
            assert!(complete(text), "{text}");
        }
    }

    #[test]
    fn a_verb_waiting_for_its_target_waits() {
        for text in [
            "click",
            "Click.",
            "go to",
            "Go to.",
            "open",
            "switch to",
            "type",
            "search for",
            "press",
            "scroll",
            "Scroll the",
            "",
            "   ",
        ] {
            assert!(!complete(text), "{text}");
        }
    }

    #[test]
    fn a_command_with_a_name_in_it_waits() {
        // The name may be half said: "go to YouTube" before "Music".
        for text in [
            "click Reply",
            "go to YouTube",
            "Open LinkedIn in a new browser window.",
            "switch to Outlook",
            "type hello there",
            "search for flights to Rome",
            "press enter",
            "control s",
            "start Notepad",
            // Pointing is harmless, but its name may go on: "where is
            // save" before "as".
            "where is save",
            "Where is the export button?",
            "show me Save",
            "point to the search field",
            "hvor er gem",
            "peg på søgefeltet",
        ] {
            assert!(!complete(text), "{text}");
        }
    }

    #[test]
    fn the_numbers_go_up_and_down_at_a_breath() {
        for text in [
            "show numbers",
            "Show the numbers.",
            "vis tal",
            "Vis numre.",
            "hide numbers",
        ] {
            assert!(complete(text), "{text}");
        }
        // A number itself is a click, and waits like one.
        for text in ["click 7", "7", "seven"] {
            assert!(!complete(text), "{text}");
        }
    }

    #[test]
    fn what_can_lose_something_waits() {
        for text in [
            "close this",
            "close the tab",
            "paste it",
            "cut that",
            "undo that",
            "reload the page",
            "select all",
            "copy that",
            "the next one",
            "take a screenshot",
            "minimize the window",
            "open a new tab",
        ] {
            assert!(!complete(text), "{text}");
        }
    }

    #[test]
    fn one_word_waits_and_so_does_the_start_of_a_longer_phrasing() {
        // "Next" is the button and begins "next tab"; "back" begins too
        // many sentences to be a command at a breath.
        for text in [
            "next", "Next.", "back", "louder", "frem", "previous", "stop",
        ] {
            assert!(!complete(text), "{text}");
        }
        let next = meant("next").expect("a command");
        assert!(begins_another(&bare("next"), &next));
        // Going on to the same command is no reason to wait.
        let zoom = meant("zoom in").expect("a command");
        assert!(!begins_another(&bare("zoom in"), &zoom));
    }

    #[test]
    fn a_sentence_that_plainly_goes_on_waits() {
        for text in [
            "scroll down,",
            "Scroll down and",
            "scroll down and click Send",
            "scroll down the",
            "scroll down um",
            "Scroll down...",
            "go back to the",
        ] {
            assert!(!complete(text), "{text}");
        }
    }

    #[test]
    fn nothing_the_risk_rules_name_runs_early() {
        for text in [
            "send",
            "click Send",
            "delete it",
            "submit",
            "turn off",
            "pay now",
        ] {
            assert!(!complete(text), "{text}");
        }
        // Every phrasing that does run early is clear of both lists.
        for p in phrasings() {
            let text = p.join(" ");
            if complete(&text) {
                assert!(risk::commit_word(&text).is_none(), "{text}");
                assert!(risky(&text).is_none(), "{text}");
            }
        }
    }

    #[test]
    fn only_the_harmless_kinds_among_all_known_phrasings() {
        let early: Vec<String> = phrasings()
            .map(|p| p.join(" "))
            .filter(|t| complete(t))
            .collect();
        assert!(early.len() >= 20, "{early:?}");
        for text in &early {
            let m = meant(text).expect("a command");
            assert!(harmless(&m), "{text}");
            assert!(text.contains(' '), "{text}");
        }
    }
}
