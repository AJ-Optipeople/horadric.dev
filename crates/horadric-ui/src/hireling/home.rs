//! The Hireling in Horadric's own windows, the app's side (decided
//! 2026-12-15, docs/plan/skydive.md): it operates them as any program's,
//! but never the orb, never Settings (where its own safety is set) and
//! never a window where Horadric asks the human for a permission or a
//! confirmation. The rule is
//! [`horadric_core::hireling_home`]; here the window is found and the
//! sessions it shows are asked whether one waits on the human.

use horadric_core::hireling_home::{self as home, Own};
use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::UI::WindowsAndMessaging::{
    GetAncestor, GetClassNameW, GetWindow, IsWindow, WindowFromPoint, GA_ROOT, GW_OWNER,
};

use super::super::App;
use crate::project::project_key;

/// The top level window `h` is in, None for none.
fn root(h: HWND) -> Option<HWND> {
    // SAFETY: plain calls on a handle that may be stale, which they allow.
    unsafe {
        if h.is_invalid() || !IsWindow(Some(h)).as_bool() {
            return None;
        }
        let top = GetAncestor(h, GA_ROOT);
        Some(if top.is_invalid() { h } else { top })
    }
}

fn class_of(h: HWND) -> String {
    let mut buf = [0u16; 128];
    // SAFETY: the buffer outlives the call.
    let n = unsafe { GetClassNameW(h, &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

/// Whether `h` is a list or menu Settings opened, a window of its own
/// owned by Settings: a pick there changes a setting as a click in
/// Settings does.
fn owned_by_settings(h: HWND) -> bool {
    // SAFETY: plain calls on a handle that may be stale, which they allow.
    let owner = unsafe { GetWindow(h, GW_OWNER) }
        .ok()
        .filter(|o| !o.is_invalid());
    owner.is_some_and(|o| class_of(o) == home::SETTINGS_CLASS)
}

impl App {
    /// Why the Hireling may not operate window `hwnd`, at `point` when the
    /// action aims at one, `horadric` when the program it names is
    /// Horadric. None for every window but the orb and those that ask the
    /// human, Horadric's or any other process's of Horadric's (a dev
    /// instance, the elevated helper), told by their class.
    pub(crate) fn hireling_home_refuses(
        &self,
        hwnd: isize,
        point: Option<(i32, i32)>,
        horadric: bool,
    ) -> Option<&'static str> {
        // SAFETY: plain call.
        let under = point.map(|(x, y)| unsafe { WindowFromPoint(POINT { x, y }) });
        let windows = [Some(HWND(hwnd as *mut _)), under];
        for w in windows.into_iter().flatten().filter_map(root) {
            let class = class_of(w);
            let mine = super::super::takeover::ours(w.0 as isize);
            if !(mine || class.starts_with("Horadric") || (horadric && w.0 as isize == hwnd)) {
                continue;
            }
            let kind = match crate::orb::owns(w) {
                true => Own::Orb,
                false if owned_by_settings(w) => Own::Settings,
                false => home::kind_of(&class),
            };
            // Another process's sessions can not be asked: taken as asking.
            let asking = kind == Own::Shows && (!mine || self.hireling_home_asks(w));
            if let Err(why) = home::may_operate(kind, asking) {
                return Some(why);
            }
        }
        None
    }

    /// Whether a session shown in window `w`, the stage or a cluster of
    /// tiles, waits on the human's permission now.
    fn hireling_home_asks(&self, w: HWND) -> bool {
        let Ok(r) = self.shared.registry.lock() else {
            return true;
        };
        let asks = |id: &str| r.get(id).is_some_and(|s| home::asks_permission(&s.phase));
        if let Some(stage) = self.stage.as_ref().filter(|s| s.hwnd == w) {
            return stage.sessions().iter().any(|id| asks(id));
        }
        if let Some(c) = self.clusters.iter().find(|c| c.hwnd == w) {
            return r
                .all()
                .filter(|s| project_key(s) == c.key)
                .any(|s| home::asks_permission(&s.phase));
        }
        false
    }
}
