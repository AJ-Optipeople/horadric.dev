//! A wider judgement of what is risky than takeover's own `risk` and
//! `key_risk`. It asks nothing and refuses nothing of the Hireling's
//! (decided 2026-12-21). It says which of its actions the history keeps,
//! which end of a drag a question is about, and which words no reflex
//! acts on before the human's sentence is over.
//!
//! What to call:
//!
//! - [`risk`]`(deed, &around)`: why a click, typing or key press asks,
//!   none when it does not.
//! - [`is_risky_click`]`(name, control, automation_id)`: whether a click on
//!   one element asks, for a caller (a reflex) that knows nothing of the
//!   window around it. Never looser than [`risk`] for a click outside a
//!   dialog.
//! - [`is_risky_key`]`(chord, focus_control, focus_name, title)`: the same
//!   for a key pressed outside a dialog.
//! - [`commit_word`]`(text)`: the commit word a text holds, for anything
//!   that has only words (a spoken sentence, a button's label).
//!
//! Words are matched whole, in any case and with or without accents, so
//! "KØB NU", "Køb nu" and "Koeb nu" are one. Danish bends its verbs, so each
//! form that commits is listed rather than found by stem: "Betaler" asks,
//! "Betalingskort" does not.

use crate::remote::{Chord, Key};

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

/// Why the deed is risky, none when it is not.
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

    #[test]
    fn commit_word_reads_spoken_words() {
        assert_eq!(commit_word("ok send it"), Some("send"));
        assert_eq!(commit_word("køb den"), Some("køb"));
        assert_eq!(commit_word("log ud nu"), Some("log ud"));
        assert_eq!(commit_word("open the sender's mail"), None);
    }
}
