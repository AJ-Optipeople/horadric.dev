//! The takeover engine as a reflex uses it (docs/plan/skydive.md, step
//! 10), handed in by the `horadric` binary when the app starts
//! (`takeover/reflex.rs` there): the engine lives in that crate, and this
//! one can not name it.
//!
//! Both calls are made on one thread, the reflexes' own, so the window
//! read for the match is the one the engine aims by, and a click by ref
//! does not read the window again.

use std::sync::OnceLock;

use horadric_core::reflex::everyday::StartApp;
use horadric_core::tree_diff::Item;
use serde_json::Value;

/// What the engine does for a reflex.
pub struct Engine {
    /// The actionable elements of window `hwnd`, by the engine's own refs,
    /// kept for the act that follows.
    pub read: fn(isize) -> Result<Vec<Item>, String>,
    /// Takeover tool `tool` with `args`, as session `session` showing its
    /// key `key`: the engine's whole path, the app's approval with it,
    /// and never a question (the app refuses what it would ask). The
    /// answer's text.
    pub act: fn(session: &str, key: &str, tool: &str, args: &Value) -> Result<String, String>,
    /// The programs the Start menu offers: its Apps folder (the Start
    /// menu's shortcuts and the Store apps) and the App Paths key, read
    /// afresh. The shell's lookup lives with `takeover_open`'s.
    pub apps: fn() -> Vec<StartApp>,
}

static ENGINE: OnceLock<Engine> = OnceLock::new();

/// Hands in the engine. Called once, when the app starts.
pub fn set_engine(e: Engine) {
    let _ = ENGINE.set(e);
}

pub(crate) fn engine() -> Option<&'static Engine> {
    ENGINE.get()
}

/// What the app answers a reflex's call that it would have asked the
/// human about: a reflex never asks, so its sentence goes to the talker.
pub const WOULD_ASK: &str = "a reflex does not ask: this needs the human's yes";
