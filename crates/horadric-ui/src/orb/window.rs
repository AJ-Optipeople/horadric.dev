//! The orb's window. A skeleton until the drawing lands.

use std::rc::Rc;

use windows::Win32::Foundation::HWND;

use crate::window::Shared;

/// True if it was not up and now is.
pub(super) fn open(_shared: &Rc<Shared>) -> bool {
    false
}

/// True if it was up and now is not.
pub(super) fn close() -> bool {
    false
}

pub(super) fn hwnd() -> Option<HWND> {
    None
}

pub(super) fn clear_of(_at: (i32, i32)) -> bool {
    false
}

pub(super) fn redraw() {}
