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

/// What the program said is at the click point.
pub(super) struct Hit {
    pub under: Under,
    /// The element there, as an answer names one, with its ref.
    pub what: String,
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
            Ok(Hit { under, what })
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
        let (aim, text, button, pane, window, desk) =
            (vec![7, 2], vec![7, 3], vec![7, 1], vec![7, 9], vec![7], vec![1]);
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
        let (aim, item, menu, pane, window, desk) =
            (vec![7, 2], vec![8, 5], vec![8], vec![7, 9], vec![7], vec![1]);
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
        let no = in_the_way("Button \"Save\"", "MenuItem \"Delete\" [e1]", Some(("", 77)));
        assert!(no.contains("Button \"Save\" is covered there by MenuItem \"Delete\" [e1]"));
        assert!(no.contains("id=77"), "{no}");
        assert!(no.contains("nothing was clicked"), "{no}");
        let no = in_the_way("Button \"Save\"", "Group", None);
        assert!(no.contains("take a new takeover_snapshot"), "{no}");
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
