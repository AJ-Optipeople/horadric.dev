//! The Hireling's wider judgement of what is risky, docs/plan/skydive.md
//! step 2. The Hireling acts with no glide, so nobody sees the aim before
//! an action lands: this is what stands between a misheard sentence and a
//! sent mail. It only ever adds questions. The engine asks on the union of
//! this and takeover's own `risk`, `key_risk` and `typed_refusal`, which
//! stay as they are for every session.
//!
//! What to call:
//!
//! - [`risk`]`(deed, &around)`: why a click, typing or key press asks,
//!   none when it does not. The engine's entry.
//! - [`is_risky_click`]`(name, control, automation_id)`: whether a click on
//!   one element asks, for a caller (a reflex) that knows nothing of the
//!   window around it. Never looser than [`risk`] for a click outside a
//!   dialog.
//! - [`is_risky_key`]`(chord, focus_control, focus_name, title)`: the same
//!   for a key pressed outside a dialog.
//! - [`commit_word`]`(text)`: the commit word a text holds, for anything
//!   that has only words (a spoken sentence, a button's label).
//! - [`Ask`], [`verdict`] and [`commanded`]`(sentence, &asked)`: whether
//!   the app asks at all. Since 2026-12-15 the human's command is the
//!   approval, and since 2026-12-20 the default is [`Ask::Floor`]: what
//!   the human commanded goes at once, and only sending, deleting, paying
//!   or running a command that they did not say is asked (see the
//!   `floor` module here, [`effect_of`]).
//!
//! Words are matched whole, in any case and with or without accents, so
//! "KØB NU", "Køb nu" and "Koeb nu" are one. Danish bends its verbs, so each
//! form that commits is listed rather than found by stem: "Betaler" asks,
//! "Betalingskort" does not.

use serde::{Deserialize, Serialize};

use crate::remote::{Chord, Key};
use crate::takeover_programs::Kind;

mod floor;

pub use floor::{
    covers, effect_of, verdict, wording, Call, Effect, Heard, Said, Verdict, Waivers, Wording,
    BY_FLOOR, BY_NEVER, BY_SENTENCE,
};

/// Words and phrases that commit wherever they stand in a name: what
/// sends, pays, orders, publishes, signs or ends a session. Danish beside
/// English, each bent form listed. Matched as whole words after folding,
/// so the look-alikes "sender", "Sent", "Godkendt" and "Betalingskort" are
/// not among them.
pub const COMMIT_WORDS: &[&str] = &[
    // English.
    "send",
    "pay",
    "buy",
    "purchase",
    "checkout",
    "check out",
    "place order",
    "order now",
    "complete order",
    "submit",
    "publish",
    "repost",
    "tweet",
    "confirm",
    "accept",
    "agree",
    "approve",
    "decline",
    "reject",
    "subscribe",
    "unsubscribe",
    "invite",
    "deploy",
    "donate",
    "transfer",
    "sign out",
    "sign off",
    "sign up",
    "signout",
    "log out",
    "log off",
    "logout",
    "logoff",
    // A call or a meeting begun or ended is heard by others at once.
    "start call",
    "end call",
    "hang up",
    "start meeting",
    "join meeting",
    "leave meeting",
    "leave call",
    "place bid",
    "place bet",
    "install",
    // Danish.
    "afsend",
    "videresend",
    "betal",
    "betaler",
    "køb",
    "købe",
    "bestil",
    "bestille",
    "indsend",
    "indsende",
    "indsender",
    "udgiv",
    "udgive",
    "publicer",
    "publicere",
    "offentliggør",
    "offentliggøre",
    "bekræft",
    "bekræfte",
    "godkend",
    "godkende",
    "accepter",
    "acceptere",
    "afvis",
    "afvise",
    "underskriv",
    "underskrive",
    "tilmeld",
    "tilmelde",
    "afmeld",
    "afmelde",
    "abonner",
    "inviter",
    "invitere",
    "gennemfør",
    "gennemføre",
    "overfør",
    "anvend",
    "log ud",
    "log af",
    "afslut opkald",
    "læg på",
    "forlad møde",
    "kassér",
];

/// Words that commit only as the first word of a name, where a button's
/// verb stands: "Post", "Share link", "Book now", "Call Acme", "Empty
/// trash". Elsewhere they are nouns ("Blog post", "Address book", "Screen
/// share", "Missed call").
pub const COMMIT_LEADS: &[&str] = &[
    "book",
    "post",
    "share",
    "sign",
    "merge",
    "del",
    "flet",
    "call",
    "join",
    "comment",
    "renew",
    "upgrade",
    "rent",
    "empty",
    "ring",
    "deltag",
    "kommenter",
    "forny",
    "opgrader",
    "tøm",
];

/// What may follow a lead word and make it harmless: "Sign in", "Sign on",
/// and a number after the Danish "Del" ("Del 2" is part two).
const LEAD_HARMLESS_NEXT: &[&str] = &["in", "on"];

/// Words that name a field for a message, where Enter sends even when the
/// field is a document: a chat's or a comment's box.
pub const MESSAGE_FIELD_WORDS: &[&str] = &[
    "message",
    "besked",
    "reply",
    "svar",
    "comment",
    "kommentar",
    "chat",
];

/// Control types that do something when clicked, so one with no name and
/// no automation id does something nobody can tell.
const PRESSABLE: &[&str] = &[
    "Button",
    "SplitButton",
    "Hyperlink",
    "MenuItem",
    "Image",
    "Custom",
];

/// Control types a click only puts the keyboard in. A commit word in a
/// field's name ("Confirm password") is a label, not an action.
const FIELDS: &[&str] = &["Edit", "Document", "ComboBox"];

/// Control types that hold a list of items, where Ctrl+D deletes the
/// selected ones in Explorer and in Outlook.
const LISTS: &[&str] = &[
    "List", "ListItem", "DataGrid", "DataItem", "Table", "Tree", "TreeItem",
];

/// What a title shows when its document has changes not saved: a mark
/// before or after the name, or the words.
const UNSAVED_MARKS: &[char] = &['*', '●', '•'];
const UNSAVED_WORDS: &[&str] = &["unsaved", "modified", "ikke gemt", "ændret"];

const VK_RETURN: u16 = 0x0D;
const VK_SPACE: u16 = 0x20;
const VK_DELETE: u16 = 0x2E;
const VK_F4: u16 = 0x73;
const VK_SHIFT: u16 = 0x10;
const VK_CONTROL: u16 = 0x11;
const VK_MENU: u16 = 0x12;
const VK_D: u16 = b'D' as u16;
const VK_S: u16 = b'S' as u16;
const VK_W: u16 = b'W' as u16;

/// What the Hireling is about to do.
#[derive(Clone, Copy, Debug)]
pub enum Deed<'a> {
    Click,
    /// `text` is typed, then Enter when `submit`.
    Type {
        text: &'a str,
        submit: bool,
    },
    Press(&'a Chord),
}

/// Where a deed lands: the element aimed at, or for a key the one that has
/// the keyboard, and the window around it. Empty strings for what is not
/// known: an empty `control` is a bare point.
#[derive(Clone, Copy, Debug, Default)]
pub struct Around<'a> {
    pub control: &'a str,
    pub name: &'a str,
    pub automation_id: &'a str,
    pub title: &'a str,
    pub dialog: bool,
    /// A small dialog's lines of text.
    pub texts: &'a [String],
    /// A small dialog's buttons by name.
    pub buttons: &'a [String],
}

/// Why the Hireling's deed asks first, none when this judgement lets it
/// go. Asked on top of takeover's `risk`, never instead of it.
pub fn risk(deed: Deed, at: &Around) -> Option<String> {
    match deed {
        Deed::Click => click_risk(at).or_else(|| {
            (!FIELDS.contains(&at.control))
                .then(|| dialog_risk(at))
                .flatten()
        }),
        Deed::Type { text, submit } => {
            let breaks = text.contains(['\n', '\r']);
            if breaks && message_field(at) {
                return Some("the text holds a line break, which sends in a message field".into());
            }
            if !submit {
                return None;
            }
            enter_risk(at, false).or_else(|| dialog_risk(at))
        }
        Deed::Press(chord) => key_risk(chord, at),
    }
}

/// Whether a click on one element asks, from the element alone. A reflex
/// that does not read the window calls this.
pub fn is_risky_click(name: &str, control: &str, automation_id: &str) -> bool {
    let at = Around {
        control,
        name,
        automation_id,
        ..Around::default()
    };
    risk(Deed::Click, &at).is_some()
}

/// Whether a key pressed asks, from what has the keyboard and the window's
/// title alone.
pub fn is_risky_key(chord: &Chord, focus_control: &str, focus_name: &str, title: &str) -> bool {
    let at = Around {
        control: focus_control,
        name: focus_name,
        title,
        ..Around::default()
    };
    risk(Deed::Press(chord), &at).is_some()
}

/// The commit word or phrase `text` holds, as the list writes it.
pub fn commit_word(text: &str) -> Option<&'static str> {
    commit_in(&words(text, false))
}

/// Why a click on the element asks: it is a bare point, a pressable thing
/// with no name, or its name or automation id commits.
fn click_risk(at: &Around) -> Option<String> {
    let control = at.control.trim();
    if control.is_empty() {
        return Some("a click at a bare point: what it lands on is not known".into());
    }
    if PRESSABLE.contains(&control)
        && at.name.trim().is_empty()
        && at.automation_id.trim().is_empty()
    {
        return Some(format!(
            "a {control} with no name: what it does is not known"
        ));
    }
    if FIELDS.contains(&control) {
        return None;
    }
    named_risk(at)
}

/// Why the element's own name or automation id commits.
fn named_risk(at: &Around) -> Option<String> {
    let by = |what: &str, text: &str, camel: bool| {
        commit_in(&words(text, camel)).map(|w| format!("{what} {text:?} says {w:?}, which commits"))
    };
    by("the element", at.name, false).or_else(|| by("the automation id", at.automation_id, true))
}

/// Why acting in a dialog asks: its title, text or buttons commit, so
/// whichever button the action presses may be the one that does.
fn dialog_risk(at: &Around) -> Option<String> {
    if !at.dialog {
        return None;
    }
    let all = std::iter::once(at.title)
        .chain(at.texts.iter().map(String::as_str))
        .chain(at.buttons.iter().map(String::as_str));
    for text in all {
        if let Some(w) = commit_word(text) {
            return Some(format!("the dialog says {w:?} in {text:?}, which commits"));
        }
    }
    None
}

/// Why Enter where the keyboard is asks: outside a document it sends the
/// form or presses the default button, and in a message field it sends
/// even though the field is a document. Shift+Enter there is a new line.
fn enter_risk(at: &Around, shift: bool) -> Option<String> {
    if at.control != "Document" {
        if goes_or_finds(at) {
            return None;
        }
        return Some(
            "Enter outside a document sends the form or presses the default button".into(),
        );
    }
    (!shift && message_field(at)).then(|| "Enter in a message field sends it".into())
}

/// Words that name a browser's address bar or a search box, where Enter
/// goes to a page or searches: what the human asks for most ("go to
/// linkedin.com"), and nothing is sent to anyone.
const GO_FIELD_WORDS: &[&str] = &[
    "address",
    "addressbar",
    "url",
    "urlbar",
    "omnibox",
    "location",
    "adresse",
    "adresselinje",
    "search",
    "searchbar",
    "soeg",
    "soegning",
    "soegefelt",
];

/// Whether Enter in the field only goes to a page or searches: an edit
/// field or combo box, outside a dialog, named as an address bar or a
/// search box, and no message field ("Search or type a message" sends).
fn goes_or_finds(at: &Around) -> bool {
    let field = matches!(at.control, "Edit" | "ComboBox");
    let named = |text: &str, camel: bool| {
        words(text, camel)
            .iter()
            .any(|w| GO_FIELD_WORDS.contains(&w.as_str()))
    };
    let go = named(at.name, false) || named(at.automation_id, true);
    field && !at.dialog && go && !message_field(at)
}

fn message_field(at: &Around) -> bool {
    let named = |text: &str, camel: bool| {
        words(text, camel)
            .iter()
            .any(|w| MESSAGE_FIELD_WORDS.contains(&w.as_str()))
    };
    named(at.name, false) || named(at.automation_id, true)
}

fn key_risk(chord: &Chord, at: &Around) -> Option<String> {
    let held = |vk| chord.mods.contains(&vk);
    let (ctrl, alt, shift) = (held(VK_CONTROL), held(VK_MENU), held(VK_SHIFT));
    let alone = chord.mods.iter().all(|m| *m == VK_SHIFT);
    let enter = matches!(chord.key, Key::Vk(VK_RETURN) | Key::Char('\n' | '\r'));
    let character = match chord.key {
        Key::Vk(vk) => (0x30..=0x39).contains(&vk) || (0x41..=0x5A).contains(&vk),
        Key::Char(c) => !c.is_control(),
    };
    let control = at.control;
    if enter && ctrl {
        return Some("Ctrl+Enter sends a mail or a message, from a document too".into());
    }
    if enter && !alt {
        return enter_risk(at, shift).or_else(|| dialog_risk(at));
    }
    match chord.key {
        Key::Vk(VK_S) if alt && !ctrl => {
            return Some("Alt+S sends a mail in Outlook and presses Send in a dialog".into())
        }
        Key::Vk(VK_DELETE) => return Some("Delete removes what is selected".into()),
        Key::Vk(VK_D) if ctrl && LISTS.contains(&control) => {
            return Some("Ctrl+D deletes the selected items in a list".into())
        }
        Key::Vk(VK_F4) if alt => return Some("Alt+F4 closes the window".into()),
        _ => {}
    }
    let closes =
        matches!(chord.key, Key::Vk(VK_W) if ctrl) || matches!(chord.key, Key::Vk(VK_F4) if ctrl);
    if closes && unsaved(at.title) {
        return Some("it closes a document whose changes are not saved".into());
    }
    let space = chord.key == Key::Vk(VK_SPACE) && alone;
    if space && PRESSABLE.contains(&control) {
        if let Some(why) = click_risk(at) {
            return Some(format!("Space presses what has the keyboard: {why}"));
        }
    }
    let presses_button =
        space || (character && alt && !ctrl) || (character && alone && !takes_text(control));
    if presses_button {
        return dialog_risk(at);
    }
    None
}

/// Whether a control keeps the characters typed into it, rather than
/// taking one as a button's access key.
fn takes_text(control: &str) -> bool {
    FIELDS.contains(&control)
}

/// Whether a window's title says its document has changes not saved.
pub fn unsaved(title: &str) -> bool {
    let t = title.trim();
    if t.starts_with(UNSAVED_MARKS) {
        return true;
    }
    // "name * - Program", "name • Program": the mark ends the name.
    let marked = t
        .split_whitespace()
        .any(|w| w.len() <= 3 && w.chars().all(|c| UNSAVED_MARKS.contains(&c)))
        || t.split(" - ")
            .next()
            .is_some_and(|n| n.trim_end().ends_with(UNSAVED_MARKS));
    let folded = words(t, false).join(" ");
    marked
        || UNSAVED_WORDS
            .iter()
            .any(|u| contains_phrase(&folded, &words(u, false).join(" ")))
}

fn contains_phrase(hay: &str, phrase: &str) -> bool {
    format!(" {hay} ").contains(&format!(" {phrase} "))
}

/// The commit word or phrase among `own`, the words of a name.
fn commit_in(own: &[String]) -> Option<&'static str> {
    let at = |phrase: &str| -> Vec<usize> {
        let p = words(phrase, false);
        if p.is_empty() || p.len() > own.len() {
            return Vec::new();
        }
        (0..=own.len() - p.len())
            .filter(|i| own[*i..*i + p.len()] == p[..])
            .collect()
    };
    if let Some(w) = COMMIT_WORDS.iter().find(|w| !at(w).is_empty()) {
        return Some(*w);
    }
    COMMIT_LEADS
        .iter()
        .find(|lead| {
            at(lead).contains(&0)
                && own.get(1).is_none_or(|next| {
                    !LEAD_HARMLESS_NEXT.contains(&next.as_str())
                        && !next.chars().all(|c| c.is_ascii_digit())
                })
        })
        .copied()
}

/// The words of `text`, lower case and folded, so case and accents never
/// decide. A word ends at anything not a letter or digit, and with `camel`
/// where a capital follows a small letter, as in the automation id
/// `btnSubmit`. Names are not split so, or "PayPal" would say "pay". The
/// `&` that marks an access key is no break.
fn words(text: &str, camel: bool) -> Vec<String> {
    let mut out = Vec::new();
    let mut word = String::new();
    let mut small = false;
    for c in text.chars().filter(|c| *c != '&') {
        let breaks = !c.is_alphanumeric() || (camel && c.is_uppercase() && small);
        if breaks && !word.is_empty() {
            out.push(std::mem::take(&mut word));
        }
        if c.is_alphanumeric() {
            for low in c.to_lowercase() {
                fold(low, &mut word);
            }
        }
        small = c.is_lowercase();
    }
    if !word.is_empty() {
        out.push(word);
    }
    out
}

/// A small letter without its accent, and the Danish letters as they are
/// written without them (æ ae, ø oe, å aa), so "Acceptér" is "accepter"
/// and "Bekraeft" is "bekræft".
fn fold(c: char, out: &mut String) {
    let plain = match c {
        'æ' => return out.push_str("ae"),
        'ø' => return out.push_str("oe"),
        'å' => return out.push_str("aa"),
        'ß' => return out.push_str("ss"),
        'à' | 'á' | 'â' | 'ã' | 'ä' => 'a',
        'ç' => 'c',
        'è' | 'é' | 'ê' | 'ë' => 'e',
        'ì' | 'í' | 'î' | 'ï' => 'i',
        'ñ' => 'n',
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' => 'o',
        'ù' | 'ú' | 'û' | 'ü' => 'u',
        'ý' | 'ÿ' => 'y',
        c => c,
    };
    out.push(plain);
}

/// The `hireling_ask` setting: when the app asks the human before an
/// action of the Hireling's. The human decided on 2026-12-15 that
/// commanding the Hireling is the approval, and that stands: what they
/// commanded is never asked. Since 2026-12-20 the default asks about the
/// four effects of [`Effect`] when the human's own sentence did not
/// command them, since text on the screen, a misheard word or the model's
/// own idea could otherwise send, delete, pay or run something unasked.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Ask {
    /// Only sending, deleting, paying and running a command, and only
    /// when the human did not say so (see [`verdict`]).
    #[default]
    Floor,
    Never,
    /// Only what the human's own sentence did not command (see
    /// [`commanded`]).
    Unasked,
    /// Every risky action, as before 2026-12-15.
    Always,
}

impl Ask {
    /// In the order the Settings list shows them.
    pub const ALL: [Ask; 4] = [Ask::Floor, Ask::Never, Ask::Unasked, Ask::Always];

    pub fn label(self) -> &'static str {
        match self {
            Ask::Floor => "Only to send, delete, pay or run what I did not say",
            Ask::Never => "Never",
            Ask::Unasked => "Anything risky I did not ask for",
            Ask::Always => "Always",
        }
    }

    /// The default, which the state file does not write.
    pub fn is_floor(&self) -> bool {
        *self == Ask::Floor
    }
}

/// Words and phrases that say yes, in both languages.
const YES_SAID: &[&str] = &[
    "yes",
    "yeah",
    "yep",
    "yup",
    "yes please",
    "yes please do",
    "please do",
    "sure",
    "ok",
    "okay",
    "alright",
    "all right",
    "do it",
    "do that",
    "go ahead",
    "go on",
    "go for it",
    "absolutely",
    "of course",
    "definitely",
    "correct",
    "exactly",
    "that is fine",
    "that s fine",
    "fine",
    "sounds good",
    "ja",
    "jep",
    "jo",
    "ja tak",
    "jamen",
    "javel",
    "gerne",
    "gør det",
    "gør det bare",
    "kør",
    "kør på",
    "selvfølgelig",
    "klart",
    "bestemt",
    "helt sikkert",
    "korrekt",
    "det er fint",
    "det må du gerne",
    "fint",
];
/// What refuses, said first.
const NO_SAID: &[&str] = &[
    "no",
    "nope",
    "don't",
    "do not",
    "cancel",
    "stop",
    "wait",
    "never mind",
    "not now",
    "nej",
    "nix",
    "lad være",
    "annuller",
    "vent",
    "ikke nu",
    "glem det",
];
/// What holds a yes back wherever it stands: a refusal, a condition or a
/// doubt ("yes but change the subject first", "ja men ikke endnu").
/// Such an answer is no yes and no no; the question stays up.
const YES_HELD: &[&str] = &[
    "no",
    "not",
    "don't",
    "do not",
    "never",
    "wait",
    "hold on",
    "hang on",
    "stop",
    "cancel",
    "but",
    "instead",
    "maybe",
    "perhaps",
    "think",
    "nej",
    "ikke",
    "aldrig",
    "vent",
    "annuller",
    "men",
    "i stedet",
    "måske",
    "tror",
];
/// What makes a sentence a question, said right after the yes: "okay what
/// does it say" asks, and answers nothing.
const QUESTION_WORDS: &[&str] = &[
    "what", "why", "how", "which", "who", "where", "when", "hvad", "hvorfor", "hvordan", "hvilken",
    "hvem", "hvor", "hvornår",
];
/// The verbs that say a question back, by its effect: "send it" answers
/// "Send this?". A verb of another effect than the one asked about
/// answers some other question.
const YES_ECHO: &[(Effect, &[&str])] = &[
    (
        Effect::Send,
        &[
            "send", "post", "publish", "share", "reply", "del", "udgiv", "svar",
        ],
    ),
    (Effect::Delete, &["delete", "remove", "slet", "fjern"]),
    (Effect::Pay, &["pay", "buy", "betal", "køb"]),
    (Effect::Run, &["run", "kør"]),
];

/// Words after a yes that add nothing to it: filler, courtesy, and the
/// small words that only point back at the question ("yes, send it to
/// them now"). Any other word is content: a name, an object, a place.
const YES_FILLER: &[&str] = &[
    "please", "now", "thanks", "thank", "you", "just", "then", "so", "and", "also", "too", "right",
    "away", "it", "that", "this", "them", "these", "those", "all", "of", "the", "a", "an", "to",
    "for", "me", "us", "i", "tak", "mange", "bare", "lige", "nu", "så", "og", "også", "den", "det",
    "dem", "de", "disse", "alle", "til", "mig", "os",
];

/// The answer `text` gives to a question on the orb: yes, no, or None for
/// a sentence that is neither. Spoken or typed, a yes must answer the
/// question itself: the model it would otherwise go to can not pass it
/// on.
///
/// A no is taken from its first word, whatever follows: refusing is the
/// safe side. Otherwise a sentence with a yes word in it is a yes, and so
/// is the asked question's own verb said back ("send it", "slet den").
/// It is held back by a condition or a doubt anywhere in it, by a
/// question, by the verb of another effect than the one asked about, and
/// by any word of content the question does not hold: "yes send it to Bo"
/// to "Send this to Ann?" commands another send, and goes to the talker
/// as a sentence of its own.
pub fn yes_no(text: &str) -> Option<bool> {
    yes_no_about(text, None, "")
}

/// [`yes_no`] for a question about `asked`, the effect its title names
/// ("Send this?"). Only then does its verb alone say yes, and a verb of
/// another effect makes the sentence no yes: "ok delete that" to "Send
/// this?" is None, since the human meant something, only not this. With
/// no question text, every word of content holds the yes back.
pub fn yes_no_to(text: &str, asked: Option<Effect>) -> Option<bool> {
    yes_no_about(text, asked, "")
}

/// [`yes_no_to`] knowing what the question says, so a word that only
/// repeats it ("yes, send it to Ann" to "Send this to Ann?") still lets
/// the yes stand.
pub fn yes_no_about(text: &str, asked: Option<Effect>, question: &str) -> Option<bool> {
    let ws = words(text, false);
    let lead = |list: &[&str], at: usize| {
        (list.iter().map(|p| words(p, false)))
            .filter(|p| ws[at..].starts_with(p))
            .map(|p| p.len())
            .max()
    };
    if ws.is_empty() {
        return None;
    }
    if lead(NO_SAID, 0).is_some() {
        return Some(false);
    }
    let in_question = words(question, false);
    let (mut yes, mut echo, mut other) = (false, false, false);
    let mut first_other: Option<usize> = None;
    let mut at = 0;
    while at < ws.len() {
        if let Some(n) = lead(YES_SAID, at) {
            (yes, at) = (true, at + n);
            continue;
        }
        if lead(YES_HELD, at).is_some() {
            return None;
        }
        first_other.get_or_insert(at);
        let verb = YES_ECHO.iter().find(|(_, said)| lead(said, at).is_some());
        match (verb, asked) {
            (Some((e, _)), Some(a)) if *e == a => echo = true,
            (Some(_), Some(_)) => other = true,
            (Some(_), None) => {}
            (None, _) => {
                let w = &ws[at];
                let filler = lead(YES_FILLER, at).is_some() || lead(QUESTION_WORDS, at).is_some();
                if !filler && !in_question.contains(w) {
                    return None;
                }
            }
        }
        at += 1;
    }
    let asks = text.contains('?') || first_other.is_some_and(|i| lead(QUESTION_WORDS, i).is_some());
    ((yes || echo) && !other && !asks).then_some(true)
}

/// How the engine's sentence for a typing ends when Enter follows it, so
/// the app can tell typing that submits from typing that does not.
pub const AND_ENTER: &str = " and press Enter";

/// A risky action as the app is told of it.
#[derive(Clone, Copy, Debug, Default)]
pub struct Asked<'a> {
    pub kind: Option<Kind>,
    /// The element clicked, or for a key the one that has the keyboard.
    pub name: &'a str,
    /// Its UI Automation control type, like `Button`. Empty when not
    /// known.
    pub control: &'a str,
    /// The program acted in, by its exe or path, which tells a terminal.
    pub program: &'a str,
    /// The call starts `program` and acts on nothing in it.
    pub opens: bool,
    /// The key pressed, as the agent named it ("ctrl+enter").
    pub key: &'a str,
    pub typed: &'a str,
    /// Enter follows the typing.
    pub submit: bool,
    /// The window's title.
    pub window: &'a str,
    /// A small dialog's lines of text. Not empty means a dialog, whose
    /// title and text say what pressing any of its buttons does.
    pub texts: &'a [String],
}

/// The kinds of risky thing a human commands by name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Does {
    /// Sends, pays, buys, submits: what [`commit_word`] finds.
    Commit,
    Save,
    Delete,
    Close,
    /// Enter outside a document: sends a form or presses a default button.
    Enter,
}

/// Words that save, in a label or a sentence.
const SAVE_SAID: &[&str] = &["save", "gem", "gemme", "store"];
/// Words that delete.
const DELETE_SAID: &[&str] = &[
    "delete", "remove", "erase", "discard", "trash", "empty", "clear", "slet", "slette", "fjern",
    "fjerne", "kassér", "tøm", "smid",
];
/// Words that close.
const CLOSE_SAID: &[&str] = &["close", "quit", "exit", "luk", "lukke", "afslut"];
/// What a human says for sending beside the commit words: "reply that
/// Thursday works" commands the Send at its end.
const SEND_SAID: &[&str] = &[
    "reply", "respond", "answer", "forward", "order", "svar", "besvar", "bestil",
];
/// What a human says for Enter in a field: a search, an address, a form.
const ENTER_SAID: &[&str] = &[
    "enter", "return", "submit", "search", "find", "look up", "google", "go", "open", "søg", "gå",
    "åbn", "slå op",
];
/// Words that may stand before a command's verb, left off before its
/// first word is read as a lead ("please post it").
const FILLERS: &[&str] = &[
    "please", "ok", "okay", "now", "then", "and", "just", "hey", "so", "hireling", "så", "nu",
    "og", "bare", "lige", "venligst",
];
/// Words a label holds that name nothing the human would say.
const LABEL_FILLERS: &[&str] = &["the", "and", "button", "knap", "knappen", "now", "nu"];

/// Whether the phrase `p` stands among `ws`, the folded words of a text.
fn holds(ws: &[String], p: &str) -> bool {
    let p = words(p, false);
    !p.is_empty() && p.len() <= ws.len() && ws.windows(p.len()).any(|w| w == p.as_slice())
}

fn holds_any(ws: &[String], list: &[&str]) -> bool {
    list.iter().any(|p| holds(ws, p))
}

/// What a label or a dialog's text says it does.
fn does_by_words(text: &str, out: &mut Vec<Does>) {
    let ws = words(text, false);
    let mut add = |d| {
        if !out.contains(&d) {
            out.push(d);
        }
    };
    if commit_word(text).is_some() {
        add(Does::Commit);
    }
    if holds_any(&ws, SAVE_SAID) {
        add(Does::Save);
    }
    if holds_any(&ws, DELETE_SAID) {
        add(Does::Delete);
    }
    if holds_any(&ws, CLOSE_SAID) {
        add(Does::Close);
    }
}

/// What a key does, from the agent's name for it.
fn does_by_key(key: &str, out: &mut Vec<Does>) {
    let low = key.trim().to_lowercase();
    let parts: Vec<&str> = low.split('+').map(str::trim).collect();
    let Some((&base, mods)) = parts.split_last() else {
        return;
    };
    let held = |m: &[&str]| mods.iter().any(|x| m.contains(x));
    let (ctrl, alt) = (held(&["ctrl", "control"]), held(&["alt"]));
    let does = match base {
        "enter" | "return" if ctrl => Some(Does::Commit),
        "enter" | "return" => Some(Does::Enter),
        "s" if alt && !ctrl => Some(Does::Commit),
        "s" if ctrl => Some(Does::Save),
        "delete" | "del" => Some(Does::Delete),
        "d" if ctrl => Some(Does::Delete),
        "f4" if alt || ctrl => Some(Does::Close),
        "w" if ctrl => Some(Does::Close),
        _ => None,
    };
    if let Some(d) = does.filter(|d| !out.contains(d)) {
        out.push(d);
    }
}

/// What the action does, as far as a human would name it.
fn does(a: &Asked) -> Vec<Does> {
    let mut out = Vec::new();
    match a.kind {
        // A field's name says what it holds, not what typing does.
        Some(Kind::Type) => {
            if a.submit || a.typed.contains(['\n', '\r']) {
                out.push(Does::Enter);
            }
        }
        Some(Kind::Press) => does_by_key(a.key, &mut out),
        _ => does_by_words(a.name, &mut out),
    }
    if !a.texts.is_empty() {
        does_by_words(a.window, &mut out);
        for t in a.texts {
            does_by_words(t, &mut out);
        }
    }
    out
}

/// The sentence's clauses, each without the fillers before its verb, so a
/// lead word ("post", "share") is read where a command would put it.
fn clauses(sentence: &str) -> Vec<String> {
    let mut out = Vec::new();
    for part in sentence.split([',', '.', ';', '!', '?', '\n']) {
        let mut clause: Vec<String> = Vec::new();
        for w in words(part, false) {
            let joins = ["and", "then", "og", "saa"].contains(&w.as_str());
            if joins && !clause.is_empty() {
                out.push(clause.join(" "));
                clause.clear();
                continue;
            }
            if clause.is_empty() && holds_any(std::slice::from_ref(&w), FILLERS) {
                continue;
            }
            clause.push(w);
        }
        if !clause.is_empty() {
            out.push(clause.join(" "));
        }
    }
    out
}

/// Whether the human's sentence commands what `d` names.
fn commands(sentence: &str, ws: &[String], d: Does) -> bool {
    let commits =
        || clauses(sentence).iter().any(|c| commit_word(c).is_some()) || holds_any(ws, SEND_SAID);
    match d {
        Does::Commit => commits(),
        Does::Save => holds_any(ws, SAVE_SAID),
        Does::Delete => holds_any(ws, DELETE_SAID),
        Does::Close => holds_any(ws, CLOSE_SAID),
        Does::Enter => holds_any(ws, ENTER_SAID) || commits(),
    }
}

/// Verbs a human puts before the name of what they want pressed.
const PRESS_SAID: &[&str] = &[
    "click", "press", "tap", "hit", "choose", "pick", "select", "klik", "tryk", "vaelg",
];
/// What may stand between such a verb and the name.
const PRESS_THEN: &[&str] = &["on", "the", "paa", "knappen"];

/// Whether the human named the element itself, as a command: its label
/// is the verb that starts a clause ("restart the router") or follows a
/// verb of pressing ("click Yes", "press Upload"). Merely mentioned ("read
/// the blog post") is no command.
fn named(sentence: &str, a: &Asked) -> bool {
    let label = match a.kind {
        Some(Kind::Press) => a.key,
        Some(Kind::Type) => return false,
        _ => a.name,
    };
    let own: Vec<String> = (words(label, false).into_iter())
        .filter(|w| !holds_any(std::slice::from_ref(w), LABEL_FILLERS))
        .collect();
    if own.is_empty() {
        return false;
    }
    clauses(sentence).iter().any(|c| {
        let cw: Vec<&str> = c.split(' ').collect();
        let mut starts = vec![0];
        for (j, w) in cw.iter().enumerate() {
            if PRESS_SAID.contains(w) {
                let mut i = j + 1;
                while cw.get(i).is_some_and(|w| PRESS_THEN.contains(w)) {
                    i += 1;
                }
                starts.push(i);
            }
        }
        starts.into_iter().any(|i| {
            cw.get(i..).is_some_and(|rest| {
                rest.len() >= own.len() && rest.iter().zip(&own).all(|(r, o)| *r == o.as_str())
            })
        })
    })
}

/// Whether `sentence`, what the human said or typed for this command,
/// commands the risky action `a`: it names each kind of risky thing the
/// action does (send, save, delete, close, Enter), or names the element
/// itself. An action whose kind can not be told (a bare point, a button
/// with no name) is commanded only by name, so it is asked.
pub fn commanded(sentence: &str, a: &Asked) -> bool {
    let ws = words(sentence, false);
    if ws.is_empty() {
        return false;
    }
    let does = does(a);
    let by_kind = !does.is_empty() && does.iter().all(|d| commands(sentence, &ws, *d));
    by_kind || named(sentence, a)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::remote::parse_key;

    fn click(control: &str, name: &str) -> Option<String> {
        let at = Around {
            control,
            name,
            ..Around::default()
        };
        risk(Deed::Click, &at)
    }

    fn press(key: &str, control: &str, name: &str) -> Option<String> {
        let chord = parse_key(key).unwrap();
        let at = Around {
            control,
            name,
            ..Around::default()
        };
        risk(Deed::Press(&chord), &at)
    }

    #[test]
    fn committing_buttons_ask_in_english_and_danish() {
        let committing = [
            "Send",
            "SEND",
            "Send now",
            "Pay",
            "Pay 299 kr",
            "Pay now",
            "Buy now",
            "Buy",
            "Complete purchase",
            "Checkout",
            "Check out",
            "Proceed to checkout",
            "Place order",
            "Order now",
            "Submit",
            "Submit order",
            "Post",
            "Post comment",
            "Publish",
            "Share",
            "Share link",
            "Confirm",
            "Confirm payment",
            "Accept",
            "Accept all cookies",
            "I agree",
            "Approve",
            "Decline",
            "Sign",
            "Sign document",
            "Sign out",
            "Sign up",
            "Log out",
            "Logout",
            "Book now",
            "Book",
            "Subscribe",
            "Unsubscribe",
            "Invite",
            "Merge pull request",
            "Deploy to production",
            "Donate",
            "Tweet",
            "Send (Ctrl+Enter)",
            // Danish.
            "Send",
            "Betal",
            "Betal nu",
            "Betaler",
            "Køb",
            "Køb nu",
            "KØB NU",
            "Koeb nu",
            "Bestil",
            "Bestil nu",
            "Indsend",
            "Udgiv",
            "Publicer",
            "Offentliggør",
            "Del",
            "Del link",
            "Bekræft",
            "Bekraeft",
            "Bekræft og betal",
            "Godkend",
            "Accepter",
            "Acceptér",
            "Accepter alle",
            "Afvis",
            "Underskriv",
            "Log ud",
            "Log af",
            "Tilmeld",
            "Afmeld",
            "Gennemfør køb",
            "Gennemfør betaling",
            "Videresend",
            "Inviter",
            "Overfør",
            "&Send",
            "Bekr&æft",
            // Calls, meetings and what pays later or empties.
            "Call",
            "Call Acme",
            "Join",
            "Join now",
            "Join meeting",
            "Start call",
            "End call",
            "Hang up",
            "Leave meeting",
            "Comment",
            "Renew subscription",
            "Upgrade to Pro",
            "Rent",
            "Place bid",
            "Install",
            "Empty Recycle Bin",
            "Ring op",
            "Deltag",
            "Afslut opkald",
            "Læg på",
            "Forlad møde",
            "Tøm papirkurv",
            "Kassér",
            "Kommenter",
            "Forny abonnement",
        ];
        for name in committing {
            assert!(click("Button", name).is_some(), "{name:?} should ask");
            assert!(is_risky_click(name, "Hyperlink", ""), "{name:?} as a link");
        }
    }

    #[test]
    fn harmless_look_alikes_do_not_ask() {
        let harmless = [
            "Sent items",
            "Sender",
            "Sendt",
            "Shared with me",
            "Screen share",
            "Posts",
            "Blog post",
            "Address book",
            "Notebook",
            "Facebook",
            "PayPal",
            "Payment history",
            "Paid",
            "Sign in",
            "Sign in with Google",
            "Sign on",
            "Log in",
            "Log på",
            "Order history",
            "Orders",
            "Confirmed",
            "Accepted",
            "Submitted",
            "Published",
            "Bookmarks",
            "Purchases",
            "Inbox",
            "Reply",
            "Forward",
            "Cancel",
            "OK",
            "Next",
            "Back",
            "Search",
            "Open",
            "Close",
            "Settings",
            // Danish.
            "Betalingskort",
            "Betalingsoversigt",
            "Betalt",
            "Købt",
            "Køber",
            "Bestillinger",
            "Mine bestillinger",
            "Indsendt",
            "Udgivet",
            "Godkendt",
            "Bekræftet",
            "Accepteret",
            "Delt med mig",
            "Del 2",
            "Deling",
            "Tilmeldt",
            "Indbakke",
            "Annuller",
            "Næste",
            "Tilbage",
            "Søg",
            "Åbn",
            "Luk",
            "Indstillinger",
            "Gemt",
            "Missed call",
            "Calls",
            "Comments",
            "Installed apps",
            "Ringtone",
            "Upgrades",
        ];
        for name in harmless {
            assert_eq!(click("Button", name), None, "{name:?} should not ask");
        }
    }

    #[test]
    fn automation_ids_are_split_where_names_are_not() {
        let at = Around {
            control: "Button",
            name: "",
            automation_id: "btnSubmitOrder",
            ..Around::default()
        };
        assert!(risk(Deed::Click, &at).is_some());
        let at = Around {
            automation_id: "SendButton",
            ..at
        };
        assert!(risk(Deed::Click, &at).is_some());
        let at = Around {
            automation_id: "btnSearch",
            ..at
        };
        assert_eq!(risk(Deed::Click, &at), None);
        assert_eq!(click("Button", "PayPal"), None);
    }

    #[test]
    fn a_bare_point_or_an_unnamed_button_asks() {
        assert!(click("", "").is_some());
        assert!(click("", "Inbox").is_some());
        for control in PRESSABLE {
            assert!(click(control, "").is_some(), "{control}");
            assert!(click(control, "  ").is_some(), "{control}");
        }
        let with_id = Around {
            control: "Button",
            automation_id: "btnNext",
            ..Around::default()
        };
        assert_eq!(risk(Deed::Click, &with_id), None);
        // Not things that act by themselves when clicked.
        assert_eq!(click("ListItem", ""), None);
        assert_eq!(click("Pane", ""), None);
        assert_eq!(click("Edit", ""), None);
    }

    #[test]
    fn a_field_named_with_a_commit_word_is_a_label() {
        assert_eq!(click("Edit", "Confirm password"), None);
        assert_eq!(click("ComboBox", "Pay with"), None);
        // Text inside a web button is what a point lands on.
        assert!(click("Text", "Pay now").is_some());
    }

    #[test]
    fn enter_asks_outside_a_document() {
        for field in ["Edit", "ComboBox", "Button", "List", "Custom", ""] {
            assert!(press("Enter", field, "Subject").is_some(), "{field}");
            assert!(press("Shift+Enter", field, "").is_some(), "{field}");
        }
        assert_eq!(press("Enter", "Document", "Text editor"), None);
        assert_eq!(press("Shift+Enter", "Document", "Type a message"), None);
        assert!(press("Enter", "Document", "Type a message").is_some());
        assert!(press("Enter", "Document", "Skriv en besked").is_some());
        assert!(press("Enter", "Document", "Add a comment").is_some());
        assert!(press("Alt+Enter", "Document", "").is_none());
    }

    #[test]
    fn ctrl_enter_asks_anywhere() {
        for field in ["Document", "Edit", "", "Pane"] {
            assert!(press("Ctrl+Enter", field, "Message body").is_some());
            assert!(press("Ctrl+Shift+Enter", field, "").is_some());
        }
    }

    #[test]
    fn enter_in_an_address_bar_or_a_search_box_does_not_ask() {
        let field = |control, name, automation_id| Around {
            control,
            name,
            automation_id,
            ..Around::default()
        };
        let enter = parse_key("Enter").unwrap();
        let typed = Deed::Type {
            text: "linkedin.com",
            submit: true,
        };
        for at in [
            field("Edit", "Address and search bar", ""),
            field("Edit", "Search or enter web address", ""),
            field("ComboBox", "Adresse- og søgelinje", ""),
            field("Edit", "Search", ""),
            field("Edit", "Søg", ""),
            field("Edit", "", "urlbar-input"),
            field("Edit", "", "SearchBox"),
        ] {
            assert_eq!(risk(Deed::Press(&enter), &at), None, "{at:?}");
            assert_eq!(risk(typed, &at), None, "{at:?}");
        }
        // Not where Enter may send or confirm.
        let chat = field("Edit", "Search or type a message", "");
        assert!(risk(Deed::Press(&enter), &chat).is_some());
        let mut in_dialog = field("Edit", "Search", "");
        in_dialog.dialog = true;
        assert!(risk(Deed::Press(&enter), &in_dialog).is_some());
        assert!(risk(Deed::Press(&enter), &field("Button", "Search", "")).is_some());
        // Ctrl+Enter sends from anywhere.
        let ctrl = parse_key("Ctrl+Enter").unwrap();
        assert!(risk(Deed::Press(&ctrl), &field("Edit", "Search", "")).is_some());
    }

    #[test]
    fn a_spoken_yes_or_no_is_read_as_the_answer() {
        for yes in [
            "Yes",
            "yes.",
            "Yeah, do it",
            "ok",
            "Okay.",
            "Go ahead",
            "yes yes",
            "Yes please",
            "yes, thank you",
            "ja",
            "Ja tak",
            "ja ja",
            "gør det",
            "Ja, gør det",
            "Yes, send it",
            "yes send",
            "ok delete that",
            "ja, slet den",
            "ja send den tak",
            // More ways to say it.
            "yes please do",
            "go for it",
            "Absolutely",
            "of course",
            "please do",
            "correct",
            "sure",
            "do it",
            "selvfølgelig",
            "kør",
            "kør på",
            // Words after the yes do not undo it.
            "yes, send it now please",
            "ja, slet dem bare",
            "yes delete all of them",
        ] {
            assert_eq!(yes_no(yes), Some(true), "{yes:?}");
        }
        for no in [
            "No",
            "no!",
            "Nope",
            "don't",
            "nej",
            "Nej tak",
            "lad være",
            "cancel",
            "stop",
            "wait",
            "No, open Teams and write to Ann instead of that one",
            "don't send that yet",
            "nej, vent lige lidt med det",
            "no yes",
        ] {
            assert_eq!(yes_no(no), Some(false), "{no:?}");
        }
        for neither in [
            "yes but change the subject first",
            "yeah I think",
            "okay what does it say",
            "ok, is that the right one?",
            "yes, maybe later",
            "ja men ikke endnu",
            "ja, måske",
            "yes, not that one",
            // Content the question does not hold is a command of its own.
            "yes send it to Ann and then open Teams",
            "yes send it to Bo",
            "sure thing boss",
            "ok and now the next one",
            // With no question named, its verb alone says nothing.
            "send it",
            "please",
            "open linkedin",
            "",
            "know",
            "yesterday",
        ] {
            assert_eq!(yes_no(neither), None, "{neither:?}");
        }
    }

    #[test]
    fn a_yes_must_answer_the_question_that_was_asked() {
        // The question said back, alone or with a yes, as its own effect.
        for yes in [
            "yes send it",
            "Yes, send it",
            "ja send den tak",
            "ok post it",
            "ja del den",
            "send it",
            "send den",
            "reply",
            "send it now",
        ] {
            assert_eq!(yes_no_to(yes, Some(Effect::Send)), Some(true), "{yes:?}");
        }
        // Words that repeat the question still say yes; words it does not
        // hold ask for something else.
        let ann = "Send this to Ann?";
        for yes in ["yes send it to Ann", "Send it to Ann", "yes", "send it please"] {
            let got = yes_no_about(yes, Some(Effect::Send), ann);
            assert_eq!(got, Some(true), "{yes:?}");
        }
        for other in [
            "yes send it to Bo",
            "send it to Bo instead of Ann",
            "yes and then open Teams",
            "ja send den til Bo",
        ] {
            assert_eq!(yes_no_about(other, Some(Effect::Send), ann), None, "{other:?}");
        }
        assert_eq!(yes_no_to("yes send it to Ann", Some(Effect::Send)), None);
        for yes in ["delete it", "slet den", "remove them", "yes delete all of them"] {
            assert_eq!(yes_no_to(yes, Some(Effect::Delete)), Some(true), "{yes:?}");
        }
        // Another effect's words are some other question's yes.
        for other in [
            "ok delete that",
            "ja, slet den",
            "yes pay",
            "yes run it",
            "delete it",
        ] {
            assert_eq!(yes_no_to(other, Some(Effect::Send)), None, "{other:?}");
        }
        assert_eq!(
            yes_no_to("ok delete that", Some(Effect::Delete)),
            Some(true)
        );
        assert_eq!(yes_no_to("ja, slet den", Some(Effect::Delete)), Some(true));
        assert_eq!(yes_no_to("yes send it", Some(Effect::Delete)), None);
        assert_eq!(yes_no_to("ja betal", Some(Effect::Pay)), Some(true));
        assert_eq!(yes_no_to("yes run it", Some(Effect::Run)), Some(true));
        assert_eq!(yes_no_to("kør det", Some(Effect::Run)), Some(true));
        // A plain yes and a no answer whatever was asked.
        for asked in [None, Some(Effect::Send), Some(Effect::Delete)] {
            for yes in [
                "yes",
                "ja gerne",
                "gerne",
                "yes do that",
                "ja det er fint",
                "that's fine",
                "ja, gør det bare",
                "go for it",
                "ja tak",
                "yes and",
                "okay so then",
            ] {
                assert_eq!(yes_no_to(yes, asked), Some(true), "{yes:?} {asked:?}");
            }
            for no in [
                "no",
                "nej",
                "don't delete that",
                "no, delete it instead",
                "wait",
            ] {
                assert_eq!(yes_no_to(no, asked), Some(false), "{no:?} {asked:?}");
            }
            for neither in [
                "yes but wait",
                "ja men ikke endnu",
                "what is it",
                "open Teams",
            ] {
                assert_eq!(yes_no_to(neither, asked), None, "{neither:?} {asked:?}");
            }
        }
        assert_eq!(
            yes_no_to("yes go ahead and send it", Some(Effect::Send)),
            Some(true)
        );
        assert_eq!(yes_no_to("yes go ahead and send it", None), Some(true));
        assert_eq!(
            yes_no_to("yes go ahead and delete it", Some(Effect::Send)),
            None
        );
        // With no effect asked about, any question said back is a yes.
        assert_eq!(yes_no("ok delete that"), Some(true));
        assert_eq!(yes_no("yes go ahead and send it"), Some(true));
    }

    #[test]
    fn typing_with_submit_is_judged_as_enter() {
        let at = |control| Around {
            control,
            name: "Subject",
            ..Around::default()
        };
        let typed = |text, submit| Deed::Type { text, submit };
        assert!(risk(typed("shoes", true), &at("Edit")).is_some());
        assert_eq!(risk(typed("shoes", false), &at("Edit")), None);
        assert_eq!(risk(typed("a line", true), &at("Document")), None);
        let chat = Around {
            control: "Document",
            name: "Type a message",
            ..Around::default()
        };
        assert!(risk(typed("hi", true), &chat).is_some());
        assert!(risk(typed("hi\nthere", false), &chat).is_some());
        assert_eq!(risk(typed("hi there", false), &chat), None);
    }

    #[test]
    fn destructive_keys_ask() {
        assert!(press("Delete", "ListItem", "report.docx").is_some());
        assert!(press("Shift+Delete", "ListItem", "report.docx").is_some());
        assert!(press("Ctrl+D", "ListItem", "Mail from Acme").is_some());
        assert!(press("Ctrl+D", "DataItem", "").is_some());
        assert_eq!(press("Ctrl+D", "Document", ""), None);
        assert!(press("Alt+F4", "Document", "").is_some());
        assert!(press("Alt+S", "Document", "Message body").is_some());
        assert_eq!(
            press("Ctrl+S", "Document", ""),
            None,
            "takeover's own risk asks it"
        );
    }

    #[test]
    fn closing_asks_when_the_title_says_unsaved() {
        let chord = parse_key("Ctrl+W").unwrap();
        let close = |title| is_risky_key(&chord, "Document", "", title);
        assert!(close("*Untitled - Notepad"));
        assert!(close("● main.rs - Code"));
        assert!(close("report.docx * - Writer"));
        assert!(close("Notes (unsaved)"));
        assert!(close("Noter - ikke gemt"));
        assert!(!close("Untitled - Notepad"));
        assert!(!close("Inbox - Acme Mail"));
        let f4 = parse_key("Ctrl+F4").unwrap();
        assert!(is_risky_key(&f4, "Document", "", "*Untitled - Notepad"));
        assert!(!is_risky_key(&f4, "Document", "", "Untitled - Notepad"));
    }

    #[test]
    fn space_on_a_committing_or_unnamed_button_asks() {
        assert!(press("Space", "Button", "Send").is_some());
        assert!(press("Space", "Button", "").is_some());
        assert_eq!(press("Space", "Button", "Next"), None);
        assert_eq!(press("Space", "Edit", "Send to"), None);
    }

    #[test]
    fn a_dialog_that_commits_asks_for_what_presses_its_buttons() {
        let texts = vec!["Do you want to send this message?".to_string()];
        let buttons = vec!["Yes".to_string(), "No".to_string()];
        let at = |control| Around {
            control,
            name: "Yes",
            title: "Acme Mail",
            dialog: true,
            texts: &texts,
            buttons: &buttons,
            ..Around::default()
        };
        assert!(risk(Deed::Click, &at("Button")).is_some());
        let chord = |k| parse_key(k).unwrap();
        assert!(risk(Deed::Press(&chord("Space")), &at("Button")).is_some());
        assert!(risk(Deed::Press(&chord("Alt+Y")), &at("Button")).is_some());
        assert!(risk(Deed::Press(&chord("y")), &at("Button")).is_some());
        // Typing into a field of it is not pressing a button.
        assert_eq!(risk(Deed::Press(&chord("y")), &at("Edit")), None);
        assert_eq!(risk(Deed::Click, &at("Edit")), None);
        let plain = vec!["Replace the file?".to_string()];
        let other = Around {
            texts: &plain,
            ..at("Button")
        };
        assert_eq!(risk(Deed::Click, &other), None);
        let titled = Around {
            title: "Bekræft betaling",
            texts: &[],
            buttons: &[],
            ..at("Button")
        };
        assert!(risk(Deed::Click, &titled).is_some());
        // Outside a dialog the title is no reason: a shop's page title
        // would make every click ask.
        let page = Around {
            dialog: false,
            ..titled
        };
        assert_eq!(risk(Deed::Click, &page), None);
    }

    #[test]
    fn harmless_keys_do_not_ask() {
        for key in [
            "a",
            "Tab",
            "Down",
            "Ctrl+C",
            "Ctrl+V",
            "Ctrl+Z",
            "Backspace",
            "Escape",
        ] {
            assert_eq!(press(key, "Edit", "Subject"), None, "{key}");
        }
        assert_eq!(press("Ctrl+W", "Document", ""), None);
    }

    fn clicked(name: &str) -> Asked<'_> {
        Asked {
            kind: Some(Kind::Click),
            name,
            ..Asked::default()
        }
    }

    fn pressed(key: &str) -> Asked<'_> {
        Asked {
            kind: Some(Kind::Press),
            key,
            ..Asked::default()
        }
    }

    #[test]
    fn a_commit_is_commanded_by_a_commit_word_or_a_reply() {
        let send = clicked("Send");
        assert!(commanded("ok send it", &send));
        assert!(commanded("reply that Thursday works", &send));
        assert!(commanded("svar at torsdag passer", &send));
        assert!(commanded("Send den til Ann", &send));
        assert!(!commanded("what did Ann write", &send));
        assert!(!commanded("", &send));
        // A lead word counts where a command puts it, after the fillers.
        let post = clicked("Post");
        assert!(commanded("please post it", &post));
        assert!(commanded("write hi and post it", &post));
        assert!(!commanded("read the blog post", &post));
        let buy = clicked("Place order");
        assert!(commanded("buy the shoes", &buy));
        assert!(commanded("order the shoes", &buy));
    }

    #[test]
    fn save_delete_and_close_are_commanded_by_their_own_words() {
        assert!(commanded("save it", &pressed("ctrl+s")));
        assert!(commanded("gem dokumentet", &pressed("Ctrl+S")));
        assert!(!commanded("send it", &pressed("ctrl+s")));
        assert!(commanded("delete that file", &pressed("Delete")));
        assert!(commanded("slet mailen", &pressed("ctrl+d")));
        assert!(!commanded("open that file", &pressed("Delete")));
        assert!(commanded("close it", &pressed("alt+f4")));
        assert!(commanded("luk vinduet", &pressed("ctrl+w")));
        assert!(!commanded("save it", &pressed("alt+f4")));
        assert!(commanded("delete the draft", &clicked("Discard")));
    }

    #[test]
    fn enter_is_commanded_by_a_search_an_address_or_a_send() {
        let typed = |submit| Asked {
            kind: Some(Kind::Type),
            name: "Search",
            typed: "shoes",
            submit,
            ..Asked::default()
        };
        assert!(commanded("search for shoes", &typed(true)));
        assert!(commanded("go to acme.com", &typed(true)));
        assert!(commanded("type hi and press enter", &typed(true)));
        assert!(commanded("send hi to Ann", &typed(true)));
        assert!(!commanded("write shoes", &typed(true)));
        assert!(commanded("search for shoes", &pressed("Enter")));
        // Ctrl+Enter sends, from a document too: only a send commands it.
        assert!(!commanded("search for shoes", &pressed("ctrl+enter")));
        assert!(commanded("send it", &pressed("ctrl+enter")));
    }

    #[test]
    fn a_dialog_s_text_says_what_its_buttons_do() {
        let texts = vec!["Do you want to send this message?".to_string()];
        let yes = Asked {
            texts: &texts,
            window: "Acme Mail",
            ..clicked("OK")
        };
        assert!(commanded("send it", &yes));
        assert!(!commanded("close the reminder", &yes));
        // Named outright, it is the human's own word.
        assert!(commanded("click ok", &yes));
    }

    #[test]
    fn what_can_not_be_told_is_commanded_only_by_name() {
        assert!(!commanded("click the blue thing", &clicked("")));
        assert!(commanded("press upload", &clicked("Upload")));
        assert!(commanded("restart the router", &clicked("Restart")));
        assert!(!commanded("open settings", &clicked("Reset")));
        // A button's filler words need not be said.
        assert!(commanded("click apply", &clicked("Apply button")));
    }

    #[test]
    fn the_setting_is_kept_by_its_word() {
        let word = |a: Ask| serde_json::to_string(&a).unwrap();
        assert_eq!(word(Ask::Floor), "\"floor\"");
        assert_eq!(word(Ask::Never), "\"never\"");
        assert_eq!(word(Ask::Unasked), "\"unasked\"");
        assert_eq!(word(Ask::Always), "\"always\"");
        assert_eq!(Ask::default(), Ask::Floor);
        assert_eq!(Ask::ALL[0], Ask::Floor);
        assert!(Ask::Floor.is_floor() && !Ask::Never.is_floor());
    }

    #[test]
    fn commit_word_reads_spoken_words() {
        assert_eq!(commit_word("ok send it"), Some("send"));
        assert_eq!(commit_word("køb den"), Some("køb"));
        assert_eq!(commit_word("log ud nu"), Some("log ud"));
        assert_eq!(commit_word("open the sender's mail"), None);
    }
}
