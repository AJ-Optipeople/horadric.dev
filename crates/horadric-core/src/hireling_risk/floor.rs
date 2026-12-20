//! The floor: the four effects the Hireling asks about when the human
//! did not command them (decided 2026-12-20). The human's command stays
//! the approval, so what they said goes at once. What they did not say
//! is the gap this closes: text on the screen, a misheard word or the
//! model's own idea must not send, delete, pay or run something unasked.
//!
//! What to call:
//!
//! - [`effect_of`]`(&asked)`: which of the four an action has, from local
//!   facts alone (the control, its name, the key, the text, the program).
//! - [`verdict`]`(ask, &heard, &call, &mut waivers)`: whether the action
//!   goes or is asked, for every value of the `hireling_ask` setting.
//! - [`allowance`]`(sentence, effect, &asked)`: how many actions of an
//!   effect a sentence commands. A clause that says not to, or asks,
//!   commands none. [`Waivers`] counts them off, so one "send it" covers
//!   one send, and `give_back` returns one when the action failed.
//! - [`wording`]`(effect, &asked, program)`: the question, built only
//!   from local facts, never from the model's own description.
//!
//! Everything else that is risky (save, close, Enter in an ordinary form,
//! a bare point, a button with no name) is not on the floor and is never
//! asked under [`Ask::Floor`].

use serde::{Deserialize, Serialize};

use super::{
    clauses, commanded, holds_any, named, words, Ask, Asked, FIELDS, LEAD_HARMLESS_NEXT, LISTS,
    MESSAGE_FIELD_WORDS, PRESSABLE,
};
use crate::takeover_programs::Kind;

/// What an action does that can not be taken back and reaches past the
/// screen: money, something gone, a person, a command.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Effect {
    Pay,
    Delete,
    /// To a person: send, post, publish, share, or Enter in a message
    /// field.
    Send,
    /// Enter in a terminal or the Run box, a Run button, starting a
    /// script.
    Run,
}

impl Effect {
    /// In the order they are judged: the costliest first, so "Confirm and
    /// pay" is a payment.
    pub const ALL: [Effect; 4] = [Effect::Pay, Effect::Delete, Effect::Send, Effect::Run];

    /// As the model declares it and the wire carries it.
    pub fn word(self) -> &'static str {
        match self {
            Effect::Pay => "pay",
            Effect::Delete => "delete",
            Effect::Send => "send",
            Effect::Run => "run",
        }
    }

    /// The effect a declared word names. "none" and anything unknown are
    /// none: a declaration only ever adds a question.
    pub fn parse(word: &str) -> Option<Effect> {
        let word = word.trim().to_lowercase();
        Effect::ALL.into_iter().find(|e| e.word() == word)
    }

    /// The question's title.
    pub fn title(self) -> &'static str {
        match self {
            Effect::Pay => "Pay for this?",
            Effect::Delete => "Delete this?",
            Effect::Send => "Send this?",
            Effect::Run => "Run this?",
        }
    }

    fn at(self) -> usize {
        Effect::ALL.iter().position(|e| *e == self).unwrap_or(0)
    }

    /// Words that give a button's name the effect wherever they stand.
    /// Each bent Danish form is listed, as in `COMMIT_WORDS`.
    fn label_words(self) -> &'static [&'static str] {
        match self {
            Effect::Pay => &[
                "pay",
                "buy",
                "purchase",
                "checkout",
                "check out",
                "place order",
                "place your order",
                "place the order",
                "submit order",
                "order now",
                "complete order",
                "donate",
                "place bid",
                "place bet",
                // Free or not is not told by the button, and it renews.
                "subscribe",
                "abonner",
                "betal",
                "betaler",
                "køb",
                "købe",
                "bestil",
                "bestille",
                "gennemfør betaling",
                "gennemfør ordre",
                "afgiv ordre",
                "afgiv bestilling",
                "afgiv bud",
                "doner",
            ],
            Effect::Delete => &[
                "delete",
                "erase",
                "discard",
                "uninstall",
                "move to trash",
                "move to bin",
                "slet",
                "slette",
                "sletter",
                "kassér",
                "afinstaller",
                "flyt til papirkurv",
            ],
            // Not "Reply" or "Forward", which open a draft, nor "Submit",
            // which sends an ordinary form. "Share now" ends a share where
            // a bare "Share" only opens it.
            Effect::Send => &[
                "send",
                "share now",
                "del nu",
                "publish",
                "repost",
                "tweet",
                "invite",
                "afsend",
                "udgiv",
                "udgive",
                "publicer",
                "publicere",
                "offentliggør",
                "offentliggøre",
                "inviter",
                "invitere",
            ],
            Effect::Run => &[],
        }
    }

    /// Words that give the effect only as the first word of a name, where
    /// a button's verb stands: "Post", "Remove account", "Run query".
    fn label_leads(self) -> &'static [&'static str] {
        match self {
            Effect::Pay => &[
                "renew",
                "upgrade",
                "rent",
                "transfer",
                "forny",
                "opgrader",
                "lej",
                "overfør",
                "overføre",
            ],
            Effect::Delete => &["empty", "remove", "wipe", "tøm", "fjern"],
            Effect::Send => &["post", "share", "comment", "del", "kommenter"],
            Effect::Run => &["run", "execute", "kør", "udfør", "afvikl"],
        }
    }

    /// What a dialog's text says beside the label words, where the verb
    /// stands mid sentence: "Do you want to remove these items?".
    fn text_words(self) -> &'static [&'static str] {
        match self {
            Effect::Pay => &["payment", "betaling", "overførsel"],
            Effect::Delete => &["remove", "empty", "fjerne", "tømme"],
            Effect::Send => &[],
            Effect::Run => &["want to run", "vil du køre"],
        }
    }

    /// What a human says for it, anywhere in a clause. "Check out" is
    /// not among them: it is read by what follows it, see `checks_out`.
    fn said_words(self) -> &'static [&'static str] {
        match self {
            Effect::Pay => &[
                "pay",
                "buy",
                "purchase",
                "checkout",
                "donate",
                "renew",
                "upgrade",
                "rent",
                "subscribe",
                "transfer",
                "overfør",
                "overføre",
                "betal",
                "betale",
                "køb",
                "købe",
                "bestil",
                "bestille",
                "doner",
                "donere",
                "forny",
                "opgrader",
                "lej",
                "leje",
                "abonner",
            ],
            Effect::Delete => &[
                "delete",
                "remove",
                "erase",
                "discard",
                "trash",
                "uninstall",
                "wipe",
                "get rid of",
                "throw away",
                "slet",
                "slette",
                "fjern",
                "fjerne",
                "kassér",
                "smid",
                "afinstaller",
            ],
            Effect::Send => &[
                "send",
                "sende",
                "publish",
                "repost",
                "tweet",
                "invite",
                "reply",
                "respond",
                "forward",
                "afsend",
                "videresend",
                "udgiv",
                "publicer",
                "offentliggør",
                "svar",
                "svare",
                "besvar",
                "inviter",
                "message to",
                "besked til",
            ],
            Effect::Run => &[
                "run",
                "execute",
                "launch",
                "install",
                "build",
                "compile",
                "restart",
                "kør",
                "køre",
                "udfør",
                "afvikl",
                "installer",
                "byg",
                "genstart",
            ],
        }
    }

    /// What a human says for it only where a command puts its verb, at
    /// the start of a clause: "order the shoes", not "in that order".
    fn said_leads(self) -> &'static [&'static str] {
        match self {
            Effect::Pay => &["order", "book"],
            Effect::Delete => &["empty", "clear", "tøm", "ryd"],
            Effect::Send => &[
                "post",
                "share",
                "comment",
                "answer",
                "tell",
                "say",
                "ask",
                "message",
                "text",
                "mail",
                "email",
                "ping",
                "write to",
                "write back",
                "del",
                "kommenter",
                "skriv til",
                "skriv tilbage",
                "sig",
                "spørg",
                "fortæl",
            ],
            Effect::Run => &["start"],
        }
    }
}

/// The most words a name may hold and still be read as a button's label.
/// A headline or a mail's subject in a link is longer, and "Send me the
/// report by Friday" in an inbox is not a Send button.
const LABEL_MOST: usize = 5;

/// Control types whose name says what a click on them does. A list item
/// is left out on purpose: its name is its content (a mail's subject, a
/// file's name), and clicking it only selects or opens it.
const LABELLED: &[&str] = &[
    "Button",
    "SplitButton",
    "Hyperlink",
    "MenuItem",
    "Image",
    "Custom",
    "Text",
];

/// Words that name a mail's body. Its name often holds "message" too, yet
/// Enter there is a new line: without this, writing a mail of two lines
/// would count as a send.
const BODY_WORDS: &[&str] = &["body", "brødtekst", "content", "indhold"];

/// Programs that run each line Enter ends, by exe name.
const TERMINALS: &[&str] = &[
    "cmd",
    "powershell",
    "powershell_ise",
    "pwsh",
    "windowsterminal",
    "wt",
    "conhost",
    "openconsole",
    "wsl",
    "bash",
    "ubuntu",
    "debian",
    "alacritty",
    "wezterm",
    "wezterm-gui",
    "mintty",
    "putty",
    "kitty",
    "hyper",
    "tabby",
    "conemu",
    "conemu64",
    "cmder",
    "git-bash",
    "nu",
];

/// Words that name a terminal inside another program, as an editor's
/// terminal pane has no exe of its own.
const TERMINAL_WORDS: &[&str] = &["terminal", "console", "konsol"];

/// The Run box's title, as `takeover::run_box` knows it.
const RUN_TITLES: &[&str] = &["run", "kør", "ausführen"];

/// The endings of files that run as a script or install when started.
const SCRIPT_ENDINGS: &[&str] = &[
    ".bat", ".cmd", ".ps1", ".vbs", ".vbe", ".js", ".jse", ".wsf", ".hta", ".py", ".sh", ".msi",
    ".reg", ".scr",
];

/// How a dialog's button is named when it backs out: pressing it does not
/// do what the dialog asks about.
const BACKS_OUT: &[&str] = &[
    "cancel", "no", "close", "back", "don", "dont", "keep", "not", "annuller", "nej", "luk",
    "tilbage", "fortryd", "behold",
];

/// Whether `ws` starts with one of `leads` as a verb: not "Sign in", and
/// not the Danish "Del 2", part two.
fn leads_with(ws: &[String], leads: &[&str]) -> bool {
    leads.iter().any(|lead| {
        let p = words(lead, false);
        ws.starts_with(&p)
            && ws.get(p.len()).is_none_or(|next| {
                !LEAD_HARMLESS_NEXT.contains(&next.as_str())
                    && !next.chars().all(|c| c.is_ascii_digit())
            })
    })
}

/// Leads of a name that only send from a real button: as a link or a tab,
/// "Comment" opens the comments.
const COMMENT_LEADS: &[&str] = &["comment", "kommenter"];

/// Leads of a name that send only inside a dialog: a "Share" button on a
/// page opens the dialog where the sharing is done.
const SHARE_LEADS: &[&str] = &["share", "del"];

/// What follows "Transfer" where no money moves.
const TRANSFER_NOT_MONEY: &[&str] = &[
    "file",
    "files",
    "call",
    "data",
    "ownership",
    "fil",
    "filer",
    "opkald",
];

/// Leads of a name that confirm whatever the window is about, so the
/// effect is read off the window: "Confirm" in a checkout pays.
const CONFIRM_LEADS: &[&str] = &[
    "confirm",
    "approve",
    "bekræft",
    "bekræfte",
    "godkend",
    "godkende",
];

/// What a window or a name says when a confirmation in it moves money.
const PAY_CONTEXT: &[&str] = &[
    "payment",
    "pay",
    "checkout",
    "purchase",
    "order",
    "transfer",
    "amount",
    "betaling",
    "betal",
    "overførsel",
    "overfør",
    "køb",
    "ordre",
    "bestilling",
    "beløb",
];

/// Leads of a name that answer an invitation, which tells its sender.
const ANSWER_LEADS: &[&str] = &["accept", "accepter", "decline", "tentative", "afvis"];

/// What a window or a name says when such an answer is to a meeting.
const MEETING_CONTEXT: &[&str] = &[
    "meeting",
    "invitation",
    "invite",
    "appointment",
    "event",
    "møde",
    "mødet",
    "mødeindkaldelse",
    "indkaldelse",
    "invitationen",
    "aftale",
    "begivenhed",
];

/// Mail programs by exe name, where "Accept" stands on an invitation and
/// the window's title is only the folder's.
const MAIL_PROGRAMS: &[&str] = &["outlook", "olk", "hxoutlook", "thunderbird"];

/// The program's exe name, lower case and without its ending.
fn exe(a: &Asked) -> String {
    let file = a.program.rsplit(['\\', '/']).next().unwrap_or_default();
    let exe = file.trim().to_lowercase();
    exe.strip_suffix(".exe").unwrap_or(&exe).to_string()
}

/// The effect a name that only confirms or answers takes from what is
/// around it: its own other words, the window's title, a dialog's text.
/// Bare, with nothing around it saying so, it has none, or every
/// "Confirm" and "Accept" would ask.
fn context_effect(a: &Asked, ws: &[String]) -> Option<Effect> {
    let around: Vec<Vec<String>> = std::iter::once(a.window)
        .chain(a.texts.iter().map(String::as_str))
        .map(|t| words(t, false))
        .collect();
    let says = |list: &[&str]| holds_any(ws, list) || around.iter().any(|t| holds_any(t, list));
    if leads_with(ws, ANSWER_LEADS) {
        let mail = MAIL_PROGRAMS.contains(&exe(a).as_str());
        return (mail || says(MEETING_CONTEXT)).then_some(Effect::Send);
    }
    if !leads_with(ws, CONFIRM_LEADS) {
        return None;
    }
    if says(PAY_CONTEXT) {
        return Some(Effect::Pay);
    }
    let said: Vec<Effect> = std::iter::once(a.window)
        .chain(a.texts.iter().map(String::as_str))
        .filter_map(text_effect)
        .collect();
    Effect::ALL.into_iter().find(|e| said.contains(e))
}

/// The effect the name of the element says a press on it has.
fn label_effect(a: &Asked) -> Option<Effect> {
    let ws = words(a.name, false);
    if ws.is_empty() || ws.len() > LABEL_MOST {
        return None;
    }
    let button = matches!(a.control, "Button" | "SplitButton");
    let in_dialog = !a.texts.is_empty();
    let leads = |e: Effect| match e {
        Effect::Send => {
            let opens = leads_with(&ws, COMMENT_LEADS) || leads_with(&ws, SHARE_LEADS);
            let sends = button && (in_dialog || !leads_with(&ws, SHARE_LEADS));
            leads_with(&ws, e.label_leads()) && (!opens || sends)
        }
        Effect::Pay => {
            let moved = ws.get(1).is_none_or(|w| !one_of(w, TRANSFER_NOT_MONEY));
            leads_with(&ws, e.label_leads()) && moved
        }
        _ => leads_with(&ws, e.label_leads()),
    };
    Effect::ALL
        .into_iter()
        .find(|e| holds_any(&ws, e.label_words()) || leads(*e))
        .or_else(|| context_effect(a, &ws))
}

/// Whether `word`, folded as [`words`] folds, is one of `list`.
fn one_of(word: &str, list: &[&str]) -> bool {
    list.iter().any(|l| words(l, false).join(" ") == word)
}

/// The effect a line of a dialog's text asks about.
fn text_effect(text: &str) -> Option<Effect> {
    let ws = words(text, false);
    Effect::ALL.into_iter().find(|e| {
        holds_any(&ws, e.label_words())
            || holds_any(&ws, e.text_words())
            || leads_with(&ws, e.label_leads())
    })
}

/// A key as the agent named it: its last part, and whether Control, Alt
/// and Shift are held.
fn key_parts(key: &str) -> (String, bool, bool, bool) {
    let low = key.trim().to_lowercase();
    let parts: Vec<&str> = low.split('+').map(str::trim).collect();
    let Some((base, mods)) = parts.split_last() else {
        return (String::new(), false, false, false);
    };
    let held = |m: &[&str]| mods.iter().any(|x| m.contains(x));
    (
        base.to_string(),
        held(&["ctrl", "control"]),
        held(&["alt"]),
        held(&["shift"]),
    )
}

fn is_enter(base: &str) -> bool {
    matches!(base, "enter" | "return")
}

/// Whether the keyboard is in a terminal: the program is one, or the
/// focused element is named as one.
fn terminal(a: &Asked) -> bool {
    TERMINALS.contains(&exe(a).as_str()) || holds_any(&words(a.name, false), TERMINAL_WORDS)
}

fn run_box(a: &Asked) -> bool {
    let title = words(a.window, false);
    !title.is_empty() && RUN_TITLES.iter().any(|t| words(t, false) == title)
}

/// Whether Enter in the focused field sends a message: a chat's or a
/// comment's box, and not a mail's body.
fn chat_field(a: &Asked) -> bool {
    let ws = words(a.name, false);
    holds_any(&ws, MESSAGE_FIELD_WORDS) && !holds_any(&ws, BODY_WORDS)
}

/// What Enter does where the keyboard is, when that is on the floor.
fn enter_effect(a: &Asked) -> Option<Effect> {
    if terminal(a) || run_box(a) {
        return Some(Effect::Run);
    }
    chat_field(a).then_some(Effect::Send)
}

/// Whether the action ends in Enter, pressed or typed.
fn enter_borne(a: &Asked) -> bool {
    match a.kind {
        Some(Kind::Type) => a.submit || a.typed.contains(['\n', '\r']),
        Some(Kind::Press) => is_enter(&key_parts(a.key).0),
        _ => false,
    }
}

fn key_effect(a: &Asked) -> Option<Effect> {
    let (base, ctrl, alt, shift) = key_parts(a.key);
    let field = FIELDS.contains(&a.control);
    match base.as_str() {
        b if is_enter(b) && alt => None,
        // Sends a mail or a message from a document too.
        b if is_enter(b) && ctrl => Some(match terminal(a) {
            true => Effect::Run,
            false => Effect::Send,
        }),
        // Shift+Enter in a chat is a new line; in a terminal it still runs.
        // Where the keyboard is asked first: a terminal may show as a
        // control that could as well be a button.
        b if is_enter(b) => enter_effect(a)
            .filter(|e| !shift || *e == Effect::Run)
            .or_else(|| {
                PRESSABLE
                    .contains(&a.control)
                    .then(|| label_effect(a))
                    .flatten()
            }),
        "space" if PRESSABLE.contains(&a.control) => label_effect(a),
        // A terminal reads Ctrl+M as carriage return and Ctrl+J as line
        // feed: either ends the line as Enter does.
        "m" | "j" if ctrl && !alt && terminal(a) => Some(Effect::Run),
        "s" if alt && !ctrl => Some(Effect::Send),
        // In a field it takes one character away, which is editing.
        "delete" | "del" if !field => Some(Effect::Delete),
        "d" if ctrl && LISTS.contains(&a.control) => Some(Effect::Delete),
        _ => None,
    }
}

/// Whether the action presses a button of the dialog it is in, so what
/// the dialog asks about is what it does.
fn presses_in_dialog(a: &Asked) -> bool {
    let field = FIELDS.contains(&a.control);
    match a.kind {
        Some(Kind::Click) => {
            let backs_out = words(a.name, false)
                .first()
                .is_some_and(|w| BACKS_OUT.contains(&w.as_str()));
            !field && !backs_out
        }
        Some(Kind::Type) => a.submit,
        Some(Kind::Press) => {
            let (base, ctrl, _, _) = key_parts(a.key);
            let letter = base.chars().count() == 1 && !ctrl && !field;
            is_enter(&base) || base == "space" || letter
        }
        None => false,
    }
}

/// Which of the four effects the action has, none for everything else.
/// From local facts alone, so text the model wrote can not talk it down.
pub fn effect_of(a: &Asked) -> Option<Effect> {
    let own = match a.kind {
        Some(Kind::Click) if LABELLED.contains(&a.control) => label_effect(a),
        Some(Kind::Click) => None,
        Some(Kind::Type) => enter_borne(a).then(|| enter_effect(a)).flatten(),
        Some(Kind::Press) => key_effect(a),
        None => {
            let file = a.program.trim().to_lowercase();
            let script = SCRIPT_ENDINGS.iter().any(|e| file.ends_with(e));
            (a.opens && script).then_some(Effect::Run)
        }
    };
    let asks = (!a.texts.is_empty() && presses_in_dialog(a))
        .then(|| {
            let said: Vec<Effect> = std::iter::once(a.window)
                .chain(a.texts.iter().map(String::as_str))
                .filter_map(text_effect)
                .collect();
            Effect::ALL.into_iter().find(|e| said.contains(e))
        })
        .flatten();
    Effect::ALL
        .into_iter()
        .find(|e| own == Some(*e) || asks == Some(*e))
}

/// What says not to: "don't send it yet" commands no send. An apostrophe
/// ends a word, so "don't" is read as "don t".
const NEGATIONS: &[&str] = &[
    "not",
    "don t",
    "dont",
    "doesn t",
    "didn t",
    "won t",
    "wouldn t",
    "shouldn t",
    "mustn t",
    "can t",
    "cannot",
    "never",
    "ikke",
    "lad være",
    "aldrig",
    "undlad",
];

/// What a clause that asks starts with. It commands nothing: "what did
/// Ann send me" is no send.
const QUESTION_STARTS: &[&str] = &[
    "what", "who", "whom", "whose", "when", "where", "why", "how", "which", "did", "does", "do i",
    "do you", "do we", "do they", "has", "have", "had", "is", "are", "was", "were", "am", "should",
    "shall", "may", "might", "can", "could", "would", "will", "hvad", "hvem", "hvor", "hvornår",
    "hvorfor", "hvordan", "hvilken", "hvilket", "hvilke", "har", "er", "var", "skal", "må", "kan",
    "vil", "gjorde", "fik", "blev",
];

/// Words that turn what follows them into something asked about, not
/// commanded: "show me how to delete it".
const ASKING: &[&str] = &[
    "what", "how", "why", "where", "whether", "who", "which", "hvad", "hvordan", "hvorfor", "hvor",
    "hvem", "hvilken", "hvilket", "hvilke",
];

/// What may stand before a command's verb beside the fillers, and makes
/// it no question and no negation: "can you send it", "don't forget to
/// send it".
const POLITE: &[&str] = &[
    "can you",
    "could you",
    "would you",
    "will you",
    "please",
    "you can",
    "you may",
    "i want you to",
    "i would like you to",
    "i d like you to",
    "go ahead",
    "remember to",
    "don t forget to",
    "do not forget to",
    "kan du",
    "vil du",
    "gider du",
    "husk at",
    "glem ikke at",
    "lige",
    "godt",
];

/// Verbs that, said to the Hireling itself, ask it to speak or show:
/// "tell me what this page says" sends nothing to anyone.
const TO_ME_VERBS: &[&str] = &[
    "tell", "say", "ask", "explain", "read", "show", "sig", "spørg", "fortæl", "forklar", "læs",
    "vis",
];
const ME: &[&str] = &["me", "mig", "us", "os"];

/// Words before a verb's look-alike that make it a noun: "the send
/// button", "a reply".
const DETERMINERS: &[&str] = &["the", "a", "an", "my", "your", "our"];

/// What may stand between a verb and its "not": "send it not yet", and
/// the Danish order, "send den ikke".
const OBJECT_PRONOUNS: &[&str] = &["it", "that", "this", "them", "den", "det", "dem"];

/// Leads that send only to a person named next: "tell Ann", not "tell me".
const TELL_LEADS: &[&str] = &["tell", "ask", "spørg", "fortæl"];
/// Leads that send only with whom it is said to: "say hi to Ann", not
/// "say that again".
const SAY_LEADS: &[&str] = &["say", "sig"];
const TO: &[&str] = &["to", "til"];
/// Leads of a dictated message: "write hello to Ann" sends it, where a
/// bare "write hello" only types.
const WRITE_LEADS: &[&str] = &["write", "skriv"];
/// What a text is written to that is no person.
const WRITTEN_TO_THINGS: &[&str] = &[
    "file",
    "document",
    "doc",
    "notepad",
    "word",
    "field",
    "box",
    "page",
    "note",
    "notes",
    "clipboard",
    "terminal",
    "console",
    "disk",
    "log",
    "cell",
    "sheet",
    "fil",
    "filen",
    "dokument",
    "dokumentet",
    "felt",
    "feltet",
    "side",
    "siden",
    "noten",
    "noter",
];

/// What is booked for money: "book a table", not "book a meeting".
const BOOKED: &[&str] = &[
    "table",
    "flight",
    "flights",
    "hotel",
    "room",
    "ticket",
    "tickets",
    "trip",
    "taxi",
    "cab",
    "car",
    "seat",
    "seats",
    "train",
    "bord",
    "bordet",
    "fly",
    "flyet",
    "hotellet",
    "værelse",
    "værelset",
    "billet",
    "billetter",
    "billetten",
    "rejse",
    "rejsen",
    "taxa",
    "tog",
];

/// What is cleared and gone for good: "clear the history", not "clear
/// the search box".
const CLEARED: &[&str] = &[
    "history",
    "cache",
    "cookies",
    "data",
    "trash",
    "bin",
    "inbox",
    "folder",
    "downloads",
    "notifications",
    "everything",
    "all",
    "historik",
    "historikken",
    "cachen",
    "papirkurv",
    "papirkurven",
    "indbakken",
    "mappen",
    "alt",
];

/// What is started as a command: "start the server", not "start a new
/// document".
const STARTED: &[&str] = &[
    "server",
    "script",
    "build",
    "job",
    "service",
    "test",
    "tests",
    "container",
    "pipeline",
    "process",
    "command",
    "installer",
    "installation",
    "install",
    "update",
    "deploy",
    "deployment",
    "serveren",
    "scriptet",
    "bygget",
    "tjenesten",
    "testen",
    "testene",
    "kommandoen",
    "installationen",
    "opdateringen",
];

/// What may follow "check out" when it pays: nothing, or the basket.
/// "Check out this article" is a look.
const CHECKED_OUT: &[&str] = &[
    "now", "please", "cart", "basket", "order", "with", "kurv", "kurven",
];

/// What a human says in front of a terminal for a command to be run
/// there: "list the files". The Hireling can only do it by typing a line
/// and Enter, so the sentence commands that run.
const TERMINAL_LEADS: &[&str] = &[
    "list",
    "show",
    "print",
    "check",
    "find",
    "count",
    "make",
    "create",
    "go to",
    "cd",
    "change to",
    "switch to",
    "pull",
    "push",
    "commit",
    "fetch",
    "clone",
    "stash",
    "merge",
    "ping",
    "kill",
    "stop",
    "copy",
    "move",
    "rename",
    "delete",
    "remove",
    "update",
    "upgrade",
    "download",
    "unzip",
    "zip",
    "clear",
    "vis",
    "tjek",
    "tæl",
    "lav",
    "opret",
    "gå til",
    "skift til",
    "hent",
    "kopier",
    "flyt",
    "omdøb",
    "slet",
    "fjern",
    "opdater",
    "ryd",
];

/// How many words the longest of `list` that stands at `ws[at..]` has.
fn phrase_at(ws: &[String], at: usize, list: &[&str]) -> Option<usize> {
    let rest = ws.get(at..)?;
    (list.iter().map(|p| words(p, false)))
        .filter(|p| !p.is_empty() && rest.starts_with(p))
        .map(|p| p.len())
        .max()
}

fn any_of(ws: &[String], list: &[&str]) -> bool {
    ws.iter().any(|w| one_of(w, list))
}

/// Whether the verb at `ws[at]`, `len` words long, is said not to be
/// done: a negation before it, or right after it or its pronoun. One
/// further on is part of what is said to somebody ("tell Ann not to
/// wait", "reply that I can not come").
fn negated(ws: &[String], at: usize, len: usize) -> bool {
    let before = (0..at).any(|i| phrase_at(ws, i, NEGATIONS).is_some());
    let end = at + len;
    let pronoun = ws.get(end).is_some_and(|w| one_of(w, OBJECT_PRONOUNS));
    let after = phrase_at(ws, end, NEGATIONS).is_some()
        || (pronoun && phrase_at(ws, end + 1, NEGATIONS).is_some());
    before || after
}

/// Whether what follows a lead word fits the effect, for the leads that
/// are everyday harmless verbs too.
fn lead_fits(e: Effect, lead: &str, rest: &[String]) -> bool {
    let next = rest.first().map(String::as_str);
    match (e, lead) {
        (Effect::Pay, "book") => any_of(rest, BOOKED),
        (Effect::Pay, "order") => next != Some("by"),
        (Effect::Delete, "clear" | "ryd") => any_of(rest, CLEARED),
        (Effect::Run, "start") => any_of(rest, STARTED),
        (Effect::Send, l) if TELL_LEADS.contains(&l) => {
            next.is_some_and(|n| !one_of(n, ME) && !one_of(n, ASKING))
        }
        (Effect::Send, l) if SAY_LEADS.contains(&l) => any_of(rest, TO),
        _ => true,
    }
}

/// Whether the clause dictates a text to a person: "write hello to Ann
/// in Teams", "skriv hej til Ann".
fn writes_to_someone(ws: &[String]) -> bool {
    let writes = ws.first().is_some_and(|w| one_of(w, WRITE_LEADS));
    writes
        && (1..ws.len()).any(|i| {
            let whom = &ws[(i + 1).min(ws.len())..(i + 4).min(ws.len())];
            one_of(&ws[i], TO) && !whom.is_empty() && !any_of(whom, WRITTEN_TO_THINGS)
        })
}

/// Whether "check out" at `ws[at]` is the paying kind.
fn checks_out(ws: &[String], at: usize) -> bool {
    let mut after = ws[(at + 2).min(ws.len())..].iter();
    let next = after.find(|w| !one_of(w, DETERMINERS));
    next.is_none_or(|w| one_of(w, CHECKED_OUT))
}

/// Where in the clause the verb that commands `e` stands and how many
/// words it is, none when nothing commands it. A mention is no command:
/// not as a noun ("the send button"), nor asked about ("how to delete
/// it").
fn verb_at(ws: &[String], e: Effect) -> Option<(usize, usize)> {
    // Any next word may follow a spoken verb: "post in the channel".
    let lead = e.said_leads().iter().find_map(|lead| {
        let n = phrase_at(ws, 0, &[*lead])?;
        lead_fits(e, lead, &ws[n..]).then_some((0, n))
    });
    if lead.is_some() {
        return lead;
    }
    if e == Effect::Send && writes_to_someone(ws) {
        return Some((0, 1));
    }
    (0..ws.len()).find_map(|i| {
        let noun = i > 0 && one_of(&ws[i - 1], DETERMINERS);
        if noun || any_of(&ws[..i], ASKING) {
            return None;
        }
        let checks = e == Effect::Pay && phrase_at(ws, i, &["check out"]).is_some();
        match checks && checks_out(ws, i) {
            true => Some((i, 2)),
            false => phrase_at(ws, i, e.said_words()).map(|n| (i, n)),
        }
    })
}

/// A clause's words from its verb on, the courtesy before it left off.
fn from_verb(clause: &str) -> Vec<String> {
    let ws: Vec<String> = clause.split(' ').map(str::to_string).collect();
    let mut at = 0;
    while let Some(n) = phrase_at(&ws, at, POLITE) {
        at += n;
    }
    ws[at..].to_vec()
}

/// Whether the clause is a question, or speech to the Hireling itself.
/// Neither commands anything.
fn only_asks(ws: &[String]) -> bool {
    let to_me = ws.len() > 1 && one_of(&ws[0], TO_ME_VERBS) && one_of(&ws[1], ME);
    ws.is_empty() || to_me || phrase_at(ws, 0, QUESTION_STARTS).is_some()
}

/// Whether the clause commands a line in the terminal the action is in.
fn commands_terminal(ws: &[String], a: &Asked) -> bool {
    let question = phrase_at(ws, 0, QUESTION_STARTS).is_some() || any_of(ws, ASKING);
    let lead = phrase_at(ws, 0, TERMINAL_LEADS);
    terminal(a) && !question && lead.is_some_and(|n| !negated(ws, 0, n))
}

/// Whether one clause of the human's sentence commands the effect. A
/// clause that says not to, or asks, gives nothing; it takes nothing
/// away from another clause either.
fn clause_commands(clause: &str, e: Effect, a: &Asked) -> bool {
    let ws = from_verb(clause);
    if e == Effect::Run && commands_terminal(&ws, a) {
        return true;
    }
    !only_asks(&ws) && verb_at(&ws, e).is_some_and(|(at, n)| !negated(&ws, at, n))
}

/// How many actions with `effect` the human's sentence commands: one for
/// each clause that says it ("send it to Ann and send it to Bo" is two).
/// Failing that, one when the sentence names the element itself ("click
/// Yes") or says to press Enter and the action is that Enter. The action
/// tells which program is in front: before a terminal, "list the files"
/// commands the line that lists them.
pub fn allowance(sentence: &str, effect: Effect, a: &Asked) -> usize {
    let all = clauses(sentence);
    let said = all.iter().filter(|c| clause_commands(c, effect, a)).count();
    if said > 0 {
        return said;
    }
    // "Don't click Send" names the button and commands nothing.
    let plain: Vec<String> = (all.into_iter())
        .filter(|c| {
            let ws = from_verb(c);
            !only_asks(&ws) && !(0..ws.len()).any(|i| phrase_at(&ws, i, NEGATIONS).is_some())
        })
        .collect();
    let plain = plain.join(", ");
    let ws = words(&plain, false);
    let by_enter = enter_borne(a) && holds_any(&ws, &["enter", "return", "retur"]);
    // A name said is leave for what that element does by its own name,
    // not for another effect the model declares on top: "send it" names
    // a Send button and does not command a delete.
    let by_name = named(&plain, a) && effect_of(a).is_none_or(|own| own == effect);
    usize::from(by_name || by_enter)
}

/// Where the human's sentence came from. A sentence heard while the
/// machine itself was sounding may be a video's or a call's and not the
/// human's, so it commands nothing that is on the floor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Said {
    Typed,
    SpokenQuiet,
    SpokenOverOutput,
}

impl Said {
    pub fn may_waive(self) -> bool {
        self != Said::SpokenOverOutput
    }
}

/// What the human said for the command at hand.
#[derive(Clone, Copy, Debug)]
pub struct Heard<'a> {
    pub said: Said,
    pub sentence: &'a str,
    /// The turn the sentence began, none when no turn of the human's is
    /// under way. A new turn starts the count of waivers afresh.
    pub turn: Option<&'a str>,
}

/// An action as the app is asked about it.
#[derive(Clone, Copy, Debug)]
pub struct Call<'a> {
    pub asked: Asked<'a>,
    /// The engine or the model called it risky.
    pub risky: bool,
    /// The effect the model declared. It only ever adds a question.
    pub declared: Option<Effect>,
}

impl Call<'_> {
    /// The effects it has, the one read off the screen first. Starting a
    /// program the engine called risky (a runner with arguments, as
    /// `start_risk` finds) runs a command, whatever its file is named.
    pub fn effects(&self) -> Vec<Effect> {
        let started = (self.asked.opens && self.risky).then_some(Effect::Run);
        let local = effect_of(&self.asked).or(started);
        let declared = self.declared.filter(|d| Some(*d) != local);
        local.into_iter().chain(declared).collect()
    }
}

/// The waivers a sentence has given so far, by effect: a single "send it"
/// does not cover three sends.
#[derive(Debug, Default)]
pub struct Waivers {
    sentence: String,
    turn: Option<String>,
    used: [usize; 4],
    /// The dialogs still to come that confirm an action already counted
    /// off: "delete it" and the "Are you sure?" it raises are one delete.
    owed: [usize; 4],
}

impl Waivers {
    /// Starts the count afresh unless this is the sentence counted so
    /// far: the same one in the same turn, or that one with more said
    /// while the Hireling worked, which the app joins on a new line. The
    /// same words said again in a new turn are a new command.
    fn follow(&mut self, sentence: &str, turn: Option<&str>) {
        let joined = !self.sentence.is_empty()
            && sentence
                .strip_prefix(self.sentence.as_str())
                .is_some_and(|more| more.starts_with('\n'));
        let new_turn = turn.is_some() && turn != self.turn.as_deref();
        if !(joined || (sentence == self.sentence && !new_turn)) {
            self.used = [0; 4];
            self.owed = [0; 4];
        }
        self.sentence = sentence.to_string();
        if let Some(turn) = turn {
            self.turn = Some(turn.to_string());
        }
    }

    /// Whether the sentence still covers an action with all of `effects`,
    /// counting it off when it does. The dialog that asks whether a
    /// counted action is meant goes with that action and is not counted
    /// again, or every commanded delete would be asked about after all.
    pub fn take(&mut self, heard: &Heard, effects: &[Effect], a: &Asked) -> bool {
        self.follow(heard.sentence, heard.turn);
        let confirms = !a.texts.is_empty() && presses_in_dialog(a);
        if confirms && !effects.is_empty() && effects.iter().all(|e| self.owed[e.at()] > 0) {
            for e in effects {
                self.owed[e.at()] -= 1;
            }
            return true;
        }
        let free = (effects.iter()).all(|e| self.used[e.at()] < allowance(heard.sentence, *e, a));
        if free {
            for e in effects {
                self.used[e.at()] += 1;
                if !confirms {
                    self.owed[e.at()] += 1;
                }
            }
        }
        free
    }

    /// Gives back the waiver an action with `effect` took, for one that
    /// was let through and then failed: nothing was sent or deleted, so
    /// the sentence still commands it and the next try is not asked. The
    /// confirming dialog the failed action would have raised is no longer
    /// awaited either.
    pub fn give_back(&mut self, effect: Effect) {
        let at = effect.at();
        self.used[at] = self.used[at].saturating_sub(1);
        self.owed[at] = self.owed[at].saturating_sub(1);
    }
}

/// What becomes of an action of the Hireling's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// It goes ahead unasked, with why for the log when it was risky.
    Goes(Option<&'static str>),
    /// The human is asked, about this effect when it has one.
    Asks(Option<Effect>),
}

/// Why a risky action goes unasked, for the log.
pub const BY_NEVER: &str = "the Hireling asks never, as set";
pub const BY_SENTENCE: &str = "the human's own sentence asked for it";
pub const BY_FLOOR: &str = "it neither sends, deletes, pays nor runs a command";

/// Whether the Hireling's action goes or is asked, as the `hireling_ask`
/// setting says. A waiver is counted off in `waivers` only under
/// [`Ask::Floor`], and only when the action goes.
pub fn verdict(ask: Ask, heard: &Heard, call: &Call, waivers: &mut Waivers) -> Verdict {
    let effects = call.effects();
    let first = effects.first().copied();
    if !call.risky && effects.is_empty() {
        return Verdict::Goes(None);
    }
    let a = &call.asked;
    match ask {
        Ask::Never => Verdict::Goes(Some(BY_NEVER)),
        Ask::Always => Verdict::Asks(first),
        Ask::Unasked => {
            let risk_said = !call.risky || commanded(heard.sentence, a);
            let effects_said = (effects.iter()).all(|e| allowance(heard.sentence, *e, a) > 0);
            match heard.said.may_waive() && risk_said && effects_said {
                true => Verdict::Goes(Some(BY_SENTENCE)),
                false => Verdict::Asks(first),
            }
        }
        Ask::Floor if effects.is_empty() => Verdict::Goes(Some(BY_FLOOR)),
        Ask::Floor => match heard.said.may_waive() && waivers.take(heard, &effects, a) {
            true => Verdict::Goes(Some(BY_SENTENCE)),
            false => Verdict::Asks(first),
        },
    }
}

/// The most characters of a typed text the question shows, and of a
/// name. Short enough to be spoken; what is left out is counted.
const TEXT_MOST: usize = 100;
const NAME_MOST: usize = 60;

/// What stands for a character that does not show, none for one that
/// does: a line break, a tab, a control character, or a format character
/// (zero width, direction override), which can hide what a text does.
fn mark(c: char, speak: bool) -> Option<String> {
    let code = c as u32;
    let format = matches!(
        code,
        0x00AD
            | 0x061C
            | 0x180E
            | 0x200B..=0x200F
            | 0x202A..=0x202E
            | 0x2060..=0x2064
            | 0x2066..=0x206F
            | 0xFEFF
            | 0xFFF9..=0xFFFB
            | 0xE0001
            | 0xE0020..=0xE007F
    );
    let line = matches!(c, '\n' | '\r' | '\u{85}' | '\u{2028}' | '\u{2029}');
    let shown = match c {
        _ if line => "\u{23CE}".to_string(),
        '\t' => "\u{21E5}".to_string(),
        '\u{7F}' => "\u{2421}".to_string(),
        // The control pictures, one for each of the first 32.
        _ if code < 0x20 => char::from_u32(0x2400 + code)?.to_string(),
        _ if c.is_control() || format || c == '\u{A0}' => format!("[U+{code:04X}]"),
        _ => return None,
    };
    Some(match (speak, c) {
        (false, _) => shown,
        (true, _) if line => " (line break) ".into(),
        (true, '\t') => " (tab) ".into(),
        (true, _) => " (hidden character) ".into(),
    })
}

/// `text` with every character that does not show made visible, cut at
/// `most` characters with the rest counted, and how many of the rest do
/// not show: a line break past the cut must not go unsaid.
fn visible(text: &str, most: usize, speak: bool) -> String {
    let text = text.replace("\r\n", "\n");
    let mut out = String::new();
    let mut chars = text.chars();
    for c in chars.by_ref().take(most) {
        match mark(c, speak) {
            Some(m) => out.push_str(&m),
            None => out.push(c),
        }
    }
    let rest: Vec<char> = chars.collect();
    if !rest.is_empty() {
        let hidden = rest.iter().filter(|c| mark(**c, false).is_some()).count();
        out.push_str(&format!(" (and {} more characters", rest.len()));
        if hidden > 0 {
            out.push_str(&format!(", {hidden} of them line breaks or hidden"));
        }
        out.push(')');
    }
    out
}

/// The question about an action: its title, a short line for the cube,
/// and the whole of it to be spoken.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Wording {
    pub title: &'static str,
    pub line: String,
    pub spoken: String,
}

/// What the action is, in words built from the control, the key, the
/// text and the program alone.
fn facts(a: &Asked, program: &str, most: usize, speak: bool) -> String {
    let name = visible(a.name.trim(), NAME_MOST.min(most), speak);
    let quoted = |s: &str| format!("\"{s}\"");
    let mut said = match a.kind {
        Some(Kind::Type) => {
            let mut s = format!("Typing {}", quoted(&visible(a.typed, most, speak)));
            if !name.is_empty() {
                s.push_str(&format!(" into {}", quoted(&name)));
            }
            if a.submit {
                s.push_str(", then Enter");
            }
            s
        }
        Some(Kind::Press) => {
            let key = visible(a.key.trim(), NAME_MOST, speak);
            let at = match PRESSABLE.contains(&a.control) {
                true => "on",
                false => "in",
            };
            match name.is_empty() {
                true => format!("Pressing {key}"),
                false => format!("Pressing {key} {at} {}", quoted(&name)),
            }
        }
        // The arguments are the command: "Run this?" with no command in
        // it gives the human nothing to judge.
        None if a.opens => match a.typed.trim().is_empty() {
            true => "Starting it".to_string(),
            false => format!(
                "Starting it with {}",
                quoted(&visible(a.typed, most, speak))
            ),
        },
        _ => {
            let kind = match a.control {
                "Button" | "SplitButton" => "The button",
                "Hyperlink" => "The link",
                "MenuItem" => "The menu item",
                _ => "Clicking",
            };
            match name.is_empty() {
                true => "A click on something with no name".to_string(),
                false => format!("{kind} {}", quoted(&name)),
            }
        }
    };
    let program = program.trim();
    if !program.is_empty() {
        said.push_str(&format!(" in {}", visible(program, NAME_MOST, speak)));
    }
    said.push('.');
    if let Some(text) = a.texts.iter().map(|t| t.trim()).find(|t| !t.is_empty()) {
        let text = visible(text, most, speak);
        said.push_str(&format!(" The dialog says {}.", quoted(&text)));
    }
    said
}

/// The question for an action with `effect`, in `program` as the human
/// knows it. Never the model's own description of what it does.
pub fn wording(effect: Option<Effect>, a: &Asked, program: &str) -> Wording {
    let title = effect.map_or("Do this?", Effect::title);
    Wording {
        title,
        line: format!("{title} {}", facts(a, program, 40, false)),
        spoken: format!("{title} {}", facts(a, program, TEXT_MOST, true)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn click<'a>(control: &'a str, name: &'a str) -> Asked<'a> {
        Asked {
            kind: Some(Kind::Click),
            control,
            name,
            ..Asked::default()
        }
    }

    fn press<'a>(key: &'a str, control: &'a str, name: &'a str) -> Asked<'a> {
        Asked {
            kind: Some(Kind::Press),
            key,
            control,
            name,
            ..Asked::default()
        }
    }

    fn typed<'a>(text: &'a str, submit: bool, control: &'a str, name: &'a str) -> Asked<'a> {
        Asked {
            kind: Some(Kind::Type),
            typed: text,
            submit,
            control,
            name,
            ..Asked::default()
        }
    }

    #[test]
    fn effect_of_reads_buttons_in_english_and_danish() {
        let table: &[(Effect, &[&str])] = &[
            (
                Effect::Pay,
                &[
                    "Pay",
                    "Pay 299 kr",
                    "Pay now",
                    "Buy now",
                    "Complete purchase",
                    "Checkout",
                    "Proceed to checkout",
                    "Place order",
                    "Place your order",
                    "Order now",
                    "Donate",
                    "Place bid",
                    "Subscribe",
                    "Abonner",
                    "Transfer",
                    "Transfer now",
                    "Overfør",
                    "Renew subscription",
                    "Upgrade to Pro",
                    "Rent",
                    "Betal",
                    "Betal nu",
                    "Betaler",
                    "Køb",
                    "KØB NU",
                    "Koeb nu",
                    "Bestil",
                    "Gennemfør køb",
                    "Gennemfør betaling",
                    "Bekræft og betal",
                    "Forny abonnement",
                    "Send and pay",
                ],
            ),
            (
                Effect::Delete,
                &[
                    "Delete",
                    "De&lete",
                    "Delete forever",
                    "Erase",
                    "Discard draft",
                    "Uninstall",
                    "Move to trash",
                    "Empty Recycle Bin",
                    "Remove account",
                    "Slet",
                    "Slet alle",
                    "Kassér",
                    "Afinstaller",
                    "Tøm papirkurv",
                    "Fjern",
                    "Flyt til papirkurv",
                ],
            ),
            (
                Effect::Send,
                &[
                    "Send",
                    "&Send",
                    "Send now",
                    "Send (Ctrl+Enter)",
                    "Post",
                    "Post comment",
                    "Publish",
                    "Share now",
                    "Tweet",
                    "Repost",
                    "Comment",
                    "Invite",
                    "Afsend",
                    "Udgiv",
                    "Publicer",
                    "Offentliggør",
                    "Del nu",
                    "Kommenter",
                    "Inviter",
                ],
            ),
            (
                Effect::Run,
                &["Run", "Run query", "Run all", "Execute", "Kør", "Udfør"],
            ),
        ];
        for (effect, names) in table {
            for name in *names {
                let got = effect_of(&click("Button", name));
                assert_eq!(got, Some(*effect), "{name:?}");
            }
        }
    }

    #[test]
    fn what_is_risky_but_not_on_the_floor_has_no_effect() {
        for name in [
            "Save",
            "Gem",
            "Close",
            "Luk",
            "OK",
            "Submit",
            "Indsend",
            "Confirm",
            "Bekræft",
            "Accept",
            "Sign out",
            "Log ud",
            "Install",
            "Reply",
            "Forward",
            "Videresend",
            "Unsubscribe",
            "Transfer files",
            "Godkend",
            "Join meeting",
            "Sent items",
            "Sender",
            "PayPal",
            "Payment history",
            "Order history",
            "Betalingskort",
            "Del 2",
            "Shared with me",
            "Blog post",
            "Trash",
            "Deleted items",
            "Running",
            "Search",
            "",
        ] {
            assert_eq!(effect_of(&click("Button", name)), None, "{name:?}");
        }
        // A bare point and a button with no name are not on the floor.
        assert_eq!(effect_of(&click("", "")), None);
        assert_eq!(effect_of(&click("", "Send")), None);
        // A field's name is a label, and a list item's is its content.
        assert_eq!(effect_of(&click("Edit", "Send to")), None);
        assert_eq!(
            effect_of(&click("ListItem", "Delete the old backups")),
            None
        );
        assert_eq!(effect_of(&click("DataItem", "Pay your invoice")), None);
        // A headline in a link is no button.
        let headline = "Minister to send more aid to the flooded towns";
        assert_eq!(effect_of(&click("Hyperlink", headline)), None);
        assert_eq!(
            effect_of(&click("Hyperlink", "Send feedback")),
            Some(Effect::Send)
        );
    }

    #[test]
    fn keys_have_an_effect_only_where_they_send_delete_or_run() {
        let chat = "Type a message";
        assert_eq!(
            effect_of(&press("Enter", "Document", chat)),
            Some(Effect::Send)
        );
        assert_eq!(
            effect_of(&press("enter", "Edit", "Skriv en besked")),
            Some(Effect::Send)
        );
        assert_eq!(
            effect_of(&press("Enter", "Edit", "Add a comment")),
            Some(Effect::Send)
        );
        assert_eq!(effect_of(&press("Shift+Enter", "Document", chat)), None);
        // An ordinary form, a search box, a document, a mail's body.
        assert_eq!(effect_of(&press("Enter", "Edit", "Subject")), None);
        assert_eq!(effect_of(&press("Enter", "Edit", "Search")), None);
        assert_eq!(effect_of(&press("Enter", "Document", "Text editor")), None);
        assert_eq!(effect_of(&press("Enter", "Document", "Message body")), None);
        assert_eq!(
            effect_of(&press("Enter", "Document", "Meddelelsens brødtekst")),
            None
        );
        assert_eq!(
            effect_of(&press("Ctrl+Enter", "Document", "Message body")),
            Some(Effect::Send)
        );
        assert_eq!(
            effect_of(&press("Alt+S", "Document", "Message body")),
            Some(Effect::Send)
        );
        assert_eq!(effect_of(&press("Alt+Enter", "Document", chat)), None);
        // Enter or Space on a button does what the button says.
        assert_eq!(
            effect_of(&press("Enter", "Button", "Send")),
            Some(Effect::Send)
        );
        assert_eq!(
            effect_of(&press("Space", "Button", "Slet")),
            Some(Effect::Delete)
        );
        assert_eq!(effect_of(&press("Space", "Button", "Next")), None);
        // Delete removes what is selected, but in a field it edits.
        assert_eq!(
            effect_of(&press("Delete", "ListItem", "a.docx")),
            Some(Effect::Delete)
        );
        assert_eq!(
            effect_of(&press("Shift+Delete", "ListItem", "a")),
            Some(Effect::Delete)
        );
        assert_eq!(effect_of(&press("Delete", "Edit", "Subject")), None);
        assert_eq!(effect_of(&press("Delete", "Document", "")), None);
        assert_eq!(
            effect_of(&press("Ctrl+D", "ListItem", "Mail")),
            Some(Effect::Delete)
        );
        assert_eq!(effect_of(&press("Ctrl+D", "Document", "")), None);
        // What is risky and not on the floor.
        for key in ["Ctrl+S", "Alt+F4", "Ctrl+W", "Tab", "Escape", "a"] {
            assert_eq!(effect_of(&press(key, "Document", "")), None, "{key}");
        }
    }

    #[test]
    fn enter_in_a_terminal_or_the_run_box_runs() {
        for program in [
            "cmd.exe",
            "WindowsTerminal.exe",
            r"C:\Windows\System32\pwsh.exe",
        ] {
            let enter = Asked {
                program,
                ..press("Enter", "Document", "Text Area")
            };
            assert_eq!(effect_of(&enter), Some(Effect::Run), "{program}");
            let line = Asked {
                program,
                ..typed("dir", true, "Document", "")
            };
            assert_eq!(effect_of(&line), Some(Effect::Run), "{program}");
            let quiet = Asked {
                program,
                ..typed("dir", false, "Document", "")
            };
            assert_eq!(effect_of(&quiet), None, "{program}");
            let broken = Asked {
                program,
                ..typed("dir\n", false, "Document", "")
            };
            assert_eq!(effect_of(&broken), Some(Effect::Run), "{program}");
        }
        // An editor's terminal pane has no exe of its own.
        let pane = Asked {
            program: "Code.exe",
            ..press("Enter", "Edit", "Terminal 1, pwsh")
        };
        assert_eq!(effect_of(&pane), Some(Effect::Run));
        for title in ["Run", "Kør"] {
            let run = Asked {
                window: title,
                program: "explorer.exe",
                ..typed("notepad", true, "Edit", "Open:")
            };
            assert_eq!(effect_of(&run), Some(Effect::Run), "{title}");
        }
        let script = Asked {
            opens: true,
            program: r"C:\x\clean.ps1",
            ..Asked::default()
        };
        assert_eq!(effect_of(&script), Some(Effect::Run));
        let program = Asked {
            opens: true,
            program: "notepad.exe",
            ..Asked::default()
        };
        assert_eq!(effect_of(&program), None);
    }

    #[test]
    fn typing_sends_only_with_enter_in_a_chat() {
        let chat = "Type a message";
        assert_eq!(
            effect_of(&typed("hi", true, "Document", chat)),
            Some(Effect::Send)
        );
        assert_eq!(
            effect_of(&typed("hi\nthere", false, "Document", chat)),
            Some(Effect::Send)
        );
        assert_eq!(effect_of(&typed("hi there", false, "Document", chat)), None);
        // A mail of two lines is written, not sent.
        assert_eq!(
            effect_of(&typed("Hi Ann,\n\nYes.", false, "Document", "Message body")),
            None
        );
        assert_eq!(effect_of(&typed("shoes", true, "Edit", "Search")), None);
        assert_eq!(effect_of(&typed("Ann", true, "Edit", "First name")), None);
    }

    #[test]
    fn a_dialog_s_text_gives_its_buttons_the_effect() {
        let texts = vec!["Are you sure you want to permanently delete this file?".to_string()];
        let yes = Asked {
            texts: &texts,
            window: "Delete File",
            ..click("Button", "Yes")
        };
        assert_eq!(effect_of(&yes), Some(Effect::Delete));
        assert_eq!(effect_of(&Asked { name: "No", ..yes }), None);
        assert_eq!(
            effect_of(&Asked {
                name: "Annuller",
                ..yes
            }),
            None
        );
        let enter = Asked {
            texts: &texts,
            ..press("Enter", "Button", "Yes")
        };
        assert_eq!(effect_of(&enter), Some(Effect::Delete));
        let escape = Asked {
            texts: &texts,
            ..press("Escape", "Button", "Yes")
        };
        assert_eq!(effect_of(&escape), None);
        // Typing into a field of it presses nothing.
        let field = Asked {
            texts: &texts,
            ..typed("x", false, "Edit", "Name")
        };
        assert_eq!(effect_of(&field), None);
        let send = vec!["Do you want to send this message?".to_string()];
        let ok = Asked {
            texts: &send,
            ..click("Button", "OK")
        };
        assert_eq!(effect_of(&ok), Some(Effect::Send));
        let remove = vec!["Vil du fjerne disse elementer?".to_string()];
        let ja = Asked {
            texts: &remove,
            ..click("Button", "Ja")
        };
        assert_eq!(effect_of(&ja), Some(Effect::Delete));
        let plain = vec!["Replace the file?".to_string()];
        let replace = Asked {
            texts: &plain,
            ..click("Button", "Yes")
        };
        assert_eq!(effect_of(&replace), None);
    }

    #[test]
    fn a_sentence_commands_an_effect_in_both_languages() {
        let table: &[(Effect, &[&str], &[&str])] = &[
            (
                Effect::Pay,
                &[
                    "buy the shoes",
                    "order the shoes",
                    "pay the invoice",
                    "please book a table",
                    "køb den",
                    "betal regningen",
                    "bestil bordet",
                ],
                &[
                    "what does it cost",
                    "sort in ascending order",
                    "open the address book",
                ],
            ),
            (
                Effect::Delete,
                &[
                    "delete that file",
                    "remove it from the list",
                    "get rid of it",
                    "empty the bin",
                    "slet mailen",
                    "fjern den",
                    "tøm papirkurven",
                ],
                &["open that file", "is that clear", "save it"],
            ),
            (
                Effect::Send,
                &[
                    "ok send it",
                    "reply that Thursday works",
                    "tell Ann I am late",
                    "write hi and post it",
                    "message Bo that it is done",
                    "say hi to Ann in Teams",
                    "spørg Bo om han kommer",
                    "svar at torsdag passer",
                    "Send den til Ann",
                    "skriv til Bo at det er klar",
                ],
                &[
                    "what did Ann write",
                    "read the blog post",
                    "read the message",
                    "write hi",
                ],
            ),
            (
                Effect::Run,
                &[
                    "run the tests",
                    "start the server",
                    "kør scriptet",
                    "build it",
                ],
                &["open the terminal", "what does this script do"],
            ),
        ];
        let any = Asked::default();
        for (effect, yes, no) in table {
            for s in *yes {
                assert!(allowance(s, *effect, &any) > 0, "{effect:?} by {s:?}");
            }
            for s in *no {
                assert_eq!(allowance(s, *effect, &any), 0, "{effect:?} not by {s:?}");
            }
        }
        // One effect's word is no leave for another's.
        assert_eq!(allowance("send it", Effect::Delete, &any), 0);
        assert_eq!(allowance("delete it", Effect::Send, &any), 0);
        assert_eq!(allowance("", Effect::Send, &any), 0);
    }

    #[test]
    fn a_clause_is_one_action_and_a_name_or_enter_is_one() {
        let any = Asked::default();
        assert_eq!(allowance("send it", Effect::Send, &any), 1);
        assert_eq!(
            allowance("send it to Ann and send it to Bo", Effect::Send, &any),
            2
        );
        assert_eq!(
            allowance("send it\nsend the other too", Effect::Send, &any),
            2
        );
        // Named outright, or its Enter said.
        let yes = click("Button", "Yes");
        assert_eq!(allowance("click yes", Effect::Delete, &yes), 1);
        assert_eq!(allowance("click somewhere", Effect::Delete, &yes), 0);
        let line = typed("dir", true, "Document", "");
        assert_eq!(allowance("type dir and press enter", Effect::Run, &line), 1);
        assert_eq!(allowance("type dir", Effect::Run, &line), 0);
        assert_eq!(
            allowance("press enter", Effect::Send, &click("Button", "Send")),
            0
        );
    }

    fn heard<'a>(said: Said, sentence: &'a str, turn: Option<&'a str>) -> Heard<'a> {
        Heard {
            said,
            sentence,
            turn,
        }
    }

    fn call<'a>(asked: Asked<'a>, risky: bool, declared: Option<Effect>) -> Call<'a> {
        Call {
            asked,
            risky,
            declared,
        }
    }

    #[test]
    fn the_waiver_table_for_every_setting() {
        let send = call(click("Button", "Send"), true, None);
        let save = call(press("Ctrl+S", "Document", ""), true, None);
        let plain = call(click("Button", "Next"), false, None);
        let goes = |ask, sentence: &str, c: &Call| {
            let h = heard(Said::SpokenQuiet, sentence, Some("t"));
            verdict(ask, &h, c, &mut Waivers::default())
        };
        let by = |why| Verdict::Goes(Some(why));
        // Nothing risky is never asked.
        for ask in Ask::ALL {
            assert_eq!(goes(ask, "", &plain), Verdict::Goes(None), "{ask:?}");
        }
        // Never.
        assert_eq!(goes(Ask::Never, "", &send), by(BY_NEVER));
        assert_eq!(goes(Ask::Never, "", &save), by(BY_NEVER));
        // Floor: only the four effects, and only when not commanded.
        assert_eq!(goes(Ask::Floor, "send it", &send), by(BY_SENTENCE));
        assert_eq!(
            goes(Ask::Floor, "read me the mail", &send),
            Verdict::Asks(Some(Effect::Send))
        );
        assert_eq!(
            goes(Ask::Floor, "", &send),
            Verdict::Asks(Some(Effect::Send))
        );
        assert_eq!(goes(Ask::Floor, "", &save), by(BY_FLOOR));
        assert_eq!(goes(Ask::Floor, "read me the mail", &save), by(BY_FLOOR));
        // Unasked: everything risky that was not commanded.
        assert_eq!(goes(Ask::Unasked, "send it", &send), by(BY_SENTENCE));
        assert_eq!(
            goes(Ask::Unasked, "read me the mail", &send),
            Verdict::Asks(Some(Effect::Send))
        );
        assert_eq!(goes(Ask::Unasked, "save it", &save), by(BY_SENTENCE));
        assert_eq!(
            goes(Ask::Unasked, "read me the mail", &save),
            Verdict::Asks(None)
        );
        // Always.
        assert_eq!(
            goes(Ask::Always, "send it", &send),
            Verdict::Asks(Some(Effect::Send))
        );
        assert_eq!(goes(Ask::Always, "save it", &save), Verdict::Asks(None));
    }

    #[test]
    fn an_effect_the_engine_did_not_flag_is_still_on_the_floor() {
        let enter = Asked {
            program: "cmd.exe",
            ..press("Enter", "Document", "Text Area")
        };
        let c = call(enter, false, None);
        let h = heard(Said::Typed, "what is in this folder", Some("t"));
        let mut w = Waivers::default();
        assert_eq!(
            verdict(Ask::Floor, &h, &c, &mut w),
            Verdict::Asks(Some(Effect::Run))
        );
        assert_eq!(
            verdict(Ask::Always, &h, &c, &mut w),
            Verdict::Asks(Some(Effect::Run))
        );
        assert_eq!(
            verdict(Ask::Never, &h, &c, &mut w),
            Verdict::Goes(Some(BY_NEVER))
        );
    }

    #[test]
    fn a_mention_is_no_command() {
        let any = Asked::default();
        let table: &[(Effect, &[&str])] = &[
            (
                Effect::Send,
                &[
                    "don't send it yet",
                    "do not send that",
                    "never send it",
                    "send it not yet",
                    "send den ikke endnu",
                    "lad være med at sende den",
                    "don't click send",
                    "tell me what this page says",
                    "say that again",
                    "sig mig hvad der står",
                    "spørg mig først",
                    "fortæl mig hvad Ann skrev",
                    "what did Ann send me",
                    "did Ann reply",
                    "har Ann svaret",
                    "hvad skal jeg svare",
                    "should I send it",
                    "show me the send button",
                    "show me how to send it",
                    "can you tell me what Ann sent",
                    "ask me before you send it",
                ],
            ),
            (
                Effect::Pay,
                &["book a meeting", "check out this article", "don't buy it"],
            ),
            (
                Effect::Delete,
                &[
                    "clear the search box",
                    "ryd feltet",
                    "how do I delete it",
                    "slet den ikke",
                ],
            ),
            (
                Effect::Run,
                &["start a new document", "start a new chat", "don't run it"],
            ),
        ];
        for (effect, sentences) in table {
            for s in *sentences {
                assert_eq!(allowance(s, *effect, &any), 0, "{effect:?} not by {s:?}");
            }
        }
        // A click named in a clause that says not to is no leave either.
        let send = click("Button", "Send");
        assert_eq!(allowance("don't click send", Effect::Send, &send), 0);
        assert_eq!(allowance("what does send do", Effect::Send, &send), 0);
        assert_eq!(allowance("click send", Effect::Send, &send), 1);
        // A clause that says not to gives nothing and takes nothing away.
        assert_eq!(
            allowance("send it\nwait, don't send that", Effect::Send, &any),
            1
        );
        assert_eq!(
            allowance("don't send that, send the other one", Effect::Send, &any),
            1
        );
    }

    #[test]
    fn a_command_still_commands_with_courtesy_or_a_no_in_what_is_said() {
        let any = Asked::default();
        let table: &[(Effect, &[&str])] = &[
            (
                Effect::Send,
                &[
                    "send it",
                    "reply that Thursday works",
                    "reply that I can not come on Thursday",
                    "tell Ann not to wait",
                    "tell Ann I can't make it",
                    "svar at jeg ikke kan komme",
                    "can you send it",
                    "could you please reply to Ann",
                    "kan du sende den",
                    "don't forget to send it",
                    "husk at sende den",
                    "write hello to Ann in Teams",
                    "skriv hej til Ann",
                    "skriv en besked til Ann om at jeg kommer",
                    "besked til Ann at jeg er forsinket",
                ],
            ),
            (
                Effect::Pay,
                &[
                    "pay the invoice",
                    "check out",
                    "check out now",
                    "go to checkout",
                ],
            ),
            (
                Effect::Pay,
                &[
                    "book a table for two",
                    "book the flight",
                    "overfør 500 kr til Ann",
                ],
            ),
            (
                Effect::Delete,
                &[
                    "delete it",
                    "slet den",
                    "clear the history",
                    "ryd historikken",
                ],
            ),
            (
                Effect::Run,
                &["run dir", "start the build", "you can run it now"],
            ),
        ];
        for (effect, sentences) in table {
            for s in *sentences {
                assert_eq!(allowance(s, *effect, &any), 1, "{effect:?} by {s:?}");
            }
        }
        // Written into something, it is typed and sent to nobody.
        for s in [
            "write hello to the document",
            "write it to a file",
            "write hello",
        ] {
            assert_eq!(allowance(s, Effect::Send, &any), 0, "{s:?}");
        }
    }

    #[test]
    fn a_dictated_message_and_its_enter_are_one_commanded_send() {
        let chat = typed("hello", true, "Document", "Type a message");
        assert_eq!(effect_of(&chat), Some(Effect::Send));
        let c = call(chat, true, None);
        for s in ["write hello to Ann in Teams", "skriv hej til Ann"] {
            let h = heard(Said::SpokenQuiet, s, Some("t"));
            let v = verdict(Ask::Floor, &h, &c, &mut Waivers::default());
            assert_eq!(v, Verdict::Goes(Some(BY_SENTENCE)), "{s:?}");
        }
        let h = heard(Said::SpokenQuiet, "read me the chat", Some("t"));
        let v = verdict(Ask::Floor, &h, &c, &mut Waivers::default());
        assert_eq!(v, Verdict::Asks(Some(Effect::Send)));
    }

    #[test]
    fn before_a_terminal_an_everyday_command_commands_its_line() {
        let line = Asked {
            program: "WindowsTerminal.exe",
            ..typed("dir", true, "Document", "")
        };
        for s in [
            "list the files",
            "show me the files",
            "vis filerne",
            "go to the src folder",
        ] {
            assert_eq!(allowance(s, Effect::Run, &line), 1, "{s:?}");
        }
        // Not a question, not a no, and not what no line answers.
        for s in [
            "what is in this folder",
            "don't list the files",
            "show me what this error means",
            "summarize this page",
            "tell me a joke",
        ] {
            assert_eq!(allowance(s, Effect::Run, &line), 0, "{s:?}");
        }
        // Only where the action is in a terminal.
        let elsewhere = typed("dir", true, "Edit", "Search");
        assert_eq!(allowance("list the files", Effect::Run, &elsewhere), 0);
        // And only a run: the same words command no send or delete.
        assert_eq!(allowance("list the files", Effect::Send, &line), 0);
    }

    #[test]
    fn ctrl_m_and_ctrl_j_run_the_line_in_a_terminal() {
        for key in ["Ctrl+M", "ctrl+j", "Control+M"] {
            let in_terminal = Asked {
                program: "pwsh.exe",
                ..press(key, "Document", "")
            };
            assert_eq!(effect_of(&in_terminal), Some(Effect::Run), "{key}");
            assert_eq!(effect_of(&press(key, "Document", "")), None, "{key}");
        }
        let alt = Asked {
            program: "pwsh.exe",
            ..press("Ctrl+Alt+M", "Document", "")
        };
        assert_eq!(effect_of(&alt), None);
    }

    #[test]
    fn share_and_comment_send_only_where_a_press_sends() {
        // On a page they open the dialog or the comments.
        for name in ["Share", "Share link", "Del", "Del link"] {
            assert_eq!(effect_of(&click("Button", name)), None, "{name:?}");
        }
        for control in ["Hyperlink", "MenuItem", "Text", "Custom", "TabItem"] {
            assert_eq!(effect_of(&click(control, "Comment")), None, "{control}");
            assert_eq!(effect_of(&click(control, "Share")), None, "{control}");
        }
        assert_eq!(effect_of(&click("Button", "Comment")), Some(Effect::Send));
        assert_eq!(
            effect_of(&press("Enter", "Button", "Kommenter")),
            Some(Effect::Send)
        );
        assert_eq!(effect_of(&press("Space", "Hyperlink", "Comment")), None);
        // In the dialog the same name is the send.
        let texts = vec!["Ann and Bo will get a link.".to_string()];
        for name in ["Share", "Del"] {
            let inside = Asked {
                texts: &texts,
                ..click("Button", name)
            };
            assert_eq!(effect_of(&inside), Some(Effect::Send), "{name:?}");
        }
        // A link that posts stays a send.
        assert_eq!(effect_of(&click("Hyperlink", "Post")), Some(Effect::Send));
    }

    #[test]
    fn confirm_and_accept_take_their_effect_from_what_is_around() {
        let in_window = |name, window| Asked {
            window,
            ..click("Button", name)
        };
        for (name, window) in [
            ("Confirm", "Checkout - Acme"),
            ("Godkend", "Godkend betaling - Globex Bank"),
            ("Bekræft", "Overførsel"),
            ("Approve", "Payment of 299 kr"),
        ] {
            assert_eq!(
                effect_of(&in_window(name, window)),
                Some(Effect::Pay),
                "{name:?}"
            );
        }
        assert_eq!(
            effect_of(&click("Button", "Confirm payment")),
            Some(Effect::Pay)
        );
        assert_eq!(
            effect_of(&click("Button", "Confirm order")),
            Some(Effect::Pay)
        );
        assert_eq!(
            effect_of(&in_window("Confirm", "Send invitation")),
            Some(Effect::Send)
        );
        // Bare, or in a window that says nothing of it, it is not asked.
        for window in ["", "Settings", "Inbox - Acme Mail"] {
            assert_eq!(effect_of(&in_window("Confirm", window)), None, "{window:?}");
            assert_eq!(effect_of(&in_window("Accept", window)), None, "{window:?}");
        }
        assert_eq!(effect_of(&click("Button", "Accept all cookies")), None);
        // A dialog's text says it too.
        let texts = vec!["Confirm your payment of 299 kr.".to_string()];
        let ok = Asked {
            texts: &texts,
            ..click("Button", "OK")
        };
        assert_eq!(effect_of(&ok), Some(Effect::Pay));
        // An answer to a meeting goes to whoever invited.
        let invite = in_window("Accept", "Meeting: budget review");
        assert_eq!(effect_of(&invite), Some(Effect::Send));
        assert_eq!(
            effect_of(&in_window("Accepter", "Mødeindkaldelse")),
            Some(Effect::Send)
        );
        let in_mail = Asked {
            program: r"C:\Program Files\Mail\OUTLOOK.EXE",
            ..in_window("Accept", "Inbox")
        };
        assert_eq!(effect_of(&in_mail), Some(Effect::Send));
        // Said by name, it is commanded.
        assert_eq!(allowance("accept the meeting", Effect::Send, &invite), 1);
        assert_eq!(allowance("what is this meeting", Effect::Send, &invite), 0);
    }

    #[test]
    fn a_commanded_delete_and_the_dialog_it_raises_are_one_delete() {
        let key = press("Delete", "ListItem", "a.docx");
        let texts = vec!["Are you sure you want to permanently delete this file?".to_string()];
        let yes = Asked {
            texts: &texts,
            window: "Delete File",
            ..click("Button", "Yes")
        };
        let sure = vec!["Are you sure?".to_string()];
        let delete = Asked {
            texts: &sure,
            ..click("Button", "Delete")
        };
        let h = heard(Said::SpokenQuiet, "delete it", Some("t1"));
        for confirm in [yes, delete] {
            let mut w = Waivers::default();
            assert!(w.take(&h, &[Effect::Delete], &key));
            assert!(w.take(&h, &[Effect::Delete], &confirm));
            // One dialog for one delete, and no second delete.
            assert!(!w.take(&h, &[Effect::Delete], &confirm));
            assert!(!w.take(&h, &[Effect::Delete], &key));
        }
        // Backing out of the dialog is no press of it.
        assert_eq!(effect_of(&Asked { name: "No", ..yes }), None);
        // With no delete commanded the dialog is asked about.
        let mut w = Waivers::default();
        let other = heard(Said::SpokenQuiet, "tidy up", Some("t1"));
        assert!(!w.take(&other, &[Effect::Delete], &yes));
        // The dialog alone takes the waiver, and is owed no second one.
        let mut w = Waivers::default();
        assert!(w.take(&h, &[Effect::Delete], &yes));
        assert!(!w.take(&h, &[Effect::Delete], &yes));
        // What is owed does not outlive the sentence.
        let mut w = Waivers::default();
        assert!(w.take(&h, &[Effect::Delete], &key));
        assert!(!w.take(&other, &[Effect::Delete], &yes));
    }

    #[test]
    fn a_waiver_is_given_back_when_the_action_failed() {
        let send = click("Button", "Send");
        let h = heard(Said::SpokenQuiet, "send it", Some("t1"));
        let mut w = Waivers::default();
        assert!(w.take(&h, &[Effect::Send], &send));
        assert!(!w.take(&h, &[Effect::Send], &send));
        w.give_back(Effect::Send);
        assert!(w.take(&h, &[Effect::Send], &send));
        assert!(!w.take(&h, &[Effect::Send], &send));
        // Only that effect, and never more than the sentence gave.
        w.give_back(Effect::Delete);
        w.give_back(Effect::Send);
        w.give_back(Effect::Send);
        w.give_back(Effect::Send);
        assert!(w.take(&h, &[Effect::Send], &send));
        assert!(!w.take(&h, &[Effect::Send], &send));
        assert!(!w.take(&h, &[Effect::Delete], &press("Delete", "ListItem", "a")));
        // A failed delete awaits no dialog: the next try starts over.
        let key = press("Delete", "ListItem", "a.docx");
        let texts = vec!["Delete this file?".to_string()];
        let yes = Asked {
            texts: &texts,
            ..click("Button", "Yes")
        };
        let h = heard(Said::SpokenQuiet, "delete it", Some("t1"));
        let mut w = Waivers::default();
        assert!(w.take(&h, &[Effect::Delete], &key));
        w.give_back(Effect::Delete);
        assert!(w.take(&h, &[Effect::Delete], &key));
        assert!(w.take(&h, &[Effect::Delete], &yes));
        assert!(!w.take(&h, &[Effect::Delete], &yes));
    }

    #[test]
    fn starting_a_program_the_engine_called_risky_runs_a_command() {
        let open = |program| Asked {
            opens: true,
            program,
            ..Asked::default()
        };
        let h = |s| heard(Said::SpokenQuiet, s, Some("t"));
        let asks = Verdict::Asks(Some(Effect::Run));
        let risky = call(open("powershell.exe"), true, None);
        assert_eq!(risky.effects(), vec![Effect::Run]);
        let v = verdict(
            Ask::Floor,
            &h("open the report"),
            &risky,
            &mut Waivers::default(),
        );
        assert_eq!(v, asks);
        let v = verdict(
            Ask::Floor,
            &h("run the cleanup"),
            &risky,
            &mut Waivers::default(),
        );
        assert_eq!(v, Verdict::Goes(Some(BY_SENTENCE)));
        // The effect the engine gave on the body reads the same.
        let given = call(open("powershell.exe"), true, Some(Effect::Run));
        assert_eq!(given.effects(), vec![Effect::Run]);
        // An ordinary start is not on the floor.
        let plain = call(open("notepad.exe"), false, None);
        assert!(plain.effects().is_empty());
        // Only a start: a risky click has no effect by that alone.
        assert!(call(click("Button", "Save"), true, None)
            .effects()
            .is_empty());
    }

    #[test]
    fn a_declared_effect_only_adds_a_question() {
        let h = |s| heard(Said::SpokenQuiet, s, Some("t"));
        let mut w = Waivers::default();
        // A plain button the model says deletes.
        let ok = call(click("Button", "OK"), true, Some(Effect::Delete));
        assert_eq!(
            verdict(Ask::Floor, &h("tidy up"), &ok, &mut w),
            Verdict::Asks(Some(Effect::Delete))
        );
        assert_eq!(
            verdict(Ask::Floor, &h("delete them"), &ok, &mut w),
            Verdict::Goes(Some(BY_SENTENCE))
        );
        // Declaring none, or another effect, takes no question away.
        let send = |declared| call(click("Button", "Send"), true, declared);
        for declared in [None, Some(Effect::Run), Some(Effect::Send)] {
            let v = verdict(
                Ask::Floor,
                &h("tidy up"),
                &send(declared),
                &mut Waivers::default(),
            );
            assert_eq!(v, Verdict::Asks(Some(Effect::Send)), "{declared:?}");
        }
        // Both must be commanded.
        let both = send(Some(Effect::Delete));
        assert_eq!(both.effects(), vec![Effect::Send, Effect::Delete]);
        let v = verdict(Ask::Floor, &h("send it"), &both, &mut Waivers::default());
        assert_eq!(v, Verdict::Asks(Some(Effect::Send)));
        let v = verdict(
            Ask::Floor,
            &h("send it and delete the draft"),
            &both,
            &mut Waivers::default(),
        );
        assert_eq!(v, Verdict::Goes(Some(BY_SENTENCE)));
        assert_eq!(Effect::parse("none"), None);
        assert_eq!(Effect::parse(" Delete "), Some(Effect::Delete));
        assert_eq!(Effect::parse("format the disk"), None);
        for e in Effect::ALL {
            assert_eq!(Effect::parse(e.word()), Some(e));
        }
    }

    #[test]
    fn one_sentence_waives_one_action_for_each_effect() {
        let send = click("Button", "Send");
        let delete = press("Delete", "ListItem", "a.docx");
        let mut w = Waivers::default();
        let h = heard(Said::SpokenQuiet, "send it", Some("t1"));
        assert!(w.take(&h, &[Effect::Send], &send));
        assert!(!w.take(&h, &[Effect::Send], &send));
        assert!(!w.take(&h, &[Effect::Send], &send));
        // Another effect has a count of its own, but was not commanded.
        assert!(!w.take(&h, &[Effect::Delete], &delete));
        let both = heard(Said::Typed, "send it and delete the draft", Some("t2"));
        assert!(w.take(&both, &[Effect::Send], &send));
        assert!(w.take(&both, &[Effect::Delete], &delete));
        assert!(!w.take(&both, &[Effect::Delete], &delete));
        assert!(!w.take(&both, &[Effect::Send], &send));
    }

    #[test]
    fn the_count_follows_the_sentence_and_its_turn() {
        let send = click("Button", "Send");
        let mut w = Waivers::default();
        let h = |sentence, turn| heard(Said::SpokenQuiet, sentence, turn);
        assert!(w.take(&h("send it", Some("t1")), &[Effect::Send], &send));
        // Its turn over (the doer's report), the sentence gives no more.
        assert!(!w.take(&h("send it", None), &[Effect::Send], &send));
        // Said again, it is a new command.
        assert!(w.take(&h("send it", Some("t2")), &[Effect::Send], &send));
        assert!(!w.take(&h("send it", Some("t2")), &[Effect::Send], &send));
        // More said while it worked is joined, in a turn of its own: what
        // was counted off stays counted.
        let joined = "send it\nand open Teams";
        assert!(!w.take(&h(joined, Some("t3")), &[Effect::Send], &send));
        let two = "send it\nand open Teams\nsend the other too";
        assert!(w.take(&h(two, Some("t4")), &[Effect::Send], &send));
        assert!(!w.take(&h(two, Some("t4")), &[Effect::Send], &send));
        // Another sentence starts afresh.
        assert!(w.take(&h("send that one", Some("t5")), &[Effect::Send], &send));
    }

    #[test]
    fn only_the_human_s_own_voice_or_keys_waive() {
        let send = call(click("Button", "Send"), true, None);
        for (said, goes) in [
            (Said::Typed, true),
            (Said::SpokenQuiet, true),
            (Said::SpokenOverOutput, false),
        ] {
            assert_eq!(said.may_waive(), goes);
            for ask in [Ask::Floor, Ask::Unasked] {
                let h = heard(said, "send it", Some("t"));
                let v = verdict(ask, &h, &send, &mut Waivers::default());
                assert_eq!(
                    v == Verdict::Goes(Some(BY_SENTENCE)),
                    goes,
                    "{said:?} {ask:?}"
                );
            }
            // What is not on the floor is not asked whoever spoke.
            let save = call(press("Ctrl+S", "Document", ""), true, None);
            let h = heard(said, "", Some("t"));
            let v = verdict(Ask::Floor, &h, &save, &mut Waivers::default());
            assert_eq!(v, Verdict::Goes(Some(BY_FLOOR)));
        }
        // A sentence over the machine's own sound uses no waiver up.
        let mut w = Waivers::default();
        let over = heard(Said::SpokenOverOutput, "send it", Some("t"));
        assert_eq!(
            verdict(Ask::Floor, &over, &send, &mut w),
            Verdict::Asks(Some(Effect::Send))
        );
        let quiet = heard(Said::SpokenQuiet, "send it", Some("t"));
        assert_eq!(
            verdict(Ask::Floor, &quiet, &send, &mut w),
            Verdict::Goes(Some(BY_SENTENCE))
        );
    }

    #[test]
    fn the_question_is_built_from_local_facts_with_nothing_hidden() {
        let send = wording(Some(Effect::Send), &click("Button", "Send"), "Olk");
        assert_eq!(send.title, "Send this?");
        assert_eq!(send.line, "Send this? The button \"Send\" in Olk.");
        assert_eq!(send.spoken, send.line);
        let text = "hi\r\nthere\tyou\u{202E}\u{200B}\u{1B}";
        let chat = wording(
            Some(Effect::Send),
            &typed(text, true, "Document", "Type a message"),
            "Teams",
        );
        assert_eq!(
            chat.line,
            "Send this? Typing \"hi\u{23CE}there\u{21E5}you[U+202E][U+200B]\u{241B}\" into \
             \"Type a message\", then Enter in Teams."
        );
        assert!(chat
            .spoken
            .contains("hi (line break) there (tab) you (hidden character) "));
        assert!(!chat.spoken.contains('\u{202E}') && !chat.spoken.contains('\n'));
        let key = wording(
            Some(Effect::Delete),
            &press("Delete", "ListItem", "a.docx"),
            "Explorer",
        );
        assert_eq!(
            key.line,
            "Delete this? Pressing Delete in \"a.docx\" in Explorer."
        );
        let texts = vec!["Delete 3 items?".to_string()];
        let yes = Asked {
            texts: &texts,
            ..click("Button", "Yes")
        };
        let dialog = wording(Some(Effect::Delete), &yes, "Explorer");
        assert!(dialog
            .line
            .ends_with("in Explorer. The dialog says \"Delete 3 items?\"."));
        for (effect, title) in [
            (Effect::Pay, "Pay for this?"),
            (Effect::Delete, "Delete this?"),
            (Effect::Send, "Send this?"),
            (Effect::Run, "Run this?"),
        ] {
            assert_eq!(effect.title(), title);
        }
        assert_eq!(
            wording(None, &click("Button", "Save"), "").line,
            "Do this? The button \"Save\"."
        );
    }

    #[test]
    fn a_long_text_is_cut_and_what_is_left_out_is_counted() {
        let long = format!("{}\nrm -rf x", "a".repeat(100));
        let w = wording(
            Some(Effect::Run),
            &typed(&long, true, "Document", ""),
            "cmd",
        );
        assert!(w.spoken.contains(&format!(
            "{} (and 9 more characters, 1 of them line breaks or hidden)",
            "a".repeat(100)
        )));
        assert!(w
            .line
            .contains("(and 69 more characters, 1 of them line breaks or hidden)"));
        assert_eq!(visible("abc", 10, false), "abc");
        assert_eq!(visible("abcdef", 3, false), "abc (and 3 more characters)");
    }
}
