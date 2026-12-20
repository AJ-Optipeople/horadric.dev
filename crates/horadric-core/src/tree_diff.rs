//! What changed in a window since a session last saw it, told in a few
//! lines instead of the whole tree again (docs/plan/skydive.md, step 8).
//!
//! A window is a flat list of [`Item`]s, the elements one can act on, each
//! under a ref made from its UI Automation runtime id ([`ref_of`]). The
//! ref is the same in every read of the window while the element lives,
//! and in every process that reads it, so the engine in `horadric mcp`
//! and the app name an element alike without a table between them. An
//! element that is gone leaves its ref unknown: a stale ref is refused,
//! never matched to whatever now looks like it.
//!
//! The diff says what was added, removed and changed, and where the
//! keyboard is. Past a size it gives up ([`Told::Whole`]) and the caller
//! sends the window whole, which past that size is shorter to read than a
//! diff of it.

/// The letters a ref is written in: Crockford's base 32, without the
/// letters that read as others (i, l, o, u).
const ALPHABET: &[u8; 32] = b"0123456789abcdefghjkmnpqrstvwxyz";

/// How many letters follow the `e`: 35 bits, so two elements of one window
/// share a ref about once in thirty million windows of two thousand, and
/// even then neither is acted on (see [`Refs`]).
const REF_LETTERS: usize = 7;

/// The ref of the element whose UI Automation runtime id is `id`.
pub fn ref_of(id: &[i32]) -> String {
    let bytes: Vec<u8> = id.iter().flat_map(|n| n.to_le_bytes()).collect();
    ref_of_bytes(b'r', &bytes)
}

/// A ref for an element that gave no runtime id, from where it is and what
/// it is: stable while the window keeps its shape, which is the most such
/// an element allows.
pub fn ref_of_place(place: &str) -> String {
    ref_of_bytes(b'p', place.as_bytes())
}

fn ref_of_bytes(kind: u8, bytes: &[u8]) -> String {
    // FNV-1a, fixed so every process makes the same ref of the same id,
    // which the standard library's seeded hash does not.
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in std::iter::once(&kind).chain(bytes) {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    let mut out = String::with_capacity(REF_LETTERS + 1);
    out.push('e');
    for i in 0..REF_LETTERS {
        out.push(ALPHABET[((h >> (i * 5)) & 31) as usize] as char);
    }
    out
}

/// `r` as a ref, when it is one: `e` and seven letters, with any spaces,
/// `[ref=` and `]` round it taken off and upper case read as lower.
pub fn parse_ref(r: &str) -> Option<String> {
    let r = r.trim();
    let r = r.strip_prefix("[ref=").unwrap_or(r);
    let r = r.strip_suffix(']').unwrap_or(r).trim().to_ascii_lowercase();
    let rest = r.strip_prefix('e')?;
    let ok = rest.len() == REF_LETTERS && rest.bytes().all(|b| ALPHABET.contains(&b));
    ok.then_some(r)
}

/// Whether an element of `control` that can do `actions`, in `state`, is
/// one a session acts on: a button, a field, a link, a menu item, a tab.
/// Off screen ones are left out, since nothing off screen is clicked.
pub fn actionable(control: &str, actions: &[&str], state: &[&str]) -> bool {
    if state.contains(&"offscreen") {
        return false;
    }
    if state.contains(&"focused") {
        return true;
    }
    const ACTED_ON: [&str; 16] = [
        "Button",
        "CheckBox",
        "ComboBox",
        "Edit",
        "Hyperlink",
        "ListItem",
        "MenuItem",
        "RadioButton",
        "Slider",
        "Spinner",
        "SplitButton",
        "TabItem",
        "TreeItem",
        "DataItem",
        "HeaderItem",
        "Document",
    ];
    // A pane that takes a click (invoke) is acted on as a button is; one
    // that only scrolls or holds others is not.
    ACTED_ON.contains(&control) || actions.iter().any(|a| *a != "scroll")
}

/// One element as the diff knows it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Item {
    /// Its ref, from [`ref_of`].
    pub key: String,
    pub control: String,
    pub name: String,
    pub value: Option<String>,
    pub automation_id: String,
    pub enabled: bool,
    /// What it is: checked, expanded, selected and the like. Not focus,
    /// which is told on a line of its own so a move of the keyboard is one
    /// line, not two changes.
    pub state: Vec<String>,
    pub focused: bool,
    /// For a row of a list, a table or a tree: the ref of that list, so a
    /// long one is told as its rows in view and a count ([`whole`]). Empty
    /// for anything else.
    pub list: String,
    /// For a row: how many rows its list holds in all, out of view too,
    /// when the list says so or its scroll bar lets it be worked out.
    pub list_rows: Option<u32>,
}

/// `s` on one line, cut to `most` characters.
fn short(s: &str, most: usize) -> String {
    let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if s.chars().count() <= most {
        return s;
    }
    let mut cut: String = s.chars().take(most.saturating_sub(3)).collect();
    cut.push_str("...");
    cut
}

/// What an element is, without its ref: `Button "Reply"`, its value,
/// its automation id when it has no name, and its state.
fn what(i: &Item) -> String {
    let mut l = i.control.clone();
    if !i.name.trim().is_empty() {
        l.push_str(&format!(" {:?}", short(&i.name, 80)));
    } else if !i.automation_id.is_empty() {
        l.push_str(&format!(" id={}", short(&i.automation_id, 40)));
    }
    if let Some(v) = i.value.as_deref().filter(|v| !v.is_empty()) {
        l.push_str(&format!(" value={:?}", short(v, 60)));
    }
    if !i.enabled {
        l.push_str(" disabled");
    }
    for s in &i.state {
        l.push(' ');
        l.push_str(s);
    }
    l
}

/// One element's line: what it is, then its ref.
pub fn item_line(i: &Item) -> String {
    format!("{} [{}]", what(i), i.key)
}

/// What an element was before, said of only what changed.
fn was(before: &Item, now: &Item) -> String {
    let mut parts = Vec::new();
    if before.name != now.name {
        parts.push(format!("name {:?}", short(&before.name, 60)));
    }
    if before.value != now.value {
        match before.value.as_deref().filter(|v| !v.is_empty()) {
            Some(v) => parts.push(format!("value {:?}", short(v, 40))),
            None => parts.push("no value".to_string()),
        }
    }
    if before.enabled != now.enabled {
        parts.push(
            if before.enabled {
                "enabled"
            } else {
                "disabled"
            }
            .to_string(),
        );
    }
    if before.state != now.state {
        if before.state.is_empty() {
            parts.push("no state".to_string());
        } else {
            parts.push(before.state.join(" "));
        }
    }
    if before.control != now.control || before.automation_id != now.automation_id {
        parts.push(what(before));
    }
    parts.join(", ")
}

/// What [`diff`] makes of two reads of a window.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Told {
    /// Nothing an action reaches changed.
    Same,
    /// The changes, a line each.
    Changes { text: String, lines: usize },
    /// Too much changed for a diff to be shorter than the window: send it
    /// whole ([`whole`]).
    Whole,
}

/// How many gone elements are named one by one; the rest are counted.
/// A gone element can not be acted on, so its line only says what left.
pub const GONE_NAMED: usize = 8;

/// The most rows of one list that are listed. A list of five hundred
/// files is told as the rows in view, up to this, and a count.
pub const ROWS_SHOWN: usize = 30;

/// The line every telling carries, so a model knows where a key pressed
/// now lands without asking.
pub fn focus_line(items: &[Item]) -> String {
    match items.iter().find(|i| i.focused) {
        Some(i) => format!("focus: {}", item_line(i)),
        None => "focus: none of these has the keyboard".to_string(),
    }
}

/// The lines of what changed from `before` to `after`, both as read in
/// the same window: where the keyboard is first, then `+` added, `~`
/// changed with what it was and `-` removed. [`Told::Whole`] when that is
/// more than `most_lines` lines or `most_bytes` bytes, or more than half
/// of the window changed.
///
/// It is made from two whole reads and from nothing the watcher said, so
/// it holds every change between them however many events a program
/// fired, or folded into one, and whenever the quiet wait ended.
pub fn diff(before: &[Item], after: &[Item], most_lines: usize, most_bytes: usize) -> Told {
    use std::collections::HashMap;
    let old: HashMap<&str, &Item> = before.iter().map(|i| (i.key.as_str(), i)).collect();
    let new: HashMap<&str, &Item> = after.iter().map(|i| (i.key.as_str(), i)).collect();
    let (mut added, mut changed) = (Vec::new(), Vec::new());
    // In the window's own order, so a dialog's buttons read together.
    for i in after {
        match old.get(i.key.as_str()) {
            None => added.push(format!("+ {}", item_line(i))),
            Some(b) if what(b) != what(i) => {
                changed.push(format!("~ {} (was {})", item_line(i), was(b, i)));
            }
            Some(_) => {}
        }
    }
    let gone: Vec<&Item> = before
        .iter()
        .filter(|i| !new.contains_key(i.key.as_str()))
        .collect();
    let focus_before = before.iter().find(|i| i.focused).map(|i| &i.key);
    let moved = after.iter().find(|i| i.focused).map(|i| &i.key) != focus_before;
    let count = added.len() + changed.len() + gone.len() + usize::from(moved);
    if count == 0 {
        return Told::Same;
    }
    let mut lines = vec![focus_line(after)];
    lines.extend(added);
    lines.extend(changed);
    lines.extend(
        gone.iter()
            .take(GONE_NAMED)
            .map(|i| format!("- {}", what(i))),
    );
    if gone.len() > GONE_NAMED {
        lines.push(format!("- and {} more", gone.len() - GONE_NAMED));
    }
    let text = lines.join("\n");
    let big = after.len().max(before.len());
    let most_of_it = big >= 10 && count * 2 > big;
    if lines.len() > most_lines || text.len() > most_bytes || most_of_it {
        return Told::Whole;
    }
    Told::Changes {
        lines: lines.len(),
        text,
    }
}

fn is_row(i: &Item) -> bool {
    !i.list.is_empty()
}

fn selected(i: &Item) -> bool {
    i.state.iter().any(|s| s == "selected")
}

/// Which of `items` [`whole`] lists: all but the focused one, which has a
/// line of its own, and the rows of a list past [`ROWS_SHOWN`], where the
/// selected rows count first so a selection is never left out.
fn shown(items: &[Item]) -> Vec<bool> {
    use std::collections::HashMap;
    let mut show = vec![true; items.len()];
    let mut per: HashMap<&str, usize> = HashMap::new();
    for (n, i) in items.iter().enumerate() {
        if i.focused {
            show[n] = false;
        } else if is_row(i) && selected(i) {
            *per.entry(i.list.as_str()).or_default() += 1;
        }
    }
    for (n, i) in items.iter().enumerate() {
        if i.focused || !is_row(i) || selected(i) {
            continue;
        }
        let c = per.entry(i.list.as_str()).or_default();
        if *c >= ROWS_SHOWN {
            show[n] = false;
        } else {
            *c += 1;
        }
    }
    show
}

/// What follows the last row listed of a list whose rows are not all
/// listed: how many it holds and how to reach the rest. `listed` rows were
/// listed of `read` read, and the list says it holds `total`. None when
/// every row is listed.
pub fn list_note(listed: usize, read: usize, total: Option<u32>) -> Option<String> {
    let total = total.map(|t| t as usize).filter(|&t| t > read);
    match total {
        Some(t) => Some(format!(
            "  ({listed} of {t} rows listed, the rest out of view: click one by its name, or \
             scroll)"
        )),
        None if read > listed => Some(format!(
            "  ({} more rows in view not listed: click one by its name)",
            read - listed
        )),
        None => None,
    }
}

/// A window's items, a line each after the focus line, a long list as its
/// first rows and a count, cut to `most_bytes`. The second value says it
/// was cut.
pub fn whole(items: &[Item], most_bytes: usize) -> (String, bool) {
    use std::collections::HashMap;
    let show = shown(items);
    // Per list: rows read, rows listed, and the place of the last listed.
    let mut lists: HashMap<&str, (usize, usize, usize)> = HashMap::new();
    for (n, i) in items.iter().enumerate().filter(|(_, i)| is_row(i)) {
        let e = lists.entry(i.list.as_str()).or_default();
        e.0 += 1;
        if show[n] || i.focused {
            e.1 += 1;
        }
        if show[n] {
            e.2 = n;
        }
    }
    let mut out = focus_line(items);
    out.push('\n');
    let to_tell = show.iter().filter(|s| **s).count();
    let mut told = 0;
    for (n, i) in items.iter().enumerate() {
        if !show[n] {
            continue;
        }
        let mut line = item_line(i);
        if let Some(&(read, listed, last)) = lists.get(i.list.as_str()).filter(|_| is_row(i)) {
            let note = list_note(listed, read, i.list_rows).filter(|_| last == n);
            if let Some(note) = note {
                line.push('\n');
                line.push_str(&note);
            }
        }
        if out.len() + line.len() + 1 > most_bytes {
            out.push_str(&format!(
                "(cut short here, {told} of {to_tell} told: takeover_snapshot for the rest)"
            ));
            return (out, true);
        }
        out.push_str(&line);
        out.push('\n');
        told += 1;
    }
    (out.trim_end().to_string(), false)
}

/// What a session last saw of each window it saw, so the next read can be
/// told as a diff. Kept for the last few windows only: one not seen for a
/// while is told whole again, which is right after so long anyway.
#[derive(Clone, Debug, Default)]
pub struct Seen {
    windows: Vec<(isize, Vec<Item>)>,
}

/// How many windows [`Seen`] keeps.
pub const SEEN_WINDOWS: usize = 8;

impl Seen {
    pub fn get(&self, hwnd: isize) -> Option<&[Item]> {
        self.windows
            .iter()
            .find(|(h, _)| *h == hwnd)
            .map(|(_, items)| items.as_slice())
    }

    /// `items` as what the session now knows of `hwnd`.
    pub fn put(&mut self, hwnd: isize, items: Vec<Item>) {
        self.windows.retain(|(h, _)| *h != hwnd);
        self.windows.push((hwnd, items));
        if self.windows.len() > SEEN_WINDOWS {
            self.windows.remove(0);
        }
    }

    pub fn forget(&mut self, hwnd: isize) {
        self.windows.retain(|(h, _)| *h != hwnd);
    }
}

/// What to tell of `after`, read now in window `hwnd`, given what `seen`
/// has of it, and `seen` brought up to date. The text has no heading; the
/// second value is how many lines of elements it holds, for the trace.
/// Where the keyboard is, is always told.
pub fn tell(
    seen: &mut Seen,
    hwnd: isize,
    after: Vec<Item>,
    most_lines: usize,
    most_bytes: usize,
) -> (String, usize) {
    let told = match seen.get(hwnd) {
        Some(before) => diff(before, &after, most_lines, most_bytes),
        None => Told::Whole,
    };
    let out = match told {
        Told::Same => (
            format!(
                "Nothing you can act on changed since you last saw it.\n{}",
                focus_line(&after)
            ),
            1,
        ),
        Told::Changes { text, lines } => (
            format!("Changed since you last saw it (+ new, ~ changed, - gone):\n{text}"),
            lines,
        ),
        Told::Whole => {
            let (text, _) = whole(&after, most_bytes);
            let n = text.lines().count();
            (format!("All you can act on:\n{text}"), n)
        }
    };
    seen.put(hwnd, after);
    out
}

/// How alike a name on screen is to the name wanted, from 0 to 1: the
/// better of their edit distance against the longer of the two, and the
/// share of the words wanted that begin a word of the name ("save" and
/// "Save as...", "reply all" and "Reply to all").
pub fn likeness(name: &str, wanted: &str) -> f32 {
    let low = |s: &str| -> Vec<char> { s.trim().to_lowercase().chars().take(64).collect() };
    let (a, b) = (low(name), low(wanted));
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    let longer = a.len().max(b.len()) as f32;
    let by_letters = 1.0 - edits(&a, &b) as f32 / longer;
    let words = |s: &str| -> Vec<String> {
        s.to_lowercase()
            .split(|c: char| !c.is_alphanumeric())
            .filter(|w| !w.is_empty())
            .map(str::to_string)
            .collect()
    };
    let (have, want) = (words(name), words(wanted));
    let by_words = if want.is_empty() {
        0.0
    } else {
        let met = want
            .iter()
            .filter(|w| {
                have.iter()
                    .any(|h| h.starts_with(w.as_str()) || w.starts_with(h.as_str()))
            })
            .count();
        met as f32 / want.len().max(have.len()) as f32
    };
    by_letters.max(by_words)
}

/// Edits (put in, take out, swap) from `a` to `b`.
fn edits(a: &[char], b: &[char]) -> usize {
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.iter().enumerate() {
        let mut last = row[0];
        row[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let keep = row[j + 1];
            row[j + 1] = if ca == cb {
                last
            } else {
                1 + last.min(row[j]).min(row[j + 1])
            };
            last = keep;
        }
    }
    row[b.len()]
}

/// How alike a name must be to be offered.
const LIKE_ENOUGH: f32 = 0.4;

/// The places in `names` of at most `most` names most like `wanted`, best
/// first, one place per name, none that is hardly alike. A click by a name
/// that matched nothing answers with these, so the model corrects itself
/// in one step instead of reading the window first.
pub fn closest(names: &[String], wanted: &str, most: usize) -> Vec<usize> {
    let mut scored: Vec<(f32, usize)> = Vec::new();
    let mut had: Vec<String> = Vec::new();
    for (n, name) in names.iter().enumerate() {
        let key = name.trim().to_lowercase();
        if key.is_empty() || had.contains(&key) {
            continue;
        }
        let like = likeness(name, wanted);
        if like >= LIKE_ENOUGH {
            had.push(key);
            scored.push((like, n));
        }
    }
    // Stable, so of two alike names the one earlier in the window leads.
    scored.sort_by(|a, b| b.0.total_cmp(&a.0));
    scored.into_iter().take(most).map(|(_, n)| n).collect()
}

/// Horadric's windows that come up over the human's work on their own:
/// the orb, its questions, plates, tips, menus. None of them is the window
/// the human means by "this".
pub const HORADRIC_POPUPS: &[&str] = &[
    "HoradricOrb",
    // The orb's cube (orb/float.rs): its picture and its hand alike.
    "HoradricCube",
    // The orb as a band at the screen's top edge (orb/edge.rs).
    "HoradricEdge",
    // The tag hanging from the band while it asks for the talk keys.
    "HoradricEdgeTag",
    "HoradricGhost",
    "HoradricAsk",
    "HoradricDialog",
    "HoradricToast",
    "HoradricTip",
    "HoradricDictationPlate",
    "HoradricDictateAnywhere",
    "HoradricSuggest",
    "HoradricAway",
    "HoradricGaps",
    "HoradricMenu",
    "HoradricDropdown",
];

/// One top level window as [`human_window`] weighs it.
#[derive(Clone, Copy, Debug, Default)]
pub struct Layer<'a> {
    pub class: &'a str,
    /// Of Horadric itself.
    pub horadric: bool,
    /// Always on top.
    pub topmost: bool,
    /// A tool window, which is never in the taskbar. Horadric's tiles and
    /// stage are, so it marks floating only in other programs.
    pub tool: bool,
}

/// Which of the windows on the desktop the human was using, given them
/// from the one in front down in Windows' order: the one in front, unless
/// it is one of Horadric's own that came up over the human's work (the
/// orb, a question, a plate). Then it is the first below that is neither
/// that nor floating (always on top, another program's tool window). A
/// Horadric window the human works in, the stage or a terminal, is theirs
/// like any other.
pub fn human_window(layers: &[Layer]) -> Option<usize> {
    let popup = |l: &Layer| l.horadric && HORADRIC_POPUPS.contains(&l.class);
    let front = layers.first()?;
    if !popup(front) {
        return Some(0);
    }
    layers
        .iter()
        .enumerate()
        .skip(1)
        .find(|(_, l)| !popup(l) && !l.topmost && !(l.tool && !l.horadric))
        .map(|(n, _)| n)
}

/// Which elements a ref names in one read of a window, for refusing what
/// is stale or not sure.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Named {
    /// The element at this place in the read.
    One(usize),
    /// Two elements of the read share the ref; neither is acted on.
    Two,
    /// No element of the read has it: the element is gone, or the ref is
    /// from another window.
    None,
}

/// The place in a read of the element whose ref is `r`, from the refs of
/// that read in its order.
pub fn named(refs: &[String], r: &str) -> Named {
    let mut at = refs
        .iter()
        .enumerate()
        .filter(|(_, k)| *k == r)
        .map(|(i, _)| i);
    match (at.next(), at.next()) {
        (Some(i), None) => Named::One(i),
        (Some(_), Some(_)) => Named::Two,
        _ => Named::None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(key: &str, control: &str, name: &str) -> Item {
        Item {
            key: key.to_string(),
            control: control.to_string(),
            name: name.to_string(),
            enabled: true,
            ..Item::default()
        }
    }

    #[test]
    fn a_ref_is_the_same_for_the_same_runtime_id() {
        let a = ref_of(&[42, 0x1234, 4, 7]);
        assert_eq!(a, ref_of(&[42, 0x1234, 4, 7]));
        assert_ne!(a, ref_of(&[42, 0x1234, 4, 8]));
        assert_eq!(a.len(), 8);
        assert!(a.starts_with('e'));
        assert_eq!(parse_ref(&a), Some(a.clone()));
        // Made from a place, never the same as from an id of those bytes.
        assert_ne!(ref_of_place("x"), ref_of(&[]));
    }

    #[test]
    fn a_ref_is_read_back_in_any_dress() {
        let r = ref_of(&[1, 2, 3]);
        assert_eq!(parse_ref(&format!(" [ref={r}] ")), Some(r.clone()));
        assert_eq!(parse_ref(&r.to_uppercase()), Some(r));
        assert_eq!(parse_ref("e12"), None);
        assert_eq!(parse_ref("x1234567"), None);
        assert_eq!(parse_ref("e123456i"), None);
    }

    #[test]
    fn a_shared_ref_names_nothing_and_a_gone_one_is_none() {
        let refs: Vec<String> = ["ea", "eb", "ea"].map(String::from).to_vec();
        assert_eq!(named(&refs, "eb"), Named::One(1));
        assert_eq!(named(&refs, "ea"), Named::Two);
        assert_eq!(named(&refs, "ec"), Named::None);
    }

    #[test]
    fn only_what_is_acted_on_is_kept() {
        assert!(actionable("Button", &[], &[]));
        assert!(actionable("Pane", &["invoke"], &[]));
        assert!(!actionable("Pane", &[], &[]));
        assert!(!actionable("Text", &[], &[]));
        assert!(!actionable("Button", &["invoke"], &["offscreen"]));
        assert!(actionable("Text", &[], &["focused"]));
    }

    #[test]
    fn a_line_says_what_it_is_and_its_ref() {
        let mut i = item("e1234567", "Edit", "To");
        i.value = Some("ann@acme.com".into());
        i.state = vec!["expanded".into()];
        i.enabled = false;
        assert_eq!(
            item_line(&i),
            "Edit \"To\" value=\"ann@acme.com\" disabled expanded [e1234567]"
        );
        let nameless = Item {
            automation_id: "SendBtn".into(),
            ..item("e7654321", "Button", "")
        };
        assert_eq!(item_line(&nameless), "Button id=SendBtn [e7654321]");
    }

    #[test]
    fn nothing_changed_is_same() {
        let a = vec![item("ea", "Button", "Reply")];
        assert_eq!(diff(&a, &a.clone(), 40, 4000), Told::Same);
    }

    #[test]
    fn added_removed_and_changed_are_told() {
        let before: Vec<Item> = (0..10)
            .map(|n| item(&format!("e{n}"), "Button", &format!("B{n}")))
            .collect();
        let mut after = before.clone();
        after.remove(3);
        after.push(item("enew", "Button", "Send"));
        after[0].value = Some("x".into());
        after[1].state = vec!["checked".into()];
        let Told::Changes { text, lines } = diff(&before, &after, 40, 4000) else {
            panic!("a diff")
        };
        assert_eq!(lines, 5);
        assert!(text.starts_with("focus: none of these"), "{text}");
        assert!(
            text.contains("~ Button \"B0\" value=\"x\" [e0] (was no value)"),
            "{text}"
        );
        assert!(
            text.contains("~ Button \"B1\" checked [e1] (was no state)"),
            "{text}"
        );
        assert!(text.contains("+ Button \"Send\" [enew]"), "{text}");
        // A gone element's ref names nothing, so it is not told.
        assert!(text.ends_with("- Button \"B3\""), "{text}");
        // New before changed before gone, so what opened reads first.
        let (plus, tilde) = (text.find("+ ").unwrap(), text.find("~ ").unwrap());
        assert!(plus < tilde, "{text}");
    }

    #[test]
    fn a_focus_move_is_one_line() {
        let mut before = vec![item("ea", "Edit", "To"), item("eb", "Edit", "Subject")];
        before[0].focused = true;
        let mut after = before.clone();
        after[0].focused = false;
        after[1].focused = true;
        assert_eq!(
            diff(&before, &after, 40, 4000),
            Told::Changes {
                text: "focus: Edit \"Subject\" [eb]".into(),
                lines: 1
            }
        );
        after[1].focused = false;
        let Told::Changes { text, .. } = diff(&before, &after, 40, 4000) else {
            panic!("a diff")
        };
        assert!(text.contains("none of these has the keyboard"));
    }

    #[test]
    fn too_much_is_told_whole() {
        let before: Vec<Item> = (0..20)
            .map(|n| item(&format!("e{n}"), "Button", "x"))
            .collect();
        let after: Vec<Item> = (0..20)
            .map(|n| item(&format!("f{n}"), "Button", "y"))
            .collect();
        assert_eq!(diff(&before, &after, 400, 40_000), Told::Whole);
        let few = vec![item("ea", "Button", "x")];
        let more: Vec<Item> = (0..5)
            .map(|n| item(&format!("e{n}"), "Button", "z"))
            .collect();
        assert_eq!(diff(&few, &more, 3, 4000), Told::Whole);
        assert_eq!(diff(&few, &more, 40, 20), Told::Whole);
    }

    #[test]
    fn whole_is_capped_and_says_so() {
        let items: Vec<Item> = (0..100)
            .map(|n| item(&format!("e{n:07}"), "Button", "Some button"))
            .collect();
        let (text, cut) = whole(&items, 300);
        assert!(cut);
        assert!(text.len() <= 300 + 80, "{}", text.len());
        assert!(text.contains("takeover_snapshot for the rest"));
        let (all, cut) = whole(&items[..2], 3000);
        assert!(!cut);
        // The focus line, then the two.
        assert_eq!(all.lines().count(), 3);
    }

    #[test]
    fn seen_tells_whole_first_then_a_diff() {
        let mut seen = Seen::default();
        let a = vec![item("ea", "Button", "Reply")];
        let (first, n) = tell(&mut seen, 7, a.clone(), 40, 4000);
        assert!(first.starts_with("All you can act on"));
        assert_eq!(n, 2);
        let (again, n) = tell(&mut seen, 7, a.clone(), 40, 4000);
        assert!(again.starts_with("Nothing"));
        assert!(again.contains("focus: "), "{again}");
        assert_eq!(n, 1);
        let mut b = a.clone();
        b.push(item("eb", "Button", "Send"));
        let (then, _) = tell(&mut seen, 7, b, 40, 4000);
        assert!(then.contains("+ Button \"Send\" [eb]"), "{then}");
        // Another window is its own.
        let (other, _) = tell(&mut seen, 8, a, 40, 4000);
        assert!(other.starts_with("All you can act on"));
    }

    #[test]
    fn seen_keeps_the_last_few_windows() {
        let mut seen = Seen::default();
        for h in 0..(SEEN_WINDOWS as isize + 2) {
            seen.put(h, Vec::new());
        }
        assert!(seen.get(0).is_none());
        assert!(seen.get(SEEN_WINDOWS as isize + 1).is_some());
        seen.forget(SEEN_WINDOWS as isize + 1);
        assert!(seen.get(SEEN_WINDOWS as isize + 1).is_none());
    }

    #[test]
    fn many_gone_are_counted_not_named() {
        let before: Vec<Item> = (0..12)
            .map(|n| item(&format!("e{n}"), "Button", &format!("B{n}")))
            .chain((0..30).map(|n| item(&format!("k{n}"), "Button", "Keep")))
            .collect();
        let after: Vec<Item> = before[12..].to_vec();
        let Told::Changes { text, .. } = diff(&before, &after, 40, 4000) else {
            panic!("a diff")
        };
        assert_eq!(text.matches("\n- Button").count(), GONE_NAMED, "{text}");
        assert!(text.ends_with("- and 4 more"), "{text}");
    }

    #[test]
    fn a_whole_read_states_focus_first_and_once() {
        let mut items = vec![item("ea", "Edit", "To"), item("eb", "Button", "Send")];
        items[0].focused = true;
        let (text, cut) = whole(&items, 4000);
        assert!(!cut);
        assert_eq!(text, "focus: Edit \"To\" [ea]\nButton \"Send\" [eb]");
        // Cut short, the focus is still told.
        let (text, cut) = whole(&items, 30);
        assert!(cut);
        assert!(text.starts_with("focus: Edit \"To\" [ea]"), "{text}");
    }

    fn row(n: usize, list: &str, total: Option<u32>) -> Item {
        Item {
            list: list.into(),
            list_rows: total,
            ..item(&format!("r{n:04}"), "ListItem", &format!("file{n}.txt"))
        }
    }

    #[test]
    fn a_long_list_is_its_rows_in_view_and_a_count() {
        // A folder of 500 files, 40 rows in view, the 35th selected.
        let mut items = vec![item("eup", "Button", "Up")];
        items.extend((0..40).map(|n| row(n, "elist", Some(500))));
        items[35].state = vec!["selected".into()];
        items.push(item("eok", "Button", "Open"));
        let (text, cut) = whole(&items, 6_000);
        assert!(!cut);
        let rows = text.lines().filter(|l| l.starts_with("ListItem")).count();
        assert_eq!(rows, ROWS_SHOWN, "{text}");
        assert!(text.contains("file34.txt\" selected"), "{text}");
        assert!(!text.contains("file33.txt"), "{text}");
        assert!(
            text.contains(
                "(30 of 500 rows listed, the rest out of view: click one by its name, or scroll)"
            ),
            "{text}"
        );
        // What comes after the list is still told, not cut away by it.
        assert!(text.ends_with("Button \"Open\" [eok]"), "{text}");
        assert!(text.len() < 2_000, "{}", text.len());
    }

    #[test]
    fn a_list_note_says_only_what_is_so() {
        assert_eq!(list_note(10, 10, None), None);
        assert_eq!(list_note(10, 10, Some(10)), None);
        assert!(list_note(30, 40, None)
            .unwrap()
            .contains("10 more rows in view"));
        assert!(list_note(30, 40, Some(500))
            .unwrap()
            .contains("30 of 500 rows"));
        // A count below what was read is no count.
        assert!(list_note(30, 40, Some(12))
            .unwrap()
            .contains("10 more rows in view"));
    }

    #[test]
    fn rapid_changes_folded_into_one_event_are_all_in_the_diff() {
        // The watcher may fold a burst into one change and end the quiet
        // wait early; the diff is between two whole reads, so everything
        // between them is told, and what came after the read is told next.
        let mut seen = Seen::default();
        let base: Vec<Item> = (0..12)
            .map(|n| item(&format!("e{n}"), "Button", &format!("B{n}")))
            .collect();
        tell(&mut seen, 1, base.clone(), 40, 6000);
        let mut burst = base.clone();
        burst[0].name = "Saved".into();
        burst[1].enabled = false;
        burst.push(item("enew", "Button", "Undo"));
        let (told, _) = tell(&mut seen, 1, burst.clone(), 40, 6000);
        for line in [
            "~ Button \"Saved\"",
            "~ Button \"B1\" disabled",
            "+ Button \"Undo\"",
        ] {
            assert!(told.contains(line), "{line} in {told}");
        }
        let mut later = burst.clone();
        later[2].value = Some("late".into());
        let (told, _) = tell(&mut seen, 1, later, 40, 6000);
        assert!(told.contains("~ Button \"B2\" value=\"late\""), "{told}");
        assert!(!told.contains("Undo"), "{told}");
    }

    #[test]
    fn closest_names_are_offered_best_first() {
        let names: Vec<String> = [
            "Reply",
            "Reply all",
            "Forward",
            "",
            "Delete",
            "Reply all",
            "Archive",
        ]
        .map(String::from)
        .to_vec();
        assert_eq!(closest(&names, "Reply to all", 3), vec![1, 0]);
        assert_eq!(closest(&names, "Fwd", 3), vec![2]);
        assert_eq!(closest(&names, "Forwad", 3), vec![2]);
        assert_eq!(closest(&names, "archive it", 1), vec![6]);
        assert!(closest(&names, "zzzz", 3).is_empty());
        assert!(likeness("Save as...", "save") >= 0.5);
        assert_eq!(likeness("", "x"), 0.0);
    }

    #[test]
    fn the_human_s_window_is_never_the_orb() {
        let l = |class, horadric, topmost, tool| Layer {
            class,
            horadric,
            topmost,
            tool,
        };
        let mail = l("rctrl_renwnd32", false, false, false);
        // The human's own window in front.
        assert_eq!(human_window(&[mail]), Some(0));
        // The orb took the focus: the first window under it that does not
        // float, past a picture in picture and Horadric's ghost.
        let under = [
            l("HoradricOrb", true, true, true),
            l("HoradricGhost", true, true, true),
            l("PiP", false, true, false),
            mail,
        ];
        assert_eq!(human_window(&under), Some(3));
        // A question took it while the human worked in the stage: the
        // stage is theirs (and never read, so nothing is told).
        let stage = [
            l("HoradricAsk", true, true, false),
            l("HoradricApp", true, false, true),
            mail,
        ];
        assert_eq!(human_window(&stage), Some(1));
        // The human typing in a Horadric terminal is in that terminal.
        assert_eq!(
            human_window(&[l("HoradricTerminal", true, false, true), mail]),
            Some(0)
        );
        // Another program's tool window under the orb floats.
        let floats = [
            l("HoradricOrb", true, true, true),
            l("Palette", false, false, true),
            mail,
        ];
        assert_eq!(human_window(&floats), Some(2));
        assert_eq!(human_window(&[l("HoradricOrb", true, true, true)]), None);
        assert_eq!(human_window(&[]), None);
    }
}
