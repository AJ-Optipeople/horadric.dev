//! `horadric status`: the status line of every session Horadric starts.
//!
//! Claude Code runs it after each reply with JSON on stdin that says what
//! no hook does: the model, how full the context is, the usage limits. It
//! passes that on to the Horadric that owns the session, which shows it on
//! the tile and in the Folio. The terminal's own line stays empty.

use std::io::Read;

use horadric_hooks::{client, OWNER_ENV, SESSION_ENV, SESSION_HEADER, STATUS_PATH};

pub fn run() -> Result<(), String> {
    let mut body = Vec::new();
    std::io::stdin()
        .read_to_end(&mut body)
        .map_err(|e| e.to_string())?;
    let session = std::env::var(SESSION_ENV).unwrap_or_default();
    let owner = std::env::var(OWNER_ENV)
        .ok()
        .and_then(|p| p.parse().ok())
        .unwrap_or_else(horadric_hooks::port);
    if !session.is_empty() {
        // Horadric not answering must not fail the command Claude Code runs.
        let text = String::from_utf8_lossy(&body);
        let _ = client::post(owner, STATUS_PATH, &[(SESSION_HEADER, &session)], &text);
    }
    // Claude Code shows what this prints under the prompt: an empty line.
    println!();
    Ok(())
}
