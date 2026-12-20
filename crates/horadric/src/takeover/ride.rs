//! The screen rides along (docs/plan/skydive.md, step 8): for the
//! Hireling, every action's answer carries what the action changed, so the
//! model need not call `takeover_snapshot` before its next click. The
//! engine's other sessions are not changed by any of this.
//!
//! How it holds together:
//!
//! - **Refs are stable.** A ref is made from the element's UI Automation
//!   runtime id (`tree_diff::ref_of`), so the same element has the same ref
//!   in every read of its window, here and in the app. An action by a ref
//!   no read of the window has any more is refused with what to do
//!   instead, never aimed at a look-alike (`Takeover::by_ref`).
//! - **The window acted on, not the one in front.** After an action the
//!   keyboard goes back to the human's own window, so the window in front
//!   is often theirs. What rides along is what the action opened first
//!   (a dialog, a menu, a popup another window owns), each told whole, then
//!   the window acted on as a diff, or its program's main window when the
//!   action closed it ([`Acted`]).
//! - **A diff, not the tree.** What the session was told of each window is
//!   kept (`Snap::seen`), and only the actionable elements added, removed
//!   or changed are told, after where the keyboard is. Past [`RIDE_LINES`]
//!   lines, or when most of the window changed, the window is told whole
//!   instead, a long list as its rows in view and a count.
//! - **Complete, whenever the quiet wait ended.** The diff is between two
//!   whole reads, never built from the watcher's events, so a burst the
//!   watcher folded into one is all in it. What comes after the read is in
//!   the next one, and a window that opened while this one was read is
//!   looked for again before answering.
//! - **Quick.** The read is the lean one (only what is on screen, the
//!   program leaving the rest out), each window is given [`RIDE_WAIT`]
//!   and all of it [`RIDE_BUDGET`], and a window that waits behind a
//!   dialog the action opened is not read at all. `ride.end` in the
//!   trace says how long it took, and how many elements and windows.
//! - **Only where the session may look.** A window is read only when it
//!   is of the program acted on, or of one the app let this session into,
//!   and not one the companion never reads (`companion::front::never_read`:
//!   password managers, private windows, the human's own list). One that
//!   is not is not read at all, and not even its title is told.
//! - **On demand only.** Nothing stays connected to a program between
//!   actions. A UI Automation client that stays connected switches on the
//!   accessibility mode of Edge, Chrome and every Electron program (the
//!   new Outlook among them), which is known to slow them
//!   (docs/plan/companion.md, step 0).
//!
//! # For the Hireling's session worker
//!
//! Each new sentence gets the state of the window the human was using
//! from the app side, in one call:
//! `horadric_ui::companion::front::front_state(&mut seen, may_read)`. It
//! returns the text to put after the human's words inside the fence (it
//! starts with the companion's `FRAMING`), or None when there is nothing
//! to tell. Keep one `tree_diff::Seen` per talker session and pass it
//! every time, so a sentence carries a diff of what that talker saw
//! before; start a fresh one with a fresh session. `may_read` is the
//! session's grant check, by process id and program file name. The read
//! itself is this file's [`read_items`], handed to the app by [`register`]
//! when it starts.

use std::time::{Duration, Instant};

use horadric_core::hireling_trace::mark_here;
use horadric_core::tree_diff::{self, Item};
use serde_json::Value;
use windows::Win32::Foundation::{HWND, LPARAM};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
use windows::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled;
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetClassNameW, GetWindowThreadProcessId, IsWindow, IsWindowVisible,
};

use super::{
    each, hwnd, info, items_of, out_of_reach, recheck, root_owner, text, window_rect, Takeover,
    Window, TREE_WAIT,
};
use crate::takeover_watch::{self as watch, What};

/// The most bytes a lean `takeover_snapshot` holds for the Hireling: about
/// two thousand tokens, where a whole tree is up to seventeen thousand.
pub const LEAN_TEXT: usize = 8_000;

/// The most lines of a diff that rides along before the window is told
/// whole instead.
pub const RIDE_LINES: usize = 40;

/// The most bytes of what rides along, all windows together.
pub const RIDE_BYTES: usize = 6_000;

/// How long one window's read after an action may take. A program that
/// does not answer in this costs the answer its screen, not its speed.
pub const RIDE_WAIT: Duration = Duration::from_millis(1_500);

/// How long all the reads after an action may take together.
pub const RIDE_BUDGET: Duration = Duration::from_millis(2_500);

/// The most windows an action opened that are read: a dialog and a menu,
/// or a menu and its submenu.
const OPENED_MOST: usize = 3;

/// Whether this server serves the Hireling, which the app says when it
/// starts the session, read as the stops read it.
pub fn is_hireling() -> bool {
    super::touch::hireling()
}

/// `list` with the titles of the windows the companion never reads
/// (password managers, private windows, the human's own list) taken out,
/// for the Hireling: what it reads reaches a model with no glide between
/// it and the screen. Every other session's list is as it was.
pub fn unread_kept_out(mut list: Vec<Window>) -> Vec<Window> {
    if is_hireling() {
        for w in list.iter_mut() {
            if horadric_ui::companion::front::never_read(w.hwnd) {
                w.title = NEVER_READ_TITLE.into();
            }
        }
    }
    list
}

/// Whether the answer of tool `name` carries what was read off the screen:
/// names, values, titles and text of the programs.
fn reads_screen(name: &str) -> bool {
    let verb = name.split_once('_').map_or(name, |(_, verb)| verb);
    // A pointing answer names what it framed, words off the window's
    // picture among them.
    acts(name)
        || matches!(
            verb,
            "snapshot" | "text" | "changes" | "wait" | "point" | "numbers"
        )
}

/// Puts the companion's framing before the Hireling's answer of tool
/// `name` when it carries screen text, as the plan has it: what is read
/// is not an order, and reaches the model fenced as seen.
pub fn fence(name: &str, out: &mut Vec<Value>) {
    if is_hireling() && reads_screen(name) && !out.is_empty() {
        out.insert(0, text(horadric_ui::companion::front::FRAMING));
    }
}

/// [`fence`] for a script that stopped, whose error says what it saw
/// instead. A single action's error is the engine's own words.
pub fn fence_error(name: &str, e: String) -> String {
    if is_hireling() && name.ends_with("_do") {
        format!("{}\n\n{e}", horadric_ui::companion::front::FRAMING)
    } else {
        e
    }
}

/// What stands for the title of a window Horadric never reads.
pub const NEVER_READ_TITLE: &str = "(a window Horadric never reads)";

/// Whether the tool `name` acts on the screen, so its answer carries
/// what the action changed.
pub(super) fn acts(name: &str) -> bool {
    let verb = name.split_once('_').map_or(name, |(_, verb)| verb);
    matches!(verb, "click" | "type" | "press" | "drag" | "do")
}

/// What an answer says, in the engine's own words and before what the
/// screen shows, when its action changed nothing. A model that is told
/// "clicked" and then a window that reads as before tends to say it
/// worked, or to click again; this is what it is to do instead.
pub const NOTHING_CHANGED: &str = "Nothing changed: the action was sent, but nothing in the \
    window it was sent to changed and nothing opened. Do not send the same action again and do \
    not say it worked. Look at what is there (takeover_snapshot, or takeover_screenshot when the \
    controls say too little) and try another way.";

/// What refuses, once, the same action sent again right after an answer
/// that said [`NOTHING_CHANGED`].
pub const LOOK_FIRST: &str = "this is the same action that was just answered with \"nothing \
    changed\", so it was not sent again. Look first (takeover_snapshot or takeover_screenshot of \
    the window) and act on what is there; if it has to be this very action after all, send it \
    once more and it goes through";

/// Fewer elements than this in the read of the window acted on, and the
/// read can not tell whether anything changed: UI Automation is most
/// likely blind to what the window shows (a remote desktop, a game, a
/// toolkit of its own), and a title bar's three buttons read the same
/// whatever happens under them. The idea of `point`'s `FEW`, which reads
/// such a window's picture instead, set higher since a wrong "nothing
/// changed" costs more than a number too many.
pub const BLIND_UNDER: usize = 6;

/// Whether an action on an element of this control type lands on a
/// surface: a document, a pane, a picture, a text, something drawn by
/// hand, the window itself, or nothing that could be named. What happens
/// on one (a stroke on a canvas, a line run in a terminal, a click in a
/// remote desktop) fires no event and changes no element, so neither the
/// read nor the watcher can say that nothing happened there.
pub fn surface(control: &str) -> bool {
    matches!(
        control,
        "" | "Document" | "Pane" | "Image" | "Text" | "Custom" | "Window"
    )
}

/// Whether the reads and the watcher can not tell what an action did: it
/// landed `on_surface`, or the window's read holds too few `elements`.
pub fn blind(on_surface: bool, elements: usize) -> bool {
    on_surface || elements < BLIND_UNDER
}

/// Whether an action changed nothing at all, as far as both the reads and
/// the watcher can tell: it `opened` no window, the window acted on is
/// still there (`alive`) and reads the `same` as the session last saw it,
/// and the program's watcher, `watched` and not stuck, recorded none of
/// `changes` since the action but its window coming to the front, which a
/// real click does itself. A program that is not watched is never said to
/// be unchanged: text that changed in a document is in no read of what can
/// be acted on. Nor is anything said where the two are `blind` ([`blind`]):
/// there every action would be answered "nothing changed" and the same
/// one refused every other time.
pub fn nothing_changed(
    blind: bool,
    opened: bool,
    alive: bool,
    same: bool,
    watched: bool,
    changes: &[What],
) -> bool {
    !blind
        && !opened
        && alive
        && same
        && watched
        && changes.iter().all(|w| matches!(w, What::Front))
}

/// What names an action for telling it from the next: its tool's verb and
/// what it was asked to do, without the words to the human, which a model
/// writes anew each time.
pub fn act_key(name: &str, args: &Value) -> String {
    let verb = name.split_once('_').map_or(name, |(_, verb)| verb);
    let mut args = args.clone();
    if let Some(o) = args.as_object_mut() {
        o.remove("reason");
        o.remove("risky");
    }
    format!("{verb} {args}")
}

/// The last action, when its answer said [`NOTHING_CHANGED`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unchanged {
    /// Its [`act_key`].
    pub key: String,
    /// It was sent again and refused for that, which happens once.
    pub refused: bool,
}

/// Whether the action `key` is refused for being the same one that just
/// changed nothing (`last`), and what is kept for the call after this.
/// Only the very next call is held to it, and only once: any other call
/// between is the look that was asked for, and a model that sends it a
/// third time has been told and gets its way.
pub fn repeated(last: Option<Unchanged>, key: &str) -> (bool, Option<Unchanged>) {
    match last {
        Some(u) if u.key == key && !u.refused => (true, Some(Unchanged { refused: true, ..u })),
        _ => (false, None),
    }
}

/// Reads window `hwnd`'s actionable elements with a takeover of its own,
/// for the app's sentence path ([`register`]). Nothing of it is kept, and
/// its COM is set up on whichever thread calls.
pub fn read_items(hwnd: isize) -> Result<Vec<Item>, String> {
    let w = info(hwnd);
    let mut t = Takeover::default();
    let read = t.read_tree(&w, true, TREE_WAIT)?;
    Ok(items_of(&read.nodes, &read.refs))
}

/// Hands [`read_items`] to the app, so a sentence's front window is read
/// as the engine reads it and its refs are the engine's.
pub fn register() {
    horadric_ui::companion::front::set_reader(read_items);
}

/// A top level window shown now, as [`opened_by`] weighs it.
#[derive(Clone, Debug, Default)]
pub struct Shown {
    pub hwnd: isize,
    pub pid: u32,
    /// The end of its chain of owners: the program's main window for a
    /// dialog, the window a popup belongs to.
    pub root: isize,
    pub class: String,
}

/// Every top level window shown now, frontmost first, untitled and tool
/// windows too: a menu (`#32768`) or a popup has no title, and Office's
/// and WinUI's are tool windows.
fn shown_now() -> Vec<Shown> {
    let mut all: Vec<isize> = Vec::new();
    // SAFETY: the callback only pushes into `all`, alive for the call.
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM(&mut all as *mut _ as isize));
    }
    all.into_iter()
        .filter(|&id| unsafe {
            let h = hwnd(id);
            if !IsWindowVisible(h).as_bool() {
                return false;
            }
            let mut cloaked = 0u32;
            let _ = DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut cloaked as *mut u32 as *mut _, 4);
            let r = window_rect(id);
            cloaked == 0 && r.right > r.left && r.bottom > r.top
        })
        .map(|id| {
            let h = hwnd(id);
            let mut pid = 0;
            let mut buf = [0u16; 128];
            // SAFETY: plain calls into a buffer of ours.
            let class = unsafe {
                GetWindowThreadProcessId(h, Some(&mut pid));
                let n = GetClassNameW(h, &mut buf);
                String::from_utf16_lossy(&buf[..n.max(0) as usize])
            };
            Shown {
                hwnd: id,
                pid,
                root: root_owner(h).0 as isize,
                class,
            }
        })
        .collect()
}

/// The windows shown now, by handle, for what an action is measured from.
pub fn shown_hwnds() -> Vec<isize> {
    shown_now().into_iter().map(|s| s.hwnd).collect()
}

/// What only floats over a program and is never acted on.
fn passing(class: &str) -> bool {
    let c = class.to_ascii_lowercase();
    c.contains("tooltip") || c == "sysshadow" || (c.contains("ime") && c.contains("default"))
}

/// Whether `class` is a menu's window.
fn is_menu(class: &str) -> bool {
    class == "#32768" || class.contains("Menu") || class.contains("Popup")
}

/// The windows of `open` (frontmost first) that the action on window
/// `acted` of process `pid`, whose main window is `root`, opened: shown
/// now and not in `before`, of that program or owned by its windows (a
/// popup another top level window owns), tooltips and shadows left out.
/// Menus come first, since a menu open is what the next action picks from.
pub fn opened_by(
    open: &[Shown],
    before: &[isize],
    acted: isize,
    pid: u32,
    root: isize,
) -> Vec<isize> {
    let mut new: Vec<&Shown> = open
        .iter()
        .filter(|s| s.hwnd != acted && !before.contains(&s.hwnd) && !passing(&s.class))
        .filter(|s| s.pid == pid || (root != 0 && s.root == root))
        .collect();
    new.sort_by_key(|s| !is_menu(&s.class));
    new.into_iter().map(|s| s.hwnd).collect()
}

/// The window an action was sent to, kept by `Snap::acting` just before
/// the input went, so what rides along after it is that window and what
/// it opened, not the window in front once the keyboard went back.
#[derive(Clone, Debug)]
pub struct Acted {
    pub window: Window,
    /// Its program's main window, told instead when the action closed it.
    pub main: isize,
    /// The top level windows shown before the action (before the first
    /// action, for a script).
    pub before: Vec<isize>,
    /// The watcher's newest change before the action, so what it records
    /// after is the action's doing.
    pub mark: u64,
}

impl Acted {
    pub fn now(w: &Window) -> Acted {
        Acted {
            window: w.clone(),
            main: root_owner(hwnd(w.hwnd)).0 as isize,
            before: shown_hwnds(),
            mark: watch::newest(),
        }
    }
}

/// What the reads after one action came to, for the trace.
#[derive(Default)]
struct Tally {
    elements: usize,
    lines: usize,
    windows: usize,
    /// The window told last read the same as the session last saw it.
    same: bool,
    /// How many elements the read of the window told last held.
    read: usize,
}

/// What rides along with an answer.
pub(super) struct Told {
    /// What the screen shows, for inside the fence.
    pub text: String,
    /// The action changed nothing at all ([`nothing_changed`]).
    pub nothing: bool,
}

impl Takeover {
    /// Adds to `out`, the answer of tool `name`, what the action changed,
    /// when this is the Hireling and the tool acted.
    pub fn ride_along<A: FnMut(Value) -> Result<Value, String>>(
        &mut self,
        name: &str,
        out: &mut Vec<Value>,
        app: &mut A,
    ) {
        if !is_hireling() || self.part || !acts(name) {
            return;
        }
        if let Some(told) = self.after_action_told(app) {
            // A script's actions are each checked against what they
            // expect, and its answer says which held.
            // The element's own state showed a pattern click act, which
            // the diff of what can be acted on missed.
            let acted = (self.snap.patterned.as_ref()).is_some_and(|p| p.acted());
            if told.nothing && acted {
                mark_here("ride.nothing", None, "but its state changed");
            }
            if told.nothing && !acted && !name.ends_with("_do") {
                mark_here("ride.nothing", None, "");
                out.push(text(NOTHING_CHANGED));
                self.snap.unchanged = Some(Unchanged {
                    key: self.snap.asked.take().unwrap_or_default(),
                    refused: false,
                });
                // A pattern that did nothing: the same click goes as a
                // real one next time, and the model is told so.
                let patterned = self.snap.patterned.as_mut();
                if patterned.is_some_and(|p| p.changed_nothing()) {
                    out.push(text(super::quiet::REAL_NEXT));
                }
            }
            out.push(text(format!(
                "{}\n\n{}",
                horadric_ui::companion::front::FRAMING,
                told.text
            )));
        }
    }

    /// Refuses the acting tool `name` with `args` when it is the same
    /// action that was just answered with [`NOTHING_CHANGED`], once, and
    /// keeps what names it for the answer to come. Every call passes here,
    /// so any other one between the two is the look that was asked for.
    pub(super) fn not_again(&mut self, name: &str, args: &Value) -> Result<(), String> {
        let last = self.snap.unchanged.take();
        if let Some(p) = self.snap.patterned.as_mut() {
            p.another_call();
        }
        if !is_hireling() || self.part || !acts(name) {
            return Ok(());
        }
        let key = act_key(name, args);
        let (refuse, kept) = repeated(last, &key);
        self.snap.unchanged = kept;
        if refuse {
            mark_here("ride.repeat", None, "refused");
            return Err(LOOK_FIRST.into());
        }
        self.snap.asked = Some(key);
        Ok(())
    }

    /// What the last action changed: what it opened, then the window it
    /// was sent to. None when no action was sent since the last telling.
    pub(super) fn after_action_told<A: FnMut(Value) -> Result<Value, String>>(
        &mut self,
        app: &mut A,
    ) -> Option<Told> {
        let acted = self.snap.acted.take()?;
        let begun = Instant::now();
        mark_here("ride.start", None, "");
        let mut tally = Tally::default();
        let mut parts: Vec<String> = Vec::new();
        let mut used = 0;
        let mut done: Vec<isize> = Vec::new();
        let mut same = false;
        let mut read = 0;
        // Twice: a window that opened while the others were read is looked
        // for again, since the quiet wait may have ended before it came.
        for round in 0..2 {
            let open = shown_now();
            let new = opened_by(
                &open,
                &acted.before,
                acted.window.hwnd,
                acted.window.pid,
                acted.main,
            );
            let new: Vec<isize> = new.into_iter().filter(|h| !done.contains(h)).collect();
            for h in new.into_iter().take(OPENED_MOST) {
                done.push(h);
                if begun.elapsed() >= RIDE_BUDGET {
                    parts.push("More windows opened than could be read in time: takeover_windows lists them.".into());
                    break;
                }
                let most = (RIDE_BYTES * 2 / 3).saturating_sub(used).max(800);
                let w = info(h);
                let menu = is_menu(&w.class);
                let what = if menu {
                    "a menu the action opened"
                } else {
                    "opened by the action"
                };
                // A window shown anew is told whole, even one Windows
                // reuses, like a menu's.
                self.snap.seen.forget(h);
                let told = self.window_told(&w, &acted, what, most, &mut tally, app);
                used += told.len();
                parts.push(told);
            }
            if round == 0 {
                tally.same = false;
                tally.read = 0;
                parts.push(self.acted_told(&acted, &mut used, &mut tally, begun, app));
                same = tally.same;
                read = tally.read;
            }
        }
        let pid = acted.window.pid;
        // SAFETY: plain calls.
        let alive = unsafe {
            let h = hwnd(acted.window.hwnd);
            IsWindow(Some(h)).as_bool() && IsWindowVisible(h).as_bool()
        };
        // The watcher is asked only when the reads found nothing, which is
        // seldom: the flush waits for its thread to come round.
        let watched =
            done.is_empty() && alive && same && watch::following(pid) && watch::stalled().is_none();
        let changes: Vec<What> = if watched {
            watch::flush();
            let (list, lost, _) = watch::peek(acted.mark, Some(pid));
            // Changes pushed out of the ring were changes all the same.
            let lost = lost.then_some(What::Skipped(0));
            list.iter().map(|c| c.what).chain(lost).collect()
        } else {
            Vec::new()
        };
        let blind = blind(self.snap.on_surface, read);
        if blind && same {
            mark_here("ride.blind", Some(read as u64), "elements");
        }
        let nothing = nothing_changed(blind, !done.is_empty(), alive, same, watched, &changes);
        let out = parts.join("\n\n");
        mark_here(
            "ride.end",
            Some(out.len() as u64),
            &format!(
                "bytes, {} ms, {} elements, {} lines, {} windows",
                begun.elapsed().as_millis(),
                tally.elements,
                tally.lines,
                tally.windows
            ),
        );
        Some(Told { text: out, nothing })
    }

    /// The window acted on, as a diff of what the session saw of it; its
    /// program's main window when the action closed it; a line only when
    /// it waits behind a dialog, which can be acted on first.
    fn acted_told<A: FnMut(Value) -> Result<Value, String>>(
        &mut self,
        acted: &Acted,
        used: &mut usize,
        tally: &mut Tally,
        begun: Instant,
        app: &mut A,
    ) -> String {
        let alive = |h: isize| unsafe {
            IsWindow(Some(hwnd(h))).as_bool() && IsWindowVisible(hwnd(h)).as_bool()
        };
        let (h, what, closed) = if alive(acted.window.hwnd) {
            (acted.window.hwnd, "the window acted on", false)
        } else if acted.main != acted.window.hwnd && acted.main != 0 && alive(acted.main) {
            (acted.main, "its program's main window", true)
        } else {
            self.snap.seen.forget(acted.window.hwnd);
            return format!("The window acted on, {:?}, closed.", acted.window.title);
        };
        let w = info(h);
        let mut head = String::new();
        if closed {
            self.snap.seen.forget(acted.window.hwnd);
            head = format!("The window acted on, {:?}, closed.\n", acted.window.title);
        }
        // SAFETY: a plain call.
        if !unsafe { IsWindowEnabled(HWND(h as *mut _)) }.as_bool() {
            return format!(
                "{head}Window {:?} id={} waits behind a dialog, which takes the input first.",
                w.title, w.hwnd
            );
        }
        if begun.elapsed() >= RIDE_BUDGET {
            return format!(
                "{head}Window {:?} id={}, {what}: not read in time, takeover_snapshot reads it.",
                w.title, w.hwnd
            );
        }
        let most = RIDE_BYTES.saturating_sub(*used).max(1_500);
        let told = self.window_told(&w, acted, what, most, tally, app);
        *used += told.len();
        format!("{head}{told}")
    }

    /// One window told: a heading and what can be acted on in it, as a
    /// diff of what the session saw of it, or a line saying why it is not
    /// read.
    fn window_told<A: FnMut(Value) -> Result<Value, String>>(
        &mut self,
        w: &Window,
        acted: &Acted,
        what: &str,
        most: usize,
        tally: &mut Tally,
        app: &mut A,
    ) -> String {
        // Not even its title: a window never read leaves nothing.
        if horadric_ui::companion::front::never_read(w.hwnd) {
            self.snap.seen.forget(w.hwnd);
            return format!("A window Horadric never reads is {what}.");
        }
        // The program acted on was let in for this action; any other is
        // asked about, from the app's grants alone and with no question,
        // since what this process keeps may be older than the app's.
        if w.pid != acted.window.pid {
            let let_in = self.granted.contains_key(&w.pid)
                && recheck(app, w, "read a window the action opened").is_ok();
            if !let_in {
                return format!(
                    "A window of a program this session was not let into is {what}, so it is not \
                     read; takeover_windows names it."
                );
            }
        }
        if out_of_reach(w, false).is_some() {
            return format!("A window that runs as administrator is {what}, so it is not read.");
        }
        let head = format!("Window {:?} id={} ({}), {what}.", w.title, w.hwnd, w.exe);
        let (nodes, refs, _, _) = match self.read_kept_within(w, RIDE_WAIT) {
            Ok(read) => read,
            Err(why) => return format!("{head} It could not be read: {why}."),
        };
        let items = items_of(&nodes, &refs);
        tally.elements += items.len();
        tally.read = items.len();
        tally.windows += 1;
        let budget = most.saturating_sub(head.len() + 1);
        tally.same = self.snap.seen.get(w.hwnd).is_some_and(|before| {
            tree_diff::diff(before, &items, RIDE_LINES, budget) == tree_diff::Told::Same
        });
        let (told, lines) = tree_diff::tell(&mut self.snap.seen, w.hwnd, items, RIDE_LINES, budget);
        tally.lines += lines;
        format!("{head} {told}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_actions_ride_along() {
        for name in [
            "takeover_click",
            "takeover_type",
            "takeover_press",
            "takeover_do",
        ] {
            assert!(acts(name), "{name}");
        }
        for name in [
            "takeover_snapshot",
            "takeover_changes",
            "takeover_windows",
            "lore_recall",
        ] {
            assert!(!acts(name), "{name}");
        }
        assert!(acts("desktop_click"));
    }

    #[test]
    fn screen_text_is_known_by_the_tool() {
        for name in [
            "takeover_snapshot",
            "takeover_text",
            "takeover_wait",
            "takeover_do",
            "takeover_point",
        ] {
            assert!(reads_screen(name), "{name}");
        }
        for name in ["takeover_windows", "takeover_open", "takeover_screenshot"] {
            assert!(!reads_screen(name), "{name}");
        }
    }

    #[test]
    fn nothing_changed_is_said_only_when_reads_and_watcher_agree() {
        // Nothing opened, the window is there and reads as before, and the
        // watcher saw only the window come to the front, as a real click
        // makes it.
        assert!(nothing_changed(false, false, true, true, true, &[]));
        assert!(nothing_changed(
            false,
            false,
            true,
            true,
            true,
            &[What::Front]
        ));
        // A value that changed is in no read of what can be acted on.
        assert!(!nothing_changed(
            false,
            false,
            true,
            true,
            true,
            &[What::Value]
        ));
        assert!(!nothing_changed(
            false,
            false,
            true,
            true,
            true,
            &[What::Front, What::Skipped(0)]
        ));
        // Something opened, the window closed, or its controls changed.
        assert!(!nothing_changed(false, true, true, true, true, &[]));
        assert!(!nothing_changed(false, false, false, true, true, &[]));
        assert!(!nothing_changed(false, false, true, false, true, &[]));
        // A program not watched is never said to be unchanged.
        assert!(!nothing_changed(false, false, true, true, false, &[]));
    }

    #[test]
    fn nothing_changed_is_never_said_where_the_reads_are_blind() {
        // A canvas, a remote desktop, a terminal: the read is the same
        // and the watcher heard nothing, whatever the action did.
        assert!(!nothing_changed(true, false, true, true, true, &[]));
        // A stroke on Paint's canvas, among a ribbon of buttons.
        assert!(blind(true, 80));
        for control in ["", "Document", "Pane", "Image", "Text", "Custom", "Window"] {
            assert!(surface(control), "{control}");
        }
        for control in [
            "Button", "CheckBox", "ListItem", "TabItem", "Edit", "MenuItem",
        ] {
            assert!(!surface(control), "{control}");
        }
        // A window of which UI Automation shows the title bar and no more.
        assert!(blind(false, 0));
        assert!(blind(false, 3));
        assert!(!blind(false, BLIND_UNDER));
        assert!(!blind(false, 40));
    }

    #[test]
    fn the_same_action_right_after_nothing_changed_is_refused_once() {
        use serde_json::json;
        let click = json!({ "window": "Mail", "ref": "e4k2m9q", "reason": "send it" });
        let key = act_key("takeover_click", &click);
        // The words to the human do not make it another action.
        let again = json!({ "window": "Mail", "ref": "e4k2m9q", "reason": "try once more" });
        assert_eq!(act_key("takeover_click", &again), key);
        let other = json!({ "window": "Mail", "ref": "e7", "reason": "send it" });
        assert_ne!(act_key("takeover_click", &other), key);
        assert_ne!(act_key("takeover_type", &click), key);

        let last = Some(Unchanged {
            key: key.clone(),
            refused: false,
        });
        // Sent again at once: refused, and remembered as refused.
        let (refuse, kept) = repeated(last.clone(), &key);
        assert!(refuse);
        // A third time goes through, and nothing is held against it.
        let (refuse, kept) = repeated(kept, &key);
        assert!(!refuse);
        assert_eq!(kept, None);
        // Another action is never refused, and ends the memory.
        let (refuse, kept) = repeated(last, &act_key("takeover_click", &other));
        assert!(!refuse);
        assert_eq!(kept, None);
        assert_eq!(repeated(None, &key), (false, None));
    }

    fn shown(hwnd: isize, pid: u32, root: isize, class: &str) -> Shown {
        Shown {
            hwnd,
            pid,
            root,
            class: class.into(),
        }
    }

    #[test]
    fn what_an_action_opened_is_its_program_s_new_windows_menus_first() {
        let open = [
            shown(9, 7, 9, "tooltips_class32"),
            shown(5, 7, 1, "#32770"),
            shown(6, 7, 6, "#32768"),
            shown(8, 3, 1, "Chrome_WidgetWin_1"),
            shown(4, 3, 4, "Notepad"),
            shown(1, 7, 1, "OpusApp"),
            shown(2, 7, 1, "Old dialog"),
        ];
        // The dialog and the menu are new; the tooltip only floats; a
        // popup of another process owned by the program's window counts;
        // the human's Notepad does not, nor what was open before.
        assert_eq!(opened_by(&open, &[1, 2, 4], 1, 7, 1), vec![6, 5, 8]);
        // Nothing new: nothing opened.
        assert!(opened_by(&open, &[1, 2, 4, 5, 6, 8, 9], 1, 7, 1).is_empty());
        // The window acted on is never taken for one it opened.
        assert_eq!(opened_by(&open[1..2], &[], 5, 7, 1), Vec::<isize>::new());
    }
}
