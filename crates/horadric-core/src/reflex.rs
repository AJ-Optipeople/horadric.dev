//! The Hireling's reflexes (docs/plan/skydive.md, step 10): a plain
//! command, spoken or typed, that is done at once without the model.
//!
//! Two pure steps. [`parse`] reads the words against a small grammar in
//! English and Danish and gives a [`Command`], or None when the words are
//! not one. [`decide`] then looks for the command's target among the named
//! elements of the window in front (or among the windows, for a switch)
//! and gives the one [`Act`] to do, or why not ([`Refused`]). Anything
//! refused goes to the talker as before, so every rule here leans to
//! refusing: a reflex that refuses costs a model's turn, a reflex that
//! guesses clicks the wrong thing with nobody watching.
//!
//! The rules of the match:
//!
//! - Names are compared normalised ([`norm`]): lower case, the access
//!   key's `&` dropped, apostrophes dropped, every other mark a space,
//!   spaces collapsed. "Re&ply…" and "reply" are the same name.
//! - Only whole names match, never a part: "reply" is not "Reply all".
//!   One step looser, and only when the strict step found nothing: a
//!   keyboard hint or a count at the end of the name is left out, so
//!   "Inbox (3)" and "Reply (Ctrl+R)" answer to "inbox" and "reply".
//! - Only an element the command can act on counts (its role), and only
//!   one on screen. With no ref to aim by, the engine finds the element
//!   by name again and takes the first, so then every actionable element
//!   of that name counts, on screen or not.
//! - Exactly one may match. Two are ambiguous, unless a role the human
//!   said ("the Inbox folder", "knappen") leaves one.
//! - The one found must be enabled, and neither the words said nor its
//!   name may be risky ([`risky`]), unless the human's `hireling_ask`
//!   setting does not ask before what is risky ([`decide_with`]).

use crate::hireling_risk as risk;
use crate::remote::parse_key;

/// Which way to scroll.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dir {
    Down,
    Up,
}

/// A role the human named with the target ("the Reply button").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RoleHint {
    Button,
    Tab,
    Link,
    Menu,
    Folder,
    Check,
    Field,
}

/// What a target is called, as heard.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    /// The name as said, normalised by [`norm`]. More than one only for
    /// the words that stand for a button in either language ("next",
    /// "næste").
    pub names: Vec<String>,
    /// The words as said with a role word at the end, when there was one:
    /// tried first, since an element may well be called "Back button".
    pub whole: Option<String>,
    pub role: Option<RoleHint>,
}

/// A command the grammar knows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command {
    /// "click X", "press X", "klik på X".
    Click(Target),
    /// "open X", "go to X", "åbn X": a visible element, opened.
    Open(Target),
    /// "next", "næste": the element called Next.
    Next,
    /// "previous", "forrige".
    Previous,
    Scroll(Dir),
    /// "type ...", "skriv ...": the text as said, into the focused field.
    Type(String),
    /// "go back", "tilbage".
    Back,
    /// "close this", "luk": the tab or document in front.
    Close,
    /// "switch to Outlook", "skift til Outlook", normalised.
    SwitchTo(String),
    /// "stop", "stands": halt the Hireling. Touches no program.
    Stop,
    /// "where is X", "point to X", "hvor er X": X is framed on screen and
    /// nothing is done to it (see [`point`]).
    Point(Target),
    /// "show me X", "vis mig X": a control is framed, a place (a folder, a
    /// tab, a link) is gone to.
    Show(Target),
    /// "show numbers" and "hide numbers": a number beside each control of
    /// the window in front, to click by.
    Numbers(bool),
}

/// Lower case, the access key's `&` and apostrophes dropped, every other
/// mark a space, spaces collapsed.
pub fn norm(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut space = false;
    for c in text.chars() {
        if c == '&' || c == '\'' || c == '\u{2019}' {
            continue;
        }
        if c.is_alphanumeric() {
            if space && !out.is_empty() {
                out.push(' ');
            }
            space = false;
            out.extend(c.to_lowercase());
        } else {
            space = true;
        }
    }
    out
}

/// A name without what programs add after it: a keyboard hint or a count
/// in brackets, or "3 unread". None when there is nothing to leave out.
pub fn loose(name: &str) -> Option<String> {
    let trimmed = name.trim_end();
    let cut = if trimmed.ends_with(')') {
        trimmed.rfind('(').map(|i| &trimmed[..i])
    } else {
        None
    };
    let base = norm(cut.unwrap_or(trimmed));
    let words: Vec<&str> = base.split(' ').collect();
    let base = match words.as_slice() {
        [head @ .., n, "unread" | "ulæste" | "items" | "elementer"]
            if !head.is_empty() && n.chars().all(|c| c.is_ascii_digit()) =>
        {
            head.join(" ")
        }
        _ => base,
    };
    (!base.is_empty() && base != norm(name)).then_some(base)
}

/// One word of what was said: normalised, and where it stood in the text
/// as said, so a dictated text is typed as it was written.
#[derive(Clone, Debug)]
struct Word {
    w: String,
    at: usize,
}

fn words_of(text: &str) -> Vec<Word> {
    let mut out = Vec::new();
    let mut start = None;
    let flush = |start: &mut Option<usize>, end: usize, out: &mut Vec<Word>| {
        if let Some(s) = start.take() {
            let w = norm(&text[s..end]);
            for part in w.split(' ') {
                if !part.is_empty() {
                    // Parts of one token ("pop-up") share its start.
                    out.push(Word {
                        w: part.to_string(),
                        at: s,
                    });
                }
            }
        }
    };
    for (i, c) in text.char_indices() {
        if c.is_whitespace() {
            flush(&mut start, i, &mut out);
        } else if start.is_none() {
            start = Some(i);
        }
    }
    flush(&mut start, text.len(), &mut out);
    out
}

/// Said before a command and meaning nothing for it.
const LEAD: &[&[&str]] = &[
    &["um"],
    &["umm"],
    &["uh"],
    &["uhm"],
    &["er"],
    &["erm"],
    &["eh"],
    &["ehm"],
    &["hmm"],
    &["øh"],
    &["øhm"],
    &["øhh"],
    &["okay"],
    &["ok"],
    &["oké"],
    &["so"],
    &["now"],
    &["then"],
    &["and"],
    &["hey"],
    &["hi"],
    &["hireling"],
    &["please"],
    &["pls"],
    &["just"],
    &["well"],
    &["alright"],
    &["all", "right"],
    &["go", "ahead", "and"],
    &["can", "you"],
    &["could", "you"],
    &["would", "you"],
    &["will", "you"],
    &["can", "u"],
    &["i", "want", "you", "to"],
    &["i", "want", "to"],
    &["id", "like", "to"],
    &["lets"],
    &["venligst"],
    &["lige"],
    &["og"],
    &["så"],
    &["nu"],
    &["jamen"],
    &["altså"],
    &["godt"],
    &["kan", "du"],
    &["vil", "du"],
    &["gider", "du"],
    &["prøv", "at"],
    &["vær", "sød", "at"],
    &["jeg", "vil", "gerne"],
];

/// Said after a command and meaning nothing for it.
const TAIL: &[&[&str]] = &[
    &["please"],
    &["pls"],
    &["now"],
    &["for", "me"],
    &["thanks"],
    &["thank", "you"],
    &["venligst"],
    &["tak"],
    &["nu"],
    &["lige"],
    &["for", "mig"],
];

/// Sounds the recogniser writes down anywhere in a sentence.
const FILLER: &[&str] = &[
    "um", "umm", "uh", "uhm", "erm", "ehm", "hmm", "øh", "øhm", "øhh",
];

fn starts(ws: &[Word], phrase: &[&str]) -> bool {
    ws.len() >= phrase.len() && ws.iter().zip(phrase).all(|(w, p)| w.w == *p)
}

fn ends(ws: &[Word], phrase: &[&str]) -> bool {
    ws.len() >= phrase.len()
        && ws[ws.len() - phrase.len()..]
            .iter()
            .zip(phrase)
            .all(|(w, p)| w.w == *p)
}

fn is(ws: &[Word], phrase: &[&str]) -> bool {
    ws.len() == phrase.len() && starts(ws, phrase)
}

fn strip_lead(mut ws: &[Word]) -> &[Word] {
    loop {
        match LEAD.iter().find(|p| starts(ws, p) && ws.len() > p.len()) {
            Some(p) => ws = &ws[p.len()..],
            None => return ws,
        }
    }
}

fn strip_tail(mut ws: &[Word]) -> &[Word] {
    loop {
        match TAIL.iter().find(|p| ends(ws, p) && ws.len() > p.len()) {
            Some(p) => ws = &ws[..ws.len() - p.len()],
            None => return ws,
        }
    }
}

const CLICK: &[&[&str]] = &[
    &["click", "on"],
    &["click"],
    &["klik", "på"],
    &["klik"],
    &["klikke", "på"],
    &["klikker", "på"],
    &["tap", "on"],
    &["tap"],
    &["hit"],
    &["press", "on"],
    &["press"],
    &["push"],
    &["tryk", "på"],
    &["tryk"],
    &["trykke", "på"],
    &["trykker", "på"],
    &["select"],
    &["choose"],
    &["pick"],
    &["vælg"],
];

const OPEN: &[&[&str]] = &[
    &["open", "up"],
    &["open"],
    &["åbn"],
    &["åben"],
    &["åbne"],
    &["go", "to"],
    &["gå", "til"],
    &["gå", "ind", "på"],
    &["vis"],
];

const TYPE: &[&[&str]] = &[
    &["type", "in"],
    &["type"],
    &["write"],
    &["skriv", "ind"],
    &["skriv"],
    &["dictate"],
];

const SWITCH: &[&[&str]] = &[
    &["switch", "to"],
    &["change", "to"],
    &["skift", "til"],
    &["skifte", "til"],
    &["bring", "up"],
];

const STOP: &[&[&str]] = &[
    &["stop"],
    &["stop", "it"],
    &["stop", "that"],
    &["stop", "now"],
    &["stop", "stop"],
    &["stop", "stop", "stop"],
    &["no", "stop"],
    &["stands"],
    &["stands", "nu"],
    &["stop", "det"],
    &["stop", "så"],
    &["nej", "stop"],
    &["hold", "op"],
    &["halt"],
];

const BACK: &[&[&str]] = &[
    &["back"],
    &["go", "back"],
    &["navigate", "back"],
    &["tilbage"],
    &["gå", "tilbage"],
];

const NEXT: &[&[&str]] = &[
    &["next"],
    &["next", "one"],
    &["the", "next", "one"],
    &["næste"],
    &["den", "næste"],
    &["næste", "en"],
];

const PREVIOUS: &[&[&str]] = &[
    &["previous"],
    &["previous", "one"],
    &["the", "previous", "one"],
    &["forrige"],
    &["den", "forrige"],
];

const CLOSE: &[&[&str]] = &[
    &["close"],
    &["close", "this"],
    &["close", "it"],
    &["close", "that"],
    &["close", "window"],
    &["close", "the", "window"],
    &["close", "this", "window"],
    &["close", "the", "dialog"],
    &["close", "this", "dialog"],
    &["close", "the", "pop", "up"],
    &["close", "the", "popup"],
    &["luk"],
    &["luk", "den"],
    &["luk", "det"],
    &["luk", "den", "her"],
    &["luk", "det", "her"],
    &["luk", "vinduet"],
    &["luk", "vinduet", "her"],
    &["luk", "dialogen"],
    &["luk", "den", "så"],
];

/// Words that end a scroll and say nothing of its way.
const SCROLL_SOME: &[&str] = &[
    "a", "bit", "little", "some", "more", "further", "the", "page", "list", "lidt", "mere",
    "videre", "siden", "listen",
];

/// Keys by name: "press Enter" is a key, which can commit, so it is the
/// talker's.
const KEY_WORDS: &[&str] = &[
    "enter",
    "return",
    "escape",
    "esc",
    "tab",
    "space",
    "spacebar",
    "backspace",
    "delete",
    "del",
    "home",
    "end",
    "page",
    "up",
    "down",
    "left",
    "right",
    "ctrl",
    "control",
    "alt",
    "shift",
    "windows",
    "win",
    "f1",
    "f2",
    "f3",
    "f4",
    "f5",
    "f6",
    "f7",
    "f8",
    "f9",
    "f10",
    "f11",
    "f12",
    "mellemrum",
    "slet",
];

/// Words that join two commands: one sentence, two acts, the talker's.
const JOINS: &[&str] = &["and", "then", "og", "derefter", "bagefter"];

/// The longest target, in words. A longer one is a sentence, not a name.
const LONGEST_TARGET: usize = 6;

/// The command `text` says, None when it says none the grammar knows.
pub fn parse(text: &str) -> Option<Command> {
    let all = words_of(text);
    let kept: Vec<Word> = all
        .iter()
        .filter(|w| !FILLER.contains(&w.w.as_str()))
        .cloned()
        .collect();
    let head = strip_lead(&kept);
    let ws = strip_tail(head);
    if ws.is_empty() {
        return None;
    }
    // Typing first: its text is the human's own and is not trimmed of
    // what would be a tail elsewhere ("type thanks").
    if let Some(p) = TYPE
        .iter()
        .find(|p| starts(head, p) && head.len() > p.len())
    {
        // "type hello and press Enter" is two acts, not a text to type.
        if then_more(&head[p.len()..]) {
            return None;
        }
        let from = head[p.len()].at;
        return typed(&text[from..]).map(Command::Type);
    }
    if STOP.iter().any(|p| is(ws, p)) {
        return Some(Command::Stop);
    }
    // Before the verbs: "vis tal" is no element called tal to open.
    if let Some(c) = point::parse(ws) {
        return Some(c);
    }
    if BACK.iter().any(|p| is(ws, p)) {
        return Some(Command::Back);
    }
    if NEXT.iter().any(|p| is(ws, p)) {
        return Some(Command::Next);
    }
    if PREVIOUS.iter().any(|p| is(ws, p)) {
        return Some(Command::Previous);
    }
    if CLOSE.iter().any(|p| is(ws, p)) {
        return Some(Command::Close);
    }
    if let Some(d) = scroll(ws) {
        return Some(Command::Scroll(d));
    }
    if let Some(p) = SWITCH.iter().find(|p| starts(ws, p)) {
        let rest = articles(&ws[p.len()..]);
        if rest.is_empty() || rest.len() > LONGEST_TARGET || joined(rest) {
            return None;
        }
        return Some(Command::SwitchTo(join(rest)));
    }
    if let Some(p) = CLICK.iter().find(|p| starts(ws, p)) {
        let rest = &ws[p.len()..];
        // "press Home" is the key, "click Home" the ribbon's tab.
        let keyish = matches!(
            *p,
            ["press"] | ["hit"] | ["push"] | ["tryk"] | ["tryk", "på"]
        );
        if keyish
            && rest
                .first()
                .is_some_and(|w| KEY_WORDS.contains(&w.w.as_str()))
        {
            return None;
        }
        return target(rest).map(Command::Click);
    }
    if let Some(p) = OPEN.iter().find(|p| starts(ws, p)) {
        return target(&ws[p.len()..]).map(Command::Open);
    }
    None
}

/// The text to type, from what followed the verb: as written, without
/// quotes round it and without the full stop a recogniser ends every
/// sentence with, when it is the only one.
fn typed(rest: &str) -> Option<String> {
    let mut t = rest.trim().trim_start_matches(':').trim();
    for (a, b) in [
        ('"', '"'),
        ('\u{201c}', '\u{201d}'),
        ('\'', '\''),
        ('\u{2018}', '\u{2019}'),
    ] {
        if t.len() >= 2 && t.starts_with(a) && t.ends_with(b) {
            t = t[a.len_utf8()..t.len() - b.len_utf8()].trim();
        }
    }
    if t.ends_with('.') && t.matches('.').count() == 1 && !t.ends_with("..") {
        t = t[..t.len() - 1].trim_end();
    }
    (!t.is_empty()).then(|| t.to_string())
}

fn scroll(ws: &[Word]) -> Option<Dir> {
    let rest = if starts(ws, &["scroll"]) || starts(ws, &["scrol"]) || starts(ws, &["rul"]) {
        &ws[1..]
    } else if is(ws, &["page", "down"]) {
        return Some(Dir::Down);
    } else if is(ws, &["page", "up"]) {
        return Some(Dir::Up);
    } else {
        return None;
    };
    let mut dir = None;
    for w in rest {
        let d = match w.w.as_str() {
            "down" | "ned" | "nedad" => Dir::Down,
            "up" | "op" | "opad" => Dir::Up,
            other if SCROLL_SOME.contains(&other) => continue,
            _ => return None,
        };
        if dir.is_some_and(|x| x != d) {
            return None;
        }
        dir = Some(d);
    }
    dir
}

fn articles(mut ws: &[Word]) -> &[Word] {
    const ARTICLES: &[&str] = &["the", "a", "an", "on", "den", "det", "de", "en", "et", "på"];
    while ws.first().is_some_and(|w| ARTICLES.contains(&w.w.as_str())) {
        ws = &ws[1..];
    }
    ws
}

fn joined(ws: &[Word]) -> bool {
    ws.iter().any(|w| JOINS.contains(&w.w.as_str()))
}

/// Words that start a second act after a join, beside the grammar's own
/// verbs: what a dictated text would not hold as "... and send".
const MORE_ACTS: &[&str] = &[
    "send", "save", "submit", "post", "delete", "close", "scroll", "enter", "stop", "gem", "slet",
    "luk", "rul",
];

/// Whether `ws` holds a join with an act after it ("and press Enter",
/// "og tryk enter"), the joins in a row counting as one.
fn then_more(ws: &[Word]) -> bool {
    let verb = |w: &str| {
        [CLICK, OPEN, TYPE, SWITCH]
            .iter()
            .flat_map(|list| list.iter())
            .any(|p| p[0] == w)
            || MORE_ACTS.contains(&w)
    };
    ws.iter().enumerate().any(|(i, w)| {
        JOINS.contains(&w.w.as_str())
            && ws[i + 1..]
                .iter()
                .find(|n| !JOINS.contains(&n.w.as_str()))
                .is_some_and(|n| verb(&n.w))
    })
}

fn join(ws: &[Word]) -> String {
    ws.iter()
        .map(|w| w.w.as_str())
        .collect::<Vec<_>>()
        .join(" ")
}

fn role_word(w: &str) -> Option<RoleHint> {
    Some(match w {
        "button" | "knap" | "knappen" | "icon" | "ikon" | "ikonet" => RoleHint::Button,
        "tab" | "fane" | "fanen" | "fanebladet" => RoleHint::Tab,
        "link" | "linket" | "linken" => RoleHint::Link,
        "menu" | "menuen" | "menupunkt" | "menupunktet" => RoleHint::Menu,
        "folder" | "mappe" | "mappen" => RoleHint::Folder,
        "checkbox" | "afkrydsningsfelt" | "afkrydsningsfeltet" => RoleHint::Check,
        "field" | "box" | "feltet" | "felt" => RoleHint::Field,
        _ => return None,
    })
}

fn target(ws: &[Word]) -> Option<Target> {
    let ws = articles(ws);
    if ws.is_empty() || ws.len() > LONGEST_TARGET || joined(ws) {
        return None;
    }
    let whole = join(ws);
    let role = ws.last().and_then(|w| role_word(&w.w));
    if let (Some(r), true) = (role, ws.len() > 1) {
        let name = articles(&ws[..ws.len() - 1]);
        return Some(Target {
            names: vec![join(name)],
            whole: Some(whole),
            role: Some(r),
        });
    }
    if role.is_some() {
        // A role alone ("click the button") names nothing.
        return None;
    }
    let names = match whole.as_str() {
        "next" | "næste" => vec!["next".into(), "næste".into()],
        "previous" | "forrige" => vec!["previous".into(), "forrige".into()],
        "back" | "tilbage" => vec!["back".into(), "tilbage".into()],
        _ => vec![whole],
    };
    Some(Target {
        names,
        whole: None,
        role: None,
    })
}

/// A named element of the window in front, as the kept window model or a
/// direct read gives it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Element {
    pub name: String,
    /// The UI Automation control type's name, as takeover calls it
    /// ("Button", "ListItem").
    pub role: String,
    /// The ref the engine aims by, when the model has one.
    pub ref_id: Option<String>,
    pub enabled: bool,
    pub on_screen: bool,
}

/// A top level window, for a switch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Win {
    pub title: String,
    /// The program's file name, like `OUTLOOK.EXE`.
    pub exe: String,
}

/// What a reflex does, once decided.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Act {
    /// The element at this index of those given.
    Click {
        element: usize,
        double: bool,
    },
    Scroll(Dir),
    Type(String),
    /// Keys in takeover's notation, like `alt+left`.
    Keys(&'static str),
    /// The window at this index of those given.
    Switch(usize),
    Stop,
    /// A frame round the element at this index, and nothing done to it.
    Point {
        element: usize,
    },
    /// The numbers put up, or taken down.
    Numbers(bool),
}

/// Why a command is left to the talker.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refused {
    /// Nothing answers to the name.
    NoTarget,
    /// More than one does: how many.
    Ambiguous(usize),
    /// The one that answers can not be used now.
    Disabled,
    /// The words or the target name something that commits.
    Risky(String),
    /// Opening it would run a program.
    Runs,
}

impl Refused {
    /// Why, in a few words, for the trace.
    pub fn why(&self) -> String {
        match self {
            Refused::NoTarget => "no target".into(),
            Refused::Ambiguous(n) => format!("{n} targets"),
            Refused::Disabled => "disabled".into(),
            Refused::Risky(w) => format!("risky: {w}"),
            Refused::Runs => "runs a program".into(),
        }
    }
}

/// Words that commit something, as whole words. The plan's own list
/// (send, pay, buy, submit, post, publish, delete, save, apply) in both
/// languages, and what does the same in another word: a reflex has no
/// question to ask, so the doubtful are left out too.
const RISKY_WORDS: &[&str] = &[
    "send",
    "pay",
    "buy",
    "submit",
    "post",
    "publish",
    "delete",
    "save",
    "apply",
    "order",
    "purchase",
    "checkout",
    "confirm",
    "accept",
    "decline",
    "approve",
    "reject",
    "sign",
    "transfer",
    "remove",
    "discard",
    "erase",
    "empty",
    "reset",
    "restore",
    "format",
    "install",
    "uninstall",
    "run",
    "execute",
    "print",
    "share",
    "invite",
    "call",
    "ok",
    "yes",
    "finish",
    "stop",
    "overwrite",
    "replace",
    "upload",
    "commit",
    "push",
    "merge",
    "deploy",
    "book",
    "betal",
    "køb",
    "indsend",
    "udgiv",
    "slet",
    "gem",
    "anvend",
    "bestil",
    "bekræft",
    "accepter",
    "acceptér",
    "afvis",
    "godkend",
    "underskriv",
    "overfør",
    "fjern",
    "kassér",
    "tøm",
    "nulstil",
    "gendan",
    "installer",
    "afinstaller",
    "kør",
    "udskriv",
    "del",
    "inviter",
    "ring",
    "ja",
    "afslut",
    "udfør",
    "overskriv",
    "erstat",
    "upload",
    "book",
    // What gives a permission or goes on through a flow: a site's camera,
    // the firewall, the step before paying.
    "allow",
    "grant",
    "trust",
    "unlock",
    "authorize",
    "authorise",
    "enable",
    "disable",
    "continue",
    "proceed",
    "tillad",
    "giv",
    "lås",
    "aktiver",
    "aktivér",
    "deaktiver",
    "fortsæt",
];

/// Phrases that commit, as whole words in a row.
const RISKY_PHRASES: &[&[&str]] = &[
    &["slå", "op"],
    &["sign", "in"],
    &["log", "in"],
    &["sign", "out"],
    &["turn", "on"],
    &["turn", "off"],
    &["slå", "til"],
    &["slå", "fra"],
];

/// Program files that run when opened.
const RUNS: &[&str] = &[
    ".exe",
    ".bat",
    ".cmd",
    ".ps1",
    ".vbs",
    ".msi",
    ".lnk",
    ".scr",
    ".hta",
    ".com",
    ".js",
    ".jse",
    ".wsf",
    ".jar",
    ".reg",
    ".appref-ms",
];

/// The words of a name, split also where a capital follows a small
/// letter, as in an automation id like `btnSend`.
fn split_words(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut word = String::new();
    let mut small = false;
    for c in text.chars().filter(|c| *c != '&' && *c != '\'') {
        if (!c.is_alphanumeric() || (c.is_uppercase() && small)) && !word.is_empty() {
            out.push(std::mem::take(&mut word));
        }
        if c.is_alphanumeric() {
            word.extend(c.to_lowercase());
        }
        small = c.is_lowercase();
    }
    if !word.is_empty() {
        out.push(word);
    }
    out
}

/// The risky word `text` holds, None when it holds none. The Hireling's
/// wider judgement (step 2) is asked first; this list adds to it, never
/// takes from it.
pub fn risky(text: &str) -> Option<String> {
    let ws = split_words(text);
    if let Some(w) = ws.iter().find(|w| RISKY_WORDS.contains(&w.as_str())) {
        return Some(w.clone());
    }
    RISKY_PHRASES.iter().find_map(|p| {
        ws.windows(p.len())
            .any(|win| win.iter().zip(p.iter()).all(|(a, b)| a == b))
            .then(|| p.join(" "))
    })
}

const CLICKABLE: &[&str] = &[
    "Button",
    "SplitButton",
    "MenuItem",
    "Hyperlink",
    "TabItem",
    "ListItem",
    "TreeItem",
    "DataItem",
    "CheckBox",
    "RadioButton",
    "HeaderItem",
    "ComboBox",
    "Edit",
];

const OPENABLE: &[&str] = &[
    "Button",
    "SplitButton",
    "MenuItem",
    "Hyperlink",
    "TabItem",
    "ListItem",
    "TreeItem",
    "DataItem",
];

/// Roles an item is opened by a double click in: a click only selects it.
const OPENED_TWICE: &[&str] = &["ListItem", "DataItem"];

fn fits(role: &str, hint: RoleHint) -> bool {
    match hint {
        RoleHint::Button => matches!(role, "Button" | "SplitButton"),
        RoleHint::Tab => role == "TabItem",
        RoleHint::Link => role == "Hyperlink",
        RoleHint::Menu => matches!(role, "MenuItem" | "Menu"),
        RoleHint::Folder => matches!(role, "TreeItem" | "ListItem"),
        RoleHint::Check => matches!(role, "CheckBox" | "RadioButton"),
        RoleHint::Field => matches!(role, "Edit" | "ComboBox"),
    }
}

/// Roles "show me X" goes to, where any other is pointed at: showing a
/// folder, a tab or a link means opening it, showing a button never means
/// pressing it.
const PLACES: &[&str] = &["TabItem", "ListItem", "TreeItem", "DataItem", "Hyperlink"];

/// The one element `t` names among `els`, by the rules at the top.
pub fn find(t: &Target, els: &[Element], roles: &[&str]) -> Result<usize, Refused> {
    find_where(t, els, &|e| roles.contains(&e.role.as_str()), false)
}

/// The one element on screen `t` names, of any role, to frame it. One step
/// looser than [`find`], and only when its steps found nothing: a name
/// that holds the words said in a row, so "export" finds "Export to PDF".
/// A frame round the wrong control costs a glance; a click on it would
/// cost more, which is why only pointing takes a part of a name.
pub fn find_shown(t: &Target, els: &[Element]) -> Result<usize, Refused> {
    find_where(t, els, &|e| e.on_screen, true)
}

fn find_where(
    t: &Target,
    els: &[Element],
    able: &dyn Fn(&Element) -> bool,
    part: bool,
) -> Result<usize, Refused> {
    // With a ref the engine aims at this very element, so one on screen
    // is enough; by name it takes the first of that name.
    let counts = |e: &Element| able(e) && (e.on_screen || e.ref_id.is_none());
    type Tier<'a> = &'a dyn Fn(&Element, &str) -> bool;
    let whole: [Tier; 2] = [&|e, n| norm(&e.name) == n, &|e, n| {
        loose(&e.name).is_some_and(|l| l == n)
    }];
    let holds: Tier = &|e, n| format!(" {} ", norm(&e.name)).contains(&format!(" {n} "));
    let tiers: Vec<Tier> = match part {
        true => vec![whole[0], whole[1], holds],
        false => whole.to_vec(),
    };
    let wanted: Vec<(&str, Option<RoleHint>)> = t
        .whole
        .iter()
        .map(|w| (w.as_str(), None))
        .chain(t.names.iter().map(|n| (n.as_str(), t.role)))
        .collect();
    for (name, hint) in wanted {
        if name.is_empty() {
            continue;
        }
        for tier in &tiers {
            let hits: Vec<usize> = (0..els.len())
                .filter(|&i| counts(&els[i]) && tier(&els[i], name))
                .collect();
            if hits.is_empty() {
                continue;
            }
            if let [i] = hits.as_slice() {
                return Ok(*i);
            }
            // A role the human said may leave one of several.
            let fitting: Vec<usize> = hint.map_or(Vec::new(), |h| {
                hits.iter()
                    .copied()
                    .filter(|&i| fits(&els[i].role, h))
                    .collect()
            });
            return match fitting.as_slice() {
                [i] => Ok(*i),
                _ => Err(Refused::Ambiguous(hits.len())),
            };
        }
    }
    Err(Refused::NoTarget)
}

/// Program names said for a program whose file is called otherwise.
const PROGRAMS: &[(&str, &str)] = &[
    ("word", "winword"),
    ("edge", "msedge"),
    ("teams", "ms-teams"),
    ("explorer", "explorer"),
    ("file explorer", "explorer"),
    ("stifinder", "explorer"),
    ("stifinderen", "explorer"),
    ("powerpoint", "powerpnt"),
    ("notesblok", "notepad"),
    ("lommeregner", "calculatorapp"),
    ("calculator", "calculatorapp"),
];

/// The one window `name` names: by its program's file name (or a name
/// said for it), else by its title holding the words in a row.
pub fn find_window(name: &str, wins: &[Win]) -> Result<usize, Refused> {
    let name = norm(name);
    if name.is_empty() {
        return Err(Refused::NoTarget);
    }
    let file = PROGRAMS
        .iter()
        .find(|(said, _)| *said == name)
        .map_or(name.as_str(), |(_, f)| f);
    let stem = |w: &Win| {
        let e = w.exe.to_lowercase();
        e.strip_suffix(".exe").map(str::to_string).unwrap_or(e)
    };
    let by_exe: Vec<usize> = (0..wins.len())
        .filter(|&i| stem(&wins[i]) == file)
        .collect();
    let hits = if by_exe.is_empty() {
        let padded = format!(" {name} ");
        (0..wins.len())
            .filter(|&i| format!(" {} ", norm(&wins[i].title)).contains(&padded))
            .collect()
    } else {
        by_exe
    };
    match hits.as_slice() {
        [] => Err(Refused::NoTarget),
        [i] => Ok(*i),
        many => Err(Refused::Ambiguous(many.len())),
    }
}

/// The window in front, as far as a reflex needs it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Front {
    pub title: String,
    /// Its named elements.
    pub elements: Vec<Element>,
    /// What has the keyboard, by role and name, empty when not known.
    pub focus_role: String,
    pub focus_name: String,
}

/// The commit word `text` holds by either list: the Hireling's wider
/// judgement first, then this module's stricter one.
fn judge(text: &str) -> Option<String> {
    risk::commit_word(text)
        .map(str::to_string)
        .or_else(|| risky(text))
}

/// The act `cmd` comes to in the window `front`, with `wins` the top level
/// windows for a switch, or why it is left to the talker.
///
/// Every risk is judged here before anything is sent, by the Hireling's
/// wider judgement (`hireling_risk`) and [`risky`] together, since a
/// reflex has no question to ask. The engine judges again as it acts.
pub fn decide(cmd: &Command, front: &Front, wins: &[Win]) -> Result<Act, Refused> {
    decide_with(cmd, front, wins, false)
}

/// [`decide`], with `risky_goes` letting a risky target through: the
/// human's `hireling_ask` setting does not ask before it (decided
/// 2026-12-15), and the app judges the call by that setting as it judges
/// the talker's. The one match, an enabled target and never a program run
/// by opening it hold either way.
pub fn decide_with(
    cmd: &Command,
    front: &Front,
    wins: &[Win],
    risky_goes: bool,
) -> Result<Act, Refused> {
    let els = &front.elements;
    let judged = |text: &str| judge(text).filter(|_| !risky_goes);
    let pick = |t: &Target, roles: &[&str]| -> Result<usize, Refused> {
        for said in t.names.iter().chain(t.whole.iter()) {
            if let Some(w) = judged(said) {
                return Err(Refused::Risky(w));
            }
        }
        let i = find(t, els, roles)?;
        let e = &els[i];
        if let Some(w) = judged(&e.name) {
            return Err(Refused::Risky(w));
        }
        if !risky_goes && risk::is_risky_click(&e.name, &e.role, "") {
            return Err(Refused::Risky(format!("a click on {:?}", e.name)));
        }
        if !e.enabled {
            return Err(Refused::Disabled);
        }
        Ok(i)
    };
    let keys = |k: &'static str| -> Result<Act, Refused> {
        let chord = parse_key(k).map_err(Refused::Risky)?;
        let risky = risk::is_risky_key(&chord, &front.focus_role, &front.focus_name, &front.title)
            || risk::unsaved(&front.title);
        if risky && !risky_goes {
            return Err(Refused::Risky(format!("{k} in {:?}", front.title)));
        }
        Ok(Act::Keys(k))
    };
    let click = |i: usize| Act::Click {
        element: i,
        double: false,
    };
    let named = |a: &str, b: &str| Target {
        names: vec![a.into(), b.into()],
        whole: None,
        role: None,
    };
    let open = |t: &Target| -> Result<Act, Refused> {
        let i = pick(t, OPENABLE)?;
        let low = els[i].name.trim().to_lowercase();
        if RUNS.iter().any(|r| low.ends_with(r)) {
            return Err(Refused::Runs);
        }
        Ok(Act::Click {
            element: i,
            double: OPENED_TWICE.contains(&els[i].role.as_str()),
        })
    };
    match cmd {
        Command::Click(t) => pick(t, CLICKABLE).map(click),
        Command::Open(t) => open(t),
        // Nothing is done to what is pointed at, so neither its name nor
        // whether it is enabled is judged.
        Command::Point(t) => find_shown(t, els).map(|i| Act::Point { element: i }),
        Command::Show(t) => {
            let i = find_shown(t, els)?;
            match PLACES.contains(&els[i].role.as_str()) {
                true => open(t),
                false => Ok(Act::Point { element: i }),
            }
        }
        Command::Numbers(on) => Ok(Act::Numbers(*on)),
        Command::Next => pick(&named("next", "næste"), CLICKABLE).map(click),
        Command::Previous => pick(&named("previous", "forrige"), CLICKABLE).map(click),
        Command::Scroll(d) => Ok(Act::Scroll(*d)),
        Command::Type(text) => {
            let at = risk::Around {
                control: &front.focus_role,
                name: &front.focus_name,
                title: &front.title,
                ..risk::Around::default()
            };
            let deed = risk::Deed::Type {
                text,
                submit: false,
            };
            match risk::risk(deed, &at).filter(|_| !risky_goes) {
                Some(why) => Err(Refused::Risky(why)),
                None => Ok(Act::Type(text.clone())),
            }
        }
        Command::Back => keys("alt+left"),
        // Alt+F4 closes the whole window and always asks (step 2); Ctrl+W
        // closes the tab or document in front, and asks only unsaved.
        Command::Close => keys("ctrl+w"),
        Command::SwitchTo(name) => find_window(name, wins).map(Act::Switch),
        Command::Stop => Ok(Act::Stop),
    }
}

/// The line the talker is told in its next turn, so its picture of the
/// screen stays right: "done by reflex: clicked Reply in Outlook".
pub fn told(act: &Act, els: &[Element], wins: &[Win], program: &str) -> String {
    let what = match act {
        Act::Click { element, double } => {
            let name = els.get(*element).map_or("", |e| e.name.as_str());
            let verb = if *double { "opened" } else { "clicked" };
            format!("{verb} {}", name.trim())
        }
        Act::Scroll(Dir::Down) => "scrolled down".into(),
        Act::Scroll(Dir::Up) => "scrolled up".into(),
        Act::Type(t) => format!("typed {t:?} into the focused field"),
        Act::Keys("alt+left") => "went back (Alt+Left)".into(),
        Act::Keys("ctrl+w") => "closed the tab or document in front (Ctrl+W)".into(),
        Act::Keys(k) => format!("pressed {k}"),
        Act::Switch(i) => {
            let w = wins.get(*i);
            return format!(
                "done by reflex: switched to {}",
                w.map_or(String::new(), |w| format!("{:?} ({})", w.title, w.exe))
            );
        }
        Act::Stop => return "done by reflex: stopped".into(),
        Act::Point { element } => {
            let name = els.get(*element).map_or("", |e| e.name.as_str());
            format!(
                "framed {} on screen to show where it is, without clicking it",
                name.trim()
            )
        }
        Act::Numbers(true) => "numbered the controls on screen, so the human can say a number \
                               to click one"
            .into(),
        Act::Numbers(false) => "took the numbers off the screen".into(),
    };
    if program.is_empty() {
        format!("done by reflex: {what}")
    } else {
        format!("done by reflex: {what} in {program}")
    }
}

pub mod early;
pub mod everyday;
pub mod point;

#[cfg(test)]
#[path = "reflex_tests.rs"]
mod tests;
