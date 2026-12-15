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
        parts.push(if before.enabled { "enabled" } else { "disabled" }.to_string());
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

/// The lines of what changed from `before` to `after`, both as read in
/// the same window: `+` added, `-` removed, `~` changed with what it was,
/// and `focus:` where the keyboard went. [`Told::Whole`] when that is more
/// than `most_lines` lines or `most_bytes` bytes, or more than half of the
/// window changed.
pub fn diff(before: &[Item], after: &[Item], most_lines: usize, most_bytes: usize) -> Told {
    use std::collections::HashMap;
    let old: HashMap<&str, &Item> = before.iter().map(|i| (i.key.as_str(), i)).collect();
    let new: HashMap<&str, &Item> = after.iter().map(|i| (i.key.as_str(), i)).collect();
    let mut lines = Vec::new();
    // In the window's own order, so a dialog's buttons read together.
    for i in after {
        match old.get(i.key.as_str()) {
            None => lines.push(format!("+ {}", item_line(i))),
            Some(b) if what(b) != what(i) => {
                lines.push(format!("~ {} (was {})", item_line(i), was(b, i)));
            }
            Some(_) => {}
        }
    }
    for i in before {
        if !new.contains_key(i.key.as_str()) {
            lines.push(format!("- {}", item_line(i)));
        }
    }
    let focus_before = before.iter().find(|i| i.focused).map(|i| &i.key);
    let focus_after = after.iter().find(|i| i.focused);
    if focus_after.map(|i| &i.key) != focus_before {
        lines.push(match focus_after {
            Some(i) => format!("focus: {}", item_line(i)),
            None => "focus: nothing of the window has the keyboard".to_string(),
        });
    }
    if lines.is_empty() {
        return Told::Same;
    }
    let text = lines.join("\n");
    let big = after.len().max(before.len());
    let most_of_it = big >= 10 && lines.len() * 2 > big;
    if lines.len() > most_lines || text.len() > most_bytes || most_of_it {
        return Told::Whole;
    }
    Told::Changes {
        lines: lines.len(),
        text,
    }
}

/// A window's items, a line each, cut to `most_bytes`. The second value
/// says it was cut.
pub fn whole(items: &[Item], most_bytes: usize) -> (String, bool) {
    let mut out = String::new();
    for (n, i) in items.iter().enumerate() {
        let line = item_line(i);
        if out.len() + line.len() + 1 > most_bytes {
            out.push_str(&format!(
                "(cut short here, {} of {} told: takeover_snapshot for the rest)",
                n,
                items.len()
            ));
            return (out, true);
        }
        out.push_str(&line);
        out.push('\n');
    }
    if let Some(f) = items.iter().find(|i| i.focused) {
        out.push_str(&format!("focus: {}\n", item_line(f)));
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
        Told::Same => ("Nothing you can act on changed since you last saw it.".to_string(), 0),
        Told::Changes { text, lines } => (
            format!("What changed since you last saw it (+ new, - gone, ~ changed):\n{text}"),
            lines,
        ),
        Told::Whole => {
            let (text, _) = whole(&after, most_bytes);
            let n = text.lines().count();
            (format!("What you can act on now:\n{text}"), n)
        }
    };
    seen.put(hwnd, after);
    out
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
    let mut at = refs.iter().enumerate().filter(|(_, k)| *k == r).map(|(i, _)| i);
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
        assert_eq!(lines, 4);
        assert!(text.contains("~ Button \"B0\" value=\"x\" [e0] (was no value)"), "{text}");
        assert!(text.contains("~ Button \"B1\" checked [e1] (was no state)"), "{text}");
        assert!(text.contains("+ Button \"Send\" [enew]"), "{text}");
        assert!(text.contains("- Button \"B3\" [e3]"), "{text}");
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
        assert!(text.contains("nothing of the window"));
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
        let more: Vec<Item> = (0..5).map(|n| item(&format!("e{n}"), "Button", "z")).collect();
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
        assert_eq!(all.lines().count(), 2);
    }

    #[test]
    fn seen_tells_whole_first_then_a_diff() {
        let mut seen = Seen::default();
        let a = vec![item("ea", "Button", "Reply")];
        let (first, n) = tell(&mut seen, 7, a.clone(), 40, 4000);
        assert!(first.starts_with("What you can act on now"));
        assert_eq!(n, 1);
        let (again, n) = tell(&mut seen, 7, a.clone(), 40, 4000);
        assert!(again.starts_with("Nothing"));
        assert_eq!(n, 0);
        let mut b = a.clone();
        b.push(item("eb", "Button", "Send"));
        let (then, _) = tell(&mut seen, 7, b, 40, 4000);
        assert!(then.contains("+ Button \"Send\" [eb]"), "{then}");
        // Another window is its own.
        let (other, _) = tell(&mut seen, 8, a, 40, 4000);
        assert!(other.starts_with("What you can act on now"));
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
}
