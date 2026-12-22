//! How long a quiet ends a sentence the Hireling's open microphone heard,
//! judged by the words already written down of it (docs/plan/skydive.md,
//! step 9). The ear writes a sentence down as soon as speech stops, so by
//! the time the pause could end it the words are known, and they say how
//! long to wait.
//!
//! A pause that ends a sentence costs its length on every command, yet cut
//! short it takes the turn while the human is still thinking (feedback of
//! 2026-12-15: "The Hireling is interrupting too fast and the user doesn't
//! get a second to think"). So the words give a score, how finished the
//! sentence sounds, and the pause runs between a floor for a sentence that
//! is plainly done and a ceiling for one that plainly is not ([`Pace`]).
//!
//! Why these numbers. Between two people a turn changes hands after about
//! 200 ms, but only because the listener predicts the end; a pause inside
//! one person's turn, a breath between sentences, runs 300 to 700 ms, and
//! a pause to think or find a word often 1 to 2 s and sometimes 3. So a
//! floor above the breaths (0.7 s) is safe only where the words are done
//! beyond doubt, a whole sentence that may still get a second one waits
//! past the breaths into the thinking pauses (about 1.5 s), and a sentence
//! cut on "and" or "um" waits out nearly all of them (3 s).
//!
//! The words are not all there is: a model that hears the voice itself
//! says how likely the turn is over ([`sounded`]). Where it is sure, it
//! moves the score of words that leave it open, and the pause with it.

use serde::{Deserialize, Serialize};

use crate::reflex::{self, Command};

/// When a quiet ends the sentence written down so far.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Hush {
    /// "Stop": acted on now, with no pause at all. Wanted most while the
    /// Hireling acts, and it touches no program, so a stop heard a little
    /// early does no harm.
    Now,
    /// "Wait", "let me think", "øh" said alone: the human keeps the turn.
    /// It waits longer than any sentence ([`Pace::hold_ms`]), and if
    /// nothing follows it is dropped, never said to the Hireling.
    Hold,
    /// How finished it sounds, 0 (it plainly goes on) to 1 (plainly done).
    Done(f32),
}

/// The `hireling_pause` setting: how long the Hireling waits before it
/// answers. It scales the floor and the ceiling the score runs between.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Pace {
    /// The pauses before 2026-12-15's feedback: a done command at 0.4 s,
    /// a whole sentence near 0.9 s.
    Short,
    #[default]
    Normal,
    Long,
}

impl Pace {
    /// In the order the Settings list shows them.
    pub const ALL: [Pace; 3] = [Pace::Short, Pace::Normal, Pace::Long];

    pub fn label(self) -> &'static str {
        match self {
            Pace::Short => "Short",
            Pace::Normal => "Normal",
            Pace::Long => "Long",
        }
    }

    pub fn is_normal(&self) -> bool {
        *self == Pace::Normal
    }

    /// The quiet after a sentence that is plainly done, in ms.
    pub fn floor_ms(self) -> u32 {
        match self {
            Pace::Short => 400,
            Pace::Normal => 700,
            Pace::Long => 1000,
        }
    }

    /// The quiet after one that plainly goes on, in ms.
    pub fn ceiling_ms(self) -> u32 {
        match self {
            Pace::Short => 1800,
            Pace::Normal => 3000,
            Pace::Long => 4500,
        }
    }

    /// How long "wait" or "um" alone holds the turn before it is dropped.
    pub fn hold_ms(self) -> u32 {
        2 * self.ceiling_ms()
    }

    /// The quiet that ends a sentence judged `hush`, in ms.
    pub fn wait_ms(self, hush: Hush) -> u32 {
        match hush {
            Hush::Now => 0,
            Hush::Hold => self.hold_ms(),
            Hush::Done(done) => {
                let (floor, ceiling) = (self.floor_ms() as f32, self.ceiling_ms() as f32);
                (floor + (ceiling - floor) * (1.0 - done.clamp(0.0, 1.0))).round() as u32
            }
        }
    }
}

/// A whole sentence with its full stop or question mark: done, though
/// the human often adds a second one ("What's happening? I don't see
/// LinkedIn up."), so it waits past the breaths.
const SENTENCE: f32 = 0.65;

/// No end mark: a model that writes none, or one cut mid thought.
const BARE: f32 = 0.4;

/// One or two words with an end mark that are no known command or answer
/// ("LinkedIn.", "Thanks Claude."): little room left to go on.
const FEW: f32 = 0.9;

/// The Hireling just asked something: a short reply is the answer.
const ANSWERED: f32 = 0.95;

/// Words that make a reply short enough to be the answer to a question.
const ANSWER_WORDS: usize = 4;

/// Longer than this and a sentence is someone thinking aloud, likely to
/// go on after a breath, even with a full stop written after it.
pub const SHORT_WORDS: usize = 12;

/// Longer still, and it is a monologue: the next breath rarely ends it.
const LONG_WORDS: usize = 25;

/// Words a sentence is not finished on: it was cut where the speaker drew
/// breath. Pronouns and particles are left out, since commands end on
/// them ("close it", "luk den", "turn it on", "luk den så").
const UNFINISHED: &[&str] = &[
    // English: conjunctions, prepositions, articles, possessives.
    "and", "or", "but", "to", "the", "a", "an", "of", "with", "from", "for", "into", "onto", "at",
    "my", "your", "our", "their", "because", "if", "than", "which", "whose", "about", "by", "in",
    "as", "then", "also", "plus", // Danish.
    "og", "eller", "men", "at", "til", "af", "med", "fra", "fordi", "hvis", "når", "end", "min",
    "mit", "mine", "din", "dit", "dine", "vores", "en", "et", "som", "om", "på", "hos", "mod",
    "efter", "også", "plus",
];

/// Helping verbs: a sentence ending on one still owes its verb ("I need
/// you to tell me what the mail is"). A short answer may end on one ("Yes
/// I can"), which [`open_end`] lets by.
const AUX: &[&str] = &[
    "is", "are", "was", "were", "be", "been", "am", "have", "has", "had", "do", "does", "did",
    "can", "could", "will", "would", "should", "shall", "may", "might", "must", "gonna", "wanna",
    "er", "var", "har", "havde", "skal", "skulle", "vil", "ville", "kan", "kunne", "må", "bliver",
    "blev",
];

/// Verbs that want an object and are left hanging without one ("Can you
/// find", "Kan du skrive").
const DANGLING: &[&str] = &[
    "need", "want", "find", "tell", "show", "give", "put", "bring", "make", "type", "write",
    "send", "finde", "skrive", "sende", "vise", "give", "lave", "åbne", "lukke", "sætte",
];

/// "That" ends "do that" but not "I think that": these before it mean a
/// clause is still to come.
const THAT_OPENS: &[&str] = &[
    "think", "said", "say", "know", "sure", "so", "believe", "hope", "mean", "means", "is", "was",
    "except", "such", "tror", "ved", "siger", "sagde", "mener", "håber",
];

/// "So" ends "I think so" but is a filler anywhere else.
const SO_CLOSES: &[&str] = &[
    "think", "guess", "hope", "believe", "said", "do", "not", "it",
];

/// Question words that open a question still to be asked ("what", "how
/// do").
const QUESTION: &[&str] = &[
    "what", "why", "how", "where", "when", "who", "which", "hvad", "hvorfor", "hvordan", "hvor",
    "hvornår", "hvem", "hvilken", "hvilket",
];

/// Sounds people make while they think, as the model writes them, with
/// any stretch ("ummm", "øhhh") squeezed out first.
const FILLERS: &[&str] = &[
    "um", "uhm", "uh", "er", "erm", "eh", "ehm", "hm", "mm", "ah", "øh", "øhm", "æh", "æhm",
    "altså", "like",
];

/// Said alone, these keep the turn: the human is not done, they are
/// thinking. Matched on the words with fillers and a leading "okay" or
/// "no" taken off.
const HOLDS: &[&str] = &[
    "wait",
    "wait wait",
    "wait a second",
    "wait a sec",
    "wait a moment",
    "wait a minute",
    "hold on",
    "hang on",
    "one moment",
    "one second",
    "one sec",
    "just a second",
    "just a moment",
    "just a sec",
    "a moment",
    "a second",
    "let me think",
    "let me see",
    "let me check",
    "let me just think",
    "give me a second",
    "give me a moment",
    "lets see",
    "vent",
    "vent lige",
    "vent vent",
    "vent et øjeblik",
    "vent lige et øjeblik",
    "et øjeblik",
    "lige et øjeblik",
    "øjeblik",
    "et sekund",
    "lige et sekund",
    "lad mig tænke",
    "lad mig se",
    "lad mig lige se",
    "lad mig lige tænke",
    "two secs",
    "to sekunder",
];

/// Leading words that do not change a hold ("Okay, wait", "Nej vent").
const HOLD_LEADS: &[&str] = &["ok", "okay", "oh", "no", "nej", "so", "and", "og", "så"];

/// Thinking phrases that leave a sentence open when it ends on them
/// ("Open the mail from, you know").
const OPEN_TAILS: &[&str] = &[
    "you know",
    "i mean",
    "or something",
    "and so on",
    "hvad hedder det",
    "eller sådan",
    "ikke også",
];

/// Whole sentences that answer the Hireling: done however short.
const ANSWERS: &[&str] = &[
    "yes",
    "yeah",
    "yep",
    "no",
    "nope",
    "ok",
    "okay",
    "sure",
    "thanks",
    "thank you",
    "go on",
    "carry on",
    "continue",
    "cancel",
    "do it",
    "go ahead",
    "yes please",
    "no thanks",
    "no thank you",
    "that s it",
    "thats it",
    "that s all",
    "perfect",
    "great",
    "ja",
    "nej",
    "jo",
    "ja tak",
    "nej tak",
    "tak",
    "fortsæt",
    "gør det",
    "annuller",
    "okay tak",
    "det er fint",
    "perfekt",
    "super",
];

/// When a quiet ends `text`, the sentence as written down so far. `asked`
/// when the Hireling's last words were a question, or the orb asks one.
pub fn hush(text: &str, asked: bool) -> Hush {
    let text = text.trim();
    if !text.chars().any(char::is_alphanumeric) {
        return Hush::Done(0.0);
    }
    let command = reflex::parse(text);
    if command == Some(Command::Stop) {
        return Hush::Now;
    }
    let words: Vec<String> = reflex::norm(text).split(' ').map(squeeze).collect();
    if holds(&words) {
        return Hush::Hold;
    }
    // A command known word for word is whole whatever word it ends on:
    // "zoom in" and "sæt ind" end on words a sentence is not finished on.
    let fixed = matches!(
        reflex::everyday::parse(text),
        Some(reflex::everyday::Command::Window(_))
    ) && !trails_off(text);
    if let Some(done) = open_end(text, &words).filter(|_| !fixed) {
        return Hush::Done(done);
    }
    // The everyday commands are reflexes too ("go to YouTube", "volume
    // up"), and as clearly done as a click.
    if command.is_some()
        || reflex::everyday::parse(text).is_some()
        || ANSWERS.contains(&words.join(" ").as_str())
    {
        return Hush::Done(1.0);
    }
    if let Some(done) = hanging(text, &words) {
        return Hush::Done(done);
    }
    let n = words.len();
    if asked && n <= ANSWER_WORDS {
        return Hush::Done(ANSWERED);
    }
    // A question waits like any sentence, however short: "What's
    // happening?" was followed by "I don't see LinkedIn up."
    let mut done = match text.chars().last() {
        Some('.' | '!') if n <= 2 => FEW,
        Some('.' | '!' | '?') => SENTENCE,
        _ => BARE,
    };
    if n > SHORT_WORDS {
        done -= 0.15;
    }
    if n > LONG_WORDS {
        done -= 0.1;
    }
    // Length alone never makes a sentence plainly open, or a voice sure
    // of its end would go unheard ([`sounded`]).
    Hush::Done(done.max(PLAINLY_OPEN + 0.01))
}

/// `done` nudged by how the voice ended, `fade` the loudness of its last
/// moment over the sentence's: a voice that drops at the end yields the
/// turn more often than one held level or rising (Gravano and Hirschberg,
/// "Turn-taking cues in task-oriented dialogue", 2011). A weak sign, so it
/// only moves a score the words left in doubt, and only a little.
pub fn faded(done: f32, fade: Option<f32>) -> f32 {
    let Some(fade) = fade else { return done };
    if !(0.2..0.9).contains(&done) {
        return done;
    }
    if fade < 0.6 {
        done + 0.05
    } else if fade > 1.2 {
        done - 0.1
    } else {
        done
    }
}

/// As likely as this that the turn is over, and the voice says so. On
/// Smart Turn's own test clips, cut 200 ms after the last word (2026-12-22),
/// three in four finished English turns reach it and one unfinished in
/// eighty; of 63 unfinished Danish ones, four did.
const FINISHED: f32 = 0.95;

/// As unlikely as this, and the voice says the human goes on: four in five
/// unfinished turns fall under it and one finished in 250.
const GOING_ON: f32 = 0.05;

/// `done` moved by how the voice ended. `turn` is how likely the model
/// that hears the voice says the turn is over, None when it is not here,
/// was too slow or failed: then, and when it is not sure, the fall of the
/// voice alone nudges it ([`faded`]), as before there was a model.
///
/// Sure of the end, it takes half the way to an answer's score and no
/// more: it hears that a sentence is whole, not that no second one comes,
/// and that second is what the human asked for on 2026-12-15. Sure that
/// it goes on, it halves the score. What the words settle stays settled:
/// a command or an answer keeps the floor, and a sentence cut on "and" is
/// never ended sooner for how it sounded.
pub fn sounded(done: f32, turn: Option<f32>, fade: Option<f32>) -> f32 {
    if done >= ANSWERED {
        return done;
    }
    match turn {
        Some(p) if p <= GOING_ON => done / 2.0,
        Some(p) if p >= FINISHED && done > PLAINLY_OPEN => done + (ANSWERED - done) / 2.0,
        _ => faded(done, fade),
    }
}

/// The most a sentence scores whose last word plainly wants another
/// ([`open_end`], [`hanging`]).
const PLAINLY_OPEN: f32 = 0.2;

/// `word` with any letter said long squeezed to one ("ummm", "sooo",
/// "øhhh"). Real words keep their double letters ("all", "see"): only a
/// run of three or more, or a filler's own double, is squeezed.
fn squeeze(word: &str) -> String {
    let mut out = String::with_capacity(word.len());
    let chars: Vec<char> = word.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let mut j = i;
        while j < chars.len() && chars[j] == c {
            j += 1;
        }
        let run = j - i;
        out.push(c);
        if run == 2 {
            out.push(c);
        }
        i = j;
    }
    match out.as_str() {
        "umm" | "uhh" | "hmm" | "ehh" | "ahh" | "øhh" => {
            out.pop();
            out
        }
        _ => out,
    }
}

fn filler(word: &str) -> bool {
    FILLERS.contains(&word) || word == "hmm" || word == "mm"
}

/// Whether `words` is only a hold ("wait", "hmm", "okay, let me think"),
/// nothing the Hireling could act on.
fn holds(words: &[String]) -> bool {
    let said: Vec<&str> = words
        .iter()
        .map(String::as_str)
        .filter(|w| !filler(w))
        .collect();
    if said.is_empty() {
        return true;
    }
    // "No" and "Okay" alone are answers, so a lead counts only before a hold.
    let rest: Vec<&str> = said
        .into_iter()
        .skip_while(|w| HOLD_LEADS.contains(w))
        .collect();
    !rest.is_empty() && HOLDS.contains(&rest.join(" ").as_str())
}

/// Whether `text` is written as going on: a comma, a dash or dots at its
/// end.
fn trails_off(text: &str) -> bool {
    text.ends_with([',', ';', ':', '-', '\u{2013}', '\u{2014}', '\u{2026}']) || text.ends_with("..")
}

/// How finished `text` is when it stops where a sentence goes on, None
/// when it does not. The model writes a full stop after nearly anything,
/// so a word before the stop still counts.
fn open_end(text: &str, words: &[String]) -> Option<f32> {
    if trails_off(text) {
        return Some(0.1);
    }
    let n = words.len();
    let last = words.last()?.as_str();
    let before = n.checked_sub(2).map(|i| words[i].as_str());
    let all = words.join(" ");
    if filler(last)
        || OPEN_TAILS
            .iter()
            .any(|t| all.ends_with(t) && all.len() > t.len())
    {
        return Some(0.0);
    }
    if last == "so" && !before.is_some_and(|b| SO_CLOSES.contains(&b)) {
        return Some(0.05);
    }
    // A sentence that ends on a hold keeps the turn ("Open the mail, hold
    // on"), though unlike a hold alone it is said once the pause is over.
    if n > 1
        && HOLDS
            .iter()
            .any(|h| h.contains(' ') && all.ends_with(&format!(" {h}")))
    {
        return Some(0.0);
    }
    if UNFINISHED.contains(&last) {
        return Some(0.05);
    }
    if last == "that" && before.is_some_and(|b| THAT_OPENS.contains(&b)) {
        return Some(0.05);
    }
    None
}

/// How finished `text` is when its last word leaves something hanging
/// that a command never does ("Can you find", "what the problem is"),
/// None when not. Asked after the commands, which end on such words
/// ("Click Send").
fn hanging(text: &str, words: &[String]) -> Option<f32> {
    let n = words.len();
    let last = words.last()?.as_str();
    if DANGLING.contains(&last) && n > 1 {
        return Some(0.15);
    }
    // "Yes I can" and "it is" are answers; "I need you to tell me what the
    // problem is" is not done until its verb comes.
    if AUX.contains(&last) && n > 3 {
        return Some(0.2);
    }
    // "What", "How do", "Hvad med": the question is still to be asked.
    let asks = text.ends_with('?');
    if !asks && n <= 2 && QUESTION.contains(&words[0].as_str()) {
        return Some(0.15);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn done(said: &str) -> f32 {
        match hush(said, false) {
            Hush::Done(d) => d,
            other => panic!("{said}: {other:?}"),
        }
    }

    /// The pause for `said` at the default pace, in ms.
    fn wait(said: &str) -> u32 {
        Pace::Normal.wait_ms(hush(said, false))
    }

    #[test]
    fn the_humans_sentences_of_today_get_a_second_to_think() {
        // Said to the Hireling on 2026-12-15, when it took the turn too
        // soon: whole sentences, each of which may get a second one.
        for said in [
            "What's happening?",
            "What's happening? I don't see LinkedIn up.",
            "I don't see LinkedIn up.",
            "Can you check why the page did not load?",
            "Hvad sker der?",
        ] {
            let w = wait(said);
            assert!((1300..=1800).contains(&w), "{said}: {w}");
        }
        // "Yes" is an answer and the first a command the reflexes do, done
        // at the floor; a second sentence after it is joined by the ear.
        assert_eq!(wait("Yes."), 700);
        assert_eq!(wait("Open LinkedIn in a new browser window."), 700);
        assert_eq!(wait("I need you to go to LinkedIn.com now."), 700);
    }

    /// The pause for `said` at `pace`, the voice judged `turn`.
    fn heard(pace: Pace, said: &str, turn: Option<f32>) -> u32 {
        pace.wait_ms(Hush::Done(sounded(done(said), turn, None)))
    }

    #[test]
    fn a_long_sentence_with_no_end_mark_still_hears_a_sure_voice() {
        let long = format!("I was looking at the{} page", " old".repeat(30));
        assert!(done(&long) > PLAINLY_OPEN);
        let sure = heard(Pace::Normal, &long, Some(0.99));
        assert!(sure + 500 < wait(&long), "{sure}");
        // One left hanging waits on, however sure the voice.
        let hanging = format!("{long} and");
        assert_eq!(heard(Pace::Normal, &hanging, Some(0.99)), wait(&hanging));
    }

    #[test]
    fn a_sure_voice_moves_the_pause_and_the_setting_still_counts() {
        let said = "Can you check why the page did not load?";
        for (pace, over, words, on) in [
            (Pace::Short, 680, 890, 1345),
            (Pace::Normal, 1160, 1505, 2253),
            (Pace::Long, 1700, 2225, 3363),
        ] {
            assert_eq!(heard(pace, said, Some(0.98)), over, "{pace:?}");
            assert_eq!(heard(pace, said, None), words, "{pace:?}");
            assert_eq!(heard(pace, said, Some(0.01)), on, "{pace:?}");
        }
        // Written with no end mark it stays the longer of the two.
        let bare = "can you check why the page did not load";
        assert_eq!(heard(Pace::Normal, bare, None), 2080);
        assert_eq!(heard(Pace::Normal, bare, Some(0.98)), 1448);
        assert_eq!(heard(Pace::Normal, bare, Some(0.01)), 2540);
    }

    #[test]
    fn a_voice_unsure_or_unheard_changes_nothing() {
        for done in [0.0, 0.1, 0.2, 0.4, 0.5, 0.65, 0.9, 0.95, 1.0] {
            for fade in [None, Some(0.4), Some(1.0), Some(1.5)] {
                for turn in [None, Some(0.06), Some(0.5), Some(0.94), Some(f32::NAN)] {
                    assert_eq!(
                        sounded(done, turn, fade),
                        faded(done, fade),
                        "{done} {turn:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn what_the_words_settle_the_voice_does_not_unsettle() {
        for turn in [Some(0.0), Some(1.0)] {
            assert_eq!(heard(Pace::Normal, "Scroll down.", turn), 700);
            assert_eq!(heard(Pace::Normal, "Yes.", turn), 700);
        }
        for said in ["Open the mail from", "Can you find", "I want the, um"] {
            let words = heard(Pace::Normal, said, None);
            assert_eq!(heard(Pace::Normal, said, Some(1.0)), words, "{said}");
            assert!(heard(Pace::Normal, said, Some(0.0)) >= words, "{said}");
        }
        // Nothing the voice says leaves the pace's floor and ceiling.
        for turn in [Some(0.0), Some(1.0)] {
            for done in [0.0, 0.3, 0.9] {
                assert!((0.0..=1.0).contains(&sounded(done, turn, None)));
            }
        }
    }

    #[test]
    fn only_reflexes_and_short_answers_get_the_floor() {
        for said in [
            "Yes",
            "no",
            "Okay.",
            "Go on.",
            "Ja.",
            "Nej tak",
            "Fortsæt",
            "Tak.",
            "next tab",
            "Scroll down.",
            "go back",
            "Close this.",
            "volume up",
            "Næste.",
            "Luk den så.",
            "Skift til Outlook",
            "Åbn LinkedIn.",
            "luk vinduet",
            "Gå tilbage.",
            "Click Send",
            "Switch to Outlook.",
            "go to youtube",
            "start spotify",
            "Press control enter",
            "Search for cheap flights to Rome",
            "Yes please.",
            "That's it.",
        ] {
            assert_eq!(hush(said, false), Hush::Done(1.0), "{said}");
            assert_eq!(wait(said), Pace::Normal.floor_ms(), "{said}");
        }
    }

    #[test]
    fn stop_in_either_language_acts_at_once() {
        for said in [
            "Stop.",
            "stop",
            "Stop, stop.",
            "Stop stop!",
            "No, stop!",
            "Stands!",
            "Stands nu.",
            "Hold op.",
            "hold op",
            "Nej, stop.",
        ] {
            assert_eq!(hush(said, false), Hush::Now, "{said}");
            assert_eq!(hush(said, true), Hush::Now, "{said}");
        }
        assert_eq!(Pace::Long.wait_ms(Hush::Now), 0);
    }

    #[test]
    fn a_stop_inside_a_longer_sentence_is_no_stop() {
        assert_ne!(hush("Stop the music.", false), Hush::Now);
        assert_ne!(hush("Don't stop now, open the next one.", false), Hush::Now);
    }

    #[test]
    fn everyday_commands_never_take_a_stop() {
        // A stop is the click grammar's, which acts on it at once; the
        // everyday grammar, asked first by the reflexes, must not take it.
        for said in ["stop", "Stop.", "Stands!", "hold op"] {
            assert!(reflex::everyday::parse(said).is_none(), "{said}");
        }
        assert!(done("go to youtube and") < 0.1);
    }

    #[test]
    fn a_sentence_cut_at_a_breath_waits_nearly_the_ceiling() {
        for said in [
            "Open LinkedIn and",
            "Open LinkedIn and.",
            "I need you to go to",
            "Can you open the",
            "Open the settings,",
            "Write a mail to Acme about the.",
            "So, um",
            "Type hello and",
            "Åbn LinkedIn og",
            "Kan du gå til",
            "Jeg skal bruge, øh",
            "Skriv en mail til",
            "Skriv en mail til Globex om at",
            "Find the invoice from",
            "Open the mail from Acme, which",
            "I think that",
            "Send it to Ann because",
            "Look at the mail from Acme and then, um",
            "Open the mail from, you know",
            "Can you find",
            "Kan du skrive",
            "I need you to tell me what the problem is",
            "Jeg tror at",
            "Den som",
            "Open the thing, so",
            "Show me the file about",
            "Åbn mappen med",
            "Det er den mail, øhm",
            "Okay so the mail from Globex sooo",
            "And then ummm",
            "Hvad med",
            "How do",
        ] {
            let w = wait(said);
            assert!(w >= 2500, "{said}: {w}");
        }
    }

    #[test]
    fn ending_on_a_word_that_closes_is_not_trailing_off() {
        for said in [
            "I think so.",
            "Do that.",
            "Undo that.",
            "Yes I can.",
            "It is.",
            "Close it.",
        ] {
            assert!(done(said) >= SENTENCE, "{said}: {}", done(said));
        }
    }

    #[test]
    fn a_hold_said_alone_keeps_the_turn() {
        for said in [
            "Wait.",
            "wait",
            "Wait, wait.",
            "Hold on.",
            "Hang on",
            "One second.",
            "Let me think.",
            "Um, let me think.",
            "Hmm...",
            "Hmmm.",
            "Um.",
            "Uh",
            "Øh.",
            "Øhm",
            "Okay, wait.",
            "No, wait.",
            "Let me see.",
            "Vent.",
            "Vent lige.",
            "Lige et øjeblik.",
            "Et øjeblik.",
            "Lad mig tænke.",
            "Øh, lad mig lige se.",
            "Nej vent.",
            "Give me a second.",
        ] {
            assert_eq!(hush(said, false), Hush::Hold, "{said}");
        }
        assert_eq!(wait("Wait."), 6000);
        // A sentence with a hold in it is no hold: it is said.
        assert_ne!(hush("Wait for the page to load.", false), Hush::Hold);
        assert_ne!(hush("Vent på at siden er klar.", false), Hush::Hold);
        // Ending on one, it is said after the longest pause.
        assert_eq!(
            hush("Open the mail from Acme, hold on.", false),
            Hush::Done(0.0)
        );
    }

    #[test]
    fn a_long_or_unpunctuated_sentence_waits_longer_than_a_short_one() {
        let short = done("Can you find the last invoice from Globex?");
        let bare = done("Kan du finde den sidste faktura fra Globex");
        let long = done(
            "I want you to look at the mail from Acme and once you have read it write a reply.",
        );
        let longer = done(
            "So what I would like is that you go through the mails from Acme from this week and \
             find the one where they talk about the new contract and the price.",
        );
        assert!(short > long && long > longer, "{short} {long} {longer}");
        assert!(short > bare, "{short} {bare}");
        assert_eq!(bare, BARE);
        assert_eq!(done("Hvad sker der?"), SENTENCE);
        assert!(
            wait(
                "I want you to look at the mail from Acme and once you have read it write a reply."
            ) > 1800
        );
    }

    #[test]
    fn after_a_question_a_short_reply_is_the_answer() {
        for said in [
            "The one from Acme.",
            "Tomorrow at ten.",
            "Den fra Globex.",
            "In the inbox",
        ] {
            assert_eq!(hush(said, true), Hush::Done(ANSWERED), "{said}");
            assert!(done(said) < ANSWERED, "{said}");
        }
        // Still open on "and", asked or not.
        assert!(matches!(hush("The one from Acme and", true), Hush::Done(d) if d < 0.1));
        // A longer reply is a sentence like any other.
        assert_eq!(
            hush("I would like the one they sent last week.", true),
            Hush::Done(SENTENCE)
        );
    }

    #[test]
    fn one_or_two_words_with_a_stop_are_nearly_done() {
        assert_eq!(done("LinkedIn."), FEW);
        assert_eq!(done("Thanks Claude."), FEW);
        // A question waits as a sentence does, however short.
        assert_eq!(done("What?"), SENTENCE);
    }

    #[test]
    fn the_voice_falling_nudges_only_a_score_in_doubt() {
        assert_eq!(faded(SENTENCE, None), SENTENCE);
        assert!(faded(SENTENCE, Some(0.4)) > SENTENCE);
        assert!(faded(SENTENCE, Some(1.5)) < SENTENCE);
        assert_eq!(faded(SENTENCE, Some(1.0)), SENTENCE);
        // Plain cases are the words' to decide.
        assert_eq!(faded(1.0, Some(1.5)), 1.0);
        assert_eq!(faded(0.05, Some(0.3)), 0.05);
    }

    #[test]
    fn the_pace_scales_the_floor_and_the_ceiling() {
        let sentence = Hush::Done(SENTENCE);
        // Short is the pause before the feedback: 0.4 s for a command,
        // about 0.9 s for a sentence.
        assert_eq!(Pace::Short.wait_ms(Hush::Done(1.0)), 400);
        assert_eq!(Pace::Short.wait_ms(sentence), 890);
        assert_eq!(Pace::Normal.wait_ms(Hush::Done(1.0)), 700);
        assert_eq!(Pace::Normal.wait_ms(sentence), 1505);
        assert_eq!(Pace::Normal.wait_ms(Hush::Done(0.0)), 3000);
        assert_eq!(Pace::Long.wait_ms(Hush::Done(1.0)), 1000);
        assert_eq!(Pace::Long.wait_ms(sentence), 2225);
        for pace in Pace::ALL {
            assert!(pace.wait_ms(Hush::Hold) > pace.ceiling_ms());
            assert!(pace.floor_ms() < pace.ceiling_ms());
        }
        assert_eq!(Pace::default(), Pace::Normal);
        assert_eq!(serde_json::to_string(&Pace::Long).unwrap(), "\"long\"");
    }

    #[test]
    fn a_long_sound_is_squeezed_but_a_word_keeps_its_letters() {
        assert_eq!(squeeze("ummm"), "um");
        assert_eq!(squeeze("umm"), "um");
        assert_eq!(squeeze("sooo"), "so");
        assert_eq!(squeeze("øhhh"), "øh");
        assert_eq!(squeeze("hmmm"), "hm");
        assert_eq!(squeeze("all"), "all");
        assert_eq!(squeeze("see"), "see");
        assert_eq!(squeeze("eeeh"), "eh");
    }

    #[test]
    fn nothing_written_waits_the_ceiling() {
        assert_eq!(hush("", false), Hush::Done(0.0));
        assert_eq!(hush(" . ", false), Hush::Done(0.0));
    }
}
