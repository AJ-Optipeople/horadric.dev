//! What a session asks to have shown on the human's screen without
//! acting: a frame round what it points at, or a number beside each
//! control that can be pressed. The rules of it, apart from the drawing
//! (`pointing.rs`).
//!
//! It comes from a session, as the `show` of a look at a program, so
//! nothing in it is trusted: what does not lie in the program's own
//! window is dropped, names are cut short and the counts are capped. A
//! number leads to a click, which the Hireling then makes in its own
//! name, so only the Hireling's own numbers are kept (the caller's rule,
//! see `takeover.rs`).
//!
//! When it comes down again is here too. A frame answers one question
//! and is gone a few seconds later; numbers wait for the number to be
//! said. Either goes at the human's next sentence, at any action, at a
//! stop, and when the window moves, closes or is no longer in front:
//! each then shows something that is no longer so.

use std::time::Duration;

use serde_json::Value;

/// Screen pixels: left, top, right, bottom.
pub(crate) type Rect = [i32; 4];

/// How long a frame stays up.
pub(super) const POINT_FOR: Duration = Duration::from_secs(6);
/// How long the numbers wait for one to be said.
pub(super) const NUMBERS_FOR: Duration = Duration::from_secs(20);

/// The most frames and numbers drawn, whatever a session sends.
const MOST_FRAMES: usize = 8;
const MOST_NUMBERS: usize = 48;
/// The longest name shown beside a frame, in characters.
const NAME_MOST: usize = 40;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Point,
    Numbers,
}

/// How a click on a number is aimed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Aim {
    /// The element's ref, as the engine's reads name it.
    Ref(String),
    /// A screen point, for what only the window's picture showed.
    At(i32, i32),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Item {
    /// Its number, 0 for a frame.
    pub n: u32,
    /// The element.
    pub rect: Rect,
    /// Where its number is drawn.
    pub badge: Option<Rect>,
    pub name: String,
    pub aim: Option<Aim>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Show {
    pub kind: Kind,
    pub items: Vec<Item>,
    /// How many answered in all, when more than are shown.
    pub of: usize,
}

fn rect_of(v: Option<&Value>) -> Option<Rect> {
    let a = v?.as_array()?;
    if a.len() != 4 {
        return None;
    }
    let n = |i: usize| a[i].as_i64().and_then(|n| i32::try_from(n).ok());
    let r = [n(0)?, n(1)?, n(2)?, n(3)?];
    (r[2] > r[0] && r[3] > r[1]).then_some(r)
}

/// Reads the `show` of a `desktop.allow` body: none when there is none or
/// it is not one, and never more items than are drawn.
pub(crate) fn show_of(v: Option<&Value>) -> Option<Show> {
    let v = v?;
    let kind = match v.get("kind")?.as_str()? {
        "point" => Kind::Point,
        "numbers" => Kind::Numbers,
        _ => return None,
    };
    let most = match kind {
        Kind::Point => MOST_FRAMES,
        Kind::Numbers => MOST_NUMBERS,
    };
    let mut items: Vec<Item> = Vec::new();
    for i in v.get("items")?.as_array()?.iter().take(most) {
        let Some(rect) = rect_of(i.get("rect")) else {
            continue;
        };
        let name: String = (i.get("name").and_then(Value::as_str).unwrap_or_default())
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .chars()
            .take(NAME_MOST)
            .collect();
        let at = i.get("at").and_then(Value::as_array).and_then(|a| {
            let n = |k: usize| a.get(k)?.as_i64().and_then(|n| i32::try_from(n).ok());
            Some(Aim::At(n(0)?, n(1)?))
        });
        let by_ref = (i.get("ref").and_then(Value::as_str))
            .filter(|r| !r.is_empty() && r.len() <= 32)
            .map(|r| Aim::Ref(r.to_string()));
        let n = (i.get("n").and_then(Value::as_u64))
            .and_then(|n| u32::try_from(n).ok())
            .unwrap_or(0);
        let item = Item {
            n,
            rect,
            badge: rect_of(i.get("badge")),
            name,
            aim: by_ref.or(at),
        };
        // A number must say where it stands and what a click on it means,
        // and no two may be the same.
        let whole = match kind {
            Kind::Point => true,
            Kind::Numbers => {
                (1..=99).contains(&n)
                    && item.badge.is_some()
                    && item.aim.is_some()
                    && !items.iter().any(|o| o.n == n)
            }
        };
        if whole {
            items.push(item);
        }
    }
    let of = (v.get("of").and_then(Value::as_u64)).map_or(0, |n| n.min(9999) as usize);
    (!items.is_empty()).then_some(Show { kind, items, of })
}

fn meets(a: Rect, b: Rect) -> bool {
    a[0] < b[2] && b[0] < a[2] && a[1] < b[3] && b[1] < a[3]
}

fn within(a: Rect, b: Rect) -> bool {
    a[0] >= b[0] && a[1] >= b[1] && a[2] <= b[2] && a[3] <= b[3]
}

/// `show` with only what lies in `window`, the rectangle of the program's
/// own window: a frame is cut to it, and a number whose badge or point
/// is outside it is dropped. None when nothing is left. So a session can
/// draw on nothing but the window it was let look at.
pub(super) fn kept_in(mut show: Show, window: Rect) -> Option<Show> {
    show.items.retain_mut(|i| {
        if !meets(i.rect, window) {
            return false;
        }
        i.rect = [
            i.rect[0].max(window[0]),
            i.rect[1].max(window[1]),
            i.rect[2].min(window[2]),
            i.rect[3].min(window[3]),
        ];
        let badge = i.badge.is_none_or(|b| within(b, window));
        let point = match i.aim {
            Some(Aim::At(x, y)) => within([x, y, x + 1, y + 1], window),
            _ => true,
        };
        badge && point
    });
    (!show.items.is_empty()).then_some(show)
}

/// What stands beside frame `i` of `show`: its name, and on the first of
/// several how many there are, when more answered than are framed.
pub(super) fn label(show: &Show, i: usize) -> String {
    let name = show.items.get(i).map_or("", |it| it.name.as_str());
    let shown = show.items.len();
    match (i, show.of > shown) {
        (0, true) if name.is_empty() => format!("{shown} of {}", show.of),
        (0, true) => format!("{name}  ({shown} of {})", show.of),
        _ => name.to_string(),
    }
}

/// Where the label of a frame goes, its top left corner: above the frame
/// at its left edge, below it when there is no room above, and pulled in
/// from the right edge of `bounds`. All in one unit.
pub(super) fn label_place(frame: Rect, size: (i32, i32), gap: i32, bounds: Rect) -> (i32, i32) {
    let above = frame[1] - gap - size.1;
    let y = if above >= bounds[1] {
        above
    } else {
        (frame[3] + gap).min(bounds[3] - size.1)
    };
    let x = frame[0].min(bounds[2] - size.0).max(bounds[0]);
    (x, y)
}

/// Whether the human's sentence, now `now`, is another than `was`, the
/// one that stood when this went up. A sentence the recogniser is still
/// writing down grows at its end and is the same one; a new one comes on
/// a line of its own or says something else. None at all is no new one:
/// the sentence is put away when its turn ends, with the answer still
/// on screen.
pub(super) fn new_sentence(was: &str, now: &str) -> bool {
    if now == was || now.is_empty() {
        return false;
    }
    match now.strip_prefix(was) {
        Some(more) => was.is_empty() || more.contains('\n'),
        None => true,
    }
}

/// Whether what is shown comes down for the human's new sentence, of
/// which `said` is the newest line: always a frame, and the numbers
/// unless the sentence is one of them, which is what they wait for.
pub(super) fn sentence_ends(kind: Kind, said: &str) -> bool {
    match kind {
        Kind::Point => true,
        Kind::Numbers => horadric_core::reflex::point::number(said).is_none(),
    }
}

/// What the app knows of number `n` while the numbers are up.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Numbered {
    /// No numbers are on screen: the sentence is no number.
    NotUp,
    /// Numbers are up and this is none of them.
    Missing,
    Is {
        hwnd: isize,
        aim: Aim,
        name: String,
    },
}

/// Number `n` of `show`, the numbers up in window `hwnd`.
pub(super) fn numbered(show: Option<(&Show, isize)>, n: u32) -> Numbered {
    let Some((show, hwnd)) = show.filter(|(s, _)| s.kind == Kind::Numbers) else {
        return Numbered::NotUp;
    };
    match show.items.iter().find(|i| i.n == n) {
        Some(Item {
            aim: Some(aim),
            name,
            ..
        }) => Numbered::Is {
            hwnd,
            aim: aim.clone(),
            name: name.clone(),
        },
        _ => Numbered::Missing,
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_point_is_read_with_its_frames_and_how_many_answered() {
        let show = show_of(Some(&json!({
            "kind": "point",
            "items": [
                { "rect": [10, 20, 110, 44], "name": "Button \"Save\"" },
                { "rect": [10, 60, 110, 84], "name": "  MenuItem\n\"Save\"  " },
                { "rect": [5, 5, 5, 9], "name": "empty" },
                { "name": "nowhere" },
            ],
            "of": 7,
        })))
        .unwrap();
        assert_eq!(show.kind, Kind::Point);
        assert_eq!(show.of, 7);
        assert_eq!(show.items.len(), 2);
        assert_eq!(show.items[1].name, "MenuItem \"Save\"");
        assert_eq!(label(&show, 0), "Button \"Save\"  (2 of 7)");
        assert_eq!(label(&show, 1), "MenuItem \"Save\"");
    }

    #[test]
    fn what_is_no_show_is_none() {
        assert_eq!(show_of(None), None);
        assert_eq!(show_of(Some(&json!({}))), None);
        assert_eq!(show_of(Some(&json!({ "kind": "glow", "items": [] }))), None);
        assert_eq!(
            show_of(Some(&json!({ "kind": "point", "items": [] }))),
            None
        );
        assert_eq!(show_of(Some(&json!({ "kind": "point" }))), None);
    }

    fn numbers() -> Show {
        show_of(Some(&json!({
            "kind": "numbers",
            "items": [
                { "n": 1, "rect": [100, 100, 180, 124], "badge": [81, 104, 98, 120],
                  "name": "Button \"Save\"", "ref": "e4k2m9q" },
                { "n": 2, "rect": [100, 140, 180, 164], "badge": [81, 144, 98, 160],
                  "name": "\"Export\"", "at": [140, 152] },
                // No badge, no aim, a number twice and one out of range.
                { "n": 3, "rect": [100, 180, 180, 204], "name": "x", "ref": "e1" },
                { "n": 4, "rect": [100, 220, 180, 244], "badge": [81, 224, 98, 240] },
                { "n": 2, "rect": [100, 260, 180, 284], "badge": [81, 264, 98, 280], "ref": "e2" },
                { "n": 0, "rect": [100, 300, 180, 324], "badge": [81, 304, 98, 320], "ref": "e3" },
            ],
            "of": 2,
        })))
        .unwrap()
    }

    #[test]
    fn a_number_needs_its_badge_and_its_aim_and_is_one_of_a_kind() {
        let show = numbers();
        assert_eq!(show.items.iter().map(|i| i.n).collect::<Vec<_>>(), [1, 2]);
        assert_eq!(show.items[0].aim, Some(Aim::Ref("e4k2m9q".into())));
        assert_eq!(show.items[1].aim, Some(Aim::At(140, 152)));
    }

    #[test]
    fn no_more_is_drawn_than_the_most() {
        let items: Vec<_> = (1..=80)
            .map(|n| {
                json!({ "n": n, "rect": [0, n * 10, 50, n * 10 + 8],
                             "badge": [60, n * 10, 77, n * 10 + 8], "ref": "e1" })
            })
            .collect();
        let show = show_of(Some(&json!({ "kind": "numbers", "items": items }))).unwrap();
        assert_eq!(show.items.len(), 48);
        let frames: Vec<_> = (0..20)
            .map(|n| json!({ "rect": [0, n * 10, 50, n * 10 + 8] }))
            .collect();
        let show = show_of(Some(&json!({ "kind": "point", "items": frames }))).unwrap();
        assert_eq!(show.items.len(), 8);
    }

    #[test]
    fn nothing_is_drawn_outside_the_program_s_window() {
        let window = [80, 90, 400, 200];
        let kept = kept_in(numbers(), window).unwrap();
        assert_eq!(kept.items.len(), 2);
        // A frame half out of the window is cut to it.
        let half = Show {
            kind: Kind::Point,
            items: vec![Item {
                n: 0,
                rect: [50, 50, 150, 150],
                badge: None,
                name: "x".into(),
                aim: None,
            }],
            of: 1,
        };
        assert_eq!(
            kept_in(half.clone(), window).unwrap().items[0].rect,
            [80, 90, 150, 150]
        );
        // One wholly elsewhere is not drawn at all.
        assert_eq!(kept_in(half, [500, 500, 900, 900]), None);
        // A badge or a click point outside the window drops its number.
        assert_eq!(kept_in(numbers(), [100, 100, 400, 400]), None);
        let narrow = kept_in(numbers(), [80, 90, 400, 150]).unwrap();
        assert_eq!(narrow.items.iter().map(|i| i.n).collect::<Vec<_>>(), [1]);
    }

    #[test]
    fn a_label_goes_above_its_frame_or_below_when_there_is_no_room() {
        let bounds = [0, 0, 1000, 800];
        assert_eq!(
            label_place([100, 100, 200, 130], (80, 20), 4, bounds),
            (100, 76)
        );
        assert_eq!(
            label_place([100, 10, 200, 40], (80, 20), 4, bounds),
            (100, 44)
        );
        // Pulled in from the right edge, and never past the bottom.
        assert_eq!(
            label_place([960, 100, 990, 130], (80, 20), 4, bounds),
            (920, 76)
        );
        assert_eq!(
            label_place([100, 0, 200, 790], (80, 20), 4, bounds),
            (100, 780)
        );
    }

    #[test]
    fn a_sentence_still_being_written_down_is_the_same_one() {
        assert!(!new_sentence("where is save", "where is save"));
        assert!(!new_sentence("where is", "where is save"));
        assert!(new_sentence("where is save", "where is save\nclick it"));
        assert!(new_sentence("where is save", "scroll down"));
        assert!(new_sentence("", "scroll down"));
        assert!(!new_sentence("where is save", ""));
    }

    #[test]
    fn the_numbers_stay_for_a_number_and_a_frame_goes_at_any_sentence() {
        assert!(sentence_ends(Kind::Point, "7"));
        assert!(sentence_ends(Kind::Point, "thanks"));
        assert!(!sentence_ends(Kind::Numbers, "7"));
        assert!(!sentence_ends(Kind::Numbers, "click twelve"));
        assert!(sentence_ends(Kind::Numbers, "scroll down"));
        assert!(sentence_ends(Kind::Numbers, "hide numbers"));
    }

    #[test]
    fn a_number_is_known_only_while_the_numbers_are_up() {
        let show = numbers();
        assert_eq!(numbered(None, 1), Numbered::NotUp);
        assert_eq!(
            numbered(Some((&show, 77)), 1),
            Numbered::Is {
                hwnd: 77,
                aim: Aim::Ref("e4k2m9q".into()),
                name: "Button \"Save\"".into(),
            }
        );
        assert_eq!(numbered(Some((&show, 77)), 9), Numbered::Missing);
        let point = Show {
            kind: Kind::Point,
            ..show
        };
        assert_eq!(numbered(Some((&point, 77)), 1), Numbered::NotUp);
    }
}
