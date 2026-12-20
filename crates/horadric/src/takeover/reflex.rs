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
//! A reflex's plain click goes by a UI Automation pattern where the
//! element's own state can confirm it (a tab picked, a box ticked, a list
//! opened), as the talker's does: no window comes forward and the pointer
//! stays the human's. No model stands behind a reflex to look and send
//! the click again, so the rules are the engine's own (`quiet::for_reflex`,
//! `quiet::reflex_came`): never by invoke, and what the state does not
//! confirm is an error the talker hears, never a second click, but for a
//! pick that did nothing, which is asked about anew as a real click.
//!
//! Both calls run on the reflexes' one thread, and the engine is kept
//! there between them, so the click by ref finds the read the match was
//! made on and does not read the window again.

use std::cell::RefCell;
use std::time::Duration;

use horadric_core::reflex::everyday::{StartApp, Starts};
use horadric_core::tree_diff::Item;
use serde_json::{json, Value};
use windows::core::{HSTRING, PWSTR};
use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::System::Registry::{
    RegCloseKey, RegEnumKeyExW, RegOpenKeyExW, HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE,
    KEY_READ, KEY_WOW64_32KEY, KEY_WOW64_64KEY,
};

use super::{info, items_of, open, Takeover};

/// How long after an action the program is given to react, as a
/// session's server gives it.
const SETTLE: Duration = Duration::from_millis(400);

thread_local! {
    static KEPT: RefCell<Takeover> = RefCell::new(Takeover::default());
}

/// Hands the reflexes' calls to the app.
pub fn register() {
    horadric_ui::reflex_engine::set_engine(horadric_ui::reflex_engine::Engine { read, act, apps });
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

fn apps() -> Vec<StartApp> {
    let mut out: Vec<StartApp> = open::in_sta(open::apps_folder)
        .unwrap_or_default()
        .into_iter()
        .map(|(name, id)| StartApp {
            name,
            how: Starts::Folder(id),
        })
        .collect();
    out.extend(app_paths());
    out
}

/// The programs the App Paths key names, each by its file's stem
/// ("excel" for EXCEL.EXE), where the Run box finds them.
fn app_paths() -> Vec<StartApp> {
    const KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\App Paths";
    let mut files: Vec<String> = Vec::new();
    for (hive, view) in [
        (HKEY_CURRENT_USER, KEY_READ),
        (HKEY_LOCAL_MACHINE, KEY_READ | KEY_WOW64_64KEY),
        (HKEY_LOCAL_MACHINE, KEY_READ | KEY_WOW64_32KEY),
    ] {
        let mut key = HKEY::default();
        // SAFETY: the name outlives the call; the key is closed below.
        if unsafe { RegOpenKeyExW(hive, &HSTRING::from(KEY), None, view, &mut key) }
            != ERROR_SUCCESS
        {
            continue;
        }
        // Bounded, in case the key keeps changing under the walk.
        for index in 0..4000u32 {
            let mut name = [0u16; 260];
            let mut len = name.len() as u32;
            // SAFETY: the buffer goes with its length in characters.
            let found = unsafe {
                RegEnumKeyExW(
                    key,
                    index,
                    Some(PWSTR(name.as_mut_ptr())),
                    &mut len,
                    None,
                    None,
                    None,
                    None,
                )
            };
            if found != ERROR_SUCCESS {
                break;
            }
            files.push(String::from_utf16_lossy(&name[..len as usize]));
        }
        // SAFETY: opened above.
        let _ = unsafe { RegCloseKey(key) };
    }
    let mut out: Vec<StartApp> = Vec::new();
    for file in files {
        let low = file.to_ascii_lowercase();
        let Some(stem) = low.strip_suffix(".exe") else {
            continue;
        };
        if out.iter().any(|a| a.name == stem) {
            continue;
        }
        if let Some(path) = open::app_path(&file) {
            out.push(StartApp {
                name: stem.to_string(),
                how: Starts::Exe(path),
            });
        }
    }
    out
}
