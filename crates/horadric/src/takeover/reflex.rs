//! The engine as the Hireling's reflexes use it, in the app's process
//! (docs/plan/skydive.md, step 10). The app holds the sentence, so the
//! reflex is decided there (`hireling/reflex.rs` in `horadric-ui`), and
//! [`register`] hands it these two calls when the app starts.
//!
//! The act is the engine's own `Takeover::tool`, the same path a
//! session's `horadric mcp` takes: it asks the app over its port, as the
//! talker's session with the talker's key, so the app judges it by that
//! session's grants and the Hireling's rules. Every call it makes says
//! `reflex`, which makes the app stricter only: what it would ask the
//! human, it refuses instead.
//!
//! The app's process has no `HORADRIC_HIRELING`, so [`act`] marks its
//! thread as the Hireling's (`touch::as_reflex`) for the engine's own
//! Hireling rules: the touch flag before every send, the wider risk, the
//! refusal of programs that run as administrator.
//!
//! Both calls run on the reflexes' one thread, and the engine is kept
//! there between them, so the click by ref finds the read the match was
//! made on and does not read the window again.

use std::cell::RefCell;
use std::time::Duration;

use horadric_core::tree_diff::Item;
use serde_json::{json, Value};

use super::{info, items_of, Takeover};

/// How long after an action the program is given to react, as a
/// session's server gives it.
const SETTLE: Duration = Duration::from_millis(400);

thread_local! {
    static KEPT: RefCell<Takeover> = RefCell::new(Takeover::default());
}

/// Hands the reflexes' calls to the app.
pub fn register() {
    horadric_ui::reflex_engine::set_engine(horadric_ui::reflex_engine::Engine { read, act });
}

fn read(hwnd: isize) -> Result<Vec<Item>, String> {
    let w = info(hwnd);
    KEPT.with(|t| {
        let (nodes, refs, _, _) = t.borrow_mut().read_kept(&w)?;
        Ok(items_of(&nodes, &refs))
    })
}

fn act(session: &str, key: &str, tool: &str, args: &Value) -> Result<String, String> {
    let port = horadric_hooks::port();
    let mut ask = |mut body: Value| {
        body["reflex"] = json!(true);
        body["key"] = json!(key);
        crate::mcp::ask_app(port, Some(session), &body)
    };
    // This process is the app's, with no `HORADRIC_HIRELING`: without the
    // mark the engine would skip the touch flag, the wider risk and the
    // refusal of elevated programs for every reflex.
    let parts = super::touch::as_reflex(|| {
        KEPT.with(|t| t.borrow_mut().tool(tool, args, &mut ask, SETTLE))
    })?;
    Ok(parts
        .iter()
        .filter_map(|p| p["text"].as_str())
        .collect::<Vec<_>>()
        .join("\n"))
}
