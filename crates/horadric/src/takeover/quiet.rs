//! A click without the pointer: a plain left click on an element that
//! offers a UI Automation pattern is done by that pattern, for the
//! Hireling. No window comes forward, the human's pointer stays where it
//! is, and they go on working meanwhile.
//!
//! How it holds together:
//!
//! - **One way, picked before anything is done** ([`pattern_for`]): toggle,
//!   then select, then expand, then invoke; a row is selected rather than
//!   toggled, since a click at its middle selects it. The engine never
//!   follows a pattern with a second try of its own, not even a real
//!   click: a pattern that failed or was not confirmed may still have
//!   acted.
//! - **In a process of its own** (`takeover_helper/act.rs`). A program
//!   that opens a modal dialog from a pattern holds the call until the
//!   dialog closes, and with it every later UI Automation call of the
//!   calling process to that program. So the engine never calls a click's
//!   pattern itself: a throwaway process does, and is ended after
//!   [`DONE_WAIT`]. What it held dies with it, and the engine's own UI
//!   Automation reads and answers the dialog. This supersedes "do not
//!   bring invoke back for clicks" of 2026-11-16, whose reason was that
//!   hold.
//! - **Not confirmed is said, never mended.** A pattern still going when
//!   its process is ended has most likely opened a dialog. The answer says
//!   it is not confirmed and to look again.
//! - **Invoke behind a switch**, [`INVOKE_ENV`], off unless set to 1:
//!   invoke is what opens dialogs, and nobody has tried the containment on
//!   screen yet. Toggle and select are on.
//! - **A way back to the real click.** Some elements offer a pattern that
//!   does nothing. When a pattern click changed nothing, or failed before
//!   it was called, the same click sent again goes as a real one
//!   ([`Patterned`]): the model's own second send, after it was told. One
//!   that failed in the call itself may have done half its work, and is
//!   not followed by a real click any more than one not confirmed.
//! - **The element's own state has the last word.** What the screen's
//!   diff shows can miss a box that did get ticked. So the state the
//!   pattern changes (ticked, selected, open) is read before and after,
//!   and again before any real click: one that would undo what the
//!   pattern did is refused ([`took`], [`falls_back`]).
//! - **A reflex too**, with no model to send the click again: its click
//!   goes by a pattern only where that state can confirm it, and what the
//!   state does not confirm is said and never mended, but for a row or a
//!   tab picked, where a real click after it does no more than pick it
//!   ([`for_reflex`], [`reflex_came`]).
//! - **Measured.** `click.way` in the trace says which way every click
//!   went and how it came out, so the share of pattern clicks can be
//!   counted.

use std::io::{BufRead, BufReader};
use std::os::windows::process::CommandExt;
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::OnceLock;
use std::thread;
use std::time::{Duration, Instant};

use crate::takeover_helper::act;
pub use crate::takeover_helper::act::{Order, Way};

/// What lets a click be done by the invoke pattern when set to 1.
pub const INVOKE_ENV: &str = "HORADRIC_HIRELING_INVOKE";

/// How long the process is given to start, find the element and get its
/// pattern. Nothing has been done to the program until then, so waiting
/// costs only time, and ending it then is known to have done nothing.
pub const START_WAIT: Duration = Duration::from_secs(4);

/// How long the pattern is given once it is called. A program answers one
/// in milliseconds unless it opened something that waits for the human.
pub const DONE_WAIT: Duration = Duration::from_millis(1000);

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Whether `value` of [`INVOKE_ENV`] turns invoke on: only a plain 1.
pub fn invoke_by(value: Option<&str>) -> bool {
    value.is_some_and(|v| v.trim() == "1")
}

/// Whether clicks may go by the invoke pattern, read once.
pub(super) fn invoke_on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| invoke_by(std::env::var(INVOKE_ENV).ok().as_deref()))
}

/// The patterns an element offers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Offers {
    pub toggle: bool,
    pub select: bool,
    pub expand: bool,
    pub invoke: bool,
}

/// Whether an element of this control type is only ever clicked with the
/// pointer, whatever patterns it claims. A menu runs a loop of its own
/// that wants its window in front, and a split button's click and its
/// arrow are two things a pattern can not tell apart. On a surface (a
/// document, a pane, a picture, a control drawn by hand, the window) and
/// in a field, a click means a place.
pub fn by_pointer_only(control: &str) -> bool {
    matches!(
        control,
        "MenuItem"
            | "Menu"
            | "MenuBar"
            | "SplitButton"
            | "Document"
            | "Pane"
            | "Image"
            | "Custom"
            | "Window"
            | "Edit"
    )
}

/// A row of a list, a table or a tree.
fn is_row(control: &str) -> bool {
    matches!(control, "ListItem" | "DataItem" | "TreeItem")
}

/// The one pattern a plain left click on an element goes by, None for a
/// real click. `expanded` is whether it is open now, `invoke_on` the
/// switch.
///
/// An element whose only pattern is expanding is left to the engine,
/// which has expanded those itself since before this. A row that can be
/// both ticked and selected is selected, as a click at its middle does.
pub fn pattern_for(offers: Offers, control: &str, expanded: bool, invoke_on: bool) -> Option<Way> {
    if by_pointer_only(control) {
        return None;
    }
    if offers.select && is_row(control) {
        return Some(Way::Select);
    }
    if offers.toggle {
        return Some(Way::Toggle);
    }
    if offers.select {
        return Some(Way::Select);
    }
    if offers.expand {
        return offers
            .invoke
            .then_some(if expanded { Way::Collapse } else { Way::Expand });
    }
    (offers.invoke && invoke_on).then_some(Way::Invoke)
}

/// What came of a pattern.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Came {
    /// The program took it.
    Done,
    /// It was called and had not come back when its process was ended.
    Unconfirmed,
    /// The pattern could not be got, and why. It was never called, so
    /// nothing was done.
    Failed(String),
    /// The pattern was called and came back with an error, and why. It
    /// may have done half its work.
    Broke(String),
    /// The element is not in the window any more. Nothing was done.
    Gone,
    /// It was never called, and why. Nothing was done.
    NotDone(String),
}

impl Came {
    /// A word for the trace.
    pub fn word(&self) -> &'static str {
        match self {
            Came::Done => "done",
            Came::Unconfirmed => "unconfirmed",
            Came::Failed(_) => "failed",
            Came::Broke(_) => "broke",
            Came::Gone => "gone",
            Came::NotDone(_) => "not done",
        }
    }
}

/// What came of a pattern, from the `lines` its process said before it
/// ended or was ended. Whether the pattern was called is what matters
/// most, and the process says so itself, right before it calls
/// (`act::CALLING`): an error before that word changed nothing, one after
/// it may have.
pub fn came_of(lines: &[String]) -> Came {
    let after = |word: &str| {
        lines.iter().find_map(|l| {
            let rest = l.strip_prefix(word)?;
            (rest.is_empty() || rest.starts_with(' ')).then(|| rest.trim().to_string())
        })
    };
    if after(act::DONE).is_some() {
        return Came::Done;
    }
    let called = after(act::CALLING).is_some();
    if let Some(why) = after(act::FAILED) {
        return match called {
            true => Came::Broke(why),
            false => Came::Failed(why),
        };
    }
    if called {
        return Came::Unconfirmed;
    }
    // Ended while it got the pattern: nothing was called.
    if after(act::FOUND).is_some() {
        return Came::NotDone("the program did not hand out the pattern in time".into());
    }
    if after(act::GONE).is_some() {
        return Came::Gone;
    }
    match after(act::ERROR) {
        Some(why) => Came::NotDone(why),
        None => Came::NotDone("the program did not answer in time".into()),
    }
}

/// Whether the process has said its last word in `lines`, so how long it
/// takes to end is not waited: every outcome but the two it may still
/// speak past, called and not back, and not yet called.
pub fn last_word(lines: &[String]) -> bool {
    match came_of(lines) {
        Came::Unconfirmed => false,
        Came::NotDone(_) => lines.iter().any(|l| l.starts_with(act::ERROR)),
        _ => true,
    }
}

/// Carries out `order` in a process of its own and says what came of it,
/// ending the process once it is past its time.
pub(super) fn run(order: &Order) -> Came {
    let exe = match std::env::current_exe() {
        Ok(exe) => exe,
        Err(e) => return Came::NotDone(format!("this program could not find its own file ({e})")),
    };
    let mut child = match Command::new(exe)
        .arg("takeover-helper")
        .args(order.args())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
    {
        Ok(child) => child,
        Err(e) => return Came::NotDone(format!("the process for it could not be started ({e})")),
    };
    let (tx, rx) = mpsc::channel();
    if let Some(out) = child.stdout.take() {
        thread::spawn(move || {
            for line in BufReader::new(out).lines().map_while(Result::ok) {
                if tx.send(line).is_err() {
                    break;
                }
            }
        });
    }
    let begun = Instant::now();
    let mut called: Option<Instant> = None;
    let mut lines: Vec<String> = Vec::new();
    loop {
        let left = match called {
            Some(at) => DONE_WAIT.saturating_sub(at.elapsed()),
            None => START_WAIT.saturating_sub(begun.elapsed()),
        };
        match rx.recv_timeout(left) {
            Ok(line) => {
                if line == act::CALLING {
                    called = Some(Instant::now());
                }
                lines.push(line);
                if last_word(&lines) {
                    break;
                }
            }
            // Past its time, or it ended and said all it had to say.
            Err(RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected) => break,
        }
    }
    // Ended whether it is past its time or done: what it holds, a call a
    // modal dialog keeps from coming back, must not outlive the answer.
    let _ = child.kill();
    let _ = child.wait();
    // What it said between the last look and its end: "calling" among it
    // means the pattern was called after all.
    lines.extend(rx.iter());
    came_of(&lines)
}

/// What the pattern `way` changes on its element, as UI Automation
/// numbers it: how a box is ticked, whether a row is picked, whether a
/// list is open. None for what has no such state (a button invoked) or
/// would not say.
pub type State = Option<i32>;

/// Whether the pattern did act, read off the element's own state from
/// `before` it to `after`: only a change both reads show. A row picked
/// that was picked already reads the same, as a pattern that does nothing
/// does.
pub fn took(before: State, after: State) -> bool {
    matches!((before, after), (Some(b), Some(a)) if b != a)
}

/// Whether a click done by a pattern, whose state was `before` it, may
/// now go as a real one, the state being `now`: only when the state did
/// not change. A box the pattern ticked after all would be unticked by
/// the real click. Where one of the two reads is missing nothing can be
/// told, and the click does not go; an element with no state at all (a
/// button invoked) falls back as before, on the screen's word alone.
pub fn falls_back(before: State, now: State) -> bool {
    match (before, now) {
        (Some(b), Some(n)) => b == n,
        (None, None) => true,
        _ => false,
    }
}

/// The last click done by a pattern, kept so the same click sent again
/// can go as a real one when the pattern did nothing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Patterned {
    pub hwnd: isize,
    /// The element's runtime id.
    pub id: Vec<i32>,
    /// The element's state before the pattern, for [`falls_back`].
    pub before: State,
    /// Its state showed the pattern act, whatever the screen's diff says.
    pub took: bool,
    /// The program took the pattern: only then does "nothing changed"
    /// mean the pattern does nothing. One not confirmed may still land,
    /// and is never followed by a real click on the engine's own account.
    pub sure: bool,
    /// No other call came since, so an answer being made is this click's.
    pub fresh: bool,
    /// The same click sent again goes as a real one.
    pub real_next: bool,
}

impl Patterned {
    /// A pattern click on element `id` of window `hwnd` that came to
    /// `came`, the element's state being `before` it and `after`. One
    /// whose pattern could not be got or that was never called is a real
    /// click next time at once: the model was told so, and sending it
    /// again is its choice. One that broke in the call is not: it may
    /// have acted.
    pub fn new(hwnd: isize, id: Vec<i32>, came: &Came, before: State, after: State) -> Patterned {
        Patterned {
            hwnd,
            id,
            before,
            took: *came == Came::Done && took(before, after),
            sure: *came == Came::Done,
            fresh: true,
            real_next: matches!(came, Came::Failed(_) | Came::NotDone(_)),
        }
    }

    /// Another call came in.
    pub fn another_call(&mut self) {
        self.fresh = false;
    }

    /// Whether the answer being made is this click's and its state showed
    /// it act, so "nothing changed" is not said of it: the diff missed
    /// what the element itself tells.
    pub fn acted(&self) -> bool {
        self.fresh && self.took
    }

    /// The answer being made says nothing changed. Whether that was this
    /// click's answer, so the click goes as a real one next time.
    pub fn changed_nothing(&mut self) -> bool {
        if self.fresh && self.sure && !self.took {
            self.real_next = true;
        }
        self.fresh && self.real_next
    }

    /// Whether a click on element `id` of window `hwnd` now goes as a
    /// real one.
    pub fn real_for(&self, hwnd: isize, id: &[i32]) -> bool {
        self.real_next && self.hwnd == hwnd && self.id == id
    }
}

/// What refuses the real click after a pattern whose element changed
/// state after all.
pub fn took_after_all(thing: &str) -> String {
    format!(
        "{thing} did change when it was clicked through UI Automation (its state is not what it \
         was before that click), so the click worked and was not sent again as a real one, which \
         would have undone it. Look at what it shows now; if it needs another click after all, \
         send it again"
    )
}

/// What refuses the real click after a pattern when the element's state
/// can not be read any more.
pub fn can_not_tell(thing: &str) -> String {
    format!(
        "whether {thing} changed when it was clicked through UI Automation can not be told (its \
         state does not read now), so it was not clicked again, which could undo it. Take a \
         takeover_snapshot and look at it; if it still needs the click, send it again"
    )
}

/// The way a reflex's click goes by a pattern, None for a real click. A
/// reflex has no model behind it to look and send the click again, so
/// only what the element's own state can confirm goes by a pattern: not
/// an invoke, which leaves no state, and nothing whose state does not
/// read before the click.
pub fn for_reflex(way: Option<Way>, before: State) -> Option<Way> {
    way.filter(|w| *w != Way::Invoke && before.is_some())
}

/// What a reflex does after its pattern click.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reflex {
    /// The state shows it done.
    Took,
    /// The pattern did nothing, and a real click does no harm if it did
    /// after all: asked about anew and sent.
    Real,
    /// It can not be told, or a real click could undo it: said, and left.
    Unsure,
}

/// What a reflex does after a pattern click by `way` that came to `came`,
/// the element's state being `before` it and `after`. A row or a tab
/// picked is done when it reads as picked, changed or not, and is the one
/// click a real one may follow: picking twice picks once. A box ticked or
/// a list opened that reads as before may only be slow, and a real click
/// then would untick or close it again. A pattern that was never called
/// did nothing, whatever it was.
pub fn reflex_came(way: Way, came: &Came, before: State, after: State) -> Reflex {
    if *came != Came::Done {
        return match came {
            // Never called, so a real click is the first click.
            Came::Failed(_) | Came::NotDone(_) => Reflex::Real,
            _ => Reflex::Unsure,
        };
    }
    match way {
        Way::Select if after == Some(1) => Reflex::Took,
        Way::Select if after == Some(0) => Reflex::Real,
        _ if took(before, after) => Reflex::Took,
        _ => Reflex::Unsure,
    }
}

/// What an answer adds to "nothing changed" after a pattern click.
pub const REAL_NEXT: &str = "It was done through UI Automation, without the pointer. If the \
    element needs a real click, look first, then send the same click again: it then goes as a \
    real click.";

#[cfg(test)]
mod tests {
    use super::*;

    fn offers(toggle: bool, select: bool, expand: bool, invoke: bool) -> Offers {
        Offers {
            toggle,
            select,
            expand,
            invoke,
        }
    }

    #[test]
    fn a_click_goes_by_exactly_one_pattern_or_none() {
        let way = |o, control| pattern_for(o, control, false, false);
        // Toggle, then select, then expand, then invoke.
        assert_eq!(
            way(offers(true, true, true, true), "CheckBox"),
            Some(Way::Toggle)
        );
        assert_eq!(
            way(offers(false, true, true, true), "TabItem"),
            Some(Way::Select)
        );
        assert_eq!(
            way(offers(false, true, false, false), "RadioButton"),
            Some(Way::Select)
        );
        assert_eq!(
            way(offers(false, false, true, true), "Button"),
            Some(Way::Expand)
        );
        let open = pattern_for(offers(false, false, true, true), "Button", true, false);
        assert_eq!(open, Some(Way::Collapse));
        // A row is selected even where it can be ticked: a click at its
        // middle selects it. A file in a folder is selected, never opened.
        assert_eq!(
            way(offers(true, true, false, false), "ListItem"),
            Some(Way::Select)
        );
        assert_eq!(
            way(offers(false, true, false, true), "ListItem"),
            Some(Way::Select)
        );
        assert_eq!(
            way(offers(false, true, true, true), "TreeItem"),
            Some(Way::Select)
        );
        // What only expands stays with the engine, and nothing to offer is
        // a real click.
        assert_eq!(way(offers(false, false, true, false), "ComboBox"), None);
        assert_eq!(way(offers(false, false, false, false), "Text"), None);
    }

    #[test]
    fn invoke_is_only_picked_with_its_switch_on() {
        let button = offers(false, false, false, true);
        assert_eq!(pattern_for(button, "Button", false, false), None);
        assert_eq!(
            pattern_for(button, "Button", false, true),
            Some(Way::Invoke)
        );
        assert_eq!(
            pattern_for(button, "Hyperlink", false, true),
            Some(Way::Invoke)
        );
        assert!(!invoke_by(None));
        assert!(!invoke_by(Some("")));
        assert!(!invoke_by(Some("0")));
        assert!(!invoke_by(Some("true")));
        assert!(invoke_by(Some("1")));
        assert!(invoke_by(Some(" 1 ")));
    }

    #[test]
    fn menus_surfaces_and_fields_are_always_clicked_with_the_pointer() {
        let all = offers(true, true, true, true);
        for control in [
            "MenuItem",
            "Menu",
            "MenuBar",
            "SplitButton",
            "Document",
            "Pane",
            "Image",
            "Custom",
            "Window",
            "Edit",
        ] {
            assert_eq!(pattern_for(all, control, false, true), None, "{control}");
        }
    }

    fn said(lines: &[&str]) -> Came {
        came_of(&lines.iter().map(|l| l.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn what_came_of_a_pattern_is_read_from_how_far_its_process_got() {
        assert_eq!(said(&["found", "calling", "done"]), Came::Done);
        // The pattern could not be got: nothing was called.
        assert_eq!(
            said(&["found", "failed The element is not enabled."]),
            Came::Failed("The element is not enabled.".into())
        );
        // The call itself came back with an error: it may have acted.
        assert_eq!(
            said(&["found", "calling", "failed Unspecified error"]),
            Came::Broke("Unspecified error".into())
        );
        // Called and not back when the process was ended: it may have
        // acted, and most likely opened a dialog.
        assert_eq!(said(&["found", "calling"]), Came::Unconfirmed);
        // Ended while the pattern was got: nothing was called.
        assert!(matches!(said(&["found"]), Came::NotDone(_)));
        // Never called: nothing was done.
        assert_eq!(said(&["gone"]), Came::Gone);
        assert_eq!(
            said(&["error Access is denied."]),
            Came::NotDone("Access is denied.".into())
        );
        assert!(matches!(said(&[]), Came::NotDone(_)));
        // A word is a whole word.
        assert!(matches!(said(&["donering"]), Came::NotDone(_)));
    }

    #[test]
    fn a_pattern_that_did_nothing_makes_the_same_click_real_next_time() {
        // The program took it, and the answer says nothing changed.
        let mut p = Patterned::new(5, vec![1, 2], &Came::Done, Some(0), Some(0));
        assert!(!p.real_for(5, &[1, 2]));
        assert!(!p.acted());
        assert!(p.changed_nothing());
        p.another_call();
        assert!(p.real_for(5, &[1, 2]));
        // Only that element of that window.
        assert!(!p.real_for(5, &[1, 3]));
        assert!(!p.real_for(6, &[1, 2]));

        // "Nothing changed" in the answer of a later call is not about
        // this click.
        let mut p = Patterned::new(5, vec![1, 2], &Came::Done, None, None);
        p.another_call();
        assert!(!p.changed_nothing());
        assert!(!p.real_for(5, &[1, 2]));

        // One not confirmed may still land: never a real click after it.
        // Nor one that broke in the call, which may have done half.
        for came in [Came::Unconfirmed, Came::Broke("no".into())] {
            let mut p = Patterned::new(5, vec![1, 2], &came, Some(0), Some(0));
            assert!(!p.changed_nothing(), "{came:?}");
            assert!(!p.real_for(5, &[1, 2]), "{came:?}");
        }

        // One whose pattern could not be got, or that was never called,
        // is a real click next time at once.
        for came in [Came::Failed("no".into()), Came::NotDone("slow".into())] {
            let p = Patterned::new(5, vec![1, 2], &came, Some(0), Some(0));
            assert!(p.real_for(5, &[1, 2]), "{came:?}");
        }
        // An element that is gone is neither.
        let gone = Patterned::new(5, vec![1, 2], &Came::Gone, None, None);
        assert!(!gone.real_for(5, &[1, 2]));
    }

    #[test]
    fn a_box_that_did_get_ticked_is_never_clicked_again_for_real() {
        // The diff missed it, the element's own state did not: "nothing
        // changed" is not this click's, and no real click is promised.
        let mut p = Patterned::new(5, vec![1, 2], &Came::Done, Some(0), Some(1));
        assert!(p.acted());
        assert!(!p.changed_nothing());
        assert!(!p.real_for(5, &[1, 2]));
        assert!(took(Some(0), Some(1)));
        assert!(!took(Some(1), Some(1)));
        assert!(!took(None, Some(1)));
        assert!(!took(Some(1), None));
        // Before the real click the state is read again: it goes only
        // when the state is what it was before the pattern.
        assert!(falls_back(Some(0), Some(0)));
        assert!(!falls_back(Some(0), Some(1)));
        // A program slow to tick: unchanged right after, changed by now.
        let slow = Patterned::new(5, vec![1, 2], &Came::Done, Some(0), Some(0));
        assert!(!falls_back(slow.before, Some(1)));
        // One read missing tells nothing, so nothing is clicked; no
        // state at all (a button invoked) goes on the screen's word.
        assert!(!falls_back(Some(0), None));
        assert!(!falls_back(None, Some(0)));
        assert!(falls_back(None, None));
        assert!(took_after_all("CheckBox \"Bold\"").contains("not sent again"));
        assert!(can_not_tell("CheckBox \"Bold\"").contains("not clicked again"));
    }

    #[test]
    fn the_process_is_waited_for_only_while_it_may_still_speak() {
        let lines = |l: &[&str]| l.iter().map(|l| l.to_string()).collect::<Vec<_>>();
        assert!(!last_word(&lines(&[])));
        assert!(!last_word(&lines(&["found"])));
        assert!(!last_word(&lines(&["found", "calling"])));
        assert!(last_word(&lines(&["found", "calling", "done"])));
        assert!(last_word(&lines(&["found", "failed no"])));
        assert!(last_word(&lines(&["found", "calling", "failed no"])));
        assert!(last_word(&lines(&["gone"])));
        assert!(last_word(&lines(&["error Access is denied."])));
    }

    #[test]
    fn a_reflex_clicks_by_a_pattern_only_what_its_state_can_confirm() {
        assert_eq!(for_reflex(Some(Way::Select), Some(0)), Some(Way::Select));
        assert_eq!(for_reflex(Some(Way::Toggle), Some(1)), Some(Way::Toggle));
        // No state to read, or an invoke, which leaves none: a real click.
        assert_eq!(for_reflex(Some(Way::Toggle), None), None);
        assert_eq!(for_reflex(Some(Way::Invoke), Some(0)), None);
        assert_eq!(for_reflex(None, Some(0)), None);

        let done = Came::Done;
        // A tab picked, or one that was picked already.
        assert_eq!(
            reflex_came(Way::Select, &done, Some(0), Some(1)),
            Reflex::Took
        );
        assert_eq!(
            reflex_came(Way::Select, &done, Some(1), Some(1)),
            Reflex::Took
        );
        // The pattern did nothing: a real click picks it, and picking
        // twice is picking once.
        assert_eq!(
            reflex_came(Way::Select, &done, Some(0), Some(0)),
            Reflex::Real
        );
        assert_eq!(
            reflex_came(Way::Select, &Came::Failed("no".into()), Some(0), None),
            Reflex::Real
        );
        // A box that reads as before may only be slow: never unticked by
        // a real click on the engine's own account.
        assert_eq!(
            reflex_came(Way::Toggle, &done, Some(0), Some(1)),
            Reflex::Took
        );
        assert_eq!(
            reflex_came(Way::Toggle, &done, Some(0), Some(0)),
            Reflex::Unsure
        );
        assert_eq!(
            reflex_came(Way::Expand, &done, Some(0), Some(0)),
            Reflex::Unsure
        );
        assert_eq!(
            reflex_came(Way::Expand, &done, Some(0), Some(1)),
            Reflex::Took
        );
        // An unknown outcome is never followed by a real click.
        for came in [Came::Unconfirmed, Came::Broke("no".into()), Came::Gone] {
            for way in [Way::Select, Way::Toggle, Way::Expand] {
                assert_eq!(
                    reflex_came(way, &came, Some(0), None),
                    Reflex::Unsure,
                    "{came:?}"
                );
            }
        }
        // A pattern never called did nothing: the real click is the first.
        assert_eq!(
            reflex_came(Way::Toggle, &Came::Failed("no".into()), Some(0), Some(0)),
            Reflex::Real
        );
    }
}
