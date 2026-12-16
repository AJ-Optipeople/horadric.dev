//! `horadric bot request`: what a session of a bot's task asks its node
//! for by itself, with no human in between. A project to register, a
//! follow on task to queue, a recurring task to schedule or turn off, or
//! a sensor to add or switch off. The node holds each to its own limits
//! (`horadric_core::bot`, "Requests from a session"); this only carries
//! the words there with the session's token and prints the answer.
//!
//! It never reaches the node's control socket: it posts to the hook port
//! the session's hooks post to, as the session, so nothing it asks can be
//! more than a session of a task may.

use std::time::Duration;

use horadric_core::bot_clock;
use horadric_hooks::listener::{BOT_REQUEST_WAIT, TOKEN_ENV, TOKEN_HEADER};
use horadric_hooks::{
    client, BOT_REQUEST_PATH, COMMAND_HEADER, OWNER_ENV, SESSION_ENV, SESSION_HEADER,
};
use serde_json::{json, Value};

const USAGE: &str = "\
usage: horadric bot request project <owner/name or GitHub url> [--name <name>]
       horadric bot request task [--project <name>] \"<what to do>\"
       horadric bot request schedule --name <name> --every day|weekdays|week|hours [--at HH:MM]
           [--day mon] [--hours N] [--project <name>] \"<what to do>\"
       horadric bot request schedule off <id>
       horadric bot request sensor add --name <name> --every <minutes, 5 to 1440>
           [--cooldown <minutes, default 120>] [--project <name>] <path under ~/me/sensors/>
           \"<what to do when it fires>\"
       horadric bot request sensor off <id>";

/// Reads the words after `horadric bot request` into the body the node
/// takes.
fn body(args: &[String]) -> Result<Value, String> {
    let (what, rest) = args.split_first().ok_or(USAGE)?;
    if what == "schedule" {
        return schedule(rest);
    }
    if what == "sensor" {
        let here = std::env::current_dir().unwrap_or_default();
        return sensor(rest, &here);
    }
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
            let v = it
                .next()
                .ok_or_else(|| format!("{a} needs a value\n{USAGE}"))?;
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

/// The body of `horadric bot request schedule ...`.
fn schedule(args: &[String]) -> Result<Value, String> {
    if let [off, id] = args {
        if off == "off" && !id.starts_with("--") {
            return Ok(json!({"kind": "schedule_off", "id": id}));
        }
    }
    let known = ["--name", "--every", "--at", "--day", "--hours", "--project"];
    let mut flags: Vec<(&str, &str)> = Vec::new();
    let mut words = Vec::new();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        if let Some(k) = known.iter().find(|k| **k == a) {
            let v = it.next().ok_or_else(|| {
                format!(
                    "{a} needs a value
{USAGE}"
                )
            })?;
            flags.push((k, v));
        } else if a.starts_with("--") {
            return Err(format!(
                "unknown `{a}`
{USAGE}"
            ));
        } else {
            words.push(a.as_str());
        }
    }
    let of = |k: &str| flags.iter().find(|(n, _)| *n == k).map(|(_, v)| *v);
    let (Some(name), Some(every)) = (of("--name"), of("--every")) else {
        return Err(format!(
            "a schedule needs --name and --every
{USAGE}"
        ));
    };
    let prompt = words.join(" ");
    if prompt.trim().is_empty() {
        return Err(USAGE.to_string());
    }
    let when = bot_clock::when_of(every, of("--at"), of("--day"), of("--hours"))?;
    Ok(json!({"kind": "schedule", "name": name, "when": when,
        "project": of("--project").unwrap_or(""), "prompt": prompt}))
}

/// The body of `horadric bot request sensor ...`. A relative path is
/// taken from `here`, the session's folder, as its shell would; the node
/// checks where it leads.
fn sensor(args: &[String], here: &std::path::Path) -> Result<Value, String> {
    match args {
        [off, id] if off == "off" && !id.starts_with("--") => {
            return Ok(json!({"kind": "sensor_off", "id": id}));
        }
        [add, ..] if add == "add" => {}
        _ => return Err(USAGE.to_string()),
    }
    let known = ["--name", "--every", "--cooldown", "--project"];
    let mut flags: Vec<(&str, &str)> = Vec::new();
    let mut words = Vec::new();
    let mut it = args[1..].iter();
    while let Some(a) = it.next() {
        if let Some(k) = known.iter().find(|k| **k == a) {
            let v = it
                .next()
                .ok_or_else(|| format!("{a} needs a value\n{USAGE}"))?;
            flags.push((k, v));
        } else if a.starts_with("--") {
            return Err(format!("unknown `{a}`\n{USAGE}"));
        } else {
            words.push(a.as_str());
        }
    }
    let of = |k: &str| flags.iter().find(|(n, _)| *n == k).map(|(_, v)| *v);
    let minutes = |k: &str| -> Result<Option<u32>, String> {
        of(k)
            .map(|v| {
                v.parse::<u32>()
                    .map_err(|_| format!("{k} takes minutes, not `{v}`"))
            })
            .transpose()
    };
    let (Some(name), Some(every)) = (of("--name"), minutes("--every")?) else {
        return Err(format!("a sensor needs --name and --every\n{USAGE}"));
    };
    let Some((path, prompt)) = words.split_first() else {
        return Err(USAGE.to_string());
    };
    let prompt = prompt.join(" ");
    if prompt.trim().is_empty() {
        return Err(format!("say what to do when it fires\n{USAGE}"));
    }
    let path = here.join(path).to_string_lossy().replace('\\', "/");
    let mut body = json!({"kind": "sensor", "name": name, "every": every,
        "project": of("--project").unwrap_or(""), "path": path, "prompt": prompt});
    if let Some(c) = minutes("--cooldown")? {
        body["cooldown"] = json!(c);
    }
    Ok(body)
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
        return Err(
            "Only a session of a bot's task can ask its node: this one has no \
                    session or no token."
                .into(),
        );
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
            return Err(
                "The node took too long to answer. Look at `horadric node bot \
                        project list` or the tasks before asking again."
                    .into(),
            )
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
            body(&words(&[
                "project",
                "https://github.com/acme/widgets",
                "--name",
                "w"
            ]))
            .unwrap(),
            json!({"kind": "project", "repo": "https://github.com/acme/widgets", "name": "w"})
        );
        assert_eq!(
            body(&words(&[
                "task",
                "--project",
                "widgets",
                "Now",
                "the",
                "same"
            ]))
            .unwrap(),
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

    #[test]
    fn a_sensor_is_read_from_its_words() {
        let here = std::path::Path::new("/home/bot/me");
        let read = |w: &[&str]| sensor(&words(w), here);
        assert_eq!(
            read(&[
                "add",
                "--name",
                "Errors",
                "--every",
                "5",
                "/home/bot/me/sensors/e.sh",
                "Find",
                "out"
            ])
            .unwrap(),
            json!({"kind": "sensor", "name": "Errors", "every": 5, "project": "",
                "path": "/home/bot/me/sensors/e.sh", "prompt": "Find out"})
        );
        let b = read(&[
            "add",
            "--every",
            "10",
            "--cooldown",
            "60",
            "--project",
            "site",
            "--name",
            "Signups",
            "sensors/s.py",
            "Look",
        ])
        .unwrap();
        assert_eq!(
            (&b["cooldown"], &b["project"], &b["path"]),
            (
                &json!(60),
                &json!("site"),
                &json!("/home/bot/me/sensors/s.py")
            )
        );
        assert_eq!(
            read(&["off", "ab12cd34"]).unwrap(),
            json!({"kind": "sensor_off", "id": "ab12cd34"})
        );
        for bad in [
            &["add"][..],
            &["add", "--name", "E", "/x.sh", "go"],
            &["add", "--name", "E", "--every", "soon", "/x.sh", "go"],
            &["add", "--name", "E", "--every", "5", "/x.sh"],
            &[
                "add", "--name", "E", "--every", "5", "--hours", "2", "/x.sh", "go",
            ],
            &["remove", "ab12"],
            &["off"],
            &[],
        ] {
            assert!(read(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn a_schedule_is_read_from_its_words() {
        assert_eq!(
            body(&words(&[
                "schedule", "--name", "Brief", "--every", "weekdays", "--at", "07:30", "Write",
                "my", "brief"
            ]))
            .unwrap(),
            json!({"kind": "schedule", "name": "Brief", "when": {"every": "weekdays", "at": "07:30"},
                "project": "", "prompt": "Write my brief"})
        );
        assert_eq!(
            body(&words(&[
                "schedule",
                "--name",
                "Check",
                "--every",
                "hours",
                "--hours",
                "4",
                "--project",
                "widgets",
                "Check the build"
            ]))
            .unwrap()["when"],
            json!({"every": "hours", "hours": 4})
        );
        assert_eq!(
            body(&words(&["schedule", "off", "ab12cd34"])).unwrap(),
            json!({"kind": "schedule_off", "id": "ab12cd34"})
        );
        for bad in [
            &["schedule"][..],
            &["schedule", "--name", "B", "go"],
            &["schedule", "--name", "B", "--every", "day", "go"],
            &[
                "schedule", "--name", "B", "--every", "month", "--at", "07:00", "go",
            ],
            &["schedule", "--name", "B", "--every", "day", "--at", "07:00"],
            &["schedule", "--every", "day", "--at", "07:00", "go"],
        ] {
            assert!(body(&words(bad)).is_err(), "{bad:?}");
        }
    }
}
