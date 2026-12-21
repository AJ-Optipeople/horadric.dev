//! The reflexes that reach past the window in front (docs/plan/skydive.md,
//! step 10): a web page, a search, a program from the Start menu, a key or
//! chord, and the plain window and browser commands one says all day.
//!
//! The first of the Hireling's real sentences (2026-12-15) were "Open
//! LinkedIn in a new browser window" and "I need you to go to LinkedIn.com
//! now", and none was a reflex: each went through two models in 18 to 97
//! s. These are, now.
//!
//! The same rules as the click reflexes: one reading or none. A sentence
//! that holds a second act ("open the mail from Anna and reply", "go to
//! settings and turn off notifications") is the talker's, and so is a
//! name that is no site, no program and no key.
//!
//! The allow rule for what a reflex opens or starts ([`may_open`],
//! [`may_start`]): a web address with http or https and a host with a known
//! ending, or an entry of the Start menu (its Apps folder, which holds the
//! Start menu's shortcuts and the Store apps, or the App Paths key) that
//! starts a program. Never a path or a command line as said: the grammar
//! takes no path at all, so a program is named only by what the Start menu
//! calls it, and a site only by an address the browser is handed whole.

use super::{
    ends, is, joined, norm, risky, starts, then_more, words_of, Word, FILLER, LEAD, PROGRAMS, TAIL,
};
use crate::desk_apps;

/// How the human wants a page opened.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fresh {
    /// As the browser opens what it is handed: a tab of its last window.
    Usual,
    /// "in a new tab".
    Tab,
    /// "in a new window", "i et nyt vindue".
    Window,
}

/// A command on the window in front, or on Windows itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Deed {
    Minimize,
    Maximize,
    ShowDesktop,
    NextTab,
    PreviousTab,
    NewTab,
    CloseTab,
    Reload,
    Forward,
    Copy,
    Cut,
    Paste,
    SelectAll,
    Undo,
    Redo,
    ZoomIn,
    ZoomOut,
    VolumeUp,
    VolumeDown,
    Mute,
    Screenshot,
}

impl Deed {
    /// The keys in takeover's notation, pressed in the window in front
    /// through the engine. None for a deed done on Windows itself.
    pub fn keys(self) -> Option<&'static str> {
        Some(match self {
            Deed::NextTab => "ctrl+tab",
            Deed::PreviousTab => "ctrl+shift+tab",
            Deed::NewTab => "ctrl+t",
            Deed::CloseTab => "ctrl+w",
            Deed::Reload => "f5",
            Deed::Forward => "alt+right",
            Deed::Copy => "ctrl+c",
            Deed::Cut => "ctrl+x",
            Deed::Paste => "ctrl+v",
            Deed::SelectAll => "ctrl+a",
            Deed::Undo => "ctrl+z",
            Deed::Redo => "ctrl+y",
            Deed::ZoomIn => "ctrl+plus",
            Deed::ZoomOut => "ctrl+minus",
            _ => return None,
        })
    }

    /// What was done, for the talker and the orb.
    pub fn said(self) -> &'static str {
        match self {
            Deed::Minimize => "minimized the window in front",
            Deed::Maximize => "maximized the window in front",
            Deed::ShowDesktop => "showed the desktop (Win+D)",
            Deed::NextTab => "went to the next tab (Ctrl+Tab)",
            Deed::PreviousTab => "went to the previous tab (Ctrl+Shift+Tab)",
            Deed::NewTab => "opened a new tab (Ctrl+T)",
            Deed::CloseTab => "closed the tab (Ctrl+W)",
            Deed::Reload => "reloaded (F5)",
            Deed::Forward => "went forward (Alt+Right)",
            Deed::Copy => "copied (Ctrl+C)",
            Deed::Cut => "cut (Ctrl+X)",
            Deed::Paste => "pasted (Ctrl+V)",
            Deed::SelectAll => "selected all (Ctrl+A)",
            Deed::Undo => "undid (Ctrl+Z)",
            Deed::Redo => "redid (Ctrl+Y)",
            Deed::ZoomIn => "zoomed in (Ctrl+Plus)",
            Deed::ZoomOut => "zoomed out (Ctrl+Minus)",
            Deed::VolumeUp => "turned the volume up",
            Deed::VolumeDown => "turned the volume down",
            Deed::Mute => "muted or unmuted the sound",
            Deed::Screenshot => "took a screenshot of the whole screen (Win+PrintScreen, saved in Pictures\\Screenshots)",
        }
    }
}

/// A command that reaches past the window in front.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command {
    /// A web page. `go` when said as "go to", which navigates a browser
    /// in front rather than opening another page.
    Site {
        url: String,
        fresh: Fresh,
        go: bool,
    },
    /// A search in the browser in front: "search for X". Not one with no
    /// browser in front, since in Outlook it means the mail.
    Search { query: String },
    /// A program by what the Start menu calls it, normalised.
    Launch(String),
    /// A key or chord in takeover's notation: "ctrl+s", "enter".
    Press(String),
    Window(Deed),
}

/// Said before a command, beside [`LEAD`].
const MORE_LEAD: &[&[&str]] = &[
    &["i", "need", "you", "to"],
    &["i", "need", "to"],
    &["i", "would", "like", "you", "to"],
    &["i", "would", "like", "to"],
    &["id", "like", "you", "to"],
    &["i", "wanna"],
    &["you", "can"],
    &["quickly"],
    &["jeg", "vil", "have", "dig", "til", "at"],
    &["jeg", "vil", "gerne", "have", "at", "du"],
    &["du", "må", "gerne"],
    &["du", "skal"],
    &["hurtigt"],
];

/// Said after a command, beside [`TAIL`].
const MORE_TAIL: &[&[&str]] = &[
    &["right", "now"],
    &["immediately"],
    &["quickly"],
    &["for", "me", "please"],
    &["med", "det", "samme"],
    &["hurtigt"],
];

fn strip_lead(mut ws: &[Word]) -> &[Word] {
    loop {
        // The longer phrasings first: "i need you to" before "i".
        match MORE_LEAD
            .iter()
            .chain(LEAD)
            .find(|p| starts(ws, p) && ws.len() > p.len())
        {
            Some(p) => ws = &ws[p.len()..],
            None => return ws,
        }
    }
}

fn strip_tail(mut ws: &[Word]) -> &[Word] {
    loop {
        // "right now" before "now".
        match MORE_TAIL
            .iter()
            .chain(TAIL)
            .find(|p| ends(ws, p) && ws.len() > p.len())
        {
            Some(p) => ws = &ws[..ws.len() - p.len()],
            None => return ws,
        }
    }
}

pub(super) const DEEDS: &[(Deed, &[&[&str]])] = &[
    (
        Deed::Minimize,
        &[
            &["minimize"],
            &["minimise"],
            &["minimize", "this"],
            &["minimize", "it"],
            &["minimize", "that"],
            &["minimize", "the", "window"],
            &["minimize", "this", "window"],
            &["minimise", "this"],
            &["minimise", "the", "window"],
            &["minimise", "this", "window"],
            &["minimer"],
            &["minimere"],
            &["minimere", "vinduet"],
            &["minimér"],
            &["minimer", "det"],
            &["minimer", "den"],
            &["minimer", "vinduet"],
            &["minimer", "det", "her", "vindue"],
            &["minimer", "vinduet", "her"],
        ],
    ),
    (
        Deed::Maximize,
        &[
            &["maximize"],
            &["maximise"],
            &["maximize", "this"],
            &["maximize", "it"],
            &["maximize", "the", "window"],
            &["maximize", "this", "window"],
            &["maximise", "this"],
            &["maximise", "the", "window"],
            &["maksimer"],
            &["maksimér"],
            &["maksimer", "det"],
            &["maksimer", "den"],
            &["maksimer", "vinduet"],
            &["maksimer", "vinduet", "her"],
            &["maksimere"],
            &["maksimere", "vinduet"],
        ],
    ),
    (
        Deed::ShowDesktop,
        &[
            &["show", "desktop"],
            &["show", "the", "desktop"],
            &["show", "me", "the", "desktop"],
            &["go", "to", "the", "desktop"],
            &["go", "to", "desktop"],
            &["minimize", "everything"],
            &["minimize", "all"],
            &["minimize", "all", "windows"],
            &["vis", "skrivebord"],
            &["vis", "skrivebordet"],
            &["vis", "mig", "skrivebordet"],
            &["gå", "til", "skrivebordet"],
            &["minimer", "alt"],
            &["minimer", "alle", "vinduer"],
        ],
    ),
    (
        Deed::NextTab,
        &[
            &["next", "tab"],
            &["the", "next", "tab"],
            &["go", "to", "the", "next", "tab"],
            &["go", "to", "next", "tab"],
            &["switch", "to", "the", "next", "tab"],
            &["switch", "to", "next", "tab"],
            &["tab", "right"],
            &["næste", "fane"],
            &["næste", "faneblad"],
            &["gå", "til", "næste", "fane"],
            &["gå", "til", "den", "næste", "fane"],
            &["skift", "til", "næste", "fane"],
        ],
    ),
    (
        Deed::PreviousTab,
        &[
            &["previous", "tab"],
            &["the", "previous", "tab"],
            &["go", "to", "the", "previous", "tab"],
            &["go", "to", "previous", "tab"],
            &["switch", "to", "the", "previous", "tab"],
            &["switch", "to", "previous", "tab"],
            &["tab", "left"],
            &["forrige", "fane"],
            &["forrige", "faneblad"],
            &["gå", "til", "forrige", "fane"],
            &["gå", "til", "den", "forrige", "fane"],
            &["skift", "til", "forrige", "fane"],
        ],
    ),
    (
        Deed::NewTab,
        &[
            &["new", "tab"],
            &["a", "new", "tab"],
            &["open", "a", "new", "tab"],
            &["open", "new", "tab"],
            &["open", "up", "a", "new", "tab"],
            &["ny", "fane"],
            &["en", "ny", "fane"],
            &["åbn", "en", "ny", "fane"],
            &["åbn", "ny", "fane"],
            &["åbn", "et", "nyt", "faneblad"],
            &["nyt", "faneblad"],
        ],
    ),
    (
        Deed::CloseTab,
        &[
            &["close", "tab"],
            &["close", "the", "tab"],
            &["close", "this", "tab"],
            &["close", "that", "tab"],
            &["close", "the", "current", "tab"],
            &["luk", "fanen"],
            &["luk", "fane"],
            &["luk", "denne", "fane"],
            &["luk", "fanen", "her"],
            &["luk", "fanebladet"],
        ],
    ),
    (
        Deed::Reload,
        &[
            &["reload"],
            &["refresh"],
            &["reload", "the", "page"],
            &["refresh", "the", "page"],
            &["reload", "this", "page"],
            &["refresh", "this", "page"],
            &["reload", "page"],
            &["refresh", "page"],
            &["reload", "it"],
            &["refresh", "it"],
            &["genindlæs"],
            &["genindlæs", "siden"],
            &["opdater", "siden"],
            &["opdatér", "siden"],
            &["genindlæs", "siden", "her"],
        ],
    ),
    (
        Deed::Forward,
        &[
            &["go", "forward"],
            &["navigate", "forward"],
            &["go", "forward", "a", "page"],
            &["go", "forward", "one", "page"],
            &["page", "forward"],
            &["frem"],
            &["gå", "frem"],
            &["gå", "fremad"],
            &["en", "side", "frem"],
        ],
    ),
    (
        Deed::Copy,
        &[
            &["copy"],
            &["copy", "this"],
            &["copy", "that"],
            &["copy", "it"],
            &["copy", "the", "selection"],
            &["kopier"],
            &["kopiér"],
            &["kopier", "det"],
            &["kopiér", "det"],
            &["kopier", "det", "her"],
        ],
    ),
    (
        Deed::Cut,
        &[
            &["cut"],
            &["cut", "this"],
            &["cut", "that"],
            &["cut", "it"],
            &["klip"],
            &["klip", "ud"],
            &["klip", "det", "ud"],
        ],
    ),
    (
        Deed::Paste,
        &[
            &["paste"],
            &["paste", "it"],
            &["paste", "that"],
            &["paste", "this"],
            &["paste", "it", "here"],
            &["sæt", "ind"],
            &["sæt", "det", "ind"],
            &["indsæt"],
            &["indsæt", "det"],
        ],
    ),
    (
        Deed::SelectAll,
        &[
            &["select", "all"],
            &["select", "everything"],
            &["select", "all", "of", "it"],
            &["marker", "alt"],
            &["markér", "alt"],
            &["vælg", "alt"],
            &["marker", "det", "hele"],
        ],
    ),
    (
        Deed::Undo,
        &[
            &["undo"],
            &["undo", "that"],
            &["undo", "this"],
            &["undo", "it"],
            &["fortryd"],
            &["fortryd", "det"],
            &["fortryd", "det", "der"],
        ],
    ),
    (
        Deed::Redo,
        &[
            &["redo"],
            &["redo", "that"],
            &["redo", "it"],
            &["annuller", "fortryd"],
            &["annullér", "fortryd"],
            &["gør", "det", "igen"],
        ],
    ),
    (
        Deed::ZoomIn,
        &[
            &["zoom", "in"],
            &["zoom", "in", "a", "bit"],
            &["zoom", "in", "more"],
            &["zoom", "ind"],
            &["zoom", "mere", "ind"],
            &["forstør"],
        ],
    ),
    (
        Deed::ZoomOut,
        &[
            &["zoom", "out"],
            &["zoom", "out", "a", "bit"],
            &["zoom", "out", "more"],
            &["zoom", "ud"],
            &["zoom", "mere", "ud"],
            &["formindsk"],
        ],
    ),
    (
        Deed::VolumeUp,
        &[
            &["volume", "up"],
            &["turn", "the", "volume", "up"],
            &["turn", "up", "the", "volume"],
            &["turn", "volume", "up"],
            &["turn", "it", "up"],
            &["louder"],
            &["skru", "op"],
            &["skru", "op", "for", "lyden"],
            &["skru", "lyden", "op"],
            &["lyd", "op"],
            &["lydstyrke", "op"],
            &["højere", "lyd"],
        ],
    ),
    (
        Deed::VolumeDown,
        &[
            &["volume", "down"],
            &["turn", "the", "volume", "down"],
            &["turn", "down", "the", "volume"],
            &["turn", "volume", "down"],
            &["turn", "it", "down"],
            &["quieter"],
            &["skru", "ned"],
            &["skru", "ned", "for", "lyden"],
            &["skru", "lyden", "ned"],
            &["lyd", "ned"],
            &["lydstyrke", "ned"],
            &["lavere", "lyd"],
        ],
    ),
    (
        Deed::Mute,
        // Not a bare "mute": said to the Hireling it may mean its own
        // microphone, which the orb mutes.
        &[
            &["mute", "the", "sound"],
            &["mute", "sound"],
            &["mute", "the", "volume"],
            &["mute", "volume"],
            &["mute", "the", "audio"],
            &["mute", "audio"],
            &["mute", "the", "speakers"],
            &["unmute", "the", "sound"],
            &["unmute", "sound"],
            &["sluk", "lyden"],
            &["slå", "lyden", "fra"],
            &["lyden", "fra"],
            &["tænd", "lyden"],
            &["slå", "lyden", "til"],
        ],
    ),
    (
        Deed::Screenshot,
        &[
            &["screenshot"],
            &["screen", "shot"],
            &["take", "a", "screenshot"],
            &["take", "screenshot"],
            &["take", "a", "screen", "shot"],
            &["make", "a", "screenshot"],
            &["capture", "the", "screen"],
            &["print", "screen"],
            &["skærmbillede"],
            &["tag", "et", "skærmbillede"],
            &["tag", "skærmbillede"],
            &["tage", "et", "skærmbillede"],
            &["lav", "et", "skærmbillede"],
            &["skærmprint"],
            &["tag", "et", "skærmprint"],
        ],
    ),
];

pub(super) const PRESS: &[&[&str]] = &[
    &["press", "on"],
    &["press"],
    &["hit"],
    &["push"],
    &["tryk", "på"],
    &["tryk"],
    &["trykke", "på"],
    &["trykker", "på"],
];

/// A modifier as said, in takeover's notation. The Windows key is left
/// out on purpose: its chords act on Windows, which the engine refuses.
fn modifier(w: &str) -> Option<&'static str> {
    Some(match w {
        "control" | "ctrl" | "kontrol" | "ctl" | "strg" => "ctrl",
        "shift" | "skift" => "shift",
        "alt" => "alt",
        _ => return None,
    })
}

/// A key as said, in takeover's notation, and how many words it took.
fn key_said(ws: &[&str]) -> Option<(String, usize)> {
    let two = |a: &str, b: &str| ws.len() >= 2 && ws[0] == a && ws[1] == b;
    if two("page", "up") || two("side", "op") {
        return Some(("pageup".into(), 2));
    }
    if two("page", "down") || two("side", "ned") {
        return Some(("pagedown".into(), 2));
    }
    if two("back", "space") {
        return Some(("backspace".into(), 2));
    }
    if two("space", "bar") {
        return Some(("space".into(), 2));
    }
    if two("print", "screen") {
        return Some(("printscreen".into(), 2));
    }
    for (a, b, key) in [
        ("arrow", "up", "up"),
        ("up", "arrow", "up"),
        ("arrow", "down", "down"),
        ("down", "arrow", "down"),
        ("arrow", "left", "left"),
        ("left", "arrow", "left"),
        ("arrow", "right", "right"),
        ("right", "arrow", "right"),
        ("pil", "op", "up"),
        ("pil", "ned", "down"),
        ("pil", "venstre", "left"),
        ("pil", "højre", "right"),
    ] {
        if two(a, b) {
            return Some((key.into(), 2));
        }
    }
    let w = *ws.first()?;
    if ws.len() >= 2 && w == "f" {
        // "F 5", as a recogniser may write it.
        if let Ok(n) = ws[1].parse::<u8>() {
            return (1..=12).contains(&n).then(|| (format!("f{n}"), 2));
        }
    }
    let key = match w {
        "enter" | "return" | "retur" => "enter",
        "escape" | "esc" | "escape-tasten" => "escape",
        "tab" | "tabulator" => "tab",
        "space" | "spacebar" | "mellemrum" | "mellemrumstasten" => "space",
        "backspace" | "tilbagetast" => "backspace",
        "delete" | "del" | "slet" => "delete",
        "insert" => "insert",
        "home" => "home",
        "end" => "end",
        "up" => "up",
        "down" => "down",
        "left" => "left",
        "right" => "right",
        "pageup" => "pageup",
        "pagedown" => "pagedown",
        "plus" => "plus",
        "minus" => "minus",
        _ => {
            if let Some(n) = w.strip_prefix('f').and_then(|n| n.parse::<u8>().ok()) {
                return (1..=12).contains(&n).then(|| (format!("f{n}"), 1));
            }
            let mut cs = w.chars();
            return match (cs.next(), cs.next()) {
                (Some(c), None) if c.is_ascii_alphanumeric() => Some((c.to_string(), 1)),
                _ => None,
            };
        }
    };
    Some((key.into(), 1))
}

/// Words that may end a key's name and say nothing more: "the enter key",
/// "enter-tasten".
const KEY_TAIL: &[&str] = &["key", "button", "tast", "tasten", "knap", "knappen"];

/// The chord `ws` says, all of it, or None. `bare` when no verb was said,
/// and then a modifier is needed, so a lone "enter" or "a" is not a key.
fn chord(ws: &[&str], bare: bool) -> Option<String> {
    let mut ws: Vec<&str> = ws.to_vec();
    while ws.first().is_some_and(|w| matches!(*w, "the" | "a" | "på")) {
        ws.remove(0);
    }
    while ws.len() > 1 && ws.last().is_some_and(|w| KEY_TAIL.contains(w)) {
        ws.pop();
    }
    let mut mods: Vec<&'static str> = Vec::new();
    let mut i = 0;
    while i < ws.len() {
        if let Some(m) = modifier(ws[i]) {
            if mods.contains(&m) {
                return None;
            }
            mods.push(m);
            i += 1;
            // "control plus s": the plus only joins, unless it is the key.
            if i + 1 < ws.len() && ws[i] == "plus" {
                i += 1;
            }
            continue;
        }
        break;
    }
    let (key, took) = key_said(&ws[i..])?;
    if i + took != ws.len() || (bare && mods.is_empty()) {
        return None;
    }
    // Ctrl+Alt+Delete is Windows' own, and no program's to press.
    if mods.contains(&"ctrl") && mods.contains(&"alt") && key == "delete" {
        return None;
    }
    let mut out = mods.join("+");
    if !out.is_empty() {
        out.push('+');
    }
    out.push_str(&key);
    Some(out)
}

/// Said for the web, not for the window in front: never a reflex. The
/// talker finds it out itself with its web tools and says the answer
/// (decided 2026-12-21), where this reflex put a page of results on the
/// human's screen for them to read.
pub(super) const SEARCH_WEB: &[&[&str]] = &[
    &["look", "up"],
    &["slå", "op"],
    &["search", "the", "web", "for"],
    &["search", "the", "internet", "for"],
    &["search", "online", "for"],
    &["search", "google", "for"],
    &["search", "on", "google", "for"],
    &["do", "a", "google", "search", "for"],
    &["google", "search", "for"],
    &["google", "search"],
    &["google", "for"],
    &["google", "efter"],
    &["google"],
    &["søg", "på", "google", "efter"],
    &["søg", "på", "nettet", "efter"],
    &["søg", "på", "internettet", "efter"],
];

pub(super) const SEARCH: &[&[&str]] = &[
    &["search", "for"],
    &["do", "a", "search", "for"],
    &["search"],
    &["søg", "efter"],
    &["søg", "på"],
    &["søg"],
];

/// A search's end that says the page or program in front, not the web.
const HERE: &[&[&str]] = &[
    &["on", "this", "page"],
    &["on", "the", "page"],
    &["in", "this", "page"],
    &["here"],
    &["in", "this", "document"],
    &["in", "the", "document"],
    &["in", "my", "mail"],
    &["in", "my", "email"],
    &["in", "my", "inbox"],
    &["in", "outlook"],
    &["på", "siden"],
    &["på", "denne", "side"],
    &["her"],
    &["i", "dokumentet"],
    &["i", "min", "mail"],
    &["i", "indbakken"],
];

/// The verbs that open a page: `true` for those that go there, which
/// navigate a browser in front.
pub(super) const SITE_VERBS: &[(&[&str], bool)] = &[
    (&["open", "up"], false),
    (&["open"], false),
    (&["pull", "up"], false),
    (&["bring", "up"], false),
    (&["load"], false),
    (&["åbn"], false),
    (&["åben"], false),
    (&["åbne"], false),
    (&["go", "to"], true),
    (&["navigate", "to"], true),
    (&["take", "me", "to"], true),
    (&["visit"], true),
    (&["head", "to"], true),
    (&["browse", "to"], true),
    (&["gå", "til"], true),
    (&["gå", "lige", "til"], true),
    (&["gå", "lige", "ind", "på"], true),
    (&["gå", "ind", "på"], true),
    (&["gå", "på"], true),
    (&["tag", "mig", "til"], true),
    (&["besøg"], true),
];

/// How a page is to be opened, said at the end.
const FRESH: &[(&[&str], Fresh)] = &[
    (&["in", "a", "new", "browser", "window"], Fresh::Window),
    (&["in", "a", "new", "window"], Fresh::Window),
    (&["in", "new", "window"], Fresh::Window),
    (&["in", "a", "separate", "window"], Fresh::Window),
    (&["in", "another", "window"], Fresh::Window),
    (&["in", "a", "new", "browser", "tab"], Fresh::Tab),
    (&["in", "a", "new", "tab"], Fresh::Tab),
    (&["in", "new", "tab"], Fresh::Tab),
    (&["in", "another", "tab"], Fresh::Tab),
    (&["in", "the", "browser"], Fresh::Usual),
    (&["in", "my", "browser"], Fresh::Usual),
    (&["in", "a", "browser"], Fresh::Usual),
    (&["in", "the", "web", "browser"], Fresh::Usual),
    (&["i", "et", "nyt", "vindue"], Fresh::Window),
    (&["i", "nyt", "vindue"], Fresh::Window),
    (&["i", "et", "nyt", "browservindue"], Fresh::Window),
    (&["i", "et", "andet", "vindue"], Fresh::Window),
    (&["i", "en", "ny", "fane"], Fresh::Tab),
    (&["i", "ny", "fane"], Fresh::Tab),
    (&["i", "et", "nyt", "faneblad"], Fresh::Tab),
    (&["i", "browseren"], Fresh::Usual),
    (&["i", "en", "browser"], Fresh::Usual),
];

/// Said after a site's name and saying nothing more of it.
const SITE_WORDS: &[&str] = &[
    "website",
    "site",
    "homepage",
    "page",
    "webpage",
    "hjemmeside",
    "hjemmesiden",
    "side",
    "siden",
    "hjemmesides",
];

/// Well known sites by the name said for them, spaces left out, so
/// "Linked In" is LinkedIn. Programs of the same name (Outlook, Teams,
/// Spotify, WhatsApp, Slack, Claude) are not here: "open Outlook" is the
/// program.
const SITES: &[(&str, &str)] = &[
    ("linkedin", "https://www.linkedin.com"),
    ("youtube", "https://www.youtube.com"),
    ("youtubemusic", "https://music.youtube.com"),
    ("gmail", "https://mail.google.com"),
    ("googlemail", "https://mail.google.com"),
    ("github", "https://github.com"),
    ("google", "https://www.google.com"),
    ("googlemaps", "https://maps.google.com"),
    ("googledrive", "https://drive.google.com"),
    ("googledocs", "https://docs.google.com"),
    ("googlesheets", "https://sheets.google.com"),
    ("googlecalendar", "https://calendar.google.com"),
    ("googletranslate", "https://translate.google.com"),
    ("facebook", "https://www.facebook.com"),
    ("instagram", "https://www.instagram.com"),
    ("twitter", "https://x.com"),
    ("reddit", "https://www.reddit.com"),
    ("wikipedia", "https://www.wikipedia.org"),
    ("netflix", "https://www.netflix.com"),
    ("amazon", "https://www.amazon.com"),
    ("chatgpt", "https://chatgpt.com"),
    ("stackoverflow", "https://stackoverflow.com"),
    ("hackernews", "https://news.ycombinator.com"),
    ("bing", "https://www.bing.com"),
    ("duckduckgo", "https://duckduckgo.com"),
    ("hotmail", "https://outlook.live.com"),
    ("pinterest", "https://www.pinterest.com"),
    ("tiktok", "https://www.tiktok.com"),
    ("twitch", "https://www.twitch.tv"),
    ("ebay", "https://www.ebay.com"),
    ("eboks", "https://www.e-boks.dk"),
];

/// The endings a host may have, for a name said without `http`: the
/// common ones, and none that is also a common file's ending (md, zip,
/// mov, py, sh, rs, pl), so "open notes.md" is not a site.
const TLDS: &[&str] = &[
    "com", "net", "org", "io", "dev", "ai", "app", "co", "dk", "se", "no", "de", "uk", "eu", "fr",
    "nl", "es", "it", "fi", "is", "be", "at", "ch", "ie", "us", "ca", "au", "nz", "jp", "in",
    "info", "me", "tv", "gov", "edu", "ly", "gg", "xyz", "so", "to", "fm", "cloud", "tech",
    "online", "site", "shop", "page", "blog", "news", "biz",
];

const LONGEST_SITE: usize = 4;
const LONGEST_APP: usize = 4;
const LONGEST_QUERY: usize = 16;

/// Verbs that start a second act after a join in a search, beside the
/// click reflexes' own ([`then_more`]): "search for flights and book one".
const MORE_ACTS: &[&str] = &[
    "reply",
    "answer",
    "forward",
    "book",
    "buy",
    "order",
    "pay",
    "sign",
    "go",
    "start",
    "press",
    "search",
    "google",
    "play",
    "download",
    "install",
    "read",
    "tell",
    "show",
    "svar",
    "videresend",
    "køb",
    "bestil",
    "betal",
    "gå",
    "tryk",
    "søg",
    "spil",
    "hent",
    "installer",
    "læs",
    "fortæl",
];

fn more_acts(ws: &[Word]) -> bool {
    then_more(ws)
        || ws.windows(2).any(|p| {
            super::JOINS.contains(&p[0].w.as_str()) && MORE_ACTS.contains(&p[1].w.as_str())
        })
}

/// The command `text` says among these, None when it says none.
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
    for (deed, said) in DEEDS {
        if said.iter().any(|p| is(ws, p)) {
            return Some(Command::Window(*deed));
        }
    }
    let plain: Vec<&str> = ws.iter().map(|w| w.w.as_str()).collect();
    if let Some(p) = PRESS.iter().find(|p| starts(ws, p) && ws.len() > p.len()) {
        // "press Reply" is a click, the click reflex's.
        return chord(&plain[p.len()..], false).map(Command::Press);
    }
    if let Some(c) = chord(&plain, true) {
        return Some(Command::Press(c));
    }
    if SEARCH_WEB.iter().any(|p| starts(ws, p) && ws.len() > p.len()) {
        return None;
    }
    if let Some(p) = SEARCH.iter().find(|p| starts(ws, p) && ws.len() > p.len()) {
        return search(text, &ws[p.len()..]);
    }
    if let Some(p) = START.iter().find(|p| starts(ws, p) && ws.len() > p.len()) {
        let rest = &ws[p.len()..];
        return site(text, rest, false).or_else(|| app_name(text, rest).map(Command::Launch));
    }
    if let Some((p, go)) = SITE_VERBS
        .iter()
        .find(|(p, _)| starts(ws, p) && ws.len() > p.len())
    {
        let rest = &ws[p.len()..];
        if let Some(r) = site(text, rest, *go) {
            return Some(r);
        }
        // "open Notepad" may be an element as well as a program: the click
        // reflex looks in the window first and starts the program only
        // when nothing there answers. "open the Notepad app" is said for
        // the program.
        if matches!(p[0], "open" | "åbn" | "åben" | "åbne") {
            return app_said(text, rest);
        }
        return None;
    }
    None
}

pub(super) const START: &[&[&str]] = &[
    &["start", "up"],
    &["start"],
    &["launch"],
    &["fire", "up"],
    &["boot", "up"],
    &["starte"],
    &["åbn", "programmet"],
    &["open", "the", "program"],
    &["open", "the", "app"],
];

/// Said after a program's name: "the Notepad app".
const APP_WORDS: &[&str] = &[
    "app",
    "application",
    "program",
    "appen",
    "programmet",
    "applikationen",
];

/// "open the Notepad app": a program, said as one.
fn app_said(text: &str, ws: &[Word]) -> Option<Command> {
    let last = ws.last()?;
    if ws.len() < 2 || !APP_WORDS.contains(&last.w.as_str()) {
        return None;
    }
    app_name(text, &ws[..ws.len() - 1]).map(Command::Launch)
}

/// A program's name from what followed the verb: plain words only, no
/// path, no join, a few words at most.
fn app_name(text: &str, ws: &[Word]) -> Option<String> {
    let ws = articles(ws);
    let ws = match ws.last() {
        Some(l) if ws.len() > 1 && APP_WORDS.contains(&l.w.as_str()) => &ws[..ws.len() - 1],
        _ => ws,
    };
    if ws.is_empty() || ws.len() > LONGEST_APP || joined(ws) {
        return None;
    }
    let raw = raw_from(text, ws.first()?, ws.last()?);
    if raw.contains(['\\', '/', ':', '%', '"', '<', '>', '|', '*', '?']) {
        return None;
    }
    let name = ws
        .iter()
        .map(|w| w.w.as_str())
        .collect::<Vec<_>>()
        .join(" ");
    Some(name)
}

fn articles(mut ws: &[Word]) -> &[Word] {
    const ARTICLES: &[&str] = &[
        "the", "a", "an", "my", "den", "det", "en", "et", "min", "mit",
    ];
    while ws.first().is_some_and(|w| ARTICLES.contains(&w.w.as_str())) {
        ws = &ws[1..];
    }
    ws
}

/// The text as written from word `a` to the end of the token word `b`
/// stands in, so an address keeps its dots and its case.
fn raw_from<'t>(text: &'t str, a: &Word, b: &Word) -> &'t str {
    let end = text[b.at..]
        .find(char::is_whitespace)
        .map_or(text.len(), |i| b.at + i);
    &text[a.at..end]
}

fn search(text: &str, ws: &[Word]) -> Option<Command> {
    if more_acts(ws) || ws.len() > LONGEST_QUERY {
        return None;
    }
    if HERE.iter().any(|h| ends(ws, h)) {
        return None;
    }
    let query = raw_from(text, ws.first()?, ws.last()?);
    let query = query
        .trim()
        .trim_end_matches(['.', '!', '?', ','])
        .trim_matches(['"', '\u{201c}', '\u{201d}'])
        .trim();
    (!query.is_empty()).then(|| Command::Search {
        query: query.to_string(),
    })
}

fn site(text: &str, ws: &[Word], go: bool) -> Option<Command> {
    let mut ws = ws;
    let mut fresh = Fresh::Usual;
    if let Some((p, f)) = FRESH
        .iter()
        .find(|(p, _)| ends(ws, p) && ws.len() > p.len())
    {
        ws = &ws[..ws.len() - p.len()];
        fresh = *f;
    }
    let ws = articles(ws);
    if ws.is_empty() || joined(ws) {
        return None;
    }
    let url = site_url(text, ws)?;
    // A new tab or window is no navigation of the one in front.
    let go = go && fresh == Fresh::Usual;
    Some(Command::Site { url, fresh, go })
}

/// The address `ws` names: one written whole, one spelled out with
/// "dot", or a well known site by name.
fn site_url(text: &str, ws: &[Word]) -> Option<String> {
    let raw = raw_from(text, ws.first()?, ws.last()?);
    let tokens: Vec<&str> = raw.split_whitespace().collect();
    if tokens.len() == 1 {
        if let Some(u) = url_of(tokens[0]) {
            return Some(u);
        }
    }
    if tokens.len() <= 6 {
        if let Some(u) = spelled(&tokens) {
            return Some(u);
        }
    }
    let mut names: Vec<&str> = ws.iter().map(|w| w.w.as_str()).collect();
    while names.len() > 1 && names.last().is_some_and(|w| SITE_WORDS.contains(w)) {
        names.pop();
    }
    if names.len() > LONGEST_SITE {
        return None;
    }
    let key: String = names.concat();
    let found = |k: &str| {
        SITES
            .iter()
            .find(|(n, _)| *n == k)
            .map(|(_, u)| u.to_string())
    };
    found(&key).or_else(|| {
        // "LinkedIn's website".
        (names.len() < ws.len()).then(|| key.strip_suffix('s').and_then(found))?
    })
}

/// "linkedin dot com", "dr punktum dk": an address said a part at a time.
fn spelled(tokens: &[&str]) -> Option<String> {
    let low: Vec<String> = tokens
        .iter()
        .map(|t| t.trim_end_matches(['.', ',', '!', '?']).to_lowercase())
        .collect();
    let dot = |t: &str| matches!(t, "dot" | "punktum" | "punkt");
    if !low.iter().any(|t| dot(t)) {
        return None;
    }
    let mut host = String::new();
    for t in &low {
        if dot(t) {
            host.push('.');
        } else if t
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '.')
        {
            host.push_str(t);
        } else {
            return None;
        }
    }
    url_of(&host)
}

/// The address a token written as one is, None when it is none: http or
/// https only, a host with a known ending unless the scheme was written.
pub fn url_of(token: &str) -> Option<String> {
    let t = token
        .trim_matches(['"', '\'', '<', '>', '(', ')', '\u{201c}', '\u{201d}'])
        .trim_end_matches(['.', ',', '!', '?', ';', ':']);
    let lower = t.to_ascii_lowercase();
    let (scheme, rest, written) = if lower.starts_with("https://") {
        ("https", &t[8..], true)
    } else if lower.starts_with("http://") {
        ("http", &t[7..], true)
    } else if lower.contains("://") || lower.contains(':') {
        return None;
    } else {
        ("https", t, false)
    };
    let cut = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let host = rest[..cut].to_ascii_lowercase();
    let host = host.trim_end_matches('.');
    let path = &rest[cut..];
    if !host_ok(host, written) {
        return None;
    }
    let url = format!("{scheme}://{host}{path}");
    may_open(&url).then_some(url)
}

fn host_ok(host: &str, written: bool) -> bool {
    let labels: Vec<&str> = host.split('.').collect();
    if labels.len() < 2 || host.len() > 253 {
        return false;
    }
    let label_ok = |l: &&str| {
        !l.is_empty()
            && l.len() <= 63
            && !l.starts_with('-')
            && !l.ends_with('-')
            && l.chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
    };
    if !labels.iter().all(label_ok) {
        return false;
    }
    let end = labels[labels.len() - 1];
    if written {
        end.len() >= 2 && end.chars().all(|c| c.is_ascii_lowercase())
    } else {
        TLDS.contains(&end)
    }
}

/// The allow rule for a page a reflex opens: http or https, a host of
/// plain labels, nothing that could be read as a second argument or a
/// login (no space, quote, backslash or `@`), and not too long.
pub fn may_open(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    let rest = match lower
        .strip_prefix("https://")
        .or_else(|| lower.strip_prefix("http://"))
    {
        Some(r) => r,
        None => return false,
    };
    if url.len() > 2048
        || url.chars().any(|c| {
            c.is_whitespace()
                || c.is_control()
                || matches!(
                    c,
                    '"' | '\'' | '`' | '\\' | '<' | '>' | '^' | '{' | '}' | '|' | '@'
                )
                || !c.is_ascii()
        })
    {
        return false;
    }
    let cut = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    host_ok(&rest[..cut], true)
}

/// The page that searches the web for `query`. Google, which the human
/// meant by "google X" and is most people's default; the browser's own
/// default is not to be had from outside it.
pub fn search_url(query: &str) -> String {
    let mut q = String::new();
    for b in query.trim().bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                q.push(b as char)
            }
            b' ' => q.push('+'),
            _ => q.push_str(&format!("%{b:02X}")),
        }
    }
    format!("https://www.google.com/search?q={q}")
}

/// A web address as the human would read it: no scheme, no `www.`, no
/// slash at the end.
pub fn shown_url(url: &str) -> String {
    let u = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))
        .unwrap_or(url);
    let u = u.strip_prefix("www.").unwrap_or(u);
    u.trim_end_matches('/').to_string()
}

/// A browser, by its family's command line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Browser {
    /// Chrome, Edge, Brave, Vivaldi, Opera, Arc: `--new-window`.
    Chromium,
    /// `-new-window`.
    Firefox,
}

/// The browser program `exe` (a file name or a path) is, None for any
/// other program.
pub fn browser_of(exe: &str) -> Option<Browser> {
    let stem = desk_apps::process_name(exe);
    let stem = stem.strip_suffix(".exe").unwrap_or(&stem);
    match stem {
        "chrome" | "msedge" | "brave" | "vivaldi" | "opera" | "launcher" | "arc" | "chromium" => {
            // Opera's is called launcher.exe; any other launcher is not a
            // browser.
            (stem != "launcher" || exe.to_ascii_lowercase().contains("opera"))
                .then_some(Browser::Chromium)
        }
        "firefox" | "librewolf" | "waterfox" => Some(Browser::Firefox),
        _ => None,
    }
}

/// A browser's name as said.
pub fn browser_name(exe: &str) -> String {
    let stem = desk_apps::process_name(exe);
    let stem = stem.strip_suffix(".exe").unwrap_or(&stem).to_string();
    match stem.as_str() {
        "msedge" => "Edge".into(),
        "chrome" => "Chrome".into(),
        "firefox" => "Firefox".into(),
        "brave" => "Brave".into(),
        "vivaldi" => "Vivaldi".into(),
        "launcher" => "Opera".into(),
        _ => stem,
    }
}

/// The arguments that open `url` in a new window of `b`. The address is
/// one argument after the switch, and [`may_open`] holds it to one.
pub fn new_window_args(b: Browser, url: &str) -> Vec<String> {
    let switch = match b {
        Browser::Chromium => "--new-window",
        Browser::Firefox => "-new-window",
    };
    vec![switch.to_string(), url.to_string()]
}

/// The program a registered command line starts (`"C:\..\chrome.exe"
/// --single-argument %1`): its first argument, when that is an absolute
/// path to an .exe.
pub fn exe_of_command(command: &str) -> Option<String> {
    let c = command.trim();
    let exe = match c.strip_prefix('"') {
        Some(rest) => rest.split('"').next()?,
        None => {
            let low = c.to_ascii_lowercase();
            let end = low.find(".exe")? + 4;
            &c[..end]
        }
    };
    let low = exe.to_ascii_lowercase();
    let absolute = exe.len() > 3 && exe.as_bytes()[1] == b':' && exe.as_bytes()[2] == b'\\';
    (absolute && low.ends_with(".exe")).then(|| exe.to_string())
}

/// How a Start menu entry starts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Starts {
    /// By its id in the Start menu's Apps folder, as
    /// `shell:AppsFolder\<id>`: a Store app's AppUserModelID, a
    /// shortcut's id, or the program a shortcut starts.
    Folder(String),
    /// A program the App Paths key names, by its full path.
    Exe(String),
}

/// A program the Start menu offers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StartApp {
    /// What the Start menu calls it: "Notepad", "Lommeregner".
    pub name: String,
    pub how: Starts,
}

/// Files a Start menu shortcut may start that are no program, or a
/// program that runs whatever it is handed.
const NOT_PROGRAMS: &[&str] = &[
    ".bat",
    ".cmd",
    ".ps1",
    ".vbs",
    ".vbe",
    ".js",
    ".jse",
    ".wsf",
    ".wsh",
    ".msi",
    ".msc",
    ".reg",
    ".hta",
    ".scr",
    ".url",
    ".lnk",
    ".txt",
    ".pdf",
    ".chm",
    ".htm",
    ".html",
    ".rtf",
    ".doc",
    ".docx",
    ".ini",
    ".appref-ms",
    ".com",
    ".cpl",
    ".jar",
    ".py",
];

/// The allow rule for a program a reflex starts: an entry of the Start
/// menu that starts a program, never Horadric itself, and none whose name
/// is a risky word ("Uninstall X", "Reset Y").
pub fn may_start(app: &StartApp) -> bool {
    if risky(&app.name).is_some() || desk_apps::own_refusal(&app.name).is_some() {
        return false;
    }
    let ends_in = |s: &str, list: &[&str]| {
        let low = s.to_ascii_lowercase();
        list.iter().any(|e| low.ends_with(e))
    };
    match &app.how {
        Starts::Folder(id) => {
            let id = id.trim();
            if id.is_empty() || desk_apps::own_refusal(id).is_some() {
                return false;
            }
            let pathish = id.contains(['\\', '/', ':']);
            if pathish {
                ends_in(id, &[".exe"]) && !id.to_ascii_lowercase().starts_with("http")
            } else {
                !ends_in(id, NOT_PROGRAMS)
            }
        }
        Starts::Exe(path) => {
            let b = path.as_bytes();
            let absolute = b.len() > 3 && b[1] == b':' && b[2] == b'\\';
            absolute && ends_in(path, &[".exe"])
        }
    }
}

/// The names a program said is known by in the Start menu, in English
/// and in Danish, its own first.
const APP_NAMES: &[(&[&str], &[&str])] = &[
    (
        &["calculator", "calc", "lommeregner", "lommeregneren"],
        &["calculator", "lommeregner"],
    ),
    (
        &["notepad", "notesblok", "notesblokken"],
        &["notepad", "notesblok"],
    ),
    (
        &[
            "file explorer",
            "explorer",
            "windows explorer",
            "stifinder",
            "stifinderen",
            "filstifinder",
        ],
        &["file explorer", "stifinder"],
    ),
    (
        &[
            "settings",
            "windows settings",
            "indstillinger",
            "indstillingerne",
        ],
        &["settings", "indstillinger"],
    ),
    (
        &["terminal", "windows terminal", "the terminal"],
        &["terminal", "windows terminal"],
    ),
    (
        &["task manager", "jobliste", "joblisten"],
        &["task manager", "jobliste"],
    ),
    (
        &["control panel", "kontrolpanel", "kontrolpanelet"],
        &["control panel", "kontrolpanel"],
    ),
    (
        &["snipping tool", "klippeværktøj", "klippeværktøjet"],
        &["snipping tool", "klippeværktøj"],
    ),
    (&["camera", "kamera", "kameraet"], &["camera", "kamera"]),
    (&["photos", "fotos", "billeder"], &["photos", "fotos"]),
    (
        &["calendar", "kalender", "kalenderen"],
        &["calendar", "kalender"],
    ),
    (&["paint"], &["paint"]),
    (
        &["vs code", "vscode", "visual studio code"],
        &["visual studio code"],
    ),
    (&["word"], &["word", "microsoft word"]),
    (&["excel"], &["excel", "microsoft excel"]),
    (
        &["powerpoint", "power point"],
        &["powerpoint", "microsoft powerpoint"],
    ),
    (&["outlook"], &["outlook", "microsoft outlook"]),
    (&["teams"], &["microsoft teams", "teams"]),
    (&["edge"], &["microsoft edge"]),
    (&["chrome"], &["google chrome"]),
    (&["firefox"], &["firefox", "mozilla firefox"]),
];

/// Vendor words a Start menu name may start with and a human leaves out.
const VENDORS: &[&str] = &["microsoft", "google", "mozilla", "adobe", "windows"];

/// A Start menu name normalised, its pluses and sharps kept as words:
/// "Notepad++" is not "Notepad".
fn app_norm(name: &str) -> String {
    norm(&name.replace('+', " plus ").replace('#', " sharp "))
}

/// The Start menu names `said` may stand for.
fn names_for(said: &str) -> Vec<String> {
    let said = norm(said);
    let mut out = vec![said.clone()];
    for (spoken, names) in APP_NAMES {
        if spoken.contains(&said.as_str()) {
            out.extend(names.iter().map(|n| n.to_string()));
        }
    }
    out.sort();
    out.dedup();
    out
}

/// The one Start menu entry `said` names: its name whole (normalised),
/// else without a vendor's word in front ("Microsoft Edge" for "edge"),
/// else without what follows in brackets ("Outlook (new)"). The first
/// step that finds any decides, and only one entry may answer.
pub fn find_app(said: &str, apps: &[StartApp]) -> Result<usize, super::Refused> {
    let wanted = names_for(said);
    if wanted.iter().all(|w| w.is_empty()) {
        return Err(super::Refused::NoTarget);
    }
    let unvendored = |n: &str| {
        let n = app_norm(n);
        VENDORS
            .iter()
            .find_map(|v| n.strip_prefix(&format!("{v} ")).map(str::to_string))
    };
    type Tier<'a> = &'a dyn Fn(&str) -> Option<String>;
    let tiers: [Tier; 3] = [&|n| Some(app_norm(n)), &unvendored, &|n| super::loose(n)];
    for tier in tiers {
        let mut hits: Vec<usize> = (0..apps.len())
            .filter(|&i| tier(&apps[i].name).is_some_and(|n| wanted.contains(&n)))
            .collect();
        // The same program listed twice is one.
        let mut seen: Vec<&Starts> = Vec::new();
        hits.retain(|&i| {
            let new = !seen.contains(&&apps[i].how);
            seen.push(&apps[i].how);
            new
        });
        match hits.as_slice() {
            [] => continue,
            [i] => return Ok(*i),
            many => {
                // The Apps folder first: an App Paths entry of the same
                // name is the same program found the other way.
                let folder: Vec<usize> = many
                    .iter()
                    .copied()
                    .filter(|&i| matches!(apps[i].how, Starts::Folder(_)))
                    .collect();
                return match folder.as_slice() {
                    [i] => Ok(*i),
                    _ => Err(super::Refused::Ambiguous(many.len())),
                };
            }
        }
    }
    Err(super::Refused::NoTarget)
}

/// The process names, lower case without `.exe`, that mean `said` (or
/// the entry `app` found for it) runs already.
pub fn process_names(said: &str, app: Option<&StartApp>) -> Vec<String> {
    let said = norm(said);
    let known = names_for(&said);
    let mut out: Vec<String> = vec![said.replace(' ', "")];
    for n in &known {
        if let Some((_, file)) = PROGRAMS.iter().find(|(s, _)| s == n) {
            out.push(file.to_string());
        }
        if let Some(a) = desk_apps::find(n) {
            out.extend(a.processes.iter().map(|p| p.to_string()));
        }
    }
    for (spoken, files) in RUNS_AS {
        if known.iter().any(|n| spoken.contains(&n.as_str())) {
            out.extend(files.iter().map(|f| f.to_string()));
        }
    }
    let path = match app.map(|a| &a.how) {
        Some(Starts::Exe(p)) => Some(p.as_str()),
        Some(Starts::Folder(id)) if id.to_ascii_lowercase().ends_with(".exe") => Some(id.as_str()),
        _ => None,
    };
    out.extend(path.map(desk_apps::process_name));
    // Explorer's process is the desktop's and the taskbar's too, so it
    // means File Explorer only when that was said.
    let explorer = known.iter().any(|n| n == "file explorer");
    out.retain(|n| !n.is_empty() && (n != "explorer" || explorer));
    out.sort();
    out.dedup();
    out
}

/// Programs whose process is called otherwise than they are said.
const RUNS_AS: &[(&[&str], &[&str])] = &[
    (&["settings", "indstillinger"], &["systemsettings"]),
    (&["terminal", "windows terminal"], &["windowsterminal"]),
    (&["outlook"], &["outlook", "olk"]),
    (&["visual studio code"], &["code"]),
    (&["calculator", "lommeregner"], &["calculatorapp"]),
    (&["task manager", "jobliste"], &["taskmgr"]),
    (&["microsoft teams"], &["ms-teams"]),
];

/// The window of a program that runs already, the frontmost first in
/// `wins` (as Windows lists them): by its process, or for a Store app,
/// whose windows are all ApplicationFrameHost's, by a title that is the
/// Start menu's name for it.
pub fn running(said: &str, app: Option<&StartApp>, wins: &[super::Win]) -> Option<usize> {
    let names = process_names(said, app);
    let stem = |w: &super::Win| {
        let e = desk_apps::process_name(&w.exe);
        e.strip_suffix(".exe").map(str::to_string).unwrap_or(e)
    };
    let titles: Vec<String> = names_for(said)
        .into_iter()
        .chain(app.map(|a| norm(&a.name)))
        .collect();
    (0..wins.len()).find(|&i| {
        let s = stem(&wins[i]);
        // The desktop is Explorer's too, and no window to bring forward.
        if norm(&wins[i].title) == "program manager" {
            return false;
        }
        names.contains(&s)
            || (s == "applicationframehost" && titles.contains(&norm(&wins[i].title)))
    })
}

/// The command in a few words, for the orb.
pub fn said_as(r: &Command) -> String {
    match r {
        Command::Site { url, .. } => format!("open {}", shown_url(url)),
        Command::Search { query, .. } => format!("search for {query}"),
        Command::Launch(n) => format!("start {n}"),
        Command::Press(k) => format!("press {k}"),
        Command::Window(d) => d.said().split(" (").next().unwrap_or("").to_string(),
    }
}

#[cfg(test)]
#[path = "everyday_tests.rs"]
mod tests;
