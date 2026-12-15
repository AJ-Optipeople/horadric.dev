//! How long a quiet ends a sentence the Hireling's open microphone heard,
//! judged by the words already written down of it (docs/plan/skydive.md,
//! step 9). The ear writes a sentence down as soon as speech stops, so by
//! the time the pause could end it the words are known, and they say
//! whether to wait out the whole pause.
//!
//! A pause that ends a sentence costs its length on every command, yet cut
//! short it splits "open LinkedIn and ... the inbox" in two. So the words
//! decide: a stop acts at once, a sentence that is clearly done ends at a
//! short pause, and anything that may go on keeps the long one.

use crate::reflex::{self, Command};

/// When a quiet ends the sentence written down so far.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hush {
    /// "Stop": acted on now, with no pause at all. Wanted most while the
    /// Hireling acts, and it touches no program, so a stop heard a little
    /// early does no harm.
    Now,
    /// Done: a command the reflexes know, a short answer, or a short
    /// sentence that ends in a full stop or a question mark. The short
    /// pause ends it.
    Soon,
    /// It may go on: it ends in "and", "to", a comma, a filler, or it is
    /// long or has no end mark. The full pause ends it.
    Late,
}

/// Longer than this and a sentence is someone thinking aloud, likely to
/// go on after a breath, even with a full stop written after it.
pub const SHORT_WORDS: usize = 12;

/// Words a sentence is not finished on: it was cut where the speaker drew
/// breath. Pronouns and particles are left out, since commands end on
/// them ("close it", "luk den", "turn it on", "luk den så").
const UNFINISHED: &[&str] = &[
    // English.
    "and", "or", "but", "to", "the", "a", "an", "of", "with", "from", "for", "into", "onto",
    "at", "my", "your", "our", "their", "because", "if", "than", "um", "umm", "uh", "uhm", "er",
    "erm", "eh", "ehm", "hmm", "like",
    // Danish.
    "og", "eller", "men", "at", "til", "af", "med", "fra", "fordi", "hvis", "når", "end", "min",
    "mit", "mine", "din", "dit", "dine", "vores", "en", "et", "øh", "øhm", "øhh", "altså",
];

/// Whole sentences that answer the Hireling: done however short.
const ANSWERS: &[&str] = &[
    "yes", "yeah", "yep", "no", "nope", "ok", "okay", "sure", "thanks", "thank you", "go on",
    "carry on", "continue", "cancel", "do it", "go ahead", "ja", "nej", "jo", "ja tak", "nej tak",
    "tak", "fortsæt", "gør det", "annuller", "okay tak",
];

/// When a quiet ends `text`, the sentence as written down so far.
pub fn hush(text: &str) -> Hush {
    let text = text.trim();
    if !text.chars().any(char::is_alphanumeric) {
        return Hush::Late;
    }
    let command = reflex::parse(text);
    if command == Some(Command::Stop) {
        return Hush::Now;
    }
    if trails_off(text) {
        return Hush::Late;
    }
    // The everyday commands are reflexes too ("go to YouTube", "volume
    // up"), and as clearly done as a click.
    if command.is_some()
        || reflex::everyday::parse(text).is_some()
        || ANSWERS.contains(&reflex::norm(text).as_str())
    {
        return Hush::Soon;
    }
    let ended = text.ends_with(['.', '!', '?']);
    if ended && text.split_whitespace().count() <= SHORT_WORDS {
        Hush::Soon
    } else {
        Hush::Late
    }
}

/// Whether `text` stops where a sentence goes on: a comma or the like, an
/// ellipsis, or a word nothing ends on. The model writes a full stop
/// after nearly anything, so a word before it still counts.
fn trails_off(text: &str) -> bool {
    if text.ends_with([',', ';', ':', '-', '\u{2013}', '\u{2014}', '\u{2026}']) || text.ends_with("..") {
        return true;
    }
    let words = reflex::norm(text);
    words
        .rsplit(' ')
        .next()
        .is_some_and(|last| UNFINISHED.contains(&last))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_humans_sentences_of_today_end_at_the_short_pause() {
        for said in [
            "Open LinkedIn in a new browser window.",
            "Yes.",
            "What's happening? I don't see LinkedIn up.",
            "I need you to go to LinkedIn.com now.",
        ] {
            assert_eq!(hush(said), Hush::Soon, "{said}");
        }
    }

    #[test]
    fn stop_in_either_language_acts_at_once() {
        for said in [
            "Stop.", "stop", "Stop, stop.", "Stop stop!", "No, stop!", "Stands!", "Stands nu.",
            "Hold op.", "hold op", "Nej, stop.",
        ] {
            assert_eq!(hush(said), Hush::Now, "{said}");
        }
    }

    #[test]
    fn a_stop_inside_a_longer_sentence_is_no_stop() {
        assert_ne!(hush("Stop the music."), Hush::Now);
        assert_ne!(hush("Don't stop now, open the next one."), Hush::Now);
    }

    #[test]
    fn commands_the_reflexes_know_end_soon_written_with_or_without_a_stop() {
        for said in [
            "Close this.",
            "go back",
            "Scroll down.",
            "Click Send",
            "Switch to Outlook.",
            "Åbn LinkedIn.",
            "luk vinduet",
            "Gå tilbage.",
            "Næste.",
            "Skift til Outlook",
            "Luk den så.",
        ] {
            assert_eq!(hush(said), Hush::Soon, "{said}");
        }
    }

    #[test]
    fn everyday_commands_end_soon_and_never_take_a_stop() {
        for said in [
            "go to youtube",
            "Search for cheap flights to Rome",
            "volume up",
            "start spotify",
            "next tab",
            "Press control enter",
        ] {
            assert_eq!(hush(said), Hush::Soon, "{said}");
        }
        // A stop is the click grammar's, which acts on it at once; the
        // everyday grammar, asked first by the reflexes, must not take it.
        for said in ["stop", "Stop.", "Stands!", "hold op"] {
            assert!(reflex::everyday::parse(said).is_none(), "{said}");
        }
        assert_eq!(hush("go to youtube and"), Hush::Late);
    }

    #[test]
    fn short_answers_end_soon() {
        for said in ["Yes", "no", "Okay.", "Go on.", "Ja.", "Nej tak", "Fortsæt", "Tak."] {
            assert_eq!(hush(said), Hush::Soon, "{said}");
        }
    }

    #[test]
    fn a_sentence_cut_at_a_breath_waits_for_the_rest() {
        for said in [
            "Open LinkedIn and",
            "Open LinkedIn and.",
            "I need you to go to",
            "Can you open the",
            "Open the settings,",
            "Write a mail to Acme about the.",
            "So, um",
            "Hmm...",
            "Type hello and",
            "Åbn LinkedIn og",
            "Kan du gå til",
            "Jeg skal bruge, øh",
            "Skriv en mail til",
            "Skriv en mail til Globex om at",
            "Find the invoice from",
        ] {
            assert_eq!(hush(said), Hush::Late, "{said}");
        }
    }

    #[test]
    fn a_long_or_unpunctuated_sentence_keeps_the_long_pause() {
        // No end mark: a model that writes none, or one cut mid thought.
        assert_eq!(hush("i need you to go to linkedin com now"), Hush::Late);
        assert_eq!(hush("Kan du finde den sidste faktura fra Globex"), Hush::Late);
        let long = "I want you to look at the mail from Acme and once you have read it write a reply.";
        assert!(long.split_whitespace().count() > SHORT_WORDS);
        assert_eq!(hush(long), Hush::Late);
        // Short and ended, it is done, in Danish too.
        assert_eq!(hush("Kan du finde den sidste faktura fra Globex?"), Hush::Soon);
        assert_eq!(hush("Hvad sker der?"), Hush::Soon);
    }

    #[test]
    fn nothing_written_waits() {
        assert_eq!(hush(""), Hush::Late);
        assert_eq!(hush(" . "), Hush::Late);
    }
}
