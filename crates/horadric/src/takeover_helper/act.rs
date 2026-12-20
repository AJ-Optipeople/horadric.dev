//! `horadric takeover-helper act <way> <window> <x,y or -> <runtime id>`:
//! one UI Automation pattern on one element, in a process of its own that
//! the engine ends when it takes too long.
//!
//! Why a process: a program that opens a modal dialog from a pattern holds
//! the call until the dialog closes, and with it every later UI Automation
//! call of the calling process to that program (tried on screen
//! 2026-11-16, with the call on a thread of its own, which did not help).
//! Here the call that is held is this process's alone. The engine waits a
//! short while, ends this process, and reads and answers the dialog with
//! its own UI Automation, which never made the call.
//!
//! It says how far it got on its output, a word a line, so the engine can
//! tell "nothing was done" from "sent, not confirmed" when it ends this
//! process: [`FOUND`] when it has the element, [`CALLING`] right before
//! the pattern is called, then [`DONE`] or [`FAILED`] with why. A
//! [`FAILED`] with no [`CALLING`] before it is the pattern that could not
//! be got, and nothing was done; one after it may have done half its work.
//! [`GONE`] when the element is not there, [`ERROR`] with why when it
//! never got as far as looking.
//!
//! It runs as whoever starts it and does nothing they could not do with UI
//! Automation themselves, so it asks nobody: the engine asked the app
//! before it started this.

use std::io::Write;

use windows::core::Interface;
use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, SAFEARRAY,
};
use windows::Win32::System::Ole::{
    SafeArrayAccessData, SafeArrayDestroy, SafeArrayGetLBound, SafeArrayGetUBound,
    SafeArrayUnaccessData,
};
use windows::Win32::System::Variant::{VARENUM, VARIANT, VT_ARRAY, VT_I4};
use windows::Win32::UI::Accessibility::{
    CUIAutomation, IUIAutomation, IUIAutomationElement, IUIAutomationExpandCollapsePattern,
    IUIAutomationInvokePattern, IUIAutomationSelectionItemPattern, IUIAutomationTogglePattern,
    TreeScope_Subtree, UIA_ExpandCollapsePatternId, UIA_InvokePatternId, UIA_RuntimeIdPropertyId,
    UIA_SelectionItemPatternId, UIA_TogglePatternId,
};
use windows::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};

/// The first argument that sends `takeover-helper` here.
pub const COMMAND: &str = "act";

/// The element was found and its pattern is got next.
pub const FOUND: &str = "found";
/// The pattern was got and is called next: from this word on something
/// may have been done to the program.
pub const CALLING: &str = "calling";
/// The pattern came back well.
pub const DONE: &str = "done";
/// Getting the pattern (before [`CALLING`]) or the pattern itself (after
/// it) came back with an error, which follows on the line.
pub const FAILED: &str = "failed";
/// No element of the window has that runtime id any more.
pub const GONE: &str = "gone";
/// It never got as far as looking, and why follows on the line.
pub const ERROR: &str = "error";

/// How far up from the element at the point the aimed one is looked for.
const DEPTH: usize = 48;

/// The pattern to call.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Way {
    Toggle,
    Select,
    Expand,
    Collapse,
    Invoke,
}

impl Way {
    /// Its word on the command line and in the trace.
    pub fn word(self) -> &'static str {
        match self {
            Way::Toggle => "toggle",
            Way::Select => "select",
            Way::Expand => "expand",
            Way::Collapse => "collapse",
            Way::Invoke => "invoke",
        }
    }

    pub fn from_word(word: &str) -> Option<Way> {
        [
            Way::Toggle,
            Way::Select,
            Way::Expand,
            Way::Collapse,
            Way::Invoke,
        ]
        .into_iter()
        .find(|w| w.word() == word)
    }

    /// What it did to the element, for the answer.
    pub fn did(self) -> &'static str {
        match self {
            Way::Toggle => "toggled",
            Way::Select => "selected",
            Way::Expand => "expanded",
            Way::Collapse => "collapsed",
            Way::Invoke => "invoked",
        }
    }
}

/// What the engine asks for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Order {
    pub way: Way,
    pub hwnd: isize,
    /// The element's middle on screen, when it has a place: the quick way
    /// to find it again.
    pub at: Option<(i32, i32)>,
    /// Its runtime id, which is what it is known by.
    pub id: Vec<i32>,
}

impl Order {
    /// The arguments after `takeover-helper`.
    pub fn args(&self) -> Vec<String> {
        let at = match self.at {
            Some((x, y)) => format!("{x},{y}"),
            None => "-".into(),
        };
        let id: Vec<String> = self.id.iter().map(i32::to_string).collect();
        vec![
            COMMAND.into(),
            self.way.word().into(),
            self.hwnd.to_string(),
            at,
            id.join(","),
        ]
    }

    /// Read back from the arguments after `takeover-helper act`.
    pub fn parse(args: &[String]) -> Result<Order, String> {
        let [way, hwnd, at, id] = args else {
            return Err(
                "usage: horadric takeover-helper act <way> <window> <x,y or -> <id>".into(),
            );
        };
        let way = Way::from_word(way).ok_or(format!("{way:?} is no pattern"))?;
        let hwnd = hwnd.parse::<isize>().map_err(|e| e.to_string())?;
        let at = match at.as_str() {
            "-" => None,
            xy => {
                let (x, y) = xy.split_once(',').ok_or("the point is x,y")?;
                let n = |s: &str| s.parse::<i32>().map_err(|e| e.to_string());
                Some((n(x)?, n(y)?))
            }
        };
        let id = id
            .split(',')
            .map(|n| n.parse::<i32>().map_err(|e| e.to_string()))
            .collect::<Result<Vec<i32>, String>>()?;
        if id.is_empty() {
            return Err("the runtime id is empty".into());
        }
        Ok(Order { way, hwnd, at, id })
    }
}

/// One word on the output, sent at once: the engine may end this process
/// right after it.
fn say(line: &str) {
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{line}");
    let _ = out.flush();
}

/// An error on one line.
fn one_line(e: &windows::core::Error) -> String {
    let said = e.message();
    let said = said.split_whitespace().collect::<Vec<_>>().join(" ");
    if said.is_empty() {
        format!("{:#010X}", e.code().0)
    } else {
        said
    }
}

/// Runs the order in `args`, the arguments after `takeover-helper act`.
/// What came of it is on the output, so this only fails on a bad order.
pub fn run(args: &[String]) -> Result<(), String> {
    let order = Order::parse(args)?;
    let el = match unsafe { find(&order) } {
        Ok(Some(el)) => el,
        Ok(None) => {
            say(GONE);
            return Ok(());
        }
        Err(e) => {
            say(&format!("{ERROR} {}", one_line(&e)));
            return Ok(());
        }
    };
    say(FOUND);
    let pattern = match unsafe { pattern(&el, order.way) } {
        Ok(pattern) => pattern,
        Err(e) => {
            say(&format!("{FAILED} {}", one_line(&e)));
            return Ok(());
        }
    };
    say(CALLING);
    match unsafe { call(&pattern, order.way) } {
        Ok(()) => say(DONE),
        Err(e) => say(&format!("{FAILED} {}", one_line(&e))),
    }
    Ok(())
}

/// The element the order names: the one at its point or one that sits in,
/// when that has its runtime id, else whichever element of the window has.
unsafe fn find(order: &Order) -> windows::core::Result<Option<IUIAutomationElement>> {
    // The point is in the pixels the engine reads, which are the screen's.
    let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    let uia: IUIAutomation = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)?;
    if let Some((x, y)) = order.at {
        if let Ok(mut at) = uia.ElementFromPoint(POINT { x, y }) {
            let walker = uia.RawViewWalker()?;
            for _ in 0..DEPTH {
                if id_of(&at).as_deref() == Some(&order.id[..]) {
                    return Ok(Some(at));
                }
                match walker.GetParentElement(&at) {
                    Ok(parent) => at = parent,
                    Err(_) => break,
                }
            }
        }
    }
    // Out of view or under something: looked for in the whole window.
    let root = uia.ElementFromHandle(HWND(order.hwnd as *mut _))?;
    let wanted = uia.IntNativeArrayToSafeArray(&order.id)?;
    let mut id = VARIANT::default();
    // The variant owns the array from here, and frees it when dropped.
    {
        let v = &mut *id.Anonymous.Anonymous;
        v.vt = VARENUM(VT_ARRAY.0 | VT_I4.0);
        v.Anonymous.parray = wanted;
    }
    let same = uia.CreatePropertyCondition(UIA_RuntimeIdPropertyId, &id)?;
    match root.FindFirst(TreeScope_Subtree, &same) {
        Ok(el) => Ok(Some(el)),
        // Nothing found comes back as an error without a failure.
        Err(e) if e.code().is_ok() => Ok(None),
        Err(e) => Err(e),
    }
}

/// The runtime id of `el`, asked of the program.
unsafe fn id_of(el: &IUIAutomationElement) -> Option<Vec<i32>> {
    let sa: *mut SAFEARRAY = el.GetRuntimeId().ok()?;
    if sa.is_null() {
        return None;
    }
    let read = || -> windows::core::Result<Vec<i32>> {
        let lo = SafeArrayGetLBound(sa, 1)?;
        let hi = SafeArrayGetUBound(sa, 1)?;
        let mut data = std::ptr::null_mut();
        SafeArrayAccessData(sa, &mut data)?;
        let n = usize::try_from(hi - lo + 1).unwrap_or(0);
        let id = if data.is_null() {
            Vec::new()
        } else {
            std::slice::from_raw_parts(data as *const i32, n).to_vec()
        };
        let _ = SafeArrayUnaccessData(sa);
        Ok(id)
    };
    let id = read().ok();
    let _ = SafeArrayDestroy(sa);
    id
}

/// The pattern of `el` that `way` goes by, got and not yet called.
enum Pattern {
    Toggle(IUIAutomationTogglePattern),
    Select(IUIAutomationSelectionItemPattern),
    Expand(IUIAutomationExpandCollapsePattern),
    Invoke(IUIAutomationInvokePattern),
}

/// Gets the pattern `way` goes by. Nothing is done to the program by
/// this, so an error here is known to have changed nothing.
unsafe fn pattern(el: &IUIAutomationElement, way: Way) -> windows::core::Result<Pattern> {
    Ok(match way {
        Way::Toggle => Pattern::Toggle(el.GetCurrentPattern(UIA_TogglePatternId)?.cast()?),
        Way::Select => Pattern::Select(el.GetCurrentPattern(UIA_SelectionItemPatternId)?.cast()?),
        Way::Expand | Way::Collapse => {
            Pattern::Expand(el.GetCurrentPattern(UIA_ExpandCollapsePatternId)?.cast()?)
        }
        Way::Invoke => Pattern::Invoke(el.GetCurrentPattern(UIA_InvokePatternId)?.cast()?),
    })
}

/// Calls the one pattern. Nothing else is tried when it fails: a pattern
/// that fails may have done half its work.
unsafe fn call(pattern: &Pattern, way: Way) -> windows::core::Result<()> {
    match pattern {
        Pattern::Toggle(p) => p.Toggle(),
        Pattern::Select(p) => p.Select(),
        Pattern::Expand(p) if way == Way::Collapse => p.Collapse(),
        Pattern::Expand(p) => p.Expand(),
        Pattern::Invoke(p) => p.Invoke(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_order_reads_back_from_its_arguments() {
        let order = Order {
            way: Way::Toggle,
            hwnd: 0x30_1F2A,
            at: Some((-1200, 344)),
            id: vec![42, 0x30_1F2A, 4, -7],
        };
        let args = order.args();
        assert_eq!(args[0], COMMAND);
        assert_eq!(Order::parse(&args[1..]), Ok(order.clone()));
        // An element with no place on screen has no point.
        let hidden = Order { at: None, ..order };
        assert_eq!(Order::parse(&hidden.args()[1..]), Ok(hidden));
        for way in [Way::Select, Way::Expand, Way::Collapse, Way::Invoke] {
            assert_eq!(Way::from_word(way.word()), Some(way));
        }
    }

    #[test]
    fn a_bad_order_is_refused_before_anything_is_looked_for() {
        let args = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert!(Order::parse(&args(&["press", "1", "-", "1,2"])).is_err());
        assert!(Order::parse(&args(&["toggle", "x", "-", "1,2"])).is_err());
        assert!(Order::parse(&args(&["toggle", "1", "5", "1,2"])).is_err());
        assert!(Order::parse(&args(&["toggle", "1", "-", ""])).is_err());
        assert!(Order::parse(&args(&["toggle", "1", "-", "1,x"])).is_err());
        assert!(Order::parse(&args(&["toggle", "1", "-"])).is_err());
    }
}
