//! A message the Hireling proposed and the human said yes to. The talker
//! offers "shall I tell them: coordinate with each other and ship local
//! when all the changes are done?", the human says "yes, do that", and
//! `hireling_send` with exactly those words goes as the human's own, as
//! though they had dictated it. Without this the guard that keeps the
//! Hireling from inventing messages ([`crate::hireling_reach::send_said`])
//! refused every such send, since "yes, do that" holds none of the words.
//!
//! The guard's purpose holds: the words must stand in the talker's own
//! reply to the human just before this turn (the caller keeps that reply,
//! never tool output or anything older), the human's turn must be a bare
//! yes with nothing else in it, and the send must be the proposal word for
//! word, only quotes, case, punctuation and spacing aside.

/// Words that say yes on their own: a confirmation holds at least one.
const AFFIRM: &[&str] = &[
    "yes",
    "yeah",
    "yep",
    "yup",
    "sure",
    "ok",
    "okay",
    "okey",
    "alright",
    "absolutely",
    "definitely",
    "exactly",
    "correct",
    "perfect",
    "great",
    "good",
    "send",
    "go",
    "do",
    "ja",
    "jo",
    "jep",
    "jeps",
    "okej",
    "gør",
    "kør",
    "fint",
    "perfekt",
    "præcis",
    "godt",
];

/// Words that may stand beside a yes without making it more than one:
/// "go ahead and send it", "yes please, do that", "ja tak, send den".
/// Anything outside these and [`AFFIRM`] is a new instruction or a doubt
/// ("yes but change X", "no", "maybe"), and then the human's own words are
/// what counts.
const ALONG: &[&str] = &[
    "it", "that", "this", "them", "those", "please", "just", "ahead", "then", "and", "so", "sounds",
    "fine", "right", "all", "message", "the", "den", "det", "dem", "bare", "gerne", "tak", "så",
    "lyder", "beskeden", "du", "kan",
];

/// The most words a confirmation has. Past it the human is saying more
/// than yes.
const MOST_WORDS: usize = 6;

/// Fewer words than this in a proposal are only taken when quoted in the
/// reply: "yes" or "ship it" alone stand in many a reply that proposed
/// nothing.
const QUOTED_BELOW: usize = 3;

/// Words in the reply's sentence before the proposal that turn it around:
/// "I would not tell them to ship local" proposes nothing.
const NEGATING: &[&str] = &[
    "not",
    "dont",
    "wont",
    "never",
    "shouldnt",
    "cant",
    "wouldnt",
    "ikke",
    "aldrig",
];

const QUOTES: &[char] = &[
    '"', '\'', '\u{201C}', '\u{201D}', '\u{2018}', '\u{2019}', '\u{00AB}', '\u{00BB}', '\u{201E}',
];

/// What ends a sentence of the reply.
const ENDS: &[char] = &['.', '!', '?', ';', ':', '\n'];

/// The words of `text` with where each stands, lower case, an apostrophe
/// dropped rather than a break, so "don't" is one word.
fn spans(text: &str) -> Vec<(String, usize, usize)> {
    let mut out = Vec::new();
    let mut start = None;
    for (i, ch) in text.char_indices().chain([(text.len(), ' ')]) {
        let inside = ch.is_alphanumeric() || ch == '\'' || ch == '\u{2019}';
        match (inside, start) {
            (true, None) => start = Some(i),
            (false, Some(s)) => {
                let word: String = text[s..i].to_lowercase().replace(['\'', '\u{2019}'], "");
                if !word.is_empty() {
                    out.push((word, s, i));
                }
                start = None;
            }
            _ => {}
        }
    }
    out
}

/// Whether `sentence`, what the human said this turn, is a bare yes: a
/// few words, at least one of them a yes, none of them anything else, and
/// no question.
pub fn confirms(sentence: &str) -> bool {
    if sentence.contains('?') {
        return false;
    }
    let words = spans(sentence);
    if words.is_empty() || words.len() > MOST_WORDS {
        return false;
    }
    let known = |w: &str| AFFIRM.contains(&w) || ALONG.contains(&w);
    words.iter().all(|(w, ..)| known(w)) && words.iter().any(|(w, ..)| AFFIRM.contains(&w.as_str()))
}

/// The proposal in `reply`, the talker's last reply to the human, that
/// `text` is: cut from the reply, not from `text`, so not a character of
/// it is new. None when `text` is not in the reply word for word.
///
/// The words must stand in the reply in the same order, none left out and
/// none added, and run to the end of the reply's sentence, or be the whole
/// of a quote, so no "after the tests pass" behind them is dropped. A
/// question mark that ends the reply's sentence is the talker's asking,
/// not the message's, and stays behind. A proposal
/// of a word or two must be quoted. A "not" or the like before it in its
/// sentence means it was no proposal.
pub fn proposed(reply: &str, text: &str) -> Option<String> {
    if text.trim_start().starts_with('/') {
        return None;
    }
    let sent: Vec<String> = spans(text).into_iter().map(|(w, ..)| w).collect();
    let words = spans(reply);
    if sent.is_empty() || words.len() < sent.len() {
        return None;
    }
    for at in 0..=words.len() - sent.len() {
        let run = &words[at..at + sent.len()];
        if run.iter().zip(&sent).any(|((w, ..), s)| w != s) {
            continue;
        }
        let (from, to) = (run[0].1, run[sent.len() - 1].2);
        let before = reply[..from].trim_end();
        let after = reply[to..].trim_start();
        let opened = reply[from..].starts_with(QUOTES) || before.ends_with(QUOTES);
        let closed = reply[..to].ends_with(QUOTES) || after.starts_with(QUOTES);
        let ended = after.is_empty() || after.starts_with(ENDS);
        // A quoted proposal is taken whole, never its tail.
        let whole = match closed {
            true => opened,
            false => ended,
        };
        if !whole || (sent.len() < QUOTED_BELOW && !(opened && closed)) {
            continue;
        }
        let sentence_start = before.rfind(ENDS).map(|i| i + 1).unwrap_or(0);
        let negated = spans(&reply[sentence_start..from])
            .iter()
            .any(|(w, ..)| NEGATING.contains(&w.as_str()));
        if negated {
            continue;
        }
        let mut end = to;
        if let Some(c) = reply[to..].chars().next().filter(|c| matches!(c, '.' | '!')) {
            end += c.len_utf8();
        }
        let cut = reply[from..end].trim_matches(|c: char| QUOTES.contains(&c) || c.is_whitespace());
        return Some(cut.to_string());
    }
    None
}

/// The proposal `text` is, when the human confirmed it: any version of
/// their sentence (as heard, with dictation's fixes) is a bare yes, and
/// `text` stands in `reply` as [`proposed`] reads it.
pub fn confirmed(heard: &[&str], reply: &str, text: &str) -> Option<String> {
    heard
        .iter()
        .any(|s| confirms(s))
        .then(|| proposed(reply, text))
        .flatten()
}

#[cfg(test)]
mod tests {
    use super::*;

    const REPLY: &str = "Both sessions are done with their parts. Shall I tell them: \
        \"Coordinate with each other and ship local when all the changes are done\"?";

    #[test]
    fn bare_yes_confirms() {
        for s in [
            "yes",
            "Yes, do that.",
            "yes do that",
            "send it",
            "go ahead",
            "do it",
            "ok send that",
            "Okay, go ahead and send it",
            "sounds good",
            "ja",
            "gør det",
            "send den",
            "ja tak, send den",
        ] {
            assert!(confirms(s), "{s}");
        }
    }

    #[test]
    fn more_than_yes_does_not_confirm() {
        for s in [
            "no",
            "yes but change the second part",
            "maybe",
            "yes, and tell it to run the tests first",
            "don't do it",
            "do it?",
            "not yet",
            "nej",
            "ja men vent",
            "fine",
            "",
            "yes yes yes yes yes yes yes",
        ] {
            assert!(!confirms(s), "{s}");
        }
    }

    #[test]
    fn the_proposal_is_cut_from_the_reply() {
        let want = "Coordinate with each other and ship local when all the changes are done";
        assert_eq!(proposed(REPLY, want).as_deref(), Some(want));
        // Quotes, case, punctuation and spacing aside.
        assert_eq!(
            proposed(REPLY, "\"coordinate with each other and ship local when all the changes are done.\"  ")
                .as_deref(),
            Some(want)
        );
    }

    #[test]
    fn an_unquoted_proposal_runs_to_its_sentence_end() {
        let reply = "Want me to tell both sessions to coordinate with each other and ship local \
            when all the changes are done?";
        assert_eq!(
            proposed(reply, "Coordinate with each other and ship local when all the changes are done")
                .as_deref(),
            Some("coordinate with each other and ship local when all the changes are done")
        );
        // Cut short of the sentence: "when all the changes are done" would be lost.
        assert_eq!(proposed(reply, "coordinate with each other and ship local"), None);
    }

    #[test]
    fn a_send_that_differs_is_not_the_proposal() {
        for text in [
            "Coordinate with each other and ship public when all the changes are done",
            "Ship local now",
            "Coordinate with each other and ship local when all the changes are done, then delete the old branch",
            "with each other and ship local when all the changes are done",
        ] {
            assert_eq!(proposed(REPLY, text), None, "{text}");
        }
    }

    #[test]
    fn short_words_need_quotes() {
        assert_eq!(proposed("It asks whether to go on. Say yes?", "yes"), None);
        assert_eq!(
            proposed("Shall I answer it \"yes\"?", "yes").as_deref(),
            Some("yes")
        );
    }

    #[test]
    fn a_negated_mention_is_no_proposal() {
        let reply = "I would not tell them to ship local when all the changes are done.";
        assert_eq!(proposed(reply, "ship local when all the changes are done"), None);
    }

    #[test]
    fn only_a_bare_yes_approves_it() {
        let text = "Coordinate with each other and ship local when all the changes are done";
        assert!(confirmed(&["yes, do that"], REPLY, text).is_some());
        assert!(confirmed(&["yes but say ship public"], REPLY, text).is_none());
        assert!(confirmed(&["no"], REPLY, text).is_none());
        // Nothing proposed before this turn: nothing to say yes to.
        assert!(confirmed(&["yes, do that"], "", text).is_none());
    }
}
