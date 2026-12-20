//! The hit test before a real click: what the program itself says is at
//! the click point must be the element aimed at.
//!
//! `covered` only tells another program over the point. A menu, a popup or
//! an overlay of the same program passes it, and the click then lands on
//! whatever that shows there. So the program is asked, through UI
//! Automation's `ElementFromPoint`, what is at the point, and the click is
//! refused when that is neither the aimed element, nor inside it, nor one
//! of the elements it sits in.
//!
//! Which way it fails, decided so a click never hangs on it and never gets
//! refused on a guess:
//!
//! - No answer within [`HIT_WAIT`], or an error: the click goes on as
//!   before. The check by process already ran, and a busy program would
//!   otherwise stop every click in it.
//! - The element at the point is one the aimed element sits in (its
//!   button, its row, its pane, the window): the click goes on. The
//!   program's hit test went less deep than the read did, which says
//!   nothing is over the element. A toolkit with a coarse hit test would
//!   otherwise have every click in it refused, for good.
//! - A walk up the tree that was cut short, or an element without a
//!   runtime id: nothing can be told, the click goes on.
//! - An element of another process: the click goes on, since `covered`
//!   found the program's own window there and UI Automation looked through
//!   something a click does not.
//!
//! `HORADRIC_HIT_TEST=0` turns the test off, read once: it is Win32 work
//! nobody could try on every toolkit.
//!
//! A refusal has a way back, as a pattern click has ([`Covered`]). What
//! lies over an element's middle in the raw view is often no cover at all:
//! a focus ring, an adorner, a label drawn over its button. So when the
//! thing in the way does nothing of its own when clicked ([`passive`]) and
//! is in the very window acted on, the same click sent again as the next
//! action goes through. A button, a menu item or a link in the way, or
//! anything in a popup of its own, refuses every time.
//!
//! The same question, what is at a point, is asked for a click or a drag
//! that names no element ([`spot`]): the app is told the control type and
//! name found there, so a click at a bare point on a Send button is
//! judged as a click on a Send button.

use std::sync::mpsc;
use std::sync::OnceLock;
use std::thread;
use std::time::Duration;

use horadric_core::tree_diff;
use windows::Win32::Foundation::POINT;
use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};
use windows::Win32::UI::Accessibility::{
    IUIAutomation, IUIAutomationCacheRequest, IUIAutomationElement, IUIAutomationTreeWalker,
};

use super::{control_name, runtime_id, short, Sent};

/// How long the program is given to say what is at the click point. It
/// answers in a few milliseconds when it answers at all; past this the
/// click goes on untested.
pub const HIT_WAIT: Duration = Duration::from_millis(250);

/// What turns the hit test off when set to 0.
pub const HIT_ENV: &str = "HORADRIC_HIT_TEST";

/// How far up the tree an element's place is followed. Web pages nest
/// deep, and a walk cut short tells nothing.
const DEPTH: usize = 48;

/// Whether `value` of [`HIT_ENV`] leaves the hit test on: anything but 0.
pub fn on_by(value: Option<&str>) -> bool {
    value.is_none_or(|v| v.trim() != "0")
}

/// Whether the hit test runs, read once.
pub(super) fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| on_by(std::env::var(HIT_ENV).ok().as_deref()))
}

/// Where the element at the click point is, seen from the aimed one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Under {
    /// The aimed element itself.
    Aim,
    /// Something inside it: the text of a button, a cell of a row.
    Inside,
    /// Something it sits in.
    Above,
    /// Neither: something else of the program is at the point.
    Elsewhere,
    /// It could not be told.
    Unknown,
}

impl Under {
    /// A word for the trace.
    pub fn word(self) -> &'static str {
        match self {
            Under::Aim => "aim",
            Under::Inside => "inside",
            Under::Above => "above",
            Under::Elsewhere => "elsewhere",
            Under::Unknown => "unknown",
        }
    }
}

/// Where the element at the point is, by runtime ids. `aim` is the aimed
/// element's. `hit_up` is the element at the point and then each element
/// it sits in, going up; `aim_up` the elements the aimed one sits in.
/// `whole` says both walks reached the top of the tree: only then is
/// "neither" known, and not just not found.
pub fn under(aim: &[i32], hit_up: &[Vec<i32>], aim_up: &[Vec<i32>], whole: bool) -> Under {
    let Some(hit) = hit_up.first().filter(|id| !id.is_empty()) else {
        return Under::Unknown;
    };
    if aim.is_empty() {
        return Under::Unknown;
    }
    if hit == aim {
        return Under::Aim;
    }
    if hit_up.iter().any(|id| id == aim) {
        return Under::Inside;
    }
    if aim_up.iter().any(|id| id == hit) {
        return Under::Above;
    }
    if whole {
        Under::Elsewhere
    } else {
        Under::Unknown
    }
}

/// Whether a click at the point lands where it was aimed, as far as can
/// be told: only something else known to be there refuses it.
pub fn lands(u: Under) -> bool {
    u != Under::Elsewhere
}

/// The refusal: `thing` was aimed at and `over` is at its place instead,
/// in the window `popup` (title and id) when that is not the window acted
/// on. In the words of the refusal for another program covering it.
pub fn in_the_way(thing: &str, over: &str, popup: Option<(&str, isize)>) -> String {
    let (place, next) = match popup {
        Some((title, id)) => (
            format!(" in {title:?} (id={id})"),
            format!("read that window by its id (takeover_snapshot with window {id})"),
        ),
        None => (String::new(), "take a new takeover_snapshot".to_string()),
    };
    format!(
        "{thing} is covered there by {over}{place} of the same program (a menu, a popup or a \
         dialog over it), so a click would land on that; nothing was clicked. To go on, {next} \
         and act on what is there, or close it first"
    )
}

/// Whether an element of this control type does nothing of its own when
/// clicked, so one lying over the aimed element is most likely drawn
/// there and not in the way: a text, a picture, a pane, an adorner drawn
/// by hand. Everything else, and what has no type, is taken to act.
pub fn passive(control: &str) -> bool {
    matches!(control, "Text" | "Image" | "Pane" | "Custom")
}

/// A click refused because something passive of the same window lay over
/// its element, kept so the same click sent again goes through.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Covered {
    pub hwnd: isize,
    /// The aimed element's runtime id.
    pub id: Vec<i32>,
    /// The acting calls since the refusal. Looks in between are what the
    /// refusal asked for and are not counted.
    pub acted: u32,
}

impl Covered {
    /// What is kept of a refusal of the click on element `id` of window
    /// `hwnd`: nothing when what was in the way acts itself (`control`)
    /// or is in a window of its own (`popup`), which refuses every time.
    pub fn of(hwnd: isize, id: &[i32], control: &str, popup: bool) -> Option<Covered> {
        (passive(control) && !popup && !id.is_empty()).then(|| Covered {
            hwnd,
            id: id.to_vec(),
            acted: 0,
        })
    }

    /// Another call came in, one that acts or not.
    pub fn another_call(&mut self, acts: bool) {
        self.acted += u32::from(acts);
    }

    /// Whether a click on element `id` of window `hwnd`, covered again
    /// by something of type `control`, in a `popup` or not, now goes
    /// through: the same click, as the first action since the refusal,
    /// and what is in the way still does nothing of its own.
    pub fn lets(&self, hwnd: isize, id: &[i32], control: &str, popup: bool) -> bool {
        self.acted <= 1 && self.hwnd == hwnd && self.id == id && passive(control) && !popup
    }
}

/// What the refusal adds when the same click sent again will go through.
pub const AGAIN: &str = " What is in the way does nothing of its own when clicked, so it may \
    only be drawn over it (a label, a focus ring): if a look shows nothing over it, send the \
    same click again as your next action and it goes through.";

/// What the program said is at the click point.
pub(super) struct Hit {
    pub under: Under,
    /// The element there, as an answer names one, with its ref.
    pub what: String,
    /// Its control type.
    pub control: &'static str,
}

/// How long the program is given to say what is at a point no element
/// was named for. Longer than [`HIT_WAIT`]: the walk up to what the point
/// belongs to is a few calls more, and nothing is refused on it.
pub const SPOT_WAIT: Duration = Duration::from_millis(400);

/// How far up from the element at a point the control it belongs to is
/// looked for: the text of a button is one step, a picture in a link in
/// a row a few.
const SPOT_UP: usize = 4;

/// What is at a point, for the app's judgement of a click there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Spot {
    pub control: &'static str,
    pub name: String,
}

/// Control types a click acts on, as against the text or picture drawn
/// in them.
fn acts(control: &str) -> bool {
    matches!(
        control,
        "Button"
            | "SplitButton"
            | "Hyperlink"
            | "MenuItem"
            | "CheckBox"
            | "RadioButton"
            | "TabItem"
            | "ListItem"
            | "TreeItem"
            | "DataItem"
            | "ComboBox"
            | "Edit"
    )
}

/// Which of `up`, the element at a point and then what it sits in going
/// up, a click at the point is a click on: the nearest one that acts, so
/// the text "Send" in a button is the button and a word in a mail's row
/// is the row; failing that the nearest with a name; failing that the
/// element itself. None when nothing was found there.
pub fn belongs_to(up: &[(&'static str, String)]) -> Option<Spot> {
    let named = |seen: &&(&'static str, String)| !seen.1.trim().is_empty();
    up.iter()
        .find(|seen| acts(seen.0))
        .or_else(|| up.iter().find(named))
        .or(up.first())
        .map(|seen| Spot {
            control: seen.0,
            name: seen.1.clone(),
        })
}

/// Asks the program of process `pid` what is at `x, y` on screen, for a
/// click that names no element. None when it did not answer within
/// [`SPOT_WAIT`], would not say, or what is there is another program's:
/// nothing is told then, and the click is judged as one at a bare point.
pub(super) fn spot(
    uia: &IUIAutomation,
    one: &IUIAutomationCacheRequest,
    (x, y): (i32, i32),
    pid: u32,
) -> Option<Spot> {
    let (uia, one) = (Sent(uia.clone()), Sent(one.clone()));
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let read = || -> windows::core::Result<Option<Spot>> {
            let (uia, one) = (uia.get(), one.get());
            let hit = unsafe { uia.ElementFromPointBuildCache(POINT { x, y }, one) }?;
            if unsafe { hit.CurrentProcessId() }? != pid as i32 {
                return Ok(None);
            }
            let look = |el: &IUIAutomationElement| {
                let control = control_name(unsafe { el.CachedControlType() }.map_or(0, |c| c.0));
                let name = unsafe { el.CachedName() }
                    .map(|b| b.to_string())
                    .unwrap_or_default();
                (control, name)
            };
            let walker = unsafe { uia.RawViewWalker() }?;
            let mut up = vec![look(&hit)];
            let mut at = hit;
            for _ in 0..SPOT_UP {
                // The window itself is no control a click is on.
                let Ok(parent) = (unsafe { walker.GetParentElementBuildCache(&at, one) }) else {
                    break;
                };
                let seen = look(&parent);
                if seen.0 == "Window" {
                    break;
                }
                up.push(seen);
                at = parent;
            }
            Ok(belongs_to(&up))
        };
        let _ = tx.send(read().ok().flatten());
    });
    rx.recv_timeout(SPOT_WAIT).ok().flatten()
}

/// The runtime ids from `from` up the tree, `from` first, and whether the
/// walk ended at the top (or at `until`) and not at an error or [`DEPTH`].
fn up(
    walker: &IUIAutomationTreeWalker,
    from: &IUIAutomationElement,
    one: &IUIAutomationCacheRequest,
    until: &[i32],
) -> (Vec<Vec<i32>>, bool) {
    let mut ids = vec![runtime_id(from).unwrap_or_default()];
    let mut at = from.clone();
    for _ in 0..DEPTH {
        if !until.is_empty() && ids.last().is_some_and(|id| id == until) {
            return (ids, true);
        }
        match unsafe { walker.GetParentElementBuildCache(&at, one) } {
            Ok(parent) => {
                ids.push(runtime_id(&parent).unwrap_or_default());
                at = parent;
            }
            // No parent comes back as an error without a failure: the top.
            Err(e) => return (ids, e.code().is_ok()),
        }
    }
    (ids, false)
}

/// Asks the program of process `pid` what is at `x, y` on screen, and
/// where that is from `aim`. None when it did not answer within
/// [`HIT_WAIT`] or would not say. On a thread of its own, as every UI
/// Automation call here: a program that holds the call must not hold the
/// click, let alone the server.
pub(super) fn look(
    uia: &IUIAutomation,
    one: &IUIAutomationCacheRequest,
    aim: &IUIAutomationElement,
    (x, y): (i32, i32),
    pid: u32,
) -> Option<Hit> {
    let (uia, one, aim) = (Sent(uia.clone()), Sent(one.clone()), Sent(aim.clone()));
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let read = || -> windows::core::Result<Hit> {
            let (uia, one, aim) = (uia.get(), one.get(), aim.get());
            let hit = unsafe { uia.ElementFromPointBuildCache(POINT { x, y }, one) }?;
            // The raw view: what is at a point is often a part the control
            // view leaves out (a picture or a line of text in a button).
            let walker = unsafe { uia.RawViewWalker() }?;
            let aim_id = runtime_id(aim).unwrap_or_default();
            let (hit_up, hit_whole) = up(&walker, &hit, one, &aim_id);
            let mut aim_up = Vec::new();
            let mut aim_whole = true;
            if !hit_up.contains(&aim_id) {
                let stop = hit_up.first().cloned().unwrap_or_default();
                (aim_up, aim_whole) = up(&walker, aim, one, &stop);
                aim_up.remove(0);
            }
            let mut under = under(&aim_id, &hit_up, &aim_up, hit_whole && aim_whole);
            // Asked only before a refusal, since it is one more call.
            if under == Under::Elsewhere
                && unsafe { hit.CurrentProcessId() }.is_ok_and(|p| p != pid as i32)
            {
                under = Under::Unknown;
            }
            let control = control_name(unsafe { hit.CachedControlType() }.map_or(0, |c| c.0));
            let name = unsafe { hit.CachedName() }
                .map(|b| b.to_string())
                .unwrap_or_default();
            let mut what = if name.is_empty() {
                control.to_string()
            } else {
                format!("{control} {:?}", short(&name, 60))
            };
            if let Some(id) = hit_up.first().filter(|id| !id.is_empty()) {
                what.push_str(&format!(" [{}]", tree_diff::ref_of(id)));
            }
            Ok(Hit {
                under,
                what,
                control,
            })
        };
        let _ = tx.send(read().ok());
    });
    rx.recv_timeout(HIT_WAIT).ok().flatten()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_click_lands_on_the_aim_inside_it_or_on_what_it_sits_in() {
        let (aim, text, button, pane, window, desk) = (
            vec![7, 2],
            vec![7, 3],
            vec![7, 1],
            vec![7, 9],
            vec![7],
            vec![1],
        );
        // The aimed element itself.
        let up = [aim.clone(), pane.clone(), window.clone(), desk.clone()];
        assert_eq!(under(&aim, &up, &[], true), Under::Aim);
        // A line of text inside the aimed button.
        let up = [text.clone(), aim.clone(), window.clone(), desk.clone()];
        assert_eq!(under(&aim, &up, &[], true), Under::Inside);
        // The button the aimed text sits in, or the window itself when the
        // program's hit test goes no deeper.
        let aim_up = [button.clone(), window.clone(), desk.clone()];
        let hit_up = [button.clone(), window.clone(), desk.clone()];
        assert_eq!(under(&aim, &hit_up, &aim_up, true), Under::Above);
        let hit_up = [window.clone(), desk.clone()];
        assert_eq!(under(&aim, &hit_up, &aim_up, true), Under::Above);
        for u in [Under::Aim, Under::Inside, Under::Above, Under::Unknown] {
            assert!(lands(u), "{u:?}");
        }
    }

    #[test]
    fn a_menu_of_the_same_program_over_the_aim_refuses_the_click() {
        let (aim, item, menu, pane, window, desk) = (
            vec![7, 2],
            vec![8, 5],
            vec![8],
            vec![7, 9],
            vec![7],
            vec![1],
        );
        let hit_up = [item.clone(), menu.clone(), desk.clone()];
        let aim_up = [pane.clone(), window.clone(), desk.clone()];
        assert_eq!(under(&aim, &hit_up, &aim_up, true), Under::Elsewhere);
        assert!(!lands(Under::Elsewhere));
        // A walk that did not reach the top found nothing, which is not
        // the same as there being nothing: no refusal on a guess.
        assert_eq!(under(&aim, &hit_up, &aim_up, false), Under::Unknown);
        // Nor without an id to compare by.
        assert_eq!(under(&[], &hit_up, &aim_up, true), Under::Unknown);
        assert_eq!(under(&aim, &[Vec::new()], &aim_up, true), Under::Unknown);
        assert_eq!(under(&aim, &[], &aim_up, true), Under::Unknown);
    }

    #[test]
    fn the_refusal_names_what_is_in_the_way_and_where_to_read_it() {
        let no = in_the_way(
            "Button \"Save\"",
            "MenuItem \"Delete\" [e1]",
            Some(("", 77)),
        );
        assert!(no.contains("Button \"Save\" is covered there by MenuItem \"Delete\" [e1]"));
        assert!(no.contains("id=77"), "{no}");
        assert!(no.contains("nothing was clicked"), "{no}");
        let no = in_the_way("Button \"Save\"", "Group", None);
        assert!(no.contains("take a new takeover_snapshot"), "{no}");
    }

    #[test]
    fn a_passive_thing_over_the_aim_lets_the_same_click_through_next_time() {
        let id = [7, 2];
        // A label drawn over its button, in the same window.
        let mut kept = Covered::of(5, &id, "Text", false).unwrap();
        // A look in between is what the refusal asked for.
        kept.another_call(false);
        kept.another_call(true);
        assert!(kept.lets(5, &id, "Text", false));
        assert!(kept.lets(5, &id, "Image", false));
        // Only that element of that window.
        assert!(!kept.lets(5, &[7, 3], "Text", false));
        assert!(!kept.lets(6, &id, "Text", false));
        // What is in the way now acts itself, or is a popup's.
        assert!(!kept.lets(5, &id, "Button", false));
        assert!(!kept.lets(5, &id, "Text", true));
        // Another action came between: it is not the same click again.
        kept.another_call(true);
        assert!(!kept.lets(5, &id, "Text", false));
    }

    #[test]
    fn a_pressable_thing_or_a_popup_in_the_way_refuses_every_time() {
        let id = [7, 2];
        for control in [
            "Button",
            "MenuItem",
            "Hyperlink",
            "ListItem",
            "CheckBox",
            "Edit",
            "",
        ] {
            assert_eq!(Covered::of(5, &id, control, false), None, "{control}");
            assert!(!passive(control), "{control}");
        }
        for control in ["Text", "Image", "Pane", "Custom"] {
            assert!(passive(control), "{control}");
            assert!(Covered::of(5, &id, control, false).is_some(), "{control}");
            // In a window of its own it is a menu or a dialog over it.
            assert_eq!(Covered::of(5, &id, control, true), None, "{control}");
        }
        // Without an id the same click can not be told again.
        assert_eq!(Covered::of(5, &[], "Text", false), None);
    }

    #[test]
    fn a_point_is_a_click_on_the_nearest_control_that_acts() {
        let up = |v: &[(&'static str, &str)]| -> Vec<(&'static str, String)> {
            v.iter().map(|(c, n)| (*c, n.to_string())).collect()
        };
        let spot = |control, name: &str| {
            Some(Spot {
                control,
                name: name.into(),
            })
        };
        // The text of a button is the button.
        let send = up(&[("Text", "Send"), ("Button", "Send"), ("Pane", "")]);
        assert_eq!(belongs_to(&send), spot("Button", "Send"));
        // A picture with no name in a link is the link.
        let link = up(&[("Image", ""), ("Hyperlink", "Pay now"), ("Group", "")]);
        assert_eq!(belongs_to(&link), spot("Hyperlink", "Pay now"));
        // A word of a mail's subject is its row, which only selects.
        let row = up(&[
            ("Text", "Delete the old backups"),
            ("ListItem", "Mail from Ann"),
        ]);
        assert_eq!(belongs_to(&row), spot("ListItem", "Mail from Ann"));
        // Nothing that acts: the nearest thing with a name.
        let label = up(&[("Image", ""), ("Custom", "Send"), ("Pane", "Toolbar")]);
        assert_eq!(belongs_to(&label), spot("Custom", "Send"));
        // Nothing named either: what is there.
        assert_eq!(
            belongs_to(&up(&[("Pane", ""), ("Pane", "")])),
            spot("Pane", "")
        );
        assert_eq!(belongs_to(&[]), None);
    }

    #[test]
    fn the_hit_test_is_on_unless_set_to_zero() {
        assert!(on_by(None));
        assert!(on_by(Some("1")));
        assert!(on_by(Some("")));
        assert!(!on_by(Some("0")));
        assert!(!on_by(Some(" 0 ")));
    }
}
