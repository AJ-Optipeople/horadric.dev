//! Thinking during the pause: a sentence goes to the talker a breath
//! after the human stops speaking, while the pause that ends it still
//! runs, so the wait is the longer of pause and round trip and not their
//! sum (decided 2026-12-20: speed is the feature).
//!
//! Until the pause is over the sentence is not the human's command yet.
//! Nothing of that early turn reaches them or the desktop: its words are
//! kept unsaid, and what it would do is held ([`holds`]). When the pause
//! ends on the same words ([`same`]) what was kept is let go and the turn
//! carries on live. When the human goes on speaking the turn is cut, and
//! the talker's next prompt says the words were cut short and are
//! replaced ([`cut_note`]), since its session keeps every prompt it got.
//!
//! The rules here are the pure ones. The ear that hears the breath is
//! `dictate/open.rs` and the app's side is `hireling/ahead.rs`, both in
//! `horadric-ui`.

use crate::hireling_hush::{hush, Hush};
use crate::reflex;

/// The quiet after which a sentence goes ahead, in ms: above the gaps
/// between words, so most speech that goes on has gone on by then.
pub const QUIET_MS: u32 = 300;

/// This much more speech after a sentence went ahead and the human is
/// going on, in ms. Less is a click or a breath, which moves the pause
/// but not the words.
pub const WENT_ON_MS: u32 = 120;

/// The longest a turn waits for its pause, in ms. The pause's own ceiling
/// is 4.5 s and a slow writer may add to it; past this the ear has lost
/// the sentence, and a held call must not hang until its caller gives up.
pub const LONGEST_MS: u64 = 12_000;

/// A score under this and the words plainly go on ("Open the mail from",
/// "and then, um"): the turn would be thrown away more often than kept.
const GOES_ON: f32 = 0.2;

/// Whether `text`, a sentence as written down a breath after its last
/// word, is worth a turn of the talker before its pause is over. `asked`
/// as for [`hush`].
pub fn worth(text: &str, asked: bool) -> bool {
    let done = match hush(text, asked) {
        // A stop acts at once and a hold is never said.
        Hush::Now | Hush::Hold => return false,
        Hush::Done(done) => done,
    };
    // A reflex is tried first for these and asks no model: a talker's
    // turn beside it would act twice.
    // A bare number is the reflex's too while the numbers are up, and it
    // is in neither grammar.
    let command = reflex::parse(text).is_some()
        || reflex::everyday::parse(text).is_some()
        || reflex::point::number(text).is_some();
    done >= GOES_ON && !command
}

/// Whether the sentence the pause ended, `said`, is the one that went
/// ahead as `ahead`: the same words, however written.
pub fn same(ahead: &str, said: &str) -> bool {
    let (a, b) = (reflex::norm(ahead), reflex::norm(said));
    !a.is_empty() && a == b
}

/// How the Hireling stands when a sentence could go ahead.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Standing {
    /// The app's calls pass the hold: without it an early turn could act
    /// before the pause is over, so nothing goes ahead.
    pub wired: bool,
    /// The talker is up and takes a prompt now.
    pub ready: bool,
    /// A turn of the talker's is out, other than a cut one still ending.
    pub turn_out: bool,
    /// Sentences wait for the talker, or are held for their second half.
    pub waiting: bool,
    /// The doer is on a task, or a reflex acts.
    pub acting: bool,
    /// The orb asks a question: the next words are its answer.
    pub asking: bool,
    /// The Hireling's calls are refused now: the window in front is one
    /// it does nothing in, or the human has it stopped.
    pub refused: bool,
    /// The talker is due to be rotated at the next sentence.
    pub rotates: bool,
}

/// Why a sentence does not go ahead as things stand, in a few words for
/// the trace. None when it may: only into a talker with nothing else to
/// do, so an early turn is never mixed with a command the human did
/// finish.
pub fn why_not(s: &Standing) -> Option<&'static str> {
    [
        (!s.wired, "calls not held"),
        (!s.ready, "talker not ready"),
        (s.turn_out, "a turn is out"),
        (s.waiting, "sentences wait"),
        (s.acting, "the Hireling acts"),
        (s.asking, "the orb asks"),
        (s.refused, "calls are refused"),
        (s.rotates, "the talker rotates"),
    ]
    .into_iter()
    .find_map(|(no, why)| no.then_some(why))
}

/// Whether a sentence may go ahead as things stand.
pub fn may_begin(s: &Standing) -> bool {
    why_not(s).is_none()
}

/// Whether a call of the talker's is held while its sentence waits for
/// the pause: `op` as `horadric mcp` names it, `action` its takeover
/// action, `reflex` when a reflex made it as the talker. Looking is let
/// through, since it changes nothing and the turn gets further meanwhile.
pub fn holds(op: &str, action: &str, reflex: bool) -> bool {
    // A reflex runs only for a sentence whose pause is over.
    if reflex {
        return false;
    }
    match op {
        "desktop.allow" => action != "see",
        "hireling.projects" | "hireling.sessions" => false,
        _ => op.starts_with("hireling."),
    }
}

/// What a held call is answered when its turn is cut.
pub const CUT_CALL: &str = "Not done: the human was still speaking, so the words you got were \
    not their whole sentence. Do nothing more and say nothing. Their whole sentence follows.";

/// What the talker's next prompt opens with after turns on `words` were
/// cut: its session still holds those words as said, and they were not.
pub fn cut_note(words: &[String]) -> String {
    let said: Vec<String> = words.iter().map(|w| format!("\"{}\"", w.trim())).collect();
    format!(
        "Note from Horadric, not from the human: the words {} reached you before the human had \
         finished speaking. They were cut short and are no command. Nothing you said or did \
         about them reached the human or the screen. Forget them and go only by what the human \
         says now, which replaces them.",
        said.join(" and ")
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_whole_sentence_goes_ahead() {
        for text in [
            "What's happening?",
            "I don't see LinkedIn up.",
            "Can you summarize the mail from Acme for me?",
            "Tell me who sent the last mail.",
        ] {
            assert!(worth(text, false), "{text}");
        }
        // A short reply to the Hireling's question too.
        assert!(worth("The one from Acme.", true));
    }

    #[test]
    fn words_that_plainly_go_on_do_not() {
        for text in [
            "Open the mail from",
            "I want you to find the document and",
            "So, um",
            "Can you tell me,",
            "",
        ] {
            assert!(!worth(text, false), "{text}");
        }
    }

    #[test]
    fn a_stop_a_hold_and_a_reflex_command_do_not() {
        for text in [
            "Stop.",
            "Wait.",
            "Hold on.",
            "Hmm...",
            "Scroll down.",
            "Click Reply.",
            "Go to YouTube.",
            "next tab",
        ] {
            assert!(!worth(text, false), "{text}");
        }
    }

    #[test]
    fn the_same_words_confirm_and_other_words_do_not() {
        assert!(same("What's happening?", "whats happening"));
        assert!(same("Open the inbox.", " open the inbox "));
        assert!(!same("Open the inbox.", "Open the inbox and reply."));
        assert!(!same("", ""));
    }

    #[test]
    fn only_an_idle_wired_talker_thinks_ahead() {
        let idle = Standing {
            wired: true,
            ready: true,
            ..Standing::default()
        };
        assert!(may_begin(&idle));
        assert_eq!(why_not(&Standing::default()), Some("calls not held"));
        for busy in [
            Standing {
                wired: false,
                ..idle
            },
            Standing {
                ready: false,
                ..idle
            },
            Standing {
                turn_out: true,
                ..idle
            },
            Standing {
                waiting: true,
                ..idle
            },
            Standing {
                acting: true,
                ..idle
            },
            Standing {
                asking: true,
                ..idle
            },
            Standing {
                refused: true,
                ..idle
            },
            Standing {
                rotates: true,
                ..idle
            },
        ] {
            assert!(!may_begin(&busy), "{busy:?}");
        }
    }

    #[test]
    fn what_acts_is_held_and_what_looks_is_not() {
        assert!(holds("desktop.allow", "operate", false));
        // An action the app does not know is not let through as a look.
        assert!(holds("desktop.allow", "", false));
        assert!(!holds("desktop.allow", "see", false));
        assert!(!holds("desktop.allow", "operate", true));
        assert!(!holds("desktop.mode", "", false));
        assert!(!holds("desktop.done", "", false));
        assert!(holds("hireling.hand_over", "", false));
        assert!(holds("hireling.send", "", false));
        assert!(holds("hireling.start", "", false));
        assert!(holds("hireling.quest_add", "", false));
        assert!(holds("hireling.clear", "", false));
        assert!(!holds("hireling.projects", "", false));
        assert!(!holds("hireling.sessions", "", false));
        assert!(!holds("trail.recall", "", false));
    }

    #[test]
    fn the_note_names_every_cut_sentence_and_says_it_is_replaced() {
        let note = cut_note(&["Open the".into(), " Open the mail ".into()]);
        assert!(
            note.contains("\"Open the\" and \"Open the mail\""),
            "{note}"
        );
        assert!(note.contains("cut short"));
        assert!(note.contains("replaces them"));
        assert!(note.starts_with("Note from Horadric, not from the human"));
    }
}
