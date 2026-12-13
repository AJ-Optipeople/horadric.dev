//! `horadric bot request`: what a session of a bot's task asks its node
//! for by itself, with no human in between. A project to register, or a
//! follow on task to queue. The node holds both to its own limits
//! (`horadric_core::bot`, "Requests from a session"); this only carries
//! the words there with the session's token and prints the answer.
//!
//! It never reaches the node's control socket: it posts to the hook port
//! the session's hooks post to, as the session, so nothing it asks can be
//! more than a session of a task may.

use std::time::Duration;

use horadric_hooks::listener::{BOT_REQUEST_WAIT, TOKEN_ENV, TOKEN_HEADER};
use horadric_hooks::{client, BOT_REQUEST_PATH, COMMAND_HEADER, OWNER_ENV, SESSION_ENV, SESSION_HEADER};
use serde_json::{json, Value};

const USAGE: &str = "\
usage: horadric bot request project <owner/name or GitHub url> [--name <name>]
       horadric bot request task [--project <name>] \"<what to do>\"";

/// Reads the words after `horadric bot request` into the body the node
/// takes.
fn body(args: &[String]) -> Result<Value, String> {
    let (what, rest) = args.split_first().ok_or(USAGE)?;
    let mut flag: Option<(&str, String)> = None;
    let mut words = Vec::new();
    let mut it = rest.iter();
    let known = match what.as_str() {
        "project" => "--name",
        "task" => "--project",
        _ => return Err(USAGE.to_string()),
    };
    while let Some(a) = it.next() {
        if a == known {
            let v = it.next().ok_or_else(|| format!("{a} needs a value\n{USAGE}"))?;
            flag = Some((known, v.clone()));
        } else if a.starts_with("--") {
            return Err(format!("unknown `{a}`\n{USAGE}"));
        } else {
            words.push(a.as_str());
        }
    }
    let flagged = flag.map(|(_, v)| v).unwrap_or_default();
    match what.as_str() {
        "project" => match words.as_slice() {
            [repo] => Ok(json!({"kind": "project", "repo": repo, "name": flagged})),
            _ => Err(USAGE.to_string()),
        },
        _ => {
            let prompt = words.join(" ");
            if prompt.trim().is_empty() {
                return Err(USAGE.to_string());
            }
            Ok(json!({"kind": "task", "project": flagged, "prompt": prompt}))
        }
    }
}

/// The port the session's node listens on: the one its hooks post to.
fn port() -> u16 {
    std::env::var(OWNER_ENV)
        .ok()
        .and_then(|p| p.trim().parse().ok())
        .unwrap_or_else(horadric_hooks::port)
}

pub fn run(args: &[String]) -> Result<(), String> {
    let body = body(args)?;
    let session = std::env::var(SESSION_ENV).unwrap_or_default();
    let token = std::env::var(TOKEN_ENV).unwrap_or_default();
    if session.trim().is_empty() || token.trim().is_empty() {
        return Err("Only a session of a bot's task can ask its node: this one has no \
                    session or no token."
            .into());
    }
    let headers = [
        (COMMAND_HEADER, "bot-request"),
        (SESSION_HEADER, session.as_str()),
        (TOKEN_HEADER, token.as_str()),
    ];
    let wait = BOT_REQUEST_WAIT + Duration::from_secs(10);
    let (status, reply) = client::ask(port(), BOT_REQUEST_PATH, &headers, &body.to_string(), wait)
        .map_err(|e| format!("the bot's node did not answer: {e}"))?;
    match status {
        200 => {}
        403 => return Err("The node refused: only a session of one of its tasks may ask.".into()),
        504 => {
            return Err("The node took too long to answer. Look at `horadric node bot \
                        project list` or the tasks before asking again."
                .into())
        }
        s => return Err(format!("The node answered {s}.")),
    }
    let answer: Value = serde_json::from_str(&reply).unwrap_or(Value::Null);
    let text = answer["text"].as_str().unwrap_or(&reply);
    if answer["ok"] == json!(true) {
        println!("{text}");
        Ok(())
    } else {
        Err(format!("Refused: {text}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(s: &[&str]) -> Vec<String> {
        s.iter().map(|w| w.to_string()).collect()
    }

    #[test]
    fn a_request_is_read_from_its_words() {
        assert_eq!(
            body(&words(&["project", "acme/widgets"])).unwrap(),
            json!({"kind": "project", "repo": "acme/widgets", "name": ""})
        );
        assert_eq!(
            body(&words(&["project", "https://github.com/acme/widgets", "--name", "w"])).unwrap(),
            json!({"kind": "project", "repo": "https://github.com/acme/widgets", "name": "w"})
        );
        assert_eq!(
            body(&words(&["task", "--project", "widgets", "Now", "the", "same"])).unwrap(),
            json!({"kind": "task", "project": "widgets", "prompt": "Now the same"})
        );
        assert_eq!(
            body(&words(&["task", "Write it up"])).unwrap(),
            json!({"kind": "task", "project": "", "prompt": "Write it up"})
        );
        for bad in [
            &["project"][..],
            &["project", "a/b", "c/d"],
            &["project", "a/b", "--project", "x"],
            &["task"],
            &["task", "--project", "w"],
            &["task", "--name", "w", "go"],
            &["merge", "x"],
            &[],
        ] {
            assert!(body(&words(bad)).is_err(), "{bad:?}");
        }
    }
}
