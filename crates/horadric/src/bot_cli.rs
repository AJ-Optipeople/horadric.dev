//! `horadric bot`: hand the bot work from a terminal. The bot is a
//! brother of the running app, which holds the link to it, so this
//! leaves a wish in the state folder for the app to carry out at its
//! next check and waits there for the answer (`horadric_core::afar`,
//! [`Wish`]). `list` reads the board the app keeps of every bot's tasks.

use std::path::Path;
use std::time::{Duration, Instant, SystemTime};

use horadric_core::afar::{self, BoardBot, Granted, Wish};
use horadric_core::bot::State;

const USAGE: &str = "\
usage: horadric bot task \"<prompt>\" [--project <p>] [--on <machine>] [--model <m>]
       horadric bot list [--on <machine>]
       horadric bot say <intent or title> \"<text>\" [--on <machine>]
       horadric bot stop <intent or title> [--on <machine>]
       horadric bot hold on|off [--on <machine>]
       horadric bot close <intent or title> [--on <machine>]
       horadric bot close --finished [--on <machine>]
       horadric bot schedule list [--on <machine>]
       horadric bot schedule add \"<name>\" --when \"<rhythm>\" \"<prompt>\" [--project <p>] [--on <machine>]
       horadric bot schedule remove|run|on|off <id or name> [--on <machine>]
a rhythm is like: every day 07:30, weekdays 07:30, monday 09:00, every 4 hours";

/// How long the app is waited on: it looks every two seconds, and the
/// bot's answer comes over a link that may cross the relay.
const WAIT: Duration = Duration::from_secs(20);

/// How long the human on the PC has to say yes to a wish, as the app
/// (`bot_view.rs`, `ASK_FOR`) gives them.
const ASK_FOR: Duration = Duration::from_secs(600);

/// What was typed after `horadric bot`, the options taken out.
#[derive(Debug, PartialEq, Eq)]
struct Typed {
    words: Vec<String>,
    on: Option<String>,
    project: Option<String>,
    model: Option<String>,
    when: Option<String>,
    finished: bool,
}

fn typed(args: &[String]) -> Result<Typed, String> {
    let mut t = Typed {
        words: Vec::new(),
        on: None,
        project: None,
        model: None,
        when: None,
        finished: false,
    };
    let mut args = args.iter();
    while let Some(a) = args.next() {
        let slot = match a.as_str() {
            "--on" => &mut t.on,
            "--project" => &mut t.project,
            "--model" => &mut t.model,
            "--when" => &mut t.when,
            "--finished" => {
                t.finished = true;
                continue;
            }
            _ => {
                t.words.push(a.clone());
                continue;
            }
        };
        *slot = Some(
            args.next()
                .ok_or(format!("{a} needs a value\n{USAGE}"))?
                .clone(),
        );
    }
    Ok(t)
}

/// What a command line lists: the board's tasks or its schedules.
#[derive(Debug, PartialEq, Eq)]
enum Listed {
    Tasks,
    Schedules,
}

fn listed(t: &Typed) -> Option<Listed> {
    match t
        .words
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .as_slice()
    {
        ["list"] => Some(Listed::Tasks),
        ["schedule", "list"] => Some(Listed::Schedules),
        _ => None,
    }
}

/// The wish a command line asks for, None for a list.
fn wish(t: Typed) -> Result<Option<Wish>, String> {
    if listed(&t).is_some() {
        return Ok(None);
    }
    let words: Vec<&str> = t.words.iter().map(String::as_str).collect();
    let on = t.on;
    let named = |words: &[&str]| words.join(" ");
    Ok(Some(match words.as_slice() {
        ["schedule", "add", name, prompt @ ..] if !prompt.is_empty() => {
            let rhythm = t.when.ok_or(format!("a schedule needs --when\n{USAGE}"))?;
            // Read here too, so a rhythm that does not read is told at once.
            afar::parse_rhythm(&rhythm)?;
            Wish::ScheduleAdd {
                on,
                name: name.to_string(),
                rhythm,
                prompt: prompt.join(" "),
                project: t.project,
            }
        }
        ["schedule", "remove", s @ ..] if !s.is_empty() => Wish::ScheduleRemove {
            on,
            schedule: named(s),
        },
        ["schedule", "run", s @ ..] if !s.is_empty() => Wish::ScheduleRun {
            on,
            schedule: named(s),
        },
        ["schedule", switch @ ("on" | "off"), s @ ..] if !s.is_empty() => Wish::ScheduleSwitch {
            on,
            schedule: named(s),
            enable: *switch == "on",
        },
        ["task", prompt @ ..] if !prompt.is_empty() => Wish::Task {
            on,
            project: t.project,
            // Unquoted words are one prompt too.
            prompt: prompt.join(" "),
            model: t.model,
        },
        ["say", task, text @ ..] if !text.is_empty() => Wish::Say {
            on,
            task: task.to_string(),
            text: text.join(" "),
        },
        ["stop", task] => Wish::Stop {
            on,
            task: task.to_string(),
        },
        ["hold", "on"] => Wish::Hold { on, hold: true },
        ["hold", "off"] => Wish::Hold { on, hold: false },
        ["close"] if t.finished => Wish::CloseFinished { on },
        ["close", task @ ..] if !task.is_empty() && !t.finished => Wish::Close {
            on,
            // A title typed without quotes is one title too.
            task: task.join(" "),
        },
        _ => return Err(USAGE.into()),
    }))
}

pub fn run(args: &[String]) -> Result<(), String> {
    let typed = typed(args)?;
    let on = typed.on.clone();
    let lists = listed(&typed);
    let dir = horadric_hooks::state_dir().ok_or("there is no state folder")?;
    if !crate::running() {
        return Err("Horadric is not running, and it holds the link to the bot".into());
    }
    match wish(typed)? {
        None => list(&dir, on.as_deref(), lists == Some(Listed::Schedules)),
        Some(wish) => ask(&dir, &wish),
    }
}

/// Leaves `wish` for the app and waits for its answer.
fn ask(dir: &Path, wish: &Wish) -> Result<(), String> {
    let inbox = dir.join(afar::INBOX);
    std::fs::create_dir_all(&inbox).map_err(|e| format!("{}: {e}", inbox.display()))?;
    let millis = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis());
    let id = format!("cli-{millis:x}-{:x}", std::process::id());
    let body = serde_json::to_string(wish).map_err(|e| e.to_string())?;
    // Written whole under another name first, so the app never reads
    // half a wish.
    let partial = inbox.join(format!("{id}.part"));
    let path = inbox.join(format!("{id}.json"));
    std::fs::write(&partial, body)
        .and_then(|_| std::fs::rename(&partial, &path))
        .map_err(|e| format!("{}: {e}", path.display()))?;
    let answer = inbox.join(format!("{id}{}", afar::ANSWER));
    let wait = if wish.asks_first() {
        println!("The wish waits for a yes on the PC (up to 10 minutes).");
        ASK_FOR + WAIT
    } else {
        WAIT
    };
    let start = Instant::now();
    let until = start + wait;
    while Instant::now() < until {
        std::thread::sleep(Duration::from_millis(200));
        let Ok(text) = std::fs::read_to_string(&answer) else {
            // An app that never took it is not waited on for the human.
            if start.elapsed() > WAIT && std::fs::remove_file(&path).is_ok() {
                return Err(
                    "Horadric did not take the wish. Is it a build that knows the bot?".into(),
                );
            }
            continue;
        };
        // Half written: read again at the next look.
        let Ok(granted) = serde_json::from_str::<Granted>(&text) else {
            continue;
        };
        let _ = std::fs::remove_file(&answer);
        return if granted.ok {
            println!("{}", granted.text);
            Ok(())
        } else {
            Err(granted.text)
        };
    }
    // Not taken yet, so it never will be: a late app must not act on it.
    let taken = std::fs::remove_file(&path).is_err();
    Err(if taken {
        "the bot has not answered yet. `horadric bot list` shows the task once it is taken".into()
    } else {
        "Horadric did not take the wish. Is it a build that knows the bot?".into()
    })
}

fn list(dir: &Path, on: Option<&str>, schedules: bool) -> Result<(), String> {
    let text = std::fs::read_to_string(dir.join(afar::BOARD)).unwrap_or_default();
    let bots: Vec<BoardBot> = if text.trim().is_empty() {
        Vec::new()
    } else {
        serde_json::from_str(&text).map_err(|e| format!("{} does not read: {e}", afar::BOARD))?
    };
    let named: Vec<(String, String)> = bots
        .iter()
        .map(|b| (b.key.clone(), b.name.clone()))
        .collect();
    let only = match on {
        Some(_) => Some(afar::wished_bot(&named, on)?),
        None => None,
    };
    if bots.is_empty() {
        println!("No bot is joined to this PC.");
    }
    let now = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let offset = utc_offset(now);
    for b in bots
        .iter()
        .filter(|b| only.as_ref().is_none_or(|k| k == &b.key))
    {
        if schedules {
            print!("{}", board_schedules(b, now, offset));
        } else {
            print!("{}{}", board(b), board_schedules(b, now, offset));
        }
    }
    Ok(())
}

/// Seconds local time is ahead of UTC, rounded to the quarter hour as
/// the app's own clock does.
fn utc_offset(now: u64) -> i64 {
    let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    let local = i64::from(t.wHour) * 3600 + i64::from(t.wMinute) * 60 + i64::from(t.wSecond);
    let d = (local - (now % 86_400) as i64 + 12 * 3600).rem_euclid(86_400) - 12 * 3600;
    (d as f64 / 900.0).round() as i64 * 900
}

/// A bot's schedules, as `list` prints them under its tasks.
fn board_schedules(b: &BoardBot, now: u64, offset: i64) -> String {
    let list = &b.tasks.schedules;
    if list.is_empty() {
        return format!("{}: no schedules\n", b.name);
    }
    let mut out = format!("{} schedules\n", b.name);
    for s in list {
        let state = if s.on { "on" } else { "off" };
        let mut line = format!("  {state:<4} {}  [{}]", s.name, afar::rhythm_words(&s.when));
        if s.on && s.next != 0 {
            line.push_str(&format!("  next {}", afar::local_when(s.next, now, offset)));
        }
        if s.by_bot() {
            line.push_str("  made by the bot");
        }
        out.push_str(&format!("{line}  {}\n", s.id));
    }
    out
}

/// One bot on the board, as `list` prints it.
fn board(b: &BoardBot) -> String {
    let mut says = vec![if b.linked { "linked" } else { "out of reach" }];
    if !b.control {
        says.push("view only");
    }
    if b.tasks.usage {
        says.push("on hold: a session stopped on a usage limit");
    } else if b.tasks.hold {
        says.push("on hold");
    }
    let mut out = format!("{} ({})\n", b.name, says.join(", "));
    if b.tasks.list.is_empty() {
        out.push_str("  no tasks\n");
    }
    for t in &b.tasks.list {
        let state = match t.state {
            State::Queued => "queued",
            State::Starting => "starting",
            State::Working => "working",
            State::Waiting => "waiting",
            State::Done => "done",
            State::Failed => "failed",
            State::Stopped => "stopped",
        };
        let project = if t.project.is_empty() {
            afar::HOME
        } else {
            &t.project
        };
        out.push_str(&format!(
            "  {state:<8} {}  [{project}]  {}\n",
            t.title, t.intent
        ));
        let said = afar::reply_start(&t.reply);
        if !said.is_empty() {
            out.push_str(&format!("           {said}\n"));
        }
        if !t.branch.is_empty() {
            out.push_str(&format!("           branch {}\n", t.branch));
        }
        for f in &t.files {
            out.push_str(&format!("           file {} ({} bytes)\n", f.name, f.size));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(text: &[&str]) -> Result<Option<Wish>, String> {
        let args: Vec<String> = text.iter().map(|a| a.to_string()).collect();
        wish(typed(&args)?)
    }

    #[test]
    fn a_task_is_typed_with_where_it_goes() {
        assert_eq!(
            line(&[
                "task",
                "Fix the login",
                "--project",
                "widgets",
                "--on",
                "vps"
            ]),
            Ok(Some(Wish::Task {
                on: Some("vps".into()),
                project: Some("widgets".into()),
                prompt: "Fix the login".into(),
                model: None,
            }))
        );
        // Options may stand first, and unquoted words are one prompt.
        assert_eq!(
            line(&["--model", "opus", "task", "Find", "three", "dentists"]),
            Ok(Some(Wish::Task {
                on: None,
                project: None,
                prompt: "Find three dentists".into(),
                model: Some("opus".into()),
            }))
        );
        assert!(line(&["task"]).is_err());
        assert!(line(&["task", "x", "--on"])
            .unwrap_err()
            .contains("--on needs"));
    }

    #[test]
    fn the_other_commands_read() {
        assert_eq!(line(&["list"]), Ok(None));
        assert_eq!(
            line(&["say", "7f3a9c", "Also fix the logout"]),
            Ok(Some(Wish::Say {
                on: None,
                task: "7f3a9c".into(),
                text: "Also fix the logout".into(),
            }))
        );
        assert_eq!(
            line(&["stop", "Fix the login", "--on", "vps"]),
            Ok(Some(Wish::Stop {
                on: Some("vps".into()),
                task: "Fix the login".into(),
            }))
        );
        assert_eq!(
            line(&["hold", "off"]),
            Ok(Some(Wish::Hold {
                on: None,
                hold: false
            }))
        );
        assert_eq!(
            line(&["close", "Fix", "the", "login"]),
            Ok(Some(Wish::Close {
                on: None,
                task: "Fix the login".into(),
            }))
        );
        assert_eq!(
            line(&["close", "--finished", "--on", "vps"]),
            Ok(Some(Wish::CloseFinished {
                on: Some("vps".into())
            }))
        );
        for bad in [
            &["say", "7f3a9c"][..],
            &["hold"],
            &["hold", "maybe"],
            &[],
            &["dance"],
            &["close"],
            &["close", "x", "--finished"],
        ] {
            assert!(line(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn the_board_lists_each_task_with_its_state() {
        let bot = BoardBot {
            key: "node-vps".into(),
            name: "vps".into(),
            linked: true,
            control: false,
            tasks: afar::Tasks {
                hold: true,
                usage: false,
                list: vec![afar::Task {
                    intent: "7f3a9d".into(),
                    id: String::new(),
                    state: State::Done,
                    project: String::new(),
                    title: "Find three dentists".into(),
                    branch: String::new(),
                    kind: horadric_core::bot::Kind::Files,
                    files: vec![horadric_core::bot::File {
                        name: "dentists.md".into(),
                        size: 2140,
                    }],
                    reply: "Three compared,\nsee dentists.md.".into(),
                    reply_cut: false,
                    turn: 1,
                    by: "pc".into(),
                    at: 1_800_000_300,
                    ended: true,
                    base: String::new(),
                    behind: false,
                    branch_url: String::new(),
                }],
                projects: Vec::new(),
                schedules: Vec::new(),
                sensors: Vec::new(),
            },
        };
        let text = board(&bot);
        assert!(text.starts_with("vps (linked, view only, on hold)\n"));
        assert!(text.contains("  done     Find three dentists  [Me]  7f3a9d\n"));
        assert!(text.contains("Three compared, see dentists.md.\n"));
        assert!(text.contains("file dentists.md (2140 bytes)\n"));
    }

    #[test]
    fn a_schedule_is_typed_and_listed() {
        assert_eq!(
            line(&[
                "schedule",
                "add",
                "Morning brief",
                "--when",
                "weekdays 07:30",
                "Brief",
                "me"
            ]),
            Ok(Some(Wish::ScheduleAdd {
                on: None,
                name: "Morning brief".into(),
                rhythm: "weekdays 07:30".into(),
                prompt: "Brief me".into(),
                project: None,
            }))
        );
        assert!(line(&["schedule", "add", "x", "Brief me"])
            .unwrap_err()
            .contains("--when"));
        assert!(line(&["schedule", "add", "x", "--when", "soon", "y"]).is_err());
        assert_eq!(
            line(&["schedule", "off", "Morning", "brief", "--on", "vps"]),
            Ok(Some(Wish::ScheduleSwitch {
                on: Some("vps".into()),
                schedule: "Morning brief".into(),
                enable: false,
            }))
        );
        assert_eq!(
            line(&["schedule", "run", "s1"]),
            Ok(Some(Wish::ScheduleRun {
                on: None,
                schedule: "s1".into(),
            }))
        );
        assert_eq!(line(&["schedule", "list"]), Ok(None));
        assert!(line(&["schedule", "remove"]).is_err());
        assert!(line(&["schedule"]).is_err());
        let typed = typed(&["schedule".to_string(), "list".to_string()]).unwrap();
        assert_eq!(listed(&typed), Some(Listed::Schedules));
        let bot = BoardBot {
            key: "node-vps".into(),
            name: "vps".into(),
            linked: true,
            control: true,
            tasks: afar::Tasks {
                schedules: vec![afar::Schedule {
                    id: "s1".into(),
                    name: "Morning brief".into(),
                    when: afar::When::Weekdays { at: "07:30".into() },
                    tz: "Europe/Copenhagen".into(),
                    prompt: "Brief me".into(),
                    project: None,
                    on: true,
                    next: 1_797_229_800,
                    last: 0,
                    last_intent: String::new(),
                    by: "bot:7f3a9c".into(),
                }],
                ..Default::default()
            },
        };
        assert_eq!(
            board_schedules(&bot, 1_797_163_200, 3600),
            "vps schedules\n  on   Morning brief  [Weekdays at 07:30]  next tomorrow 07:30  made by the bot  s1\n"
        );
    }
}
