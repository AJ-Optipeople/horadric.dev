//! The node's side of the bot (docs/plan/bot.md): what makes a `horadric
//! node` take tasks, run them as sessions and say how they went. Every
//! decision is `horadric_core::bot`'s. Here its ledger is kept on disk,
//! what was asked and what happened is fed to it, and the effects it
//! answers with are carried out: a worktree and a session, the human's
//! next words typed in, one branch pushed, a folder listed.
//!
//! A node is a bot only when told so, by the file `horadric node bot on`
//! writes in the state folder ([`switch`]).
//!
//! The ledger is written before anything it led to is done ([`Bot::turn`]),
//! so a node that dies in between finds at its next start what it was
//! about to do.
//!
//! Nothing here knows the node's own types: what the bot needs of the
//! machine it runs on is the [`Host`]. So all of it is built on every
//! platform and its tests run where it is written, with git for real;
//! only the Linux build uses it.

#![cfg_attr(not(target_os = "linux"), allow(dead_code))]

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use horadric_core::bot::{
    self, Ask, Effect, Event, File, Kind, Ledger, Mirror, ProjectAsk, Refused, SayAsk, StopAsk,
    Tasked, Tasks,
};
use horadric_core::bot_clock::{self, Schedule, ScheduleAsk, Schedules, Zone};
use horadric_core::bot_sensor::{self, Sensor, SensorAsk, Sensors};
use horadric_core::serving::Job;
use horadric_core::session::RATE_LIMIT;
use horadric_core::worktree::{self, Worktree};
use horadric_core::{HookEvent, Phase, WaitReason};
use serde_json::{json, Value};

// The switch.

/// The file in the state folder that makes the node a bot. It holds the
/// bot's home.
pub const SWITCH_FILE: &str = "bot-on.json";

/// The folder in the user's home that is the bot's, unless `--home` says
/// another.
pub const HOME: &str = "me";

/// The bot's home when none was chosen.
pub fn default_home(user_home: &str) -> String {
    format!("{}/{HOME}", user_home.trim_end_matches('/'))
}

/// The wrapper the bot's machine (`bot/`) installs, which `run_as` may
/// run through sudo and nothing else.
pub const LAUNCHER: &str = "/usr/local/lib/horadric-bot/claude-as-bot";

/// The wrapper that runs git as that user in its folders, see
/// `horadric_core::apart`.
pub const GIT_AS: &str = "/usr/local/lib/horadric-bot/git-as-bot";

/// The wrapper that reads that user's files and lists its folders.
pub const READ_AS: &str = "/usr/local/lib/horadric-bot/read-as-bot";

/// The wrapper that runs one of that user's sensors, as that user.
pub const SENSOR_AS: &str = "/usr/local/lib/horadric-bot/sensor-as-bot";

/// Where the node keeps its copies of the remotes when its sessions run
/// as another user, unless `--mirrors` says another: a folder that user
/// may read and not write.
pub const MIRRORS: &str = "/srv/horadric-bot/mirror";

/// How a bot node is set, from [`SWITCH_FILE`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Switch {
    /// Where a task with no project runs.
    pub home: String,
    /// Sessions run as this user, through sudo and [`Switch::launcher`],
    /// so nothing a session runs can reach the node: its keys, its
    /// sockets, the terminals of its hosts. None runs them as the node's
    /// own user, as a node that is no bot does.
    pub run_as: Option<RunAs>,
    /// How long a turn may work, in seconds, its waits on its human
    /// left out.
    pub limit: u64,
    /// How long a question may wait on the human before it is a no, in
    /// seconds.
    pub ask: u64,
    /// How long a finished task's session is kept for a follow up after
    /// its last turn, in seconds.
    pub idle: u64,
    /// The time zone of a schedule that names none: the human's, which
    /// the box sets (`horadric node bot schedule tz`). UTC when unset.
    pub tz: String,
}

/// Sessions run as another user, see [`Switch::run_as`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunAs {
    pub user: String,
    pub launcher: String,
    /// [`GIT_AS`] unless the switch names another.
    pub git_as: String,
    /// [`READ_AS`] unless the switch names another.
    pub read_as: String,
    /// [`SENSOR_AS`] unless the switch names another.
    pub sensor_as: String,
    /// The folder that user's projects are in, which is what a task may
    /// name. The node reads them and never runs git in them but to fetch.
    pub work: String,
    /// The node's copies of their remotes, which that user reads.
    pub mirrors: String,
}

/// A user name sudo is given: nothing it could read as an option or a
/// number.
fn plain_user(name: &str) -> bool {
    name.chars()
        .next()
        .is_some_and(|c| c.is_ascii_lowercase() || c == '_')
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-')
}

fn absolute(path: &str) -> bool {
    path.starts_with('/') && !path.split('/').any(|p| p == "..")
}

impl RunAs {
    /// How the node reaches this user's folders.
    pub fn apart(&self) -> horadric_core::apart::Apart {
        horadric_core::apart::Apart {
            sudo: SUDO.to_string(),
            user: self.user.clone(),
            git: self.git_as.clone(),
            read: self.read_as.clone(),
        }
    }
}

/// Whether keepers and takeover run on a node whose sessions run as
/// `run_as`. Never when that is another user, as handoffs never do there:
/// a snapshot reads that user's transcripts, and a takeover's landing, its
/// discard and an orphan's branch run git in a checkout as the node, where
/// that user writes the config and hooks git obeys.
pub fn keeps(run_as: Option<&RunAs>) -> bool {
    run_as.is_none()
}

impl Switch {
    /// The switch as `v` says it, `fallback` the home when it names none.
    fn read(v: &Value, fallback: &str) -> Switch {
        let text = |k: &str| {
            v[k].as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
        };
        let run_as = text("run_as").filter(|u| plain_user(u)).map(|user| RunAs {
            launcher: text("launcher").unwrap_or_else(|| LAUNCHER.to_string()),
            git_as: text("git_as").unwrap_or_else(|| GIT_AS.to_string()),
            read_as: text("read_as").unwrap_or_else(|| READ_AS.to_string()),
            sensor_as: text("sensor_as").unwrap_or_else(|| SENSOR_AS.to_string()),
            work: text("work").unwrap_or_else(|| format!("/home/{user}/work")),
            mirrors: text("mirrors").unwrap_or_else(|| MIRRORS.to_string()),
            user,
        });
        let home = text("home").unwrap_or_else(|| match &run_as {
            Some(r) => format!("/home/{}/{HOME}", r.user),
            None => fallback.to_string(),
        });
        let limit = v["limit_minutes"]
            .as_u64()
            .filter(|m| *m > 0)
            .map_or(bot::WORK_LIMIT, |m| m * 60);
        let ask = v["ask_minutes"]
            .as_u64()
            .filter(|m| *m > 0)
            .map_or(bot::ASK_LIMIT, |m| m * 60);
        let idle = v["idle_minutes"]
            .as_u64()
            .filter(|m| *m > 0)
            .map_or(bot::IDLE_LIMIT, |m| m * 60);
        let tz = text("tz")
            .filter(|z| bot_clock::plain_zone(z))
            .unwrap_or_else(|| bot_clock::UTC.to_string());
        Switch {
            home,
            run_as,
            limit,
            ask,
            idle,
            tz,
        }
    }

    fn to_json(&self) -> Value {
        let mut v = json!({
            "home": self.home,
            "limit_minutes": self.limit / 60,
            "ask_minutes": self.ask / 60,
            "idle_minutes": self.idle / 60,
            "tz": self.tz,
        });
        if let Some(r) = &self.run_as {
            v["run_as"] = json!(r.user);
            v["launcher"] = json!(r.launcher);
            v["git_as"] = json!(r.git_as);
            v["read_as"] = json!(r.read_as);
            v["sensor_as"] = json!(r.sensor_as);
            v["work"] = json!(r.work);
            v["mirrors"] = json!(r.mirrors);
        }
        v
    }
}

/// How the bot is set if the node in state folder `dir` was told to be a
/// bot, None if not. A switch file that does not read still says on: its
/// human wrote it, and `fallback` is then the home.
pub fn switch(dir: &Path, fallback: &str) -> Option<Switch> {
    let text = fs::read_to_string(dir.join(SWITCH_FILE)).ok()?;
    let v = serde_json::from_str::<Value>(&text).unwrap_or(Value::Null);
    Some(Switch::read(&v, fallback))
}

/// Turns the bot on as `on` says, or off with None. A running node reads
/// it at its next start.
pub fn set_switch(dir: &Path, on: Option<&Switch>) -> io::Result<()> {
    let path = dir.join(SWITCH_FILE);
    match on {
        Some(on) => {
            fs::create_dir_all(dir)?;
            fs::write(path, on.to_json().to_string())
        }
        None => match fs::remove_file(path) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        },
    }
}

/// `horadric node bot on`, as it was said.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct OnArgs {
    pub home: Option<String>,
    pub run_as: Option<String>,
    pub launcher: Option<String>,
    pub work: Option<String>,
    pub mirrors: Option<String>,
    pub limit_minutes: Option<u64>,
    pub ask_minutes: Option<u64>,
    pub idle_minutes: Option<u64>,
    pub tz: Option<String>,
}

impl OnArgs {
    /// The switch it makes, `fallback` the home when none is said and
    /// sessions run as the node's own user. Err for a value that is no
    /// path or no user.
    pub fn switch(&self, fallback: &str) -> Result<Switch, String> {
        for path in [&self.home, &self.launcher, &self.work, &self.mirrors]
            .into_iter()
            .flatten()
        {
            if !absolute(path) {
                return Err(format!("`{path}` is not a full path"));
            }
        }
        if let Some(user) = self.run_as.as_deref().filter(|u| !plain_user(u)) {
            return Err(format!("`{user}` is not a user name"));
        }
        if let Some(tz) = self.tz.as_deref().filter(|z| !bot_clock::plain_zone(z)) {
            return Err(format!(
                "`{tz}` is not a time zone name such as Europe/Copenhagen"
            ));
        }
        let v = json!({
            "home": self.home, "run_as": self.run_as, "launcher": self.launcher,
            "work": self.work, "mirrors": self.mirrors, "limit_minutes": self.limit_minutes,
            "ask_minutes": self.ask_minutes, "idle_minutes": self.idle_minutes, "tz": self.tz,
        });
        Ok(Switch::read(&v, fallback))
    }
}

/// What `horadric node bot ...` asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Said {
    /// No word after `bot`: say whether it is on.
    Show,
    On(OnArgs),
    Off,
    Task(TaskArgs),
    /// `project add <name> <url>`: a project tasks may name, see
    /// [`register`].
    ProjectAdd {
        name: String,
        url: String,
    },
    ProjectList,
    /// `say <intent> <words>`: more words for a task, as `task_say`.
    Say {
        intent: String,
        text: String,
    },
    /// `stop <intent>`, as `task_stop`.
    Stop {
        intent: String,
    },
    /// `close <intent>`, or `close --finished` with no intent, as
    /// `task_close`.
    Close {
        intent: Option<String>,
    },
    /// `owners add <owner>`: a GitHub owner whose repositories the bot's
    /// sessions may register themselves, see [`add_owner`].
    OwnersAdd {
        owner: String,
    },
    OwnersList,
    /// `schedule ...`: the bot's recurring tasks.
    Schedule(ScheduleSaid),
    /// `sensor ...`: the bot's checks. None is added here: the bot writes
    /// and adds its own (`horadric bot request sensor add`).
    Sensor(SensorSaid),
}

/// What `horadric node bot sensor ...` asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SensorSaid {
    List,
    /// `on <id>` and `off <id>`.
    On(String, bool),
    Remove(String),
    /// `run <id>`: one run now.
    Run(String),
}

/// What `horadric node bot schedule ...` asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScheduleSaid {
    List,
    /// `add`, as a controller's `bot_schedule` with no id.
    Add(ScheduleAsk),
    Remove(String),
    /// `run <id>`: one run now.
    Run(String),
    /// `on <id>` and `off <id>`.
    On(String, bool),
    /// `tz <zone>`: the zone of a schedule that names none.
    Tz(String),
}

/// Reads the words after `horadric node bot schedule`.
fn schedule_said(rest: &[String]) -> Result<Said, String> {
    let said = match rest {
        [list] if list == "list" => ScheduleSaid::List,
        [what, id] if !id.starts_with("--") => match what.as_str() {
            "remove" => ScheduleSaid::Remove(id.clone()),
            "run" => ScheduleSaid::Run(id.clone()),
            "on" => ScheduleSaid::On(id.clone(), true),
            "off" => ScheduleSaid::On(id.clone(), false),
            "tz" if bot_clock::plain_zone(id) => ScheduleSaid::Tz(id.clone()),
            "tz" => {
                return Err(format!(
                    "`{id}` is not a time zone name such as Europe/Copenhagen"
                ))
            }
            _ => return Err(BOT_USAGE.to_string()),
        },
        [add, rest @ ..] if add == "add" => {
            let names = [
                "--name",
                "--every",
                "--at",
                "--day",
                "--hours",
                "--tz",
                "--project",
            ];
            let (flags, words) = parse_flags(rest, &names)?;
            let of = |name: &str| {
                flags
                    .iter()
                    .find(|(n, _)| n == name)
                    .map(|(_, v)| v.clone())
            };
            let prompt = words.join(" ");
            let (Some(name), Some(every)) = (of("--name"), of("--every")) else {
                return Err(format!(
                    "schedule add needs --name and --every\n{BOT_USAGE}"
                ));
            };
            if prompt.trim().is_empty() {
                return Err(BOT_USAGE.to_string());
            }
            let when = bot_clock::when_of(
                &every,
                of("--at").as_deref(),
                of("--day").as_deref(),
                of("--hours").as_deref(),
            )?;
            let tz = of("--tz");
            if let Some(tz) = tz.as_deref().filter(|z| !bot_clock::plain_zone(z)) {
                return Err(format!(
                    "`{tz}` is not a time zone name such as Europe/Copenhagen"
                ));
            }
            ScheduleSaid::Add(ScheduleAsk {
                name,
                when,
                tz,
                prompt,
                project: of("--project").unwrap_or_default(),
                ..ScheduleAsk::default()
            })
        }
        _ => return Err(BOT_USAGE.to_string()),
    };
    Ok(Said::Schedule(said))
}

/// The time zone `name`, from the TZif files of this machine
/// (`/usr/share/zoneinfo`, or `TZDIR`). UTC needs none.
pub fn load_zone(name: &str) -> Result<Zone, String> {
    let name = name.trim();
    if matches!(name, "UTC" | "Etc/UTC" | "Etc/UCT" | "UCT" | "Zulu") {
        return Ok(Zone::utc());
    }
    if !bot_clock::plain_zone(name) {
        return Err(format!(
            "`{name}` is not a time zone name such as Europe/Copenhagen"
        ));
    }
    let dir = std::env::var("TZDIR")
        .ok()
        .filter(|d| !d.trim().is_empty())
        .unwrap_or_else(|| ZONES.to_string());
    let bytes = fs::read(Path::new(&dir).join(name))
        .map_err(|_| format!("`{name}` is not a time zone this machine knows"))?;
    Zone::parse(&bytes).map_err(|e| format!("the time zone {name} does not read: {e}"))
}

/// Where the zone files are on every Linux the node runs on.
pub const ZONES: &str = "/usr/share/zoneinfo";

/// Sets the zone of schedules that name none, in the switch, for the
/// node's next start. Err on a node that is no bot.
pub fn set_zone(dir: &Path, zone: &str) -> Result<(), String> {
    let path = dir.join(SWITCH_FILE);
    let text = fs::read_to_string(&path)
        .map_err(|_| "this node is not a bot: `horadric node bot on` first".to_string())?;
    let mut v = serde_json::from_str::<Value>(&text).unwrap_or_else(|_| json!({}));
    if !v.is_object() {
        v = json!({});
    }
    v["tz"] = json!(zone);
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, v.to_string())
        .and_then(|_| fs::rename(&tmp, &path))
        .map_err(|e| format!("cannot write {}: {e}", path.display()))
}

/// A schedule as `schedule list` prints it, its times on `zone`.
pub fn schedule_row(s: &Schedule, zone: &Zone) -> String {
    let next = if s.next == 0 {
        "-".to_string()
    } else {
        bot_clock::shown(zone, s.next)
    };
    let last = if s.last == 0 {
        "never".to_string()
    } else {
        bot_clock::shown(zone, s.last)
    };
    let project = if s.project.is_empty() {
        "Me"
    } else {
        &s.project
    };
    format!(
        "{}\t{}\t{}\t{}\t{}\tnext {next}\tlast {last}\t{project}\t{}",
        s.id,
        if s.on { "on" } else { "off" },
        s.name,
        s.when.text(),
        s.tz,
        s.by
    )
}

/// The schedules in state folder `dir`, none when none were kept. Err
/// when the file is there and does not read.
pub fn load_schedules(dir: &Path) -> Result<Schedules, String> {
    match fs::read_to_string(dir.join(bot_clock::FILE)) {
        Ok(text) => Schedules::read(&text),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Schedules::default()),
        Err(e) => Err(format!("{} cannot be read: {e}", bot_clock::FILE)),
    }
}

/// Keeps the schedules as the ledger is kept, whole or not at all.
pub fn save_schedules(dir: &Path, s: &Schedules) -> io::Result<()> {
    save_whole(dir, bot_clock::FILE, &s.write())
}

fn save_whole(dir: &Path, name: &str, text: &str) -> io::Result<()> {
    fs::create_dir_all(dir)?;
    let path = dir.join(name);
    let tmp = path.with_extension("json.tmp");
    let mut file = fs::File::create(&tmp)?;
    file.write_all(text.as_bytes())?;
    file.sync_all()?;
    drop(file);
    fs::rename(&tmp, &path)
}

/// The sensors in state folder `dir`, none when none were kept. Err when
/// the file is there and does not read.
pub fn load_sensors(dir: &Path) -> Result<Sensors, String> {
    match fs::read_to_string(dir.join(bot_sensor::FILE)) {
        Ok(text) => Sensors::read(&text),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Sensors::default()),
        Err(e) => Err(format!("{} cannot be read: {e}", bot_sensor::FILE)),
    }
}

pub fn save_sensors(dir: &Path, s: &Sensors) -> io::Result<()> {
    save_whole(dir, bot_sensor::FILE, &s.write())
}

/// A sensor as `sensor list` prints it, from what `tasks` lists, its
/// times on `zone`.
pub fn sensor_row(v: &Value, zone: &Zone) -> String {
    let text = |k: &str| v[k].as_str().unwrap_or("").to_string();
    let n = |k: &str| v[k].as_u64().unwrap_or(0);
    let at = |t: u64| {
        if t == 0 {
            "never".to_string()
        } else {
            bot_clock::shown(zone, t)
        }
    };
    let last = match v["last_result"].as_str() {
        Some(r) => format!("{r} at {}", at(n("last"))),
        None => "never run".to_string(),
    };
    let project = v["project"]
        .as_str()
        .filter(|p| !p.is_empty())
        .unwrap_or("Me");
    let reason = text("last_reason").replace(['\n', '\t'], " ");
    format!(
        "{}\t{}\t{}\tevery {} min\tcooldown {} min\t{}\tlast {last}\tfired {}\t{project}\t{}\t{reason}",
        text("id"),
        if v["on"] == json!(true) { "on" } else { "off" },
        text("name"),
        n("every"),
        n("cooldown"),
        text("path"),
        at(n("fired_at")),
        text("by"),
    )
}

/// `horadric node bot task`: a task sent from a terminal on the node
/// itself, as a controller sends one.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TaskArgs {
    pub intent: Option<String>,
    pub project: Option<String>,
    pub model: Option<String>,
    pub base: Option<String>,
    pub context: Option<String>,
    pub prompt: String,
}

pub const BOT_USAGE: &str = "usage: horadric node bot [on [--home <path>] [--run-as <user> \
     [--launcher <path>] [--work <path>] [--mirrors <path>]] [--limit-minutes <n>] \
     [--ask-minutes <n>] [--idle-minutes <n>] [--tz <zone>] | off | \
     task [--project <name or path>] [--intent <id>] [--model <name>] [--base <branch>] \
     [--context <text>] <what to do> | say <intent> <words> | stop <intent> | \
     close <intent> | close --finished | project add <name> <url> | project list | \
     owners add <owner> | owners list | schedule list | \
     schedule add --name <name> --every day|weekdays|week|hours [--at HH:MM] [--day mon] \
     [--hours N] [--tz <zone>] [--project <name>] <what to do> | \
     schedule remove|run|on|off <id> | schedule tz <zone> | sensor list |      sensor on|off|remove|run <id>]";

/// Reads the words after `horadric node bot`.
pub fn command(args: &[String]) -> Result<Said, String> {
    let rest = args.get(1..).unwrap_or_default();
    match args.first().map(String::as_str) {
        None => Ok(Said::Show),
        Some("on") => {
            let names = [
                "--home",
                "--run-as",
                "--launcher",
                "--work",
                "--mirrors",
                "--limit-minutes",
                "--ask-minutes",
                "--idle-minutes",
                "--tz",
            ];
            let (flags, words) = parse_flags(rest, &names)?;
            if !words.is_empty() {
                return Err(BOT_USAGE.to_string());
            }
            let of = |name: &str| {
                flags
                    .iter()
                    .find(|(n, _)| n == name)
                    .map(|(_, v)| v.clone())
            };
            let minutes = |name: &str| match of(name) {
                Some(m) => m
                    .parse::<u64>()
                    .ok()
                    .filter(|m| *m > 0)
                    .map(Some)
                    .ok_or_else(|| format!("{name} takes a number, not `{m}`")),
                None => Ok(None),
            };
            let limit_minutes = minutes("--limit-minutes")?;
            let ask_minutes = minutes("--ask-minutes")?;
            let idle_minutes = minutes("--idle-minutes")?;
            let on = OnArgs {
                home: of("--home"),
                run_as: of("--run-as"),
                launcher: of("--launcher"),
                work: of("--work"),
                mirrors: of("--mirrors"),
                limit_minutes,
                ask_minutes,
                idle_minutes,
                tz: of("--tz"),
            };
            let others = [&on.launcher, &on.work, &on.mirrors];
            if on.run_as.is_none() && others.iter().any(|o| o.is_some()) {
                return Err(format!(
                    "--launcher, --work and --mirrors go with --run-as\n{BOT_USAGE}"
                ));
            }
            Ok(Said::On(on))
        }
        Some("off") if rest.is_empty() => Ok(Said::Off),
        Some("schedule") => schedule_said(rest),
        Some("sensor") => match rest {
            [list] if list == "list" => Ok(Said::Sensor(SensorSaid::List)),
            [verb, id] if !id.starts_with("--") => {
                let id = id.clone();
                let said = match verb.as_str() {
                    "on" => SensorSaid::On(id, true),
                    "off" => SensorSaid::On(id, false),
                    "remove" => SensorSaid::Remove(id),
                    "run" => SensorSaid::Run(id),
                    _ => return Err(BOT_USAGE.to_string()),
                };
                Ok(Said::Sensor(said))
            }
            _ => Err(BOT_USAGE.to_string()),
        },
        Some("project") => match rest {
            [add, name, url] if add == "add" => {
                if !plain_name(name) {
                    return Err(format!("`{name}` is not a plain project name"));
                }
                if !remote_ok(url) {
                    return Err(format!(
                        "`{url}` is not a remote the node pushes to: only https and ssh ones are"
                    ));
                }
                Ok(Said::ProjectAdd {
                    name: name.clone(),
                    url: url.trim().to_string(),
                })
            }
            [list] if list == "list" => Ok(Said::ProjectList),
            _ => Err(BOT_USAGE.to_string()),
        },
        Some("owners") => match rest {
            [add, owner] if add == "add" => {
                if !bot::plain_owner(owner) {
                    return Err(format!("`{owner}` is not a GitHub owner's name"));
                }
                Ok(Said::OwnersAdd {
                    owner: owner.clone(),
                })
            }
            [list] if list == "list" => Ok(Said::OwnersList),
            _ => Err(BOT_USAGE.to_string()),
        },
        Some("say") => match rest {
            [intent, words @ ..]
                if !intent.starts_with("--") && !words.join(" ").trim().is_empty() =>
            {
                Ok(Said::Say {
                    intent: intent.clone(),
                    text: words.join(" "),
                })
            }
            _ => Err(BOT_USAGE.to_string()),
        },
        Some("stop") => match rest {
            [intent] if !intent.starts_with("--") => Ok(Said::Stop {
                intent: intent.clone(),
            }),
            _ => Err(BOT_USAGE.to_string()),
        },
        Some("close") => match rest {
            [finished] if finished == "--finished" => Ok(Said::Close { intent: None }),
            [intent] if !intent.starts_with("--") => Ok(Said::Close {
                intent: Some(intent.clone()),
            }),
            _ => Err(BOT_USAGE.to_string()),
        },
        Some("task") => {
            let names = ["--project", "--intent", "--model", "--base", "--context"];
            let (flags, words) = parse_flags(rest, &names)?;
            let prompt = words.join(" ");
            if prompt.trim().is_empty() {
                return Err(BOT_USAGE.to_string());
            }
            let of = |name: &str| {
                flags
                    .iter()
                    .find(|(n, _)| n == name)
                    .map(|(_, v)| v.clone())
            };
            Ok(Said::Task(TaskArgs {
                intent: of("--intent"),
                project: of("--project"),
                model: of("--model"),
                base: of("--base"),
                context: of("--context"),
                prompt,
            }))
        }
        Some(_) => Err(BOT_USAGE.to_string()),
    }
}

/// Flags with their values, and the other words.
type Parsed = (Vec<(String, String)>, Vec<String>);

/// The `known` flags of `args` with their values, and the other words.
fn parse_flags(args: &[String], known: &[&str]) -> Result<Parsed, String> {
    let (mut flags, mut words) = (Vec::new(), Vec::new());
    let mut args = args.iter();
    while let Some(a) = args.next() {
        if known.contains(&a.as_str()) {
            let value = args.next().ok_or_else(|| format!("{a} needs a value"))?;
            flags.push((a.clone(), value.clone()));
        } else if a.starts_with("--") {
            return Err(format!("unknown `{a}`\n{BOT_USAGE}"));
        } else {
            words.push(a.clone());
        }
    }
    Ok((flags, words))
}

/// The `task` message of a task sent from a terminal.
pub fn task_message(task: &TaskArgs, intent: &str) -> Value {
    let ask = Ask {
        intent: intent.to_string(),
        project: task.project.clone().unwrap_or_default(),
        prompt: task.prompt.clone(),
        model: task.model.clone(),
        base: task.base.clone().unwrap_or_default(),
        context: task.context.clone().unwrap_or_default(),
    };
    serde_json::to_value(bot::Heard::Task(ask)).unwrap_or(Value::Null)
}

/// The `task_say`, `task_stop` or `task_close` message of `said`, None
/// for any other.
pub fn follow_message(said: &Said) -> Option<Value> {
    let heard = match said {
        Said::Say { intent, text } => bot::Heard::TaskSay(SayAsk {
            intent: intent.clone(),
            text: text.clone(),
        }),
        Said::Stop { intent } => bot::Heard::TaskStop(StopAsk {
            intent: intent.clone(),
        }),
        Said::Close { intent } => bot::Heard::TaskClose(bot::CloseAsk {
            intent: intent.clone().unwrap_or_default(),
            finished: intent.is_none(),
        }),
        _ => return None,
    };
    serde_json::to_value(heard).ok()
}

/// A registered project as `project list` prints it: its name, the state
/// of the node's copy of its remote (and why, when that failed), its
/// remote, and the folder a task works in.
pub fn project_row(p: &bot::Project) -> String {
    let mirror = match p.mirror {
        Mirror::None => "none".to_string(),
        Mirror::Cloning => "cloning".to_string(),
        Mirror::Ready => "ready".to_string(),
        Mirror::Failed => format!("failed: {}", p.why),
    };
    format!("{}\t{mirror}\t{}\t{}", p.name, p.url, p.project)
}

// The projects a bot works on.

/// The file in the state folder that lists the projects a bot whose
/// sessions run as another user works on, each with the remote its
/// branches go to. Written by the human (`horadric node bot project
/// add`), never by a session: that user's own config would otherwise
/// choose where the node pushes with its credential.
pub const PROJECTS_FILE: &str = "bot-projects.json";

/// One project of [`PROJECTS_FILE`]: its folder in that user's work
/// folder, and its remote.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Registered {
    pub name: String,
    pub url: String,
}

/// A project's name as its folder is called: nothing that climbs, hides
/// or reads as an option.
pub fn plain_name(name: &str) -> bool {
    bot::plain_name(name)
}

/// The folder of registered project `name` in `work`, what a task names
/// as its project.
pub fn project_path(work: &str, name: &str) -> String {
    format!("{}/{name}", work.trim_end_matches('/'))
}

/// What a controller is told when the node's copy of `url` could not be
/// made. Want of access is said as what the human can do about it: the
/// node's token does not reach the repository, which GitHub also answers
/// for one that is not there.
pub fn clone_failed(url: &str, err: &str) -> String {
    let lower = err.to_ascii_lowercase();
    let denied = [
        "authentication failed",
        "could not read username",
        "could not read password",
        "terminal prompts disabled",
        "repository not found",
        "permission denied",
        "access denied",
        "403",
        "401",
    ];
    if denied.iter().any(|d| lower.contains(d)) {
        format!("The bot has no access to {url}: give its GitHub token access to this repository.")
    } else {
        format!("The bot could not copy {url}: {err}")
    }
}

/// The projects in `text`, as [`PROJECTS_FILE`] holds them. One whose
/// name or url is not as [`register`] takes it is left out.
pub fn read_registered(text: &str) -> Vec<Registered> {
    let v: Value = serde_json::from_str(text).unwrap_or(Value::Null);
    v["projects"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|p| {
            let name = p["name"].as_str()?.to_string();
            let url = p["url"].as_str()?.trim().to_string();
            (plain_name(&name) && remote_ok(&url)).then_some(Registered { name, url })
        })
        .collect()
}

/// The projects registered in state folder `dir`.
pub fn registered(dir: &Path) -> Vec<Registered> {
    fs::read_to_string(dir.join(PROJECTS_FILE))
        .map(|t| read_registered(&t))
        .unwrap_or_default()
}

/// Registers `name` with `url`, in place of what it was.
pub fn register(dir: &Path, name: &str, url: &str) -> Result<(), String> {
    if !plain_name(name) || !remote_ok(url) {
        return Err(format!("`{name}` with `{url}` cannot be registered"));
    }
    let mut all = registered(dir);
    all.retain(|r| r.name != name);
    all.push(Registered {
        name: name.to_string(),
        url: url.trim().to_string(),
    });
    all.sort_by(|a, b| a.name.cmp(&b.name));
    let list: Vec<Value> = all
        .iter()
        .map(|r| json!({"name": r.name, "url": r.url}))
        .collect();
    fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let path = dir.join(PROJECTS_FILE);
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, json!({ "projects": list }).to_string())
        .and_then(|_| fs::rename(&tmp, &path))
        .map_err(|e| format!("cannot write {}: {e}", path.display()))
}

/// The owners the human trusts, from [`bot::OWNERS_FILE`] in state
/// folder `dir`: none when it is not there or does not read.
pub fn owners(dir: &Path) -> Vec<String> {
    let text = fs::read_to_string(dir.join(bot::OWNERS_FILE)).unwrap_or_default();
    let v: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
    v["owners"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|o| o.as_str())
        .filter(|o| bot::plain_owner(o))
        .map(str::to_string)
        .collect()
}

/// Adds `owner` to those the human trusts. False when it was there.
pub fn add_owner(dir: &Path, owner: &str) -> Result<bool, String> {
    if !bot::plain_owner(owner) {
        return Err(format!("`{owner}` is not a GitHub owner's name"));
    }
    let mut all = owners(dir);
    if all.iter().any(|o| o.eq_ignore_ascii_case(owner)) {
        return Ok(false);
    }
    all.push(owner.to_string());
    fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let path = dir.join(bot::OWNERS_FILE);
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, json!({ "owners": all }).to_string())
        .and_then(|_| fs::rename(&tmp, &path))
        .map_err(|e| format!("cannot write {}: {e}", path.display()))?;
    Ok(true)
}

/// The registered project `project` is, when it is the folder of one in
/// `work`.
pub fn registered_as<'a>(
    projects: &'a [Registered],
    work: &str,
    project: &str,
) -> Option<&'a Registered> {
    let work = work.trim_end_matches('/');
    let name = project
        .trim_end_matches('/')
        .strip_prefix(work)?
        .strip_prefix('/')?;
    projects.iter().find(|r| r.name == name)
}

/// The folder in `work` that `project` names when it is a registered
/// project's name. A human types the name `project list` shows, a
/// controller sends the folder; both reach the same task.
pub fn project_named(projects: &[Registered], work: &str, project: &str) -> Option<String> {
    let name = project.trim();
    projects
        .iter()
        .any(|r| r.name == name)
        .then(|| project_path(work, name))
}

// The ledger on disk.

/// The ledger kept in state folder `dir`, empty when none was kept yet.
/// Err when the file is there and does not read.
pub fn load(dir: &Path) -> Result<Ledger, String> {
    match fs::read_to_string(dir.join(bot::FILE)) {
        Ok(text) => Ledger::read(&text),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Ledger::default()),
        Err(e) => Err(format!("{} cannot be read: {e}", bot::FILE)),
    }
}

/// Keeps the ledger: written whole beside the old one and put in its
/// place in one step, so a node that dies while writing leaves the old
/// one and never half of a new.
pub fn save(dir: &Path, ledger: &Ledger) -> io::Result<()> {
    fs::create_dir_all(dir)?;
    let path = dir.join(bot::FILE);
    let tmp = path.with_extension("json.tmp");
    let mut file = fs::File::create(&tmp)?;
    file.write_all(ledger.write().as_bytes())?;
    // On the disk before the launch it allows, not only in a cache.
    file.sync_all()?;
    drop(file);
    fs::rename(&tmp, &path)
}

/// Adds one line to the audit file.
pub fn audit(dir: &Path, line: &str) -> io::Result<()> {
    fs::create_dir_all(dir)?;
    let mut file = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join(bot::AUDIT_FILE))?;
    writeln!(file, "{line}")
}

// What may be worked in.

const NOT_OFFERED: &str = "That project is not one this node offers.";

/// Whether a task may work in `project`: a project the node serves
/// (`projects`: a folder one of its sessions works or worked in), or a
/// folder directly in one of its `roots` (the user's home and the folders
/// those projects lie in), which is what `projects` and `folders` offer a
/// controller. Any other path is refused however it is spelled, so a
/// task never makes a worktree of `/etc` or of a folder reached by `..`.
pub fn offered(project: &str, projects: &[String], roots: &[String]) -> bool {
    let clean = |p: &str| p.replace('\\', "/").trim_end_matches('/').to_string();
    let p = clean(project);
    let rooted = p.starts_with('/') || p.as_bytes().get(1) == Some(&b':');
    let plain = p
        .split('/')
        .skip(1)
        .all(|part| !matches!(part, "" | "." | ".."));
    if !rooted || !plain {
        return false;
    }
    if projects.iter().any(|known| clean(known) == p) {
        return true;
    }
    p.rfind('/').is_some_and(|i| {
        let parent = &p[..i];
        // A root of `/` would offer every folder at the top of the disk.
        !parent.is_empty() && roots.iter().any(|root| clean(root) == parent)
    })
}

/// Where a home task's folder is on disk: `out`, as the ledger named it,
/// below `home`. None for a name that is not a plain folder in the
/// home's `out`, whatever a ledger edited by hand says.
pub fn out_path(home: &str, out: &str) -> Option<PathBuf> {
    let slug = out.strip_prefix(bot::OUT)?.strip_prefix('/')?;
    let plain = !slug.is_empty()
        && !slug.starts_with('.')
        && slug
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.');
    (plain && !home.is_empty()).then(|| Path::new(home).join(bot::OUT).join(slug))
}

/// The folder of a task's worktree: beside its project, as a session's
/// own is, with the branch's slash taken out so it is one folder.
pub fn tree_folder(project: &str, branch: &str) -> String {
    worktree::folder(project, &branch.replace('/', "-"))
}

use bot::session_name;

/// What the agent is started with for a task: unattended in auto mode,
/// never bypass, on the model asked for, with the prompt as its first
/// words. Nothing for a program put in the agent's place
/// (`HORADRIC_AGENT`), which would take the flags for a script.
pub fn agent_args(prompt: &str, model: Option<&str>, flags: bool) -> Vec<String> {
    let mut args = agent_flags(model, flags);
    if flags {
        args.push(prompt.to_string());
    }
    args
}

/// [`agent_args`] without the prompt, for a session of another user's,
/// whose command line every local user can read: its prompt is typed in
/// once it is up, see [`Bot::alive`].
pub fn agent_flags(model: Option<&str>, flags: bool) -> Vec<String> {
    if !flags {
        return Vec::new();
    }
    let mut args = vec!["--permission-mode".to_string(), "auto".to_string()];
    if let Some(model) = model.map(str::trim).filter(|m| !m.is_empty()) {
        args.extend(["--model".to_string(), model.to_string()]);
    }
    args
}

/// What starts the processes of another user's session in a systemd scope
/// of the node's own user manager, so the whole of it can be killed
/// whatever user each process runs as and whatever it did to leave its
/// group ([`scope_unit`]).
pub const SYSTEMD_RUN: &str = "/usr/bin/systemd-run";

/// The scope of session `id`: its own, named for it. None for an id that
/// is not a plain unit name, which no session of this node has.
pub fn scope_unit(id: &str) -> Option<String> {
    let plain = !id.is_empty()
        && id.len() <= 200
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'));
    plain.then(|| format!("horadric-bot-{id}.scope"))
}

/// The arguments of [`SYSTEMD_RUN`] that run `program` with `args` in the
/// scope `unit`.
pub fn in_scope(unit: &str, program: &str, args: &[String]) -> Vec<String> {
    let mut line = vec![
        "--user".to_string(),
        "--scope".to_string(),
        "--quiet".to_string(),
        "--collect".to_string(),
        format!("--unit={unit}"),
        "--".to_string(),
        program.to_string(),
    ];
    line.extend(args.iter().cloned());
    line
}

/// Kills every process in the systemd scope `unit` of the node's user
/// manager, by its cgroup's `cgroup.kill`: the kernel kills each, whatever
/// its user, and none can leave a cgroup the node's user manager made.
/// When that cannot be done, what is still in it is said, to be killed by
/// hand. Nothing when the unit is gone.
pub fn kill_unit(unit: &str) {
    let shown = Command::new("systemctl")
        .args(["--user", "show", "--property=ControlGroup", "--value", unit])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output();
    let group = shown
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_default();
    // Gone already, or not a path below the cgroup root.
    if !group.starts_with('/') || group.split('/').any(|p| p == "..") {
        return;
    }
    let dir = Path::new("/sys/fs/cgroup").join(group.trim_start_matches('/'));
    if let Err(e) = fs::write(dir.join("cgroup.kill"), "1") {
        let left = fs::read_to_string(dir.join("cgroup.procs")).unwrap_or_default();
        let pids: Vec<&str> = left.split_whitespace().collect();
        if !pids.is_empty() {
            eprintln!(
                "horadric node: {unit} could not be killed whole ({e}); still in it: {}",
                pids.join(" ")
            );
        }
    }
}

/// What starts a session as another user.
pub const SUDO: &str = "/usr/bin/sudo";

/// The arguments of [`SUDO`] that start `args` in `cwd` as `run.user`,
/// through its launcher: `env` as `VAR=value` before the launcher, which
/// every local user can read on the command line, so never a secret, and
/// the variables named in `keep` taken from sudo's own environment, which
/// nobody else can read. `-n`, so a rule that does not allow it fails at
/// once rather than asking a password no one types. None for a variable
/// whose name or value would read as more than one.
pub fn as_user(
    run: &RunAs,
    cwd: &str,
    env: &[(String, String)],
    keep: &[&str],
    args: &[String],
) -> Option<Vec<String>> {
    let named = |k: &str| {
        !k.is_empty()
            && !k.starts_with(|c: char| c.is_ascii_digit())
            && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    };
    let mut line = vec!["-n".to_string()];
    if !keep.is_empty() {
        if !keep.iter().all(|k| named(k)) {
            return None;
        }
        line.push(format!("--preserve-env={}", keep.join(",")));
    }
    line.extend(["-u".to_string(), run.user.clone()]);
    for (k, v) in env {
        if !named(k) || v.contains(['\n', '\0']) {
            return None;
        }
        line.push(format!("{k}={v}"));
    }
    line.extend([run.launcher.clone(), cwd.to_string()]);
    line.extend(args.iter().cloned());
    Some(line)
}

/// Whether the node may push to `url` with its own credential: a remote
/// on another machine, by https or ssh. A project's config is written by
/// the user its sessions run as, so a url that runs a program (`ext::`),
/// reads a local path or carries an option is refused.
pub fn remote_ok(url: &str) -> bool {
    let url = url.trim();
    if url.is_empty() || url.starts_with('-') || url.chars().any(char::is_whitespace) {
        return false;
    }
    if let Some((scheme, rest)) = url.split_once("://") {
        return matches!(scheme, "https" | "ssh") && !rest.is_empty() && !rest.starts_with('/');
    }
    // scp's form, user@host:path, which git reads as ssh.
    match url.split_once(':') {
        Some((host, path)) => {
            !host.is_empty() && !host.contains('/') && !path.is_empty() && !path.starts_with('/')
        }
        None => false,
    }
}

/// The node's copy of the remote of `project`, in `mirrors`: named for
/// its folder, and for its whole path so two of the same name never meet.
pub fn mirror_of(mirrors: &str, project: &str) -> PathBuf {
    let name: String = Path::new(project)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .collect();
    let hash = horadric_core::lore::hash(project.as_bytes()) & 0xffff_ffff;
    Path::new(mirrors).join(format!("{name}-{hash:08x}.git"))
}

/// The human's next words as they are typed into a session, before the
/// Enter that sends them. Several lines go as one paste, since a bare
/// line break would send the first line alone. An escape in the text is
/// dropped: it could end the paste early and type what follows as keys.
pub fn typed(text: &str) -> Vec<u8> {
    let text: String = text
        .replace("\r\n", "\n")
        .chars()
        .filter(|c| *c != '\u{1b}')
        .collect();
    let text = text.trim_end_matches('\n');
    if !text.contains('\n') {
        return text.as_bytes().to_vec();
    }
    format!("\u{1b}[200~{}\u{1b}[201~", text.replace('\n', "\r")).into_bytes()
}

/// The Enter after [`typed`], sent apart and a moment later so the agent
/// has taken the text in and does not read both as one paste.
const ENTER: &[u8] = b"\r";

/// What answers an unanswered question no, see [`bot::Effect::Decline`].
const ESC: &[u8] = b"\x1b";
/// Long enough for the prompt to close before the words that follow it.
const DECLINE_AFTER: Duration = Duration::from_secs(2);
const ENTER_AFTER: Duration = Duration::from_millis(300);

/// How long after a session first draws (or speaks, if sooner) its first
/// words are typed. Keys typed before its input box is up are kept for it.
const FIRST_AFTER: Duration = Duration::from_secs(3);

// What the hooks say.

/// What a hook event of a task's session means to the bot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Heard {
    Waiting,
    Working,
    /// Its turn ended.
    Stopped,
    RateLimited,
    Failed(String),
    Ended,
}

/// What `event` means to the bot, for a session whose phase was `before`
/// and is `after` now that the registry took the event in. None for what
/// changes nothing: a subagent's hooks, a tool call, a status line.
pub fn heard(event: &HookEvent, before: Option<&Phase>, after: &Phase) -> Option<Heard> {
    if event.is_subagent() {
        return None;
    }
    let waits = |p: &Phase| matches!(p, Phase::Waiting(_));
    match event.hook_event_name.as_str() {
        "Stop" => Some(Heard::Stopped),
        "StopFailure" => {
            let (kind, said) = event.failure();
            if kind == RATE_LIMIT {
                Some(Heard::RateLimited)
            } else {
                Some(Heard::Failed(said.map_or(kind, str::to_string)))
            }
        }
        // Words typed into the session itself open a turn. So does a tool
        // call: one after its Stop means the turn did not end, whatever
        // that Stop said, and it takes a place again or is stopped.
        "UserPromptSubmit" | "PreToolUse" => Some(Heard::Working),
        _ => match after {
            Phase::Ended if before != Some(&Phase::Ended) => Some(Heard::Ended),
            // An error is a StopFailure's, told above.
            Phase::Waiting(WaitReason::Error(_)) => None,
            Phase::Waiting(_) if !before.is_some_and(waits) => Some(Heard::Waiting),
            Phase::Working if before.is_some_and(waits) => Some(Heard::Working),
            _ => None,
        },
    }
}

// Processes with a limit.

/// How long git may take over what is on this disk.
const LOCAL: Duration = Duration::from_secs(20);
/// Making a worktree checks a whole tree out.
const TREE: Duration = Duration::from_secs(120);
/// What asks the remote. A push of a turn's commits is small; a remote
/// that does not answer in this time is not waited for.
const REMOTE: Duration = Duration::from_secs(120);

/// How a process ended that was run with a limit.
#[derive(Debug)]
pub struct Ran {
    /// It ended by itself and said it went well.
    pub ok: bool,
    /// It was stopped at its limit.
    pub stopped: bool,
    /// Its exit code, None when a signal ended it or it was stopped.
    pub code: Option<i32>,
    pub out: String,
    pub err: String,
    /// What it printed, as it printed it: a bundle is no text.
    pub bytes: Vec<u8>,
}

/// Runs `cmd` to its end or to `limit`, where it is killed. Its outputs
/// are read on threads of their own, so a full pipe never stops it.
pub fn run(cmd: Command, limit: Duration) -> io::Result<Ran> {
    run_most(cmd, limit, usize::MAX)
}

/// [`run`], keeping at most `most` bytes of each output: the rest is
/// read and dropped, so a program that prints without end neither stops
/// nor fills the node's memory.
pub fn run_most(mut cmd: Command, limit: Duration, most: usize) -> io::Result<Ran> {
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    // A group of its own, so that what it started (the ssh under a git
    // push) is stopped with it.
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    let mut child = cmd.spawn()?;
    let out = drain(child.stdout.take(), most);
    let err = drain(child.stderr.take(), most);
    let until = Instant::now() + limit;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) if Instant::now() < until => thread::sleep(Duration::from_millis(20)),
            _ => break None,
        }
    };
    if status.is_none() {
        #[cfg(target_os = "linux")]
        unsafe {
            libc::kill(-(child.id() as libc::pid_t), libc::SIGKILL);
        }
        let _ = child.kill();
        let _ = child.wait();
    }
    // Something it started may hold a pipe open long after it: what was
    // read by then is all that is waited for.
    let read = |rx: Receiver<Vec<u8>>| rx.recv_timeout(Duration::from_secs(2)).unwrap_or_default();
    let bytes = read(out);
    Ok(Ran {
        ok: status.is_some_and(|s| s.success()),
        stopped: status.is_none(),
        code: status.and_then(|s| s.code()),
        out: String::from_utf8_lossy(&bytes).into_owned(),
        err: String::from_utf8_lossy(&read(err)).into_owned(),
        bytes,
    })
}

fn drain(pipe: Option<impl Read + Send + 'static>, most: usize) -> Receiver<Vec<u8>> {
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let mut bytes = Vec::new();
        if let Some(mut pipe) = pipe {
            if most == usize::MAX {
                let _ = pipe.read_to_end(&mut bytes);
            } else {
                let mut chunk = [0u8; 8192];
                while let Ok(n) = pipe.read(&mut chunk) {
                    if n == 0 {
                        break;
                    }
                    let room = most.saturating_sub(bytes.len());
                    bytes.extend_from_slice(&chunk[..n.min(room)]);
                }
            }
        }
        let _ = tx.send(bytes);
    });
    rx
}

/// Runs git in `dir` for `limit` at most. It never asks: a question about
/// a login or an unknown host would wait for ever on a node, where no one
/// sits. Answers what it printed, or why it failed in a line.
fn git(dir: &Path, args: &[&str], limit: Duration) -> Result<String, String> {
    let mut cmd = Command::new("git");
    horadric_hooks::no_window(&mut cmd);
    cmd.args(args)
        .current_dir(dir)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_SSH_COMMAND", ssh_unasked());
    let verb = args.first().copied().unwrap_or_default();
    let ran = run(cmd, limit).map_err(|e| format!("git could not be run: {e}"))?;
    if ran.stopped {
        return Err(format!(
            "git {verb} was stopped after {} seconds",
            limit.as_secs()
        ));
    }
    if !ran.ok {
        return Err(brief(&ran.err).unwrap_or_else(|| format!("git {verb} failed")));
    }
    Ok(ran.out)
}

/// Runs git in `dir`, a folder of the user the sessions run as, as that
/// user (`horadric_core::apart`), for `limit` at most.
fn bots_git(dir: &Path, args: &[&str], limit: Duration) -> Result<Ran, String> {
    let mut cmd = horadric_core::apart::git(dir);
    cmd.args(args);
    let verb = args.first().copied().unwrap_or_default();
    let ran = run(cmd, limit).map_err(|e| format!("git could not be run: {e}"))?;
    if ran.stopped {
        return Err(format!(
            "git {verb} was stopped after {} seconds",
            limit.as_secs()
        ));
    }
    if !ran.ok {
        return Err(brief(&ran.err).unwrap_or_else(|| format!("git {verb} failed")));
    }
    Ok(ran)
}

/// Whether `listed`, what `git bundle list-heads` printed, holds `refname`
/// and nothing else: a bundle the other user made must not bring the
/// node's copy any ref but the task's own.
pub fn one_head(listed: &str, refname: &str) -> bool {
    let mut lines = listed.lines().map(str::trim).filter(|l| !l.is_empty());
    let first = lines.next().and_then(|l| l.split_once(' '));
    matches!(first, Some((sha, name)) if name == refname
        && sha.len() >= 40 && sha.chars().all(|c| c.is_ascii_hexdigit()))
        && lines.next().is_none()
}

/// The ssh git reaches a remote with, told not to ask. What the node's
/// environment chose is kept.
fn ssh_unasked() -> String {
    let own = std::env::var("GIT_SSH_COMMAND")
        .ok()
        .filter(|v| !v.trim().is_empty());
    format!("{} -o BatchMode=yes", own.as_deref().unwrap_or("ssh"))
}

/// What git said went wrong, short enough for a task's reply: its last
/// line with words, where git puts the reason.
fn brief(err: &str) -> Option<String> {
    let line = err.lines().map(str::trim).rfind(|l| !l.is_empty())?;
    Some(line.chars().take(300).collect())
}

/// The names of the branches `project` has, here and as it last saw its
/// remotes, which a new task's branch must not meet. Empty when git does
/// not say: a name that is taken after all fails the launch, not the
/// node.
fn heads(project: &Path) -> Vec<String> {
    git(
        project,
        &[
            "for-each-ref",
            "--format=%(refname)",
            "refs/heads",
            "refs/remotes",
        ],
        LOCAL,
    )
    .map(|out| out.lines().map(str::to_string).collect())
    .unwrap_or_default()
}

/// The ref a task's branch starts from, among `refs`: the remote's
/// default branch as this clone knows it (`origin_head`), else the usual
/// names, the remote's before the local ones, since the branch is read
/// against the remote. None when there is none of them, and the checkout's
/// own head must do.
pub fn base_ref(origin_head: Option<&str>, refs: &[String]) -> Option<String> {
    let has = |name: &str| refs.iter().any(|r| r == name);
    origin_head
        .map(str::trim)
        .filter(|h| has(h))
        .or_else(|| {
            [
                "refs/remotes/origin/main",
                "refs/remotes/origin/master",
                "refs/heads/main",
                "refs/heads/master",
            ]
            .into_iter()
            .find(|name| has(name))
        })
        .map(str::to_string)
}

/// The commit a new branch of `project` starts at: the default branch's
/// head, see [`base_ref`]. `head` is the ref that names that branch: the
/// remote's HEAD in a checkout, the repository's own in a bare copy.
fn base(project: &Path, head: &str) -> Result<String, String> {
    let origin_head = git(project, &["symbolic-ref", "-q", head], LOCAL).ok();
    let from = base_ref(origin_head.as_deref(), &heads(project)).unwrap_or_else(|| "HEAD".into());
    git(
        project,
        &["rev-parse", "--verify", "-q", &format!("{from}^{{commit}}")],
        LOCAL,
    )
    .map(|sha| sha.trim().to_string())
    .map_err(|_| "The project has no commit to start a branch from.".to_string())
}

/// The commit `refname` is at, the head of the remote's branch `name`
/// a task starts from.
fn head_at(repo: &Path, refname: &str, name: &str) -> Result<String, String> {
    git(
        repo,
        &[
            "rev-parse",
            "--verify",
            "-q",
            &format!("{refname}^{{commit}}"),
        ],
        LOCAL,
    )
    .map(|sha| sha.trim().to_string())
    .map_err(|_| format!("The branch `{name}` is not on the remote."))
}

/// What a repo task's launch is told besides where: its prompt as the
/// ledger made it, and what that was made of, for a launch that must
/// make it again.
struct Brief<'a> {
    prompt: &'a str,
    human: &'a str,
    /// The remote's branch it starts from, empty for the default.
    base: &'a str,
    context: &'a str,
    /// See [`Start::unattended`].
    unattended: bool,
}

/// The key under `branch.<name>.` in the project's git config where the
/// commit a task's branch began at is kept, to tell at each turn's end
/// whether the branch moved. With the branch, so it outlives the node
/// and goes when the branch does.
const BASE_KEY: &str = "horadricbotbase";

/// The commit `branch` is at when that is not where it began, None when
/// its session made no commits.
fn moved(project: &Path, branch: &str) -> Option<String> {
    let name = format!("refs/heads/{branch}");
    let head = git(
        project,
        &["rev-parse", "--verify", "-q", &format!("{name}^{{commit}}")],
        LOCAL,
    )
    .ok()?
    .trim()
    .to_string();
    let began = git(
        project,
        &["config", "--get", &format!("branch.{branch}.{BASE_KEY}")],
        LOCAL,
    );
    let moved = match began {
        Ok(began) => began.trim() != head,
        // Where it began was not kept: it moved if it holds a commit no
        // other branch has, here or on the remote.
        Err(_) => git(
            project,
            &[
                "rev-list",
                "--count",
                &name,
                "--not",
                &format!("--exclude={branch}"),
                "--branches",
                &format!("--exclude=origin/{branch}"),
                "--remotes",
            ],
            LOCAL,
        )
        .is_ok_and(|n| n.trim() != "0"),
    };
    moved.then_some(head)
}

/// The most entries looked at when a home task's folder is listed, so a
/// task that wrote a tree of thousands does not hold the bot up.
const LISTED_MOST: usize = 5000;

/// The files in `folder` and below, by their path below it with forward
/// slashes. Links are not followed: what they point at is not in the
/// folder.
pub fn listing(folder: &Path) -> Vec<File> {
    if let Some(listed) = horadric_core::apart::list(folder) {
        let mut files: Vec<File> = listed
            .into_iter()
            .map(|(name, size)| File { name, size })
            .collect();
        files.sort_by(|a, b| a.name.cmp(&b.name));
        return files;
    }
    let mut files = Vec::new();
    let mut dirs = vec![(folder.to_path_buf(), String::new())];
    let mut seen = 0;
    while let Some((dir, prefix)) = dirs.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            seen += 1;
            if seen > LISTED_MOST {
                return files;
            }
            let name = format!("{prefix}{}", entry.file_name().to_string_lossy());
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_dir() {
                dirs.push((entry.path(), format!("{name}/")));
            } else if kind.is_file() {
                let size = entry.metadata().map_or(0, |m| m.len());
                files.push(File { name, size });
            }
        }
    }
    files.sort_by(|a, b| a.name.cmp(&b.name));
    files
}

/// The names of the folders in `out`, which a new home task's must not
/// meet.
fn folders(out: &Path) -> Vec<String> {
    if let Some(names) = horadric_core::apart::names(out) {
        return names;
    }
    let Ok(entries) = fs::read_dir(out) else {
        return Vec::new();
    };
    entries
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect()
}

// The machine the bot runs on.

/// A session to start for a task.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Start {
    /// What it is called, and what its id is made from.
    pub name: String,
    pub cwd: PathBuf,
    /// A repo task's worktree, kept with the session as a session's own.
    pub tree: Option<Worktree>,
    pub args: Vec<String>,
    /// No human sent the task: the host then sets [`UNATTENDED_ENV`] for
    /// the session. Never for a task a controller sent.
    pub unattended: bool,
}

/// Set to `1` in the session of a task no human sent ([`bot::unattended`]:
/// a schedule's, a sensor's, a task's), so its policy refuses with a note
/// what would otherwise wait on the human.
pub const UNATTENDED_ENV: &str = "HORADRIC_BOT_UNATTENDED";

/// The systemd unit `text` with the port the node was installed under
/// (`HORADRIC_PORT`), so the service listens where its hooks were told
/// to post and its commands look for it. Unchanged with no port chosen.
pub fn unit_with_port(text: &str, port: Option<&str>) -> String {
    match port.map(str::trim).filter(|p| p.parse::<u16>().is_ok()) {
        Some(port) => text.replacen(
            "[Service]
",
            &format!(
                "[Service]
Environment=HORADRIC_PORT={port}
"
            ),
            1,
        ),
        None => text.to_string(),
    }
}

/// What the machine knows of a session, for its last reply.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Told {
    pub cwd: String,
    /// The agent's own id of the conversation.
    pub conversation: Option<String>,
    /// What its last Stop hook carried.
    pub last_turn: Option<String>,
}

/// What a task may be started in, see [`offered`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Offers {
    pub projects: Vec<String>,
    pub roots: Vec<String>,
}

/// What the bot needs of the node it runs on. Sessions started through
/// it get what the node gives every session, so their hooks report as
/// any session's do.
pub trait Host: Send + Sync + 'static {
    /// Starts a session. Answers its id.
    fn start(&self, start: Start) -> Result<String, String>;
    /// Types into a session, as a viewer's `input` does. False when it
    /// has no console here.
    fn type_in(&self, session: &str, bytes: &[u8]) -> bool;
    /// Ends a session, as a controller's `stop` does.
    fn end(&self, session: &str);
    /// The sessions with a console now.
    fn live(&self) -> Vec<String>;
    fn offers(&self) -> Offers;
    fn session(&self, id: &str) -> Option<Told>;
    /// Whether the program sessions run takes the agent's flags.
    fn flags(&self) -> bool;
    /// Pushes word of a task to the human's phones, where this machine
    /// holds a key and their subscriptions. Never waits on the push.
    fn push(&self, _word: &Word) {}
}

/// A session's last reply, whole: from its transcript, and failing that
/// what its Stop hook said.
pub fn last_reply(told: &Told) -> Option<String> {
    told.conversation
        .as_deref()
        .and_then(|id| horadric_hooks::transcript::last_reply(&told.cwd, id))
        .or_else(|| told.last_turn.clone())
        .filter(|reply| !reply.trim().is_empty())
}

/// The command that runs sensor `path` of a bot with home `home` as the
/// node's own user, when no other runs its sessions: a link that leads
/// out of the sensors' folder is refused, and the node's variables are
/// not handed on, as none is to a session of another user.
fn own_sensor(home: &str, path: &str) -> Result<Command, String> {
    let dir = fs::canonicalize(bot_sensor::folder(home))
        .map_err(|e| format!("the sensors' folder cannot be read: {e}"))?;
    let real = fs::canonicalize(path).map_err(|e| format!("{path} cannot be run: {e}"))?;
    if !real.starts_with(&dir) || real == dir {
        return Err(format!("{path} leads out of {}", dir.display()));
    }
    let mut cmd = Command::new(&real);
    cmd.current_dir(home).env_clear();
    for key in ["HOME", "PATH", "USER", "LOGNAME", "LANG", "TZ"] {
        if let Ok(v) = std::env::var(key) {
            cmd.env(key, v);
        }
    }
    Ok(cmd)
}

/// Word to the human about a task, with what its push shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Word {
    pub kind: bot::Note,
    pub intent: String,
    /// Empty for a task that never had a session.
    pub session: String,
    /// The line the ledger said it in, for the log.
    pub text: String,
    /// The task's title, see `bot::title`.
    pub title: String,
    /// The task's project, empty for a home task.
    pub project: String,
    /// Its session's last reply, or why it failed.
    pub reply: String,
}

/// Word to the human about a task: it waits, it is done, it failed. The
/// one place such word leaves the bot: logged, and pushed to the human's
/// phones by the node's own push (`node_push`, through [`Host::push`]).
pub fn notify(host: &dyn Host, word: &Word) {
    eprintln!(
        "horadric node: bot: {} ({:?}, task {}, session {})",
        word.text, word.kind, word.intent, word.session
    );
    host.push(word);
}

// The bot.

/// The bot of one node. Cheap to copy: every copy is the same bot.
#[derive(Clone)]
pub struct Bot(Arc<Inner>);

struct Inner {
    host: Box<dyn Host>,
    /// The state folder, where the ledger and the audit are.
    dir: PathBuf,
    switch: Switch,
    ledger: Mutex<Ledger>,
    /// Why the ledger on disk did not read. No task is taken then: a
    /// ledger begun anew would forget every intent it answered.
    broken: Option<String>,
    work: Mutex<Sender<Work>>,
    /// The first words of sessions started without them, typed in once
    /// each is up, see [`Bot::drawn`].
    first: Mutex<HashMap<String, String>>,
    /// The sessions that said anything since the node started.
    heard: Mutex<HashSet<String>>,
    /// The sessions up since the node started: drawn on their terminal
    /// or heard.
    up: Mutex<HashSet<String>>,
    /// The folders in the home's `out`, as last listed off the serving
    /// thread, which a new home task's must not meet.
    outs: Mutex<Vec<String>>,
    /// The registered projects as last read, so `tasks`, sent often,
    /// does not read the disk.
    projects: Mutex<Vec<Registered>>,
    /// Where each registered project's copy of its remote is, by name.
    mirrors: Mutex<HashMap<String, (Mirror, String)>>,
    /// Held while the node's copies of remotes are fetched, made or
    /// pushed from: a fetch of every head would otherwise put the
    /// remote's branch back between a task's branch brought in and
    /// pushed.
    remote: Mutex<()>,
    /// Held while a session's request for a project is weighed, so two
    /// at once cannot both pass the day's limit.
    asking: Mutex<()>,
    /// The schedules, as kept in `bot_clock::FILE`. Locked before the
    /// ledger where both are, never after.
    clock: Mutex<Schedules>,
    /// Why the schedules on disk did not read. None is changed or fired
    /// then: a new file would lose the human's.
    clock_broken: Option<String>,
    /// The zones read so far, by name.
    zones: Mutex<HashMap<String, Zone>>,
    /// The sensors, as kept in `bot_sensor::FILE`. Locked before the
    /// ledger where both are, never after.
    sensors: Mutex<Sensors>,
    /// Why the sensors on disk did not read. None is changed or run then.
    sensors_broken: Option<String>,
    /// The sensors running now, by id.
    sensing: Mutex<HashSet<String>>,
}

/// What waits for the bot's own thread, done in the order it came.
enum Work {
    /// A ledger a step made, to be written, and only then the effects it
    /// allows, in order. No ledger when the step changed none.
    Commit(Option<Ledger>, Vec<Effect>),
    Fed(Event),
    /// A session's turn ended.
    Turn(String),
    /// A hook said its session ended: the node ends it, whatever is left
    /// of it, and only then is its task told.
    End(String),
    /// A session is up: its first words go in.
    First(String, String),
    /// The home's `out` is listed again.
    Outs,
}

/// How often the bot looks for a turn past its limit and a finished
/// task's session kept past [`Switch::idle`]: its worker's wait for work,
/// so no timer of its own.
const CLOCK_EVERY: Duration = Duration::from_secs(60);

/// A first copy of a whole remote.
const CLONE: Duration = Duration::from_secs(600);

/// How long a session's request for a project waits on its first copy
/// before it answers that the copy is still being made.
const FIRST_COPY: Duration = Duration::from_secs(if cfg!(test) { 20 } else { 45 });

/// Fails a launch whose thread ends without saying how it went, by a
/// panic or a return nobody wrote, so no task is left starting.
struct Unheard {
    bot: Bot,
    intent: String,
    armed: bool,
}

impl Unheard {
    fn heard(mut self) {
        self.armed = false;
    }
}

impl Drop for Unheard {
    fn drop(&mut self) {
        if self.armed {
            self.bot.feed(Event::LaunchFailed {
                intent: std::mem::take(&mut self.intent),
                why: "its launch stopped before it said how it went".into(),
            });
        }
    }
}

/// Whether `branch` is among `heads`, as git lists them, whatever the
/// case: the remote's other clones may sit on a disk that does not tell
/// it apart.
fn among(branch: &str, heads: &[String]) -> bool {
    heads.iter().any(|h| {
        let h = h.trim();
        let name = ["refs/heads/", "refs/remotes/origin/"]
            .iter()
            .find_map(|p| h.strip_prefix(p))
            .unwrap_or(h);
        name.eq_ignore_ascii_case(branch)
    })
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

impl Bot {
    /// Reads the ledger in state folder `dir` and tells it the node
    /// started, with the sessions that live and the bot's `home`. Its
    /// sessions run as the node's own user.
    #[cfg(test)]
    pub fn start(host: Box<dyn Host>, dir: PathBuf, home: String) -> Bot {
        let switch = Switch {
            home,
            run_as: None,
            limit: bot::WORK_LIMIT,
            ask: bot::ASK_LIMIT,
            idle: bot::IDLE_LIMIT,
            tz: bot_clock::UTC.to_string(),
        };
        Bot::start_with(host, dir, switch)
    }

    /// [`Bot::start`], set as `switch` says.
    pub fn start_with(host: Box<dyn Host>, dir: PathBuf, switch: Switch) -> Bot {
        let (ledger, broken) = match load(&dir) {
            Ok(ledger) => (ledger, None),
            Err(why) => (Ledger::default(), Some(why)),
        };
        let (clock, clock_broken) = match load_schedules(&dir) {
            Ok(s) => (s, None),
            Err(why) => {
                eprintln!(
                    "horadric node: bot: {why}. No schedule fires or changes until it reads."
                );
                (Schedules::default(), Some(why))
            }
        };
        let (sensors, sensors_broken) = match load_sensors(&dir) {
            Ok(s) => (s, None),
            Err(why) => {
                eprintln!("horadric node: bot: {why}. No sensor runs or changes until it reads.");
                (Sensors::default(), Some(why))
            }
        };
        let (tx, rx) = mpsc::channel();
        let bot = Bot(Arc::new(Inner {
            host,
            dir,
            switch,
            ledger: Mutex::new(ledger),
            broken,
            work: Mutex::new(tx),
            first: Mutex::default(),
            heard: Mutex::default(),
            up: Mutex::default(),
            outs: Mutex::default(),
            projects: Mutex::default(),
            mirrors: Mutex::default(),
            remote: Mutex::default(),
            asking: Mutex::default(),
            clock: Mutex::new(clock),
            clock_broken,
            zones: Mutex::default(),
            sensors: Mutex::new(sensors),
            sensors_broken,
            sensing: Mutex::default(),
        }));
        bot.projects_read();
        {
            let bot = bot.clone();
            thread::spawn(move || bot.work(rx));
        }
        match &bot.0.broken {
            Some(why) => eprintln!("horadric node: bot: {why}. No task is taken until it reads."),
            None => bot.feed(Event::Boot {
                live: bot.0.host.live(),
                home: bot.0.switch.home.clone(),
            }),
        }
        bot.later(Work::Outs);
        bot
    }

    pub fn home(&self) -> &str {
        &self.0.switch.home
    }

    /// The `tasks` message.
    pub fn tasks(&self) -> Tasks {
        let mut tasks = lock(&self.0.ledger).tasks();
        let Some(run) = &self.0.switch.run_as else {
            return tasks;
        };
        let projects = lock(&self.0.projects);
        let mirrors = lock(&self.0.mirrors);
        tasks.projects = projects
            .iter()
            .map(|r| {
                let (mirror, why) = mirrors.get(&r.name).cloned().unwrap_or_default();
                bot::Project {
                    name: r.name.clone(),
                    url: r.url.clone(),
                    project: project_path(&run.work, &r.name),
                    mirror,
                    why,
                }
            })
            .collect();
        for e in tasks.list.iter_mut().filter(|e| e.kind == Kind::Branch) {
            if let Some(r) = registered_as(&projects, &run.work, &e.project) {
                e.branch_url = bot::branch_url(&r.url, &e.branch);
            }
        }
        tasks
    }

    /// Reads the registered projects again, and finds out for each one
    /// not seen before whether its copy of the remote is there.
    fn projects_read(&self) -> Vec<Registered> {
        let Some(run) = &self.0.switch.run_as else {
            return Vec::new();
        };
        let all = registered(&self.0.dir);
        let mut mirrors = lock(&self.0.mirrors);
        for r in &all {
            mirrors.entry(r.name.clone()).or_insert_with(|| {
                let there = mirror_of(&run.mirrors, &project_path(&run.work, &r.name))
                    .join("HEAD")
                    .is_file();
                (
                    if there { Mirror::Ready } else { Mirror::None },
                    String::new(),
                )
            });
        }
        *lock(&self.0.projects) = all.clone();
        all
    }

    fn set_mirror(&self, name: &str, mirror: Mirror, why: String) {
        lock(&self.0.mirrors).insert(name.to_string(), (mirror, why));
    }

    /// A controller's `bot_project`: written down at once, or refused,
    /// and the node's copy of its remote made by the job it answers,
    /// which says `bot_projected` or why the copy failed.
    pub fn register_project(&self, ask: &ProjectAsk, by: &str) -> Result<Job, String> {
        self.whole()?;
        let run = self.0.switch.run_as.clone().ok_or(
            "This bot works in the folders its node offers, so it takes no project to register.",
        )?;
        let (name, url) = (ask.name.trim().to_string(), ask.url.trim().to_string());
        let had: Vec<(String, String)> = self
            .projects_read()
            .into_iter()
            .map(|r| (r.name, r.url))
            .collect();
        let url = if bot::registering(&had, &name, &url)? {
            register(&self.0.dir, &name, &url)?;
            let line = bot::project_line(by, &name, &url, now());
            if let Err(e) = audit(&self.0.dir, &line) {
                eprintln!("horadric node: bot: the audit could not be written: {e}");
            }
            self.projects_read();
            url
        } else {
            // The remote as it was registered: it is the one pushed to.
            had.into_iter()
                .find(|(n, _)| *n == name)
                .map_or(url, |(_, u)| u)
        };
        let project = project_path(&run.work, &name);
        let bot = self.clone();
        Ok(Box::new(move || {
            bot.set_mirror(&name, Mirror::Cloning, String::new());
            match bot.mirror(&run, &project, &url) {
                Ok(_) => {
                    bot.set_mirror(&name, Mirror::Ready, String::new());
                    let projected = bot::Projected {
                        name,
                        url,
                        project,
                        ok: true,
                    };
                    bot::Told::BotProjected(projected).message()
                }
                Err(e) => {
                    let why = clone_failed(&url, &e);
                    bot.set_mirror(&name, Mirror::Failed, why.clone());
                    bot::project_refused(&name, &why)
                }
            }
        }))
    }

    /// A request from session `session`, as `horadric bot request` sent
    /// it to the hook port with that session's token: a project to
    /// register or a task to queue (`bot::Request`). Answers
    /// `{"ok", "text"}`, the text one the session can quote. Called on a
    /// thread of its own: a project's check and first copy take time.
    pub fn request(&self, session: &str, body: &Value) -> Value {
        let answer = match serde_json::from_value::<bot::Request>(body.clone()) {
            Ok(bot::Request::Project { repo, name }) => self.request_project(session, &repo, &name),
            Ok(bot::Request::Task { project, prompt }) => {
                self.request_task(session, &project, &prompt)
            }
            Ok(bot::Request::Schedule {
                name,
                when,
                project,
                prompt,
            }) => {
                let ask = ScheduleAsk {
                    name,
                    when,
                    project,
                    prompt,
                    ..ScheduleAsk::default()
                };
                self.request_schedule(session, ask)
            }
            Ok(bot::Request::ScheduleOff { id }) => self.request_schedule_off(session, &id),
            Ok(bot::Request::Sensor(ask)) => self.request_sensor(session, ask),
            Ok(bot::Request::SensorOff { id }) => self.request_sensor_off(session, &id),
            Err(_) => {
                let why = "That is no request: ask for a project, a task, a schedule or a sensor."
                    .to_string();
                self.audit_request(session, "request refused", "", &why);
                Err(why)
            }
        };
        match answer {
            Ok(text) => json!({"ok": true, "text": text}),
            Err(text) => json!({"ok": false, "text": text}),
        }
    }

    /// Who a request of `session` is by, for the audit, also when it is
    /// refused for being no task's.
    fn by_of(&self, session: &str) -> String {
        bot::asker(&lock(&self.0.ledger), session).unwrap_or_else(|_| format!("session:{session}"))
    }

    fn audit_request(&self, session: &str, outcome: &str, about: &str, why: &str) {
        let line = bot::request_line(now(), &self.by_of(session), session, outcome, about, why);
        if let Err(e) = audit(&self.0.dir, &line) {
            eprintln!("horadric node: bot: the audit could not be written: {e}");
        }
    }

    /// A session's request for a project, see [`bot::plan_project`]. A
    /// new one is checked with `git ls-remote` on the node's own
    /// credential first, so the repositories its token reaches are the
    /// real bound, then registered as `bot_project` registers one, and
    /// its first copy waited on for a while.
    fn request_project(&self, session: &str, repo: &str, name: &str) -> Result<String, String> {
        let _one = lock(&self.0.asking);
        let asked = self.weigh_project(session, repo, name);
        match &asked {
            Ok((about, _)) => self.audit_request(session, "requested project", about, ""),
            Err(why) => self.audit_request(session, "request refused", repo.trim(), why),
        }
        asked.map(|(_, text)| text)
    }

    /// [`Bot::request_project`] without its audit: what it is about and
    /// the answer, or why it is refused.
    fn weigh_project(
        &self,
        session: &str,
        repo: &str,
        name: &str,
    ) -> Result<(String, String), String> {
        self.whole()?;
        let by = bot::asker(&lock(&self.0.ledger), session)?;
        let run =
            self.0.switch.run_as.clone().ok_or(
                "This bot works in the folders its node offers, so it registers no projects.",
            )?;
        let had: Vec<(String, String)> = self
            .projects_read()
            .into_iter()
            .map(|r| (r.name, r.url))
            .collect();
        let plan = {
            let l = lock(&self.0.ledger);
            bot::plan_project(&l, &had, &owners(&self.0.dir), repo, name, now())?
        };
        let (name, url, new) = match plan {
            bot::Plan::Known { name, url } => (name, url, false),
            bot::Plan::New { name, url } => {
                git(&self.0.dir, &["ls-remote", "--heads", &url], REMOTE)
                    .map_err(|e| clone_failed(&url, &e))?;
                self.turn(|l| {
                    (
                        bot::count_request(l, bot::Took::Project, now()),
                        (),
                        Vec::new(),
                    )
                })?;
                (name, url, true)
            }
        };
        let (mirror, why) = lock(&self.0.mirrors)
            .get(&name)
            .cloned()
            .unwrap_or_default();
        let (mirror, why) = if new || matches!(mirror, Mirror::None | Mirror::Failed) {
            // A copy that is missing or failed is made again, as a
            // controller's `bot_project` for the same project makes it.
            let job = self.register_project(
                &ProjectAsk {
                    name: name.clone(),
                    url: url.clone(),
                },
                &by,
            )?;
            let (tx, rx) = mpsc::channel();
            thread::spawn(move || {
                let _ = tx.send(job());
            });
            let _ = rx.recv_timeout(FIRST_COPY);
            lock(&self.0.mirrors)
                .get(&name)
                .cloned()
                .unwrap_or_default()
        } else {
            (mirror, why)
        };
        let state = match mirror {
            Mirror::Ready => "ready".to_string(),
            Mirror::Cloning => "still being copied".to_string(),
            Mirror::None => "not made yet".to_string(),
            Mirror::Failed => format!("failed: {why}"),
        };
        let project = project_path(&run.work, &name);
        let text = if new {
            format!(
                "Registered {name} ({url}). Its copy is {state}. Tasks name it as {name}, its \
                 folder is {project}."
            )
        } else {
            format!(
                "{name} ({url}) is registered already. Its copy is {state}. Tasks name it as \
                 {name}, its folder is {project}."
            )
        };
        if new {
            let title = format!("The bot added the project {name}");
            self.tell(&by, session, title, &project, &text);
        }
        Ok((format!("{name} {url}"), text))
    }

    /// A session's request for a follow on task, see
    /// [`bot::request_task`]: in a registered project, by its name or its
    /// folder, or in none.
    fn request_task(&self, session: &str, project: &str, prompt: &str) -> Result<String, String> {
        let refused = |why: String| -> Result<String, String> {
            self.audit_request(session, "request refused", "task", &why);
            Err(why)
        };
        if let Err(why) = self.whole() {
            return refused(why);
        }
        let path = match self.requested_project(project) {
            Ok(path) => path,
            Err(why) => return refused(why),
        };
        let taken = if path.is_empty() {
            lock(&self.0.outs).clone()
        } else {
            Vec::new()
        };
        let tasked =
            self.turn(|l| bot::request_task(l, session, &path, prompt, &taken, now()))??;
        let (title, state, by) = {
            let l = lock(&self.0.ledger);
            let t = l.task(&tasked.intent);
            (
                t.map(|t| bot::title(&t.prompt)).unwrap_or_default(),
                t.map_or("queued", |t| t.state.word()),
                t.map(|t| t.by.clone()).unwrap_or_default(),
            )
        };
        let text = format!(
            "Queued \"{title}\" as task {}, {state}. The human sees it with the others.",
            tasked.intent
        );
        let word = Word {
            kind: bot::Note::Done,
            intent: tasked.intent.clone(),
            session: String::new(),
            text: format!("{by} queued a task"),
            title: format!("The bot queued: {title}"),
            project: path,
            reply: text.clone(),
        };
        notify(&*self.0.host, &word);
        Ok(text)
    }

    /// The folder of the registered project a session names, by its name
    /// or its folder, empty for none.
    fn requested_project(&self, project: &str) -> Result<String, String> {
        let project = project.trim();
        if project.is_empty() {
            return Ok(String::new());
        }
        let regs = self.projects_read();
        let found = self.0.switch.run_as.as_ref().and_then(|run| {
            project_named(&regs, &run.work, project).or_else(|| {
                registered_as(&regs, &run.work, project).map(|r| project_path(&run.work, &r.name))
            })
        });
        found.ok_or_else(|| {
            format!(
                "`{project}` is not a registered project. Register it first with `horadric bot \
                 request project <owner/name>`, or give no project to work in the home."
            )
        })
    }

    /// A session's request for a schedule, see [`bot_clock::bot_put`]:
    /// on the node's zone, held to the bot's limits, and told to the
    /// human.
    fn request_schedule(&self, session: &str, ask: ScheduleAsk) -> Result<String, String> {
        let asked = self.weigh_schedule(session, ask);
        if let Err(why) = &asked {
            self.audit_request(session, "request refused", "schedule", why);
        }
        asked
    }

    fn weigh_schedule(&self, session: &str, mut ask: ScheduleAsk) -> Result<String, String> {
        self.whole()?;
        let by = bot::asker(&lock(&self.0.ledger), session)?;
        ask.project = self.requested_project(&ask.project)?;
        if ask.project.is_empty() && self.home().trim().is_empty() {
            return Err(Refused::NoHome.why());
        }
        let tz = self.0.switch.tz.clone();
        let zone = self.zone(&tz)?;
        let now = now();
        let id = self.clock(|c| bot_clock::bot_put(c, &ask, &tz, &zone, &by, now))?;
        let s = lock(&self.0.clock)
            .get(&id)
            .cloned()
            .ok_or("the schedule went")?;
        self.audit_line(&bot_clock::line(now, &by, "schedule set", &id, &s.name, ""));
        let when = s.when.text();
        let first = bot_clock::shown(&zone, s.next);
        let text = format!(
            "Scheduled \"{}\" as {id}, {when}, first at {first} ({tz}). The human was told; \
             say so in your reply too.",
            s.name
        );
        let title = format!("The bot scheduled: {}, {when}", s.name);
        self.tell(&by, session, title, &s.project, &text);
        Ok(text)
    }

    /// A session's request to turn schedule `id` off: any one, its own or
    /// the human's, never removed, and told to the human.
    fn request_schedule_off(&self, session: &str, id: &str) -> Result<String, String> {
        let asked = (|| -> Result<String, String> {
            self.whole()?;
            let by = bot::asker(&lock(&self.0.ledger), session)?;
            let s = lock(&self.0.clock)
                .get(id)
                .cloned()
                .ok_or("The bot has no such schedule.")?;
            let zone = self.zone_or_utc(&s.tz);
            let now = now();
            self.clock(|c| bot_clock::set_on(c, id, false, &zone, now).map(|c| (c, ())))?;
            self.audit_line(&bot_clock::line(
                now,
                &by,
                "schedule off",
                &s.id,
                &s.name,
                "",
            ));
            let text = format!(
                "Turned off \"{}\" ({}). The human can turn it on again; say so in your reply.",
                s.name, s.id
            );
            let title = format!("The bot turned off: {}", s.name);
            self.tell(&by, session, title, &s.project, &text);
            Ok(text)
        })();
        if let Err(why) = &asked {
            self.audit_request(session, "request refused", id.trim(), why);
        }
        asked
    }

    // The clock.

    /// The schedules, for `tasks`.
    pub fn schedules(&self) -> Vec<Schedule> {
        lock(&self.0.clock).list.clone()
    }

    /// The time zone `tz`, read once.
    fn zone(&self, tz: &str) -> Result<Zone, String> {
        if let Some(z) = lock(&self.0.zones).get(tz) {
            return Ok(z.clone());
        }
        let z = load_zone(tz)?;
        lock(&self.0.zones).insert(tz.to_string(), z.clone());
        Ok(z)
    }

    /// The zone of a schedule kept already, UTC when it no longer reads
    /// (its file went with a system update): a fire an hour off beats a
    /// schedule that never fires again.
    fn zone_or_utc(&self, tz: &str) -> Zone {
        self.zone(tz).unwrap_or_else(|why| {
            eprintln!("horadric node: bot: {why}; UTC instead");
            Zone::utc()
        })
    }

    fn audit_line(&self, line: &str) {
        if let Err(e) = audit(&self.0.dir, line) {
            eprintln!("horadric node: bot: the audit could not be written: {e}");
        }
    }

    /// One change of the schedules: `f` decides, and what it decided is
    /// on the disk before it is told.
    fn clock<T>(
        &self,
        f: impl FnOnce(Schedules) -> Result<(Schedules, T), String>,
    ) -> Result<T, String> {
        if let Some(why) = &self.0.clock_broken {
            return Err(format!("The bot's schedules cannot change: {why}"));
        }
        let mut held = lock(&self.0.clock);
        let (next, answer) = f(held.clone())?;
        if next != *held {
            save_schedules(&self.0.dir, &next)
                .map_err(|e| format!("the bot's schedules could not be written: {e}"))?;
            *held = next;
        }
        Ok(answer)
    }

    /// A schedule's project as the ledger knows it: a registered
    /// project's folder for its name, checked as a `task`'s is. Empty is
    /// the home, which a bot without one cannot run in.
    fn schedule_project(&self, project: &str) -> Result<String, String> {
        let project = project.trim();
        if project.is_empty() {
            if self.home().trim().is_empty() {
                return Err(Refused::NoHome.why());
            }
            return Ok(String::new());
        }
        let ask = self.named(&Ask {
            project: project.to_string(),
            ..Ask::default()
        });
        self.project(&ask.project)?;
        Ok(ask.project)
    }

    /// A controller's `bot_schedule`.
    pub fn schedule(&self, ask: &ScheduleAsk, by: &str) -> Result<(), String> {
        self.whole()?;
        let tz = match ask.tz.as_deref().map(str::trim) {
            Some(tz) if !tz.is_empty() => tz.to_string(),
            _ => self.0.switch.tz.clone(),
        };
        let zone = self.zone(&tz)?;
        let ask = ScheduleAsk {
            project: self.schedule_project(&ask.project)?,
            ..ask.clone()
        };
        let now = now();
        let id = self.clock(|c| bot_clock::put(c, &ask, &tz, &zone, by, now))?;
        self.audit_line(&bot_clock::line(
            now,
            by,
            "schedule set",
            &id,
            ask.name.trim(),
            "",
        ));
        Ok(())
    }

    /// A controller's `bot_schedule_remove`.
    pub fn schedule_remove(&self, id: &str, by: &str) -> Result<(), String> {
        self.whole()?;
        let name = lock(&self.0.clock)
            .get(id)
            .map(|s| s.name.clone())
            .unwrap_or_default();
        self.clock(|c| bot_clock::remove(c, id).map(|c| (c, ())))?;
        self.audit_line(&bot_clock::line(
            now(),
            by,
            "schedule removed",
            id.trim(),
            &name,
            "",
        ));
        Ok(())
    }

    /// A controller's `bot_schedule_run`: one run now, its time kept.
    pub fn schedule_run(&self, id: &str, by: &str) -> Result<(), String> {
        self.whole()?;
        let now = now();
        let (s, intent) = {
            let c = lock(&self.0.clock);
            let l = lock(&self.0.ledger);
            let intent = bot_clock::run_now(&c, &l, id, now)?;
            (
                c.get(id).cloned().ok_or("The bot has no such schedule.")?,
                intent,
            )
        };
        self.fire(&s, &intent)?;
        let zone = self.zone_or_utc(&s.tz);
        self.clock(|c| Ok((bot_clock::ran(c, &s.id, &intent, &zone, now, false), ())))?;
        self.audit_line(&bot_clock::line(
            now,
            by,
            "schedule run",
            &s.id,
            &s.name,
            "",
        ));
        Ok(())
    }

    /// Takes a run of `s` as a task, by `schedule:<id>`.
    fn fire(&self, s: &Schedule, intent: &str) -> Result<(), String> {
        let ask = s.ask(intent);
        let taken = if ask.project.is_empty() {
            lock(&self.0.outs).clone()
        } else {
            self.project(&ask.project)?;
            Vec::new()
        };
        self.turn(|l| bot::take_scheduled(l, &ask, &s.runs_by(), &taken, now()))?
            .map(|_| ())
            .map_err(Refused::why)
    }

    /// The clock's tick: every schedule whose time came fires, or lets
    /// the fire go with a line in the audit saying why.
    fn tick_clock(&self) {
        if self.0.clock_broken.is_some() || self.0.broken.is_some() {
            return;
        }
        let now = now();
        let dues = {
            let c = lock(&self.0.clock);
            let l = lock(&self.0.ledger);
            bot_clock::due(&c, &l, now)
        };
        for due in dues {
            let (id, fired) = match due {
                bot_clock::Due::Fire { id, intent } => {
                    let Some(s) = lock(&self.0.clock).get(&id).cloned() else {
                        continue;
                    };
                    let fired = self.fire(&s, &intent).map(|()| intent);
                    (id, fired)
                }
                bot_clock::Due::Skip { id, why } => (id, Err(why)),
            };
            let Some(s) = lock(&self.0.clock).get(&id).cloned() else {
                continue;
            };
            let zone = self.zone_or_utc(&s.tz);
            let kept = match &fired {
                Ok(intent) => {
                    self.clock(|c| Ok((bot_clock::ran(c, &id, intent, &zone, now, true), ())))
                }
                Err(_) => self.clock(|c| Ok((bot_clock::skipped(c, &id, &zone, now), ()))),
            };
            if let Err(why) = kept {
                eprintln!("horadric node: bot: {why}");
            }
            if let Err(why) = fired {
                let line =
                    bot_clock::line(now, &s.runs_by(), "schedule skipped", &id, &s.name, &why);
                self.audit_line(&line);
            }
        }
    }

    // The sensors.

    /// The sensors, as `tasks` lists them.
    pub fn sensors(&self) -> Vec<Value> {
        lock(&self.0.sensors).shown()
    }

    /// One change of the sensors: `f` decides, and what it decided is on
    /// the disk before it is told.
    fn sensed<T>(
        &self,
        f: impl FnOnce(Sensors) -> Result<(Sensors, T), String>,
    ) -> Result<T, String> {
        if let Some(why) = &self.0.sensors_broken {
            return Err(format!("The bot's sensors cannot change: {why}"));
        }
        let mut held = lock(&self.0.sensors);
        let (next, answer) = f(held.clone())?;
        if next != *held {
            save_sensors(&self.0.dir, &next)
                .map_err(|e| format!("the bot's sensors could not be written: {e}"))?;
            *held = next;
        }
        Ok(answer)
    }

    fn sensor(&self, id: &str) -> Result<Sensor, String> {
        lock(&self.0.sensors)
            .get(id)
            .cloned()
            .ok_or_else(|| "The bot has no such sensor.".to_string())
    }

    /// A session's request for a sensor, see [`bot_sensor::add`]: held to
    /// the bot's limits, and told to the human, since a sensor is code
    /// that runs again and again.
    fn request_sensor(&self, session: &str, ask: SensorAsk) -> Result<String, String> {
        let asked = self.weigh_sensor(session, ask);
        if let Err(why) = &asked {
            self.audit_request(session, "request refused", "sensor", why);
        }
        asked
    }

    fn weigh_sensor(&self, session: &str, mut ask: SensorAsk) -> Result<String, String> {
        self.whole()?;
        let by = bot::asker(&lock(&self.0.ledger), session)?;
        ask.project = self.requested_project(&ask.project)?;
        if ask.project.is_empty() && self.home().trim().is_empty() {
            return Err(Refused::NoHome.why());
        }
        let now = now();
        let home = self.home().to_string();
        let added = self.sensed(|s| bot_sensor::add(s, &ask, &home, &by, now))?;
        let s = self.sensor(&added.id)?;
        let outcome = "sensor set";
        self.audit_line(&bot_sensor::line(now, &by, outcome, &s.id, &s.name, ""));
        let verb = if added.replaced { "changed" } else { "added" };
        let text = format!(
            "The sensor \"{}\" is {verb} as {}: {} runs every {} minutes as the bot, and when it \
             exits 1 a task starts with what it printed, at most once in {} minutes. The \
             human was told; say so in your reply too.",
            s.name, s.id, s.path, s.every, s.cooldown
        );
        let title = format!("The bot {verb} a sensor: {}, every {} min", s.name, s.every);
        self.tell(&by, session, title, &s.project, &text);
        Ok(text)
    }

    /// A session's request to switch sensor `id` off: any one, its own or
    /// the human's, never removed, and told to the human.
    fn request_sensor_off(&self, session: &str, id: &str) -> Result<String, String> {
        let asked = (|| -> Result<String, String> {
            self.whole()?;
            let by = bot::asker(&lock(&self.0.ledger), session)?;
            let s = self.sensor(id)?;
            let now = now();
            self.sensed(|c| bot_sensor::set_on(c, id, false).map(|c| (c, ())))?;
            self.audit_line(&bot_sensor::line(
                now,
                &by,
                "sensor off",
                &s.id,
                &s.name,
                "",
            ));
            let text = format!(
                "Switched off the sensor \"{}\" ({}). The human can switch it on again; say so \
                 in your reply.",
                s.name, s.id
            );
            let title = format!("The bot switched off a sensor: {}", s.name);
            self.tell(&by, session, title, &s.project, &text);
            Ok(text)
        })();
        if let Err(why) = &asked {
            self.audit_request(session, "request refused", id.trim(), why);
        }
        asked
    }

    /// A controller's `bot_sensor`.
    pub fn sensor_on(&self, id: &str, on: bool, by: &str) -> Result<(), String> {
        self.whole()?;
        let s = self.sensor(id)?;
        self.sensed(|c| bot_sensor::set_on(c, id, on).map(|c| (c, ())))?;
        let outcome = if on { "sensor on" } else { "sensor off" };
        self.audit_line(&bot_sensor::line(now(), by, outcome, &s.id, &s.name, ""));
        Ok(())
    }

    /// A controller's `bot_sensor_remove`. Only a controller removes one.
    pub fn sensor_remove(&self, id: &str, by: &str) -> Result<(), String> {
        self.whole()?;
        let s = self.sensor(id)?;
        self.sensed(|c| bot_sensor::remove(c, id).map(|c| (c, ())))?;
        self.audit_line(&bot_sensor::line(
            now(),
            by,
            "sensor removed",
            &s.id,
            &s.name,
            "",
        ));
        Ok(())
    }

    /// A controller's `bot_sensor_run`: one run now, on a thread of its
    /// own. What it said, and a task it started, the `tasks` that follow
    /// show.
    pub fn sensor_run(&self, id: &str, by: &str) -> Result<(), String> {
        self.whole()?;
        if let Some(why) = &self.0.sensors_broken {
            return Err(format!("The bot's sensors cannot run: {why}"));
        }
        let s = {
            let mut running = lock(&self.0.sensing);
            bot_sensor::run_now(&lock(&self.0.sensors), id, &running)?;
            let s = self.sensor(id)?;
            running.insert(s.id.clone());
            s
        };
        self.audit_line(&bot_sensor::line(
            now(),
            by,
            "sensor run",
            &s.id,
            &s.name,
            "",
        ));
        self.sense_apart(s.id);
        Ok(())
    }

    /// The clock's tick for the sensors: those due run, as many as
    /// [`bot_sensor::RUNNING_MOST`] leaves room for, each on a thread of
    /// its own, so a slow check never holds up the bot.
    fn tick_sensors(&self) {
        if self.0.sensors_broken.is_some() || self.0.broken.is_some() {
            return;
        }
        let now = now();
        let mut running = lock(&self.0.sensing);
        let room = bot_sensor::RUNNING_MOST.saturating_sub(running.len());
        let due = bot_sensor::due(&lock(&self.0.sensors), now, &running);
        for id in due.into_iter().take(room) {
            running.insert(id.clone());
            self.sense_apart(id);
        }
    }

    /// Runs sensor `id`, marked running already, on a thread of its own,
    /// and marks it no longer running when it is done, however it went.
    fn sense_apart(&self, id: String) {
        struct Done(Bot, String);
        impl Drop for Done {
            fn drop(&mut self) {
                lock(&self.0 .0.sensing).remove(&self.1);
            }
        }
        let bot = self.clone();
        thread::spawn(move || {
            let done = Done(bot, id);
            done.0.sense(&done.1);
        });
    }

    /// Runs sensor `id` once and does what it said: nothing, a task, or
    /// an error that may switch it off. Each but a fine run is audited.
    fn sense(&self, id: &str) {
        let Ok(s) = self.sensor(id) else {
            return;
        };
        let said = self.run_sensor(&s);
        let now = now();
        let by = s.runs_by();
        let off = self.sensed(|c| Ok(bot_sensor::heard(c, id, &said, now)));
        let off = match off {
            Ok(off) => off,
            Err(why) => {
                eprintln!("horadric node: bot: {why}");
                return;
            }
        };
        match said {
            bot_sensor::Said::Ok => {}
            bot_sensor::Said::Error(why) => {
                self.audit_line(&bot_sensor::line(
                    now,
                    &by,
                    "sensor error",
                    id,
                    &s.name,
                    &why,
                ));
                if off {
                    let line = bot_sensor::line(now, &by, "sensor switched off", id, &s.name, &why);
                    self.audit_line(&line);
                    let text = format!(
                        "The sensor \"{}\" ({}) failed {} times in a row and was switched off. \
                         The last time {why}.",
                        s.name,
                        s.path,
                        bot_sensor::ERRORS_OFF
                    );
                    let word = Word {
                        kind: bot::Note::Failed,
                        intent: by.clone(),
                        session: String::new(),
                        text: format!("{by}: switched off after {} errors", bot_sensor::ERRORS_OFF),
                        title: format!("A sensor was switched off: {}", s.name),
                        project: s.project.clone(),
                        reply: text,
                    };
                    notify(&*self.0.host, &word);
                }
            }
            bot_sensor::Said::Look(out) => {
                let fired = self.fire_sensor(id, &out, now);
                let (outcome, why) = match &fired {
                    Ok(intent) => ("sensor fired", format!("task {intent}")),
                    Err(why) => ("sensor skipped", why.clone()),
                };
                self.audit_line(&bot_sensor::line(now, &by, outcome, id, &s.name, &why));
            }
        }
    }

    /// Starts the task of sensor `id`, which said look with `out`, unless
    /// one of its tasks is at work or it cools down. Its intent, or why
    /// not.
    fn fire_sensor(&self, id: &str, out: &str, now: u64) -> Result<String, String> {
        let (s, intent) = {
            let c = lock(&self.0.sensors);
            let l = lock(&self.0.ledger);
            let s = c.get(id).cloned().ok_or("it was removed")?;
            let intent = bot_sensor::look(&s, &l, now)?;
            (s, intent)
        };
        let ask = bot_sensor::ask(&s, &intent, out);
        let taken = if ask.project.is_empty() {
            lock(&self.0.outs).clone()
        } else {
            self.project(&ask.project)?;
            Vec::new()
        };
        self.turn(|l| bot::take(l, &ask, &s.runs_by(), &taken, now))?
            .map_err(Refused::why)?;
        self.sensed(|c| Ok((bot_sensor::fired(c, id, &intent, now), ())))?;
        Ok(intent)
    }

    /// Runs sensor `s` as the user the sessions run as, through its
    /// wrapper in a scope of its own, or else as the node, from the bot's
    /// home with none of the node's own variables. The scope is killed
    /// whole after, so nothing it left running outlives the run.
    fn run_sensor(&self, s: &Sensor) -> bot_sensor::Said {
        let home = self.home().to_string();
        let path = match bot_sensor::sensor_path(&home, &s.path) {
            Ok(p) => p,
            Err(why) => return bot_sensor::Said::Error(why),
        };
        let limit = Duration::from_secs(bot_sensor::RUN_LIMIT);
        let (cmd, unit) = match &self.0.switch.run_as {
            Some(run) => {
                let nanos = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map_or(0, |d| d.as_nanos());
                let unit = format!("horadric-sensor-{}-{nanos:x}.scope", s.id);
                let args = [
                    "-n".to_string(),
                    "-u".into(),
                    run.user.clone(),
                    run.sensor_as.clone(),
                    path,
                ];
                let mut cmd = Command::new(SYSTEMD_RUN);
                cmd.args(in_scope(&unit, SUDO, &args)).current_dir("/");
                (cmd, Some(unit))
            }
            None => match own_sensor(&home, &path) {
                Ok(cmd) => (cmd, None),
                Err(why) => return bot_sensor::Said::Error(why),
            },
        };
        let ran = run_most(cmd, limit, bot_sensor::OUT_MOST);
        if let Some(unit) = &unit {
            kill_unit(unit);
        }
        match ran {
            Ok(r) => bot_sensor::said(r.code, r.stopped, &r.bytes, &r.err),
            Err(e) => bot_sensor::Said::Error(format!("it could not be started: {e}")),
        }
    }

    /// Tells the human what a session did by itself: a project it added.
    fn tell(&self, by: &str, session: &str, title: String, project: &str, text: &str) {
        let word = Word {
            kind: bot::Note::Done,
            intent: by.strip_prefix("bot:").unwrap_or(by).to_string(),
            session: session.to_string(),
            text: format!("{by}: {title}"),
            title,
            project: project.to_string(),
            reply: text.to_string(),
        };
        notify(&*self.0.host, &word);
    }

    /// Whether `session` is a task's, so its hooks are the bot's to hear.
    pub fn about(&self, session: &str) -> bool {
        lock(&self.0.ledger).of_session(session).is_some()
    }

    /// A controller's `task`, answered from the ledger at once: it is
    /// called on the thread that serves every viewer. What takes time (git
    /// looking at the project's branches, the disk taking the ledger) is
    /// done on the bot's own thread and the launch's.
    pub fn task(&self, ask: &Ask, by: &str) -> Result<Tasked, String> {
        self.whole()?;
        let ask = &self.named(ask);
        // A resend is answered from the ledger alone: its project may be
        // gone by now and its answer is owed all the same.
        let intent = ask.intent.trim();
        let known = {
            let l = lock(&self.0.ledger);
            l.task(intent).is_some() || l.gone.iter().any(|g| g.tasked.intent == intent)
        };
        let project = ask.project.trim();
        let taken = if known {
            Vec::new()
        } else if project.is_empty() {
            // Listed on the bot's thread: through the other user's wrapper
            // that is a process, and this thread serves every viewer.
            lock(&self.0.outs).clone()
        } else {
            // A branch the project has already is met at the launch.
            self.project(project)?;
            Vec::new()
        };
        self.turn(|l| bot::take(l, ask, by, &taken, now()))?
            .map_err(Refused::why)
    }

    /// `ask` with a registered project's name put as its folder, which
    /// is what the ledger, the mirrors and the PC know it by.
    fn named(&self, ask: &Ask) -> Ask {
        let mut ask = ask.clone();
        if let Some(run) = &self.0.switch.run_as {
            if let Some(path) = project_named(&registered(&self.0.dir), &run.work, &ask.project) {
                ask.project = path;
            }
        }
        ask
    }

    /// A controller's `task_say`.
    pub fn say(&self, ask: &SayAsk, by: &str) -> Result<Tasked, String> {
        self.whole()?;
        self.turn(|l| bot::say(l, ask, by, now()))?
            .map_err(Refused::why)
    }

    /// A controller's `task_stop`.
    pub fn stop(&self, ask: &StopAsk, by: &str) -> Result<Tasked, String> {
        self.whole()?;
        self.turn(|l| bot::halt(l, ask, by, now()))?
            .map_err(Refused::why)
    }

    /// A controller's `task_close`.
    pub fn close(&self, ask: &bot::CloseAsk, by: &str) -> Result<(), String> {
        self.whole()?;
        self.turn(|l| bot::close(l, ask, by, now()))?
            .map(|_| ())
            .map_err(Refused::why)
    }

    /// A controller's `bot_hold`.
    pub fn hold(&self, on: bool, by: &str) -> Result<(), String> {
        self.whole()?;
        let event = Event::Hold {
            on,
            by: by.to_string(),
        };
        self.turn(|l| {
            let (l, effects) = bot::step(l, &event, now());
            (l, (), effects)
        })
    }

    /// What a hook of a task's session said, see [`heard`].
    pub fn hear(&self, session: &str, heard: Heard) {
        let session = session.to_string();
        self.later(match heard {
            Heard::Stopped => Work::Turn(session),
            Heard::Waiting => Work::Fed(Event::Waiting { session }),
            Heard::Working => Work::Fed(Event::Working { session }),
            Heard::RateLimited => Work::Fed(Event::RateLimited { session }),
            Heard::Failed(why) => Work::Fed(Event::Failed { session, why }),
            // The session's own hook cannot free its place while what it
            // ran goes on: the node ends it first.
            Heard::Ended => Work::End(session),
        });
    }

    /// Any hook of session `id`, a task's or not yet known as one: it is
    /// up. Its task is told so once ([`Event::Heard`]), and words it was
    /// started without are typed in.
    pub fn alive(&self, id: &str) {
        if lock(&self.0.heard).insert(id.to_string()) {
            self.later(Work::Fed(Event::Heard {
                session: id.to_string(),
            }));
        }
        self.drawn(id);
    }

    /// Session `id` drew on its terminal: words it was started without
    /// are typed in. Claude Code posts no hook until it is told something
    /// (never `SessionStart` to an http hook), so waiting on one would wait
    /// for ever. Its task is not told it started: only a hook says that,
    /// and a session stuck on a screen nobody answers still fails after
    /// [`bot::START_LIMIT`].
    pub fn drawn(&self, id: &str) {
        lock(&self.0.up).insert(id.to_string());
        if let Some(text) = lock(&self.0.first).remove(id) {
            self.later(Work::First(id.to_string(), text));
        }
    }

    /// Keeps `text` to type into session `id` once it is up, or types it
    /// now when it is up already.
    fn first_words(&self, id: &str, text: String) {
        lock(&self.0.first).insert(id.to_string(), text);
        if lock(&self.0.up).contains(id) {
            self.drawn(id);
        }
    }

    /// The launch of `intent` answered `session`. A session heard of
    /// before its task knew it is said to have been.
    fn started(&self, intent: String, session: String) {
        let heard = lock(&self.0.heard).contains(&session);
        self.feed(Event::Started {
            intent,
            session: session.clone(),
        });
        if heard {
            self.feed(Event::Heard { session });
        }
    }

    /// Types `text` into `session` as its human's words, and fails its
    /// task when it is not there to hear.
    fn type_words(&self, session: String, text: &str) {
        let host = &self.0.host;
        let said = host.type_in(&session, &typed(text)) && {
            thread::sleep(ENTER_AFTER);
            host.type_in(&session, ENTER)
        };
        if !said {
            let why = "its session is not running here, so it did not hear".to_string();
            self.feed(Event::Failed { session, why });
        }
    }

    /// A session is gone: its program ended, or with `asked` a
    /// controller's `stop` ended it.
    pub fn gone(&self, session: &str, asked: bool) {
        self.later(Work::Fed(Event::Ended {
            session: session.to_string(),
            asked,
        }));
    }

    fn whole(&self) -> Result<(), String> {
        match &self.0.broken {
            Some(why) => Err(format!("The bot takes no task: {why}")),
            None => Ok(()),
        }
    }

    fn later(&self, work: Work) {
        let _ = lock(&self.0.work).send(work);
    }

    /// One step of the ledger: `f` decides, and the bot's thread writes
    /// what it decided to disk and only then carries its effects out, so
    /// nothing ever happens that the disk does not know of. The answer
    /// comes from the ledger as decided, without waiting on the disk.
    fn turn<T>(&self, f: impl FnOnce(Ledger) -> (Ledger, T, Vec<Effect>)) -> Result<T, String> {
        let mut held = lock(&self.0.ledger);
        let (next, answer, effects) = f(held.clone());
        let changed = next != *held;
        if changed {
            *held = next.clone();
        }
        // Handed on with the ledger still held, so ledgers are written,
        // and their effects done, in the order they were decided.
        if changed || !effects.is_empty() {
            self.later(Work::Commit(changed.then_some(next), effects));
        }
        Ok(answer)
    }

    /// Writes a step's ledger, then carries out its effects. When it
    /// cannot be written, what it would have started is failed instead,
    /// and only a stop goes ahead.
    fn commit(&self, ledger: Option<Ledger>, effects: Vec<Effect>) {
        let written = match &ledger {
            Some(l) => save(&self.0.dir, l),
            None => Ok(()),
        };
        let Err(e) = written else {
            for effect in effects {
                self.carry(effect);
            }
            return;
        };
        let why = format!("the bot's ledger could not be written: {e}");
        eprintln!("horadric node: bot: {why}");
        for effect in effects {
            match effect {
                Effect::Launch { intent, .. } => self.feed(Event::LaunchFailed {
                    intent,
                    why: why.clone(),
                }),
                Effect::Push { intent, .. } => self.feed(Event::PushFailed {
                    intent,
                    why: why.clone(),
                }),
                Effect::Say { session, .. } => self.feed(Event::Failed {
                    session,
                    why: why.clone(),
                }),
                stop @ Effect::Stop { .. } => self.carry(stop),
                _ => {}
            }
        }
    }

    fn feed(&self, event: Event) {
        let stepped = self.turn(|l| {
            let (l, effects) = bot::step(l, &event, now());
            (l, (), effects)
        });
        if let Err(why) = stepped {
            eprintln!("horadric node: bot: {why}");
        }
    }

    /// The bot's own thread: what the hooks said and what the ledger
    /// asked for, one after another, off the threads that serve.
    /// Now and then, however busy, it looks whether a turn ran past its
    /// limit: the one thing that moves on time rather than on a hook,
    /// since a session that never stops says nothing.
    fn work(self, rx: Receiver<Work>) {
        let mut looked = Instant::now();
        loop {
            match rx.recv_timeout(CLOCK_EVERY) {
                Ok(Work::Fed(event)) => self.feed(event),
                Ok(Work::Turn(session)) => self.turn_ended(&session),
                Ok(Work::End(session)) => {
                    self.0.host.end(&session);
                    self.feed(Event::Ended {
                        session,
                        asked: false,
                    });
                }
                Ok(Work::First(session, text)) => {
                    let bot = self.clone();
                    thread::spawn(move || {
                        // Its first output comes as the program starts, a
                        // moment before its input box takes keys.
                        thread::sleep(FIRST_AFTER);
                        bot.type_words(session, &text);
                    });
                }
                Ok(Work::Outs) => {
                    let outs = folders(&Path::new(self.home()).join(bot::OUT));
                    *lock(&self.0.outs) = outs;
                }
                Ok(Work::Commit(ledger, effects)) => self.commit(ledger, effects),
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => return,
            }
            if looked.elapsed() >= CLOCK_EVERY && self.0.broken.is_none() {
                looked = Instant::now();
                self.feed(Event::Clock {
                    limit: self.0.switch.limit,
                    idle: self.0.switch.idle,
                    ask: self.0.switch.ask,
                });
                self.tick_clock();
                self.tick_sensors();
            }
        }
    }

    fn carry(&self, effect: Effect) {
        match effect {
            Effect::Audit(line) => {
                if let Err(e) = audit(&self.0.dir, &line) {
                    eprintln!("horadric node: bot: the audit could not be written: {e}");
                }
            }
            Effect::Notify {
                kind,
                intent,
                session,
                text,
            } => {
                let task = lock(&self.0.ledger).task(&intent).cloned();
                let (title, project, reply) = task
                    .map(|t| (bot::title(&t.prompt), t.project, t.reply))
                    .unwrap_or_default();
                let word = Word {
                    kind,
                    intent,
                    session,
                    text,
                    title,
                    project,
                    reply,
                };
                notify(&*self.0.host, &word);
            }
            Effect::Launch {
                intent,
                kind,
                dir,
                branch,
                out,
                prompt,
                human,
                model,
                base,
                context,
                unattended,
            } => {
                // A worktree and a fetch take their time, and the next
                // hook must not wait on them.
                let bot = self.clone();
                thread::spawn(move || {
                    let unheard = Unheard {
                        bot: bot.clone(),
                        intent: intent.clone(),
                        armed: true,
                    };
                    let model = model.as_deref();
                    let started = match kind {
                        Kind::Branch => {
                            let brief = Brief {
                                prompt: &prompt,
                                human: &human,
                                base: &base,
                                context: &context,
                                unattended,
                            };
                            bot.launch_repo(&intent, &dir, &branch, &brief, model)
                        }
                        _ => bot.launch_at_home(&dir, &out, &prompt, model, unattended),
                    };
                    unheard.heard();
                    match started {
                        Ok(session) => bot.started(intent, session),
                        Err(why) => bot.feed(Event::LaunchFailed { intent, why }),
                    }
                });
            }
            Effect::Push {
                intent,
                project,
                branch,
                head,
            } => {
                let bot = self.clone();
                thread::spawn(move || {
                    bot.feed(match bot.push(&project, &branch) {
                        Ok(remote) => Event::Pushed { intent, remote },
                        Err(_) if bot.moved_on(&project, &branch, &head) => {
                            Event::Behind { intent }
                        }
                        Err(why) => Event::PushFailed { intent, why },
                    });
                });
            }
            Effect::Say {
                intent,
                session,
                text,
            } => {
                // The fetch asks the remote, and the next hook must not
                // wait on it.
                let bot = self.clone();
                thread::spawn(move || {
                    bot.refresh(&intent);
                    bot.type_words(session, &text);
                });
            }
            Effect::Decline {
                intent: _,
                session,
                text,
            } => {
                let bot = self.clone();
                thread::spawn(move || {
                    // Esc is the no of a permission prompt and a question
                    // card alike. Words typed while one is up would be
                    // read as its keys, where Enter is the yes.
                    bot.0.host.type_in(&session, ESC);
                    thread::sleep(DECLINE_AFTER);
                    bot.type_words(session, &text);
                });
            }
            Effect::Stop { intent: _, session } => {
                self.0.host.end(&session);
                self.feed(Event::Ended {
                    session,
                    asked: false,
                });
            }
        }
    }

    /// The folder of `project` if a task may work there: one the node
    /// offers ([`offered`]) that is a git repository.
    fn project(&self, project: &str) -> Result<PathBuf, String> {
        // Another user's projects are the ones the human registered, by
        // their folder in that user's work folder; whether it holds a
        // repository yet is the launch's to see, through that user.
        if let Some(run) = &self.0.switch.run_as {
            let projects = registered(&self.0.dir);
            registered_as(&projects, &run.work, project).ok_or_else(|| {
                format!(
                    "That project is not one this bot works on. Its human registers it with \
                     `horadric node bot project add <name> <url>`, and it is then {}/<name>.",
                    run.work.trim_end_matches('/')
                )
            })?;
            return Ok(PathBuf::from(project));
        }
        let offers = self.0.host.offers();
        if !offered(project, &offers.projects, &offers.roots) {
            return Err(NOT_OFFERED.to_string());
        }
        let dir = PathBuf::from(project);
        if !dir.join(".git").exists() {
            return Err(
                "That project is not a git repository, so a task has no branch to work on \
                 there."
                    .to_string(),
            );
        }
        Ok(dir)
    }

    /// A repo task's launch, as the node's own user or another, see
    /// [`Switch::run_as`].
    fn launch_repo(
        &self,
        intent: &str,
        project: &str,
        branch: &str,
        brief: &Brief,
        model: Option<&str>,
    ) -> Result<String, String> {
        if !bot::ours(branch) {
            return Err(format!("`{branch}` is not a branch the bot makes."));
        }
        if !brief.base.is_empty() && bot::plain_branch(brief.base).as_deref() != Some(brief.base) {
            return Err(format!("`{}` is not a plain branch name.", brief.base));
        }
        match self.0.switch.run_as.clone() {
            Some(run) => self.launch_as(&run, intent, project, branch, brief, model),
            None => self.launch_in_tree(intent, project, branch, brief, model),
        }
    }

    /// `branch`, or when `heads` has it already a free name the ledger is
    /// told of ([`Event::Renamed`]), so the task works on that one.
    fn free_branch(&self, intent: &str, branch: &str, human: &str, heads: &[String]) -> String {
        if !among(branch, heads) {
            return branch.to_string();
        }
        let other = bot::branch(human, &lock(&self.0.ledger), heads);
        self.feed(Event::Renamed {
            intent: intent.to_string(),
            branch: other,
        });
        lock(&self.0.ledger)
            .task(intent)
            .map_or_else(|| branch.to_string(), |t| t.branch.clone())
    }

    /// A repo task's launch as the node's own user: a worktree of
    /// `project` on the new `branch`, from the default branch's head, and
    /// a session in it.
    fn launch_in_tree(
        &self,
        intent: &str,
        project: &str,
        branch: &str,
        brief: &Brief,
        model: Option<&str>,
    ) -> Result<String, String> {
        let dir = self.project(project)?;
        // So the branch starts where the remote is now. A project with no
        // remote, or one out of reach, starts from what this clone has.
        let _ = git(&dir, &["fetch", "--quiet", "origin"], REMOTE);
        let base = if brief.base.is_empty() {
            base(&dir, "refs/remotes/origin/HEAD")?
        } else {
            head_at(
                &dir,
                &format!("refs/remotes/origin/{}", brief.base),
                brief.base,
            )?
        };
        let free = self.free_branch(intent, branch, brief.human, &heads(&dir));
        let prompt = if free == branch {
            brief.prompt.to_string()
        } else {
            bot::repo_prompt(brief.human, &free, brief.base, brief.context)
        };
        let branch = free.as_str();
        let args = agent_args(&prompt, model, self.0.host.flags());
        let path = tree_folder(project, branch);
        if Path::new(&path).exists() {
            return Err(format!("{path} is there already."));
        }
        git(
            &dir,
            &["worktree", "add", "--quiet", "-b", branch, &path, &base],
            TREE,
        )?;
        let key = format!("branch.{branch}.{BASE_KEY}");
        let _ = git(&dir, &["config", &key, &base], LOCAL);
        let started = self.0.host.start(Start {
            name: session_name(branch, ""),
            cwd: PathBuf::from(&path),
            tree: Some(Worktree {
                path: path.clone(),
                main: project.to_string(),
                branch: branch.to_string(),
                ports: None,
            }),
            args,
            unattended: brief.unattended,
        });
        if started.is_err() {
            // Nothing ran in it: an empty branch left behind would only
            // take the name from the next task told the same.
            if git(&dir, &["worktree", "remove", "--force", &path], LOCAL).is_ok() {
                let _ = git(&dir, &["branch", "-D", branch], LOCAL);
            }
        }
        started
    }

    /// A repo task's launch as another user, who owns the project and is
    /// the only one who writes in it. The node never runs git there as
    /// itself: it keeps its own copy of the registered remote
    /// ([`mirror_of`]), which that user may read, that user clones the
    /// project from it the first time, and the session's first step makes
    /// its worktree from it. Its prompt is typed in once it is up, never
    /// put on a command line every local user reads.
    fn launch_as(
        &self,
        run: &RunAs,
        intent: &str,
        project: &str,
        branch: &str,
        brief: &Brief,
        model: Option<&str>,
    ) -> Result<String, String> {
        let human = brief.human;
        let dir = self.project(project)?;
        let projects = registered(&self.0.dir);
        let reg = registered_as(&projects, &run.work, project)
            .cloned()
            .ok_or("That project is not one this bot works on.")?;
        let mirror = self.mirror(run, project, &reg.url)?;
        let mirror_path = mirror.to_string_lossy().into_owned();
        let base = if brief.base.is_empty() {
            base(&mirror, "HEAD")?
        } else {
            head_at(&mirror, &format!("refs/heads/{}", brief.base), brief.base)?
        };
        if !dir.join(".git").exists() {
            bots_git(
                Path::new(&run.work),
                &[
                    "clone",
                    "--quiet",
                    "--no-hardlinks",
                    "--",
                    &mirror_path,
                    &reg.name,
                ],
                CLONE,
            )
            .map_err(|e| format!("The project could not be cloned from the node's copy: {e}"))?;
        }
        let mut taken = heads(&mirror);
        // Branches the project has that the remote has not seen.
        if let Ok(ran) = bots_git(
            &dir,
            &["for-each-ref", "--format=%(refname)", "refs/heads"],
            LOCAL,
        ) {
            taken.extend(ran.out.lines().map(str::to_string));
        }
        let branch = self.free_branch(intent, branch, human, &taken);
        let key = format!("branch.{branch}.{BASE_KEY}");
        let _ = git(&mirror, &["config", &key, &base], LOCAL);
        let prompt = bot::tree_prompt(
            human,
            &branch,
            &mirror_path,
            &base,
            brief.base,
            brief.context,
        );
        let tree = Path::new(project).join(bot::tree_dir(&branch));
        let id = self.0.host.start(Start {
            name: session_name(&branch, ""),
            cwd: PathBuf::from(project),
            tree: Some(Worktree {
                path: tree.to_string_lossy().into_owned(),
                main: project.to_string(),
                branch: branch.clone(),
                ports: None,
            }),
            args: agent_flags(model, self.0.host.flags()),
            unattended: brief.unattended,
        })?;
        self.first_words(&id, prompt);
        Ok(id)
    }

    /// The node's copy of the registered remote `url` of `project`, made
    /// the first time and fetched every other. Its `origin` is that url,
    /// set again each time, and the only place its branches are pushed.
    fn mirror(&self, run: &RunAs, project: &str, url: &str) -> Result<PathBuf, String> {
        if !remote_ok(url) {
            return Err(format!(
                "`{url}` is not a remote the node pushes to: only https and ssh ones are."
            ));
        }
        let mirror = mirror_of(&run.mirrors, project);
        let path = mirror.to_string_lossy().into_owned();
        let mirrors = Path::new(&run.mirrors);
        let _one = lock(&self.0.remote);
        if mirror.join("HEAD").is_file() {
            git(&mirror, &["remote", "set-url", "origin", url], LOCAL)?;
            let _ = git(
                &mirror,
                &[
                    "fetch",
                    "--quiet",
                    "--no-tags",
                    "origin",
                    "+refs/heads/*:refs/heads/*",
                ],
                REMOTE,
            );
            return Ok(mirror);
        }
        fs::create_dir_all(mirrors).map_err(|e| format!("cannot make {}: {e}", run.mirrors))?;
        git(
            mirrors,
            &["clone", "--bare", "--quiet", "--", url, &path],
            CLONE,
        )?;
        // So the session can fetch the commit its branch starts at.
        git(
            &mirror,
            &["config", "uploadpack.allowAnySHA1InWant", "true"],
            LOCAL,
        )?;
        Ok(mirror)
    }

    /// Where the node runs git for a task's branch: the project itself,
    /// or its copy of the remote when the project is another user's.
    fn git_dir(&self, project: &str) -> Result<PathBuf, String> {
        let dir = self.project(project)?;
        Ok(match &self.0.switch.run_as {
            Some(run) => mirror_of(&run.mirrors, project),
            None => dir,
        })
    }

    /// The commit a task's branch is at when its session moved it, see
    /// [`moved`]. Another user's branch is brought into the node's copy
    /// first, with a `+`: that user may have rewritten it, and it is only
    /// read and pushed from there, never forced to the remote. It comes
    /// as a bundle that user makes, never by a fetch from their
    /// repository, which would run git there as the node.
    fn head_of(&self, project: &str, branch: &str) -> Option<String> {
        if !bot::ours(branch) {
            return None;
        }
        let dir = self.git_dir(project).ok()?;
        if self.0.switch.run_as.is_some() {
            let _one = lock(&self.0.remote);
            if let Err(why) = self.bring(project, &dir, branch) {
                eprintln!("horadric node: bot: {branch} was not brought over: {why}");
            }
        }
        moved(&dir, branch)
    }

    /// Fetches `branch` of the other user's `project` into `mirror`, from
    /// a bundle of that one branch made by that user.
    fn bring(&self, project: &str, mirror: &Path, branch: &str) -> Result<(), String> {
        let refname = format!("refs/heads/{branch}");
        let base = git(
            mirror,
            &["config", "--get", &format!("branch.{branch}.{BASE_KEY}")],
            LOCAL,
        )
        .ok()
        .map(|b| b.trim().to_string())
        .filter(|b| !b.is_empty());
        let not_base = base.as_ref().map(|b| format!("^{b}"));
        let mut args = vec!["bundle", "create", "-q", "-", refname.as_str()];
        args.extend(not_base.as_deref());
        // No commit past where it began makes no bundle, and nothing new.
        let made = bots_git(Path::new(project), &args, TREE)?;
        let bundles = self.0.dir.join("bundles");
        fs::create_dir_all(&bundles).map_err(|e| e.to_string())?;
        let file = bundles.join(format!("{}.bundle", branch.replace('/', "-")));
        fs::write(&file, &made.bytes).map_err(|e| e.to_string())?;
        let file_text = file.to_string_lossy().into_owned();
        let brought =
            git(mirror, &["bundle", "list-heads", &file_text], LOCAL).and_then(|listed| {
                if !one_head(&listed, &refname) {
                    return Err(format!("its bundle holds more than {refname}"));
                }
                let spec = format!("+{refname}:{refname}");
                git(
                    mirror,
                    &["fetch", "--quiet", "--no-tags", &file_text, &spec],
                    TREE,
                )
            });
        let _ = fs::remove_file(&file);
        brought.map(drop)
    }

    /// A home task's launch: its folder made, and a session in the home.
    /// Another user's home is theirs to make folders in: the prompt tells
    /// the session to, and is typed in once it is up rather than put on
    /// its command line.
    fn launch_at_home(
        &self,
        home: &str,
        out: &str,
        prompt: &str,
        model: Option<&str>,
        unattended: bool,
    ) -> Result<String, String> {
        if home.is_empty() || home != self.home() {
            return Err("This bot has no home to run it in.".to_string());
        }
        let folder =
            out_path(home, out).ok_or_else(|| format!("`{out}` is not a folder the bot makes."))?;
        let apart = self.0.switch.run_as.is_some();
        if !apart {
            fs::create_dir_all(&folder).map_err(|e| format!("Could not make {out}: {e}"))?;
        }
        let flags = self.0.host.flags();
        let args = if apart {
            agent_flags(model, flags)
        } else {
            agent_args(prompt, model, flags)
        };
        let id = self.0.host.start(Start {
            name: session_name("", out),
            cwd: PathBuf::from(home),
            tree: None,
            args,
            unattended,
        })?;
        if apart {
            self.first_words(&id, prompt.to_string());
        }
        Ok(id)
    }

    /// Pushes exactly a task's branch to the same name, never forced, and
    /// answers what the remote lists after it.
    fn push(&self, project: &str, branch: &str) -> Result<Vec<(String, String)>, String> {
        let spec = bot::refspec(branch)
            .ok_or_else(|| format!("`{branch}` is not a branch the bot pushes"))?;
        let dir = self.git_dir(project)?;
        let _one = lock(&self.0.remote);
        // A fetch for another task may have put the remote's branch back
        // in the node's copy since the turn ended: brought in again here,
        // where nothing comes between.
        if self.0.switch.run_as.is_some() {
            self.bring(project, &dir, branch)?;
        }
        git(&dir, &["push", "--quiet", "origin", &spec], REMOTE)?;
        let listed = git(&dir, &["ls-remote", "--heads", "origin"], REMOTE)?;
        Ok(bot::ls_remote(&listed))
    }

    /// Whether a push of `head` to `branch` was refused because the
    /// remote's branch holds commits `head` lacks: its human pushed to it
    /// meanwhile. Fetched to tell, into `FETCH_HEAD` only, so no branch of
    /// the node's moves.
    fn moved_on(&self, project: &str, branch: &str, head: &str) -> bool {
        let Ok(dir) = self.git_dir(project) else {
            return false;
        };
        let refname = format!("refs/heads/{branch}");
        let _one = lock(&self.0.remote);
        let listed = git(&dir, &["ls-remote", "--heads", "origin", &refname], REMOTE)
            .map(|l| bot::ls_remote(&l))
            .unwrap_or_default();
        let Some(theirs) = bot::remote_head(branch, &listed) else {
            return false;
        };
        if theirs == head
            || git(
                &dir,
                &["fetch", "--quiet", "--no-tags", "origin", &refname],
                REMOTE,
            )
            .is_err()
        {
            return false;
        }
        // Not an ancestor of ours: a push of ours would drop their commits.
        git(&dir, &["merge-base", "--is-ancestor", &theirs, head], LOCAL).is_err()
            && git(
                &dir,
                &["cat-file", "-e", &format!("{theirs}^{{commit}}")],
                LOCAL,
            )
            .is_ok()
    }

    /// Fetches the remote of a repo task's project before words open its
    /// next turn, so the session's own fetch sees what its human pushed.
    /// A fetch that fails is let be: the turn goes on with what is here.
    fn refresh(&self, intent: &str) {
        let Some(task) = lock(&self.0.ledger).task(intent).cloned() else {
            return;
        };
        if task.kind != Kind::Branch {
            return;
        }
        match &self.0.switch.run_as {
            Some(run) => {
                let projects = registered(&self.0.dir);
                if let Some(reg) = registered_as(&projects, &run.work, &task.project) {
                    if let Err(e) = self.mirror(run, &task.project, &reg.url) {
                        eprintln!("horadric node: bot: {} was not fetched: {e}", reg.url);
                    }
                }
            }
            None => {
                if let Ok(dir) = self.project(&task.project) {
                    let _ = git(&dir, &["fetch", "--quiet", "origin"], REMOTE);
                }
            }
        }
    }

    /// A session's turn ended: what it left is looked at here, on the
    /// bot's thread, and the ledger told.
    fn turn_ended(&self, session: &str) {
        let (task, out) = {
            let ledger = lock(&self.0.ledger);
            let Some(task) = ledger.of_session(session) else {
                return;
            };
            (task.clone(), ledger.listing(session).map(str::to_string))
        };
        let reply = self
            .0
            .host
            .session(session)
            .as_ref()
            .and_then(last_reply)
            .unwrap_or_default();
        let head = (task.kind == Kind::Branch)
            .then(|| self.head_of(&task.project, &task.branch))
            .flatten();
        let home_task = out.is_some();
        let files = out
            .and_then(|out| out_path(self.home(), &out))
            .map(|folder| listing(&folder))
            .unwrap_or_default();
        if home_task {
            self.later(Work::Outs);
        }
        let session = session.to_string();
        // A turn that ends was open. One the session began by itself,
        // woken by work it had left running, was never said to be: said
        // here, so what it made is delivered like any turn's.
        self.feed(Event::Working {
            session: session.clone(),
        });
        self.feed(Event::Stopped {
            session,
            head,
            files,
            reply,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use horadric_core::bot::State;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn words(line: &str) -> Vec<String> {
        line.split_whitespace().map(str::to_string).collect()
    }

    /// A folder of this test's own.
    fn scratch(name: &str) -> PathBuf {
        static N: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "horadric-bot-{name}-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::SeqCst)
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn the_switch_is_a_file_and_holds_the_home() {
        let dir = scratch("switch");
        let home = |dir: &Path| switch(dir, "/home/me/me").map(|s| s.home);
        assert_eq!(home(&dir), None);
        let on = OnArgs {
            home: Some("/srv/bot".into()),
            ..OnArgs::default()
        };
        set_switch(&dir, Some(&on.switch("/x").unwrap())).unwrap();
        assert_eq!(home(&dir).as_deref(), Some("/srv/bot"));
        let read = switch(&dir, "/home/me/me").unwrap();
        assert_eq!(
            (read.run_as, read.limit, read.ask, read.idle),
            (None, bot::WORK_LIMIT, bot::ASK_LIMIT, bot::IDLE_LIMIT)
        );
        // Written by hand with nothing in it, it still says on.
        fs::write(dir.join(SWITCH_FILE), "").unwrap();
        assert_eq!(home(&dir).as_deref(), Some("/home/me/me"));
        set_switch(&dir, None).unwrap();
        set_switch(&dir, None).unwrap();
        assert_eq!(home(&dir), None);
        assert_eq!(default_home("/home/me/"), "/home/me/me");
    }

    #[test]
    fn a_bot_that_runs_its_sessions_as_another_user_says_so_in_its_switch() {
        let dir = scratch("run-as");
        let said = command(&words(
            "on --run-as bot --launcher /usr/local/lib/horadric-bot/claude-as-bot \
             --limit-minutes 90 --ask-minutes 600 --idle-minutes 15",
        ))
        .unwrap();
        let Said::On(on) = said else {
            panic!("not on: {said:?}");
        };
        let s = on.switch("/home/botnode/me").unwrap();
        set_switch(&dir, Some(&s)).unwrap();
        let read = switch(&dir, "/home/botnode/me").unwrap();
        assert_eq!(read, s);
        assert_eq!(read.home, "/home/bot/me");
        assert_eq!(
            (read.limit, read.ask, read.idle),
            (90 * 60, 600 * 60, 15 * 60)
        );
        assert_eq!(
            read.run_as,
            Some(RunAs {
                user: "bot".into(),
                launcher: LAUNCHER.into(),
                git_as: GIT_AS.into(),
                read_as: READ_AS.into(),
                sensor_as: SENSOR_AS.into(),
                work: "/home/bot/work".into(),
                mirrors: MIRRORS.into(),
            })
        );
        for bad in [
            "on --run-as -u",
            "on --run-as bot --launcher relative/x",
            "on --run-as bot --work /a/../etc",
            "on --launcher /x",
            "on --limit-minutes 0",
            "on --limit-minutes soon",
            "on --idle-minutes 0",
        ] {
            let said = command(&words(bad));
            let refused = match said {
                Ok(Said::On(on)) => on.switch("/h").is_err(),
                other => other.is_err(),
            };
            assert!(refused, "{bad}");
        }
    }

    #[test]
    fn keepers_and_takeover_are_off_where_sessions_run_as_another_user() {
        let switch_of = |said: &str| {
            let Ok(Said::On(on)) = command(&words(said)) else {
                panic!("not on: {said}");
            };
            on.switch("/home/botnode/me").unwrap()
        };
        assert!(keeps(None), "a node that is no bot");
        assert!(keeps(switch_of("on").run_as.as_ref()));
        assert!(!keeps(switch_of("on --run-as bot").run_as.as_ref()));
    }

    #[test]
    fn a_session_as_another_user_gets_no_secret_on_its_command_line() {
        let run = RunAs {
            user: "bot".into(),
            launcher: LAUNCHER.into(),
            git_as: GIT_AS.into(),
            read_as: READ_AS.into(),
            sensor_as: SENSOR_AS.into(),
            work: "/home/bot/work".into(),
            mirrors: MIRRORS.into(),
        };
        let env = [
            ("HORADRIC_SESSION".to_string(), "fix-it-12".to_string()),
            ("HORADRIC_OWNER_PORT".to_string(), "43100".to_string()),
        ];
        let args = [
            "--permission-mode".to_string(),
            "auto".to_string(),
            "Fix it".into(),
        ];
        let line = as_user(
            &run,
            "/home/bot/work/widgets",
            &env,
            &["HORADRIC_HOOK_TOKEN"],
            &args,
        )
        .unwrap();
        assert_eq!(
            line,
            [
                "-n",
                "--preserve-env=HORADRIC_HOOK_TOKEN",
                "-u",
                "bot",
                "HORADRIC_SESSION=fix-it-12",
                "HORADRIC_OWNER_PORT=43100",
                LAUNCHER,
                "/home/bot/work/widgets",
                "--permission-mode",
                "auto",
                "Fix it",
            ]
        );
        let odd = [("A=B".to_string(), "x".to_string())];
        assert_eq!(as_user(&run, "/w", &odd, &[], &[]), None);
        let broken = [("A".to_string(), "x\ny".to_string())];
        assert_eq!(as_user(&run, "/w", &broken, &[], &[]), None);
        assert_eq!(as_user(&run, "/w", &[], &["X,Y"], &[]), None);
    }

    #[test]
    fn only_a_registered_project_is_worked_on_and_it_names_the_remote() {
        let dir = scratch("projects");
        let said = command(&words(
            "project add widgets https://example.com/acme/widgets.git",
        ));
        assert_eq!(
            said,
            Ok(Said::ProjectAdd {
                name: "widgets".into(),
                url: "https://example.com/acme/widgets.git".into()
            })
        );
        register(&dir, "widgets", "https://example.com/acme/widgets.git").unwrap();
        register(&dir, "gadgets", "git@example.com:acme/gadgets.git").unwrap();
        // Registered again, it takes the new url.
        register(&dir, "widgets", "ssh://git@example.com/acme/widgets.git").unwrap();
        let all = registered(&dir);
        assert_eq!(all.len(), 2);
        let w = registered_as(&all, "/home/bot/work/", "/home/bot/work/widgets").unwrap();
        assert_eq!(w.url, "ssh://git@example.com/acme/widgets.git");
        for not in [
            "/home/bot/work/other",
            "/home/bot/work",
            "/home/bot/workwidgets",
            "/home/bot/work/widgets/sub",
            "/home/bot/work/../work/widgets",
            "/tmp/widgets",
        ] {
            assert!(
                registered_as(&all, "/home/bot/work", not).is_none(),
                "{not}"
            );
        }
        for bad in [
            "project add ../x https://example.com/x.git",
            "project add .hidden https://example.com/x.git",
            "project add -x https://example.com/x.git",
            "project add x /srv/local.git",
            "project add x ext::sh -c id",
            "project add x",
        ] {
            assert!(command(&words(bad)).is_err(), "{bad}");
        }
        assert!(register(&dir, "x", "file:///srv/x.git").is_err());
        // A file edited by hand with a local url keeps that project out.
        fs::write(
            dir.join(PROJECTS_FILE),
            r#"{"projects":[{"name":"a","url":"/srv/a.git"},{"name":"b","url":"https://h/b"}]}"#,
        )
        .unwrap();
        let read: Vec<String> = registered(&dir).into_iter().map(|r| r.name).collect();
        assert_eq!(read, ["b"]);
    }

    #[test]
    fn a_bundle_from_the_other_user_brings_one_head_only() {
        let sha = "0123456789abcdef0123456789abcdef01234567";
        let fix = format!("{sha} refs/heads/bot/fix");
        let main = format!("{sha} refs/heads/main");
        assert!(one_head(&format!("{fix}\n"), "refs/heads/bot/fix"));
        assert!(!one_head(&format!("{fix}\n{main}\n"), "refs/heads/bot/fix"));
        assert!(!one_head(&main, "refs/heads/bot/fix"));
        assert!(!one_head("", "refs/heads/bot/fix"));
        assert!(!one_head("zz refs/heads/bot/fix", "refs/heads/bot/fix"));
    }

    #[test]
    fn a_session_of_another_user_runs_in_a_scope_of_its_own() {
        assert_eq!(
            scope_unit("fix-it-12").as_deref(),
            Some("horadric-bot-fix-it-12.scope")
        );
        assert_eq!(scope_unit("a/b"), None);
        assert_eq!(scope_unit(""), None);
        assert_eq!(
            in_scope(
                "horadric-bot-x.scope",
                SUDO,
                &["-n".into(), "-u".into(), "bot".into()]
            ),
            [
                "--user",
                "--scope",
                "--quiet",
                "--collect",
                "--unit=horadric-bot-x.scope",
                "--",
                SUDO,
                "-n",
                "-u",
                "bot"
            ]
        );
        // Its prompt is typed in later, never on the line.
        assert_eq!(
            agent_flags(Some("opus"), true),
            ["--permission-mode", "auto", "--model", "opus"]
        );
        assert!(agent_flags(None, false).is_empty());
    }

    #[test]
    fn the_node_pushes_only_to_a_remote_on_another_machine() {
        for ok in [
            "https://github.com/acme/widgets.git",
            "ssh://git@github.com/acme/widgets.git",
            "git@github.com:acme/widgets.git",
        ] {
            assert!(remote_ok(ok), "{ok}");
        }
        for no in [
            "ext::sh -c touch% /tmp/x",
            "file:///home/bot/x",
            "/home/bot/x",
            "../x",
            "-uhelp",
            "http://example.invalid/x",
            "https:///x",
            "git@github.com:/etc",
            "",
        ] {
            assert!(!remote_ok(no), "{no}");
        }
        let m = mirror_of("/srv/m", "/home/bot/work/wid gets");
        assert!(m.starts_with("/srv/m"));
        let name = m.file_name().unwrap().to_string_lossy().into_owned();
        assert!(
            name.starts_with("widgets-") && name.ends_with(".git"),
            "{name}"
        );
        assert_ne!(m, mirror_of("/srv/m", "/home/bot/other/widgets"));
    }

    #[test]
    fn the_bot_command_reads_its_words() {
        assert_eq!(command(&[]), Ok(Said::Show));
        assert_eq!(command(&words("on")), Ok(Said::On(OnArgs::default())));
        assert_eq!(
            command(&words("on --home /srv/bot")),
            Ok(Said::On(OnArgs {
                home: Some("/srv/bot".into()),
                ..OnArgs::default()
            }))
        );
        assert_eq!(command(&words("off")), Ok(Said::Off));
        assert_eq!(
            command(&words(
                "task --project /home/me/widgets --intent i1 --base feature/x Fix the login"
            )),
            Ok(Said::Task(TaskArgs {
                intent: Some("i1".into()),
                project: Some("/home/me/widgets".into()),
                model: None,
                base: Some("feature/x".into()),
                context: None,
                prompt: "Fix the login".into(),
            }))
        );
        for bad in [
            "on extra",
            "off now",
            "task",
            "task --project",
            "task --force x",
            "maybe",
        ] {
            assert!(command(&words(bad)).is_err(), "{bad}");
        }
        let said = TaskArgs {
            prompt: "Find a dentist".into(),
            ..TaskArgs::default()
        };
        assert_eq!(
            task_message(&said, "i9"),
            json!({"t": "task", "intent": "i9", "prompt": "Find a dentist"})
        );
    }

    #[test]
    fn the_schedule_command_reads_its_words() {
        assert_eq!(
            command(&words("sensor list")),
            Ok(Said::Sensor(SensorSaid::List))
        );
        assert_eq!(
            command(&words("sensor off ab12")),
            Ok(Said::Sensor(SensorSaid::On("ab12".into(), false)))
        );
        assert_eq!(
            command(&words("sensor run ab12")),
            Ok(Said::Sensor(SensorSaid::Run("ab12".into())))
        );
        assert_eq!(
            command(&words("sensor remove ab12")),
            Ok(Said::Sensor(SensorSaid::Remove("ab12".into())))
        );
        assert_eq!(
            command(&words("schedule list")),
            Ok(Said::Schedule(ScheduleSaid::List))
        );
        assert_eq!(
            command(&words("schedule off ab12")),
            Ok(Said::Schedule(ScheduleSaid::On("ab12".into(), false)))
        );
        assert_eq!(
            command(&words("schedule tz Europe/Copenhagen")),
            Ok(Said::Schedule(ScheduleSaid::Tz("Europe/Copenhagen".into())))
        );
        let Ok(Said::Schedule(ScheduleSaid::Add(ask))) = command(&words(
            "schedule add --name Brief --every week --day fri --at 07:30 --project widgets Write it",
        )) else {
            panic!("not read");
        };
        assert_eq!(
            (
                ask.name.as_str(),
                ask.prompt.as_str(),
                ask.project.as_str(),
                ask.tz
            ),
            ("Brief", "Write it", "widgets", None)
        );
        assert_eq!(
            ask.when,
            json!({"every": "week", "day": "fri", "at": "07:30"})
        );
        for bad in [
            "schedule",
            "schedule tz ../etc",
            "schedule add --name B --every day go",
            "schedule add --every day --at 07:00 go",
            "schedule add --name B --every hours --hours 30 go",
            "schedule kick ab12",
            "sensor",
            "sensor add x",
            "sensor kick ab12",
            "sensor run --x",
        ] {
            assert!(command(&words(bad)).is_err(), "{bad}");
        }
    }

    #[test]
    fn the_zone_of_schedules_is_kept_in_the_switch() {
        let dir = scratch("zone");
        assert!(set_zone(&dir, "Europe/Copenhagen").is_err());
        set_switch(
            &dir,
            Some(&OnArgs::default().switch("/home/me/me").unwrap()),
        )
        .unwrap();
        assert_eq!(switch(&dir, "/x").unwrap().tz, "UTC");
        set_zone(&dir, "Europe/Copenhagen").unwrap();
        let read = switch(&dir, "/x").unwrap();
        assert_eq!(
            (read.tz.as_str(), read.home.as_str()),
            ("Europe/Copenhagen", "/home/me/me")
        );
        assert_eq!(load_zone("UTC"), Ok(Zone::utc()));
        assert!(load_zone("../../etc/passwd").is_err());
        let s = bot_clock::put(
            Schedules::default(),
            &ScheduleAsk {
                name: "Brief".into(),
                when: json!({"every": "day", "at": "07:00"}),
                prompt: "p".into(),
                ..ScheduleAsk::default()
            },
            "UTC",
            &Zone::utc(),
            "pc",
            86_400,
        )
        .unwrap()
        .0;
        let row = schedule_row(&s.list[0], &Zone::utc());
        assert!(
            row.ends_with(
                "	on	Brief	every day at 07:00	UTC	next 1970-01-03 07:00	last never	Me	pc"
            ) || row.contains(
                "	on	Brief	every day at 07:00	UTC	next 1970-01-02 07:00	last never	Me	pc"
            ),
            "{row}"
        );
    }

    #[test]
    fn a_task_is_followed_up_and_stopped_from_a_terminal() {
        let say = command(&words("say i1 Also fix the logout")).unwrap();
        assert_eq!(
            say,
            Said::Say {
                intent: "i1".into(),
                text: "Also fix the logout".into()
            }
        );
        assert_eq!(
            follow_message(&say),
            Some(json!({"t": "task_say", "intent": "i1", "text": "Also fix the logout"}))
        );
        let stop = command(&words("stop i1")).unwrap();
        assert_eq!(
            stop,
            Said::Stop {
                intent: "i1".into()
            }
        );
        assert_eq!(
            follow_message(&stop),
            Some(json!({"t": "task_stop", "intent": "i1"}))
        );
        let close = command(&words("close i1")).unwrap();
        assert_eq!(
            follow_message(&close),
            Some(json!({"t": "task_close", "intent": "i1"}))
        );
        let all = command(&words("close --finished")).unwrap();
        assert_eq!(all, Said::Close { intent: None });
        assert_eq!(
            follow_message(&all),
            Some(json!({"t": "task_close", "finished": true}))
        );
        for bad in ["close", "close i1 i2", "close --all", "close --finished i1"] {
            assert!(command(&words(bad)).is_err(), "{bad}");
        }
        assert_eq!(follow_message(&Said::Show), None);
        for bad in [
            "say",
            "say i1",
            "say --intent i1 go",
            "stop",
            "stop i1 now",
            "stop --x",
        ] {
            assert!(command(&words(bad)).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_project_is_named_by_its_name_or_its_folder() {
        let all = [Registered {
            name: "horadric.dev".into(),
            url: "https://github.com/acme/horadric.dev".into(),
        }];
        let work = "/home/bot/work/";
        assert_eq!(
            project_named(&all, work, "horadric.dev").as_deref(),
            Some("/home/bot/work/horadric.dev")
        );
        let named = project_named(&all, work, " horadric.dev ").unwrap();
        assert!(registered_as(&all, work, &named).is_some());
        for not in [
            "/home/bot/work/horadric.dev",
            "other",
            "",
            "../horadric.dev",
        ] {
            assert_eq!(project_named(&all, work, not), None, "{not}");
        }
    }

    #[test]
    fn a_project_row_says_where_its_copy_is() {
        let mut p = bot::Project {
            name: "widgets".into(),
            url: "https://github.com/acme/widgets".into(),
            project: "/home/bot/work/widgets".into(),
            mirror: Mirror::Ready,
            why: String::new(),
        };
        assert_eq!(
            project_row(&p),
            "widgets\tready\thttps://github.com/acme/widgets\t/home/bot/work/widgets"
        );
        p.mirror = Mirror::None;
        assert!(project_row(&p).starts_with("widgets\tnone\t"));
        p.mirror = Mirror::Cloning;
        assert!(project_row(&p).starts_with("widgets\tcloning\t"));
        p.mirror = Mirror::Failed;
        p.why = "no access".into();
        assert!(project_row(&p).starts_with("widgets\tfailed: no access\t"));
    }

    #[test]
    fn a_task_works_only_where_the_node_offers() {
        let projects = ["/home/me/widgets".to_string(), "/srv/app/".to_string()];
        let roots = ["/home/me".to_string(), "/srv".to_string()];
        let ok = |p: &str| offered(p, &projects, &roots);
        assert!(ok("/home/me/widgets"));
        assert!(ok("/home/me/widgets/"));
        assert!(ok("/srv/app"));
        // A folder directly in a root, as `folders` lists them.
        assert!(ok("/home/me/gadgets"));
        for no in [
            "/etc",
            "/",
            "",
            "widgets",
            "/home/me/gadgets/deep",
            "/home/me/../../etc",
            "/home/me/./widgets",
            "/home/me//widgets",
            "/home/other/widgets",
            "/home",
        ] {
            assert!(!ok(no), "{no}");
        }
        // A root of the whole disk offers nothing.
        assert!(!offered("/etc", &[], &["/".to_string()]));
        assert!(offered(r"C:\code\widgets", &[], &[r"C:\code".to_string()]));
    }

    #[test]
    fn a_home_tasks_folder_is_a_plain_one_in_out() {
        assert_eq!(
            out_path("/home/me/me", "out/find-a-dentist"),
            Some(
                PathBuf::from("/home/me/me")
                    .join("out")
                    .join("find-a-dentist")
            )
        );
        for no in [
            "out/",
            "out",
            "out/../x",
            "out/a/b",
            "/etc",
            "outside/x",
            "out/.x",
        ] {
            assert_eq!(out_path("/home/me/me", no), None, "{no}");
        }
        assert_eq!(out_path("", "out/x"), None);
        assert_eq!(
            tree_folder("/home/me/widgets", "bot/fix-it"),
            "/home/me/widgets.bot-fix-it"
        );
        assert_eq!(session_name("bot/fix-it", ""), "fix-it");
        assert_eq!(session_name("", "out/find-a-dentist"), "find-a-dentist");
    }

    #[test]
    fn a_unit_installed_under_a_port_listens_on_it() {
        let unit = "[Unit]
Description=x

[Service]
ExecStart=/h node
";
        assert_eq!(
            unit_with_port(unit, Some("43100")),
            "[Unit]
Description=x

[Service]
Environment=HORADRIC_PORT=43100
ExecStart=/h node
"
        );
        assert_eq!(unit_with_port(unit, None), unit);
        assert_eq!(
            unit_with_port(
                unit,
                Some(
                    "x
ExecStartPre=/bin/sh"
                )
            ),
            unit
        );
    }

    #[test]
    fn the_agent_starts_in_auto_mode_with_the_prompt_last() {
        assert_eq!(
            agent_args("Do it", Some("opus"), true),
            ["--permission-mode", "auto", "--model", "opus", "Do it"]
        );
        assert_eq!(
            agent_args("Do it", Some(" "), true),
            ["--permission-mode", "auto", "Do it"]
        );
        // A shell in the agent's place takes no flags and no prompt.
        assert!(agent_args("Do it", Some("opus"), false).is_empty());
    }

    #[test]
    fn several_lines_are_typed_as_one_paste() {
        assert_eq!(typed("Also fix the logout\n"), b"Also fix the logout");
        assert_eq!(typed("One\r\nTwo"), b"\x1b[200~One\rTwo\x1b[201~".to_vec());
        // The text cannot end the paste itself.
        assert_eq!(
            typed("One\x1b[201~\nrm"),
            b"\x1b[200~One[201~\rrm\x1b[201~".to_vec()
        );
    }

    fn hook(json: &str) -> HookEvent {
        HookEvent::from_json(json.as_bytes()).unwrap()
    }

    #[test]
    fn hooks_are_heard_as_what_they_mean_to_a_task() {
        let ev = |name: &str| HookEvent::synthetic(name);
        let asks = Phase::Waiting(WaitReason::Permission);
        let h = |e: &HookEvent, before: &Phase, after: &Phase| heard(e, Some(before), after);
        assert_eq!(
            h(&ev("Stop"), &Phase::Working, &Phase::Done),
            Some(Heard::Stopped)
        );
        assert_eq!(
            h(&ev("UserPromptSubmit"), &Phase::Done, &Phase::Working),
            Some(Heard::Working)
        );
        assert_eq!(
            h(&ev("PermissionRequest"), &Phase::Working, &asks),
            Some(Heard::Waiting)
        );
        // Said once, however many hooks follow while it waits.
        assert_eq!(h(&ev("Notification"), &asks, &asks), None);
        assert_eq!(
            h(&ev("PostToolUse"), &asks, &Phase::Working),
            Some(Heard::Working)
        );
        assert_eq!(
            h(&ev("PostToolUse"), &Phase::Working, &Phase::Working),
            None
        );
        assert_eq!(
            h(&ev("SessionEnd"), &Phase::Done, &Phase::Ended),
            Some(Heard::Ended)
        );
        let limit =
            hook(r#"{"session_id":"c","hook_event_name":"StopFailure","error":"rate_limit"}"#);
        let failed = Phase::Waiting(WaitReason::Error("x".into()));
        assert_eq!(
            h(&limit, &Phase::Working, &failed),
            Some(Heard::RateLimited)
        );
        let broke = hook(
            r#"{"session_id":"c","hook_event_name":"StopFailure","error":"server_error","error_details":"529 overloaded"}"#,
        );
        assert_eq!(
            h(&broke, &Phase::Working, &failed),
            Some(Heard::Failed("529 overloaded".into()))
        );
        // A subagent's turn is not the task's.
        let sub = hook(r#"{"session_id":"c","hook_event_name":"Stop","agent_id":"a1"}"#);
        assert_eq!(h(&sub, &Phase::Working, &Phase::Working), None);
    }

    #[test]
    fn a_branch_starts_from_the_remotes_default() {
        let refs = |names: &[&str]| names.iter().map(|n| n.to_string()).collect::<Vec<_>>();
        let all = refs(&[
            "refs/heads/main",
            "refs/heads/trunk",
            "refs/remotes/origin/main",
            "refs/remotes/origin/trunk",
        ]);
        assert_eq!(
            base_ref(Some("refs/remotes/origin/trunk\n"), &all).as_deref(),
            Some("refs/remotes/origin/trunk")
        );
        assert_eq!(
            base_ref(None, &all).as_deref(),
            Some("refs/remotes/origin/main")
        );
        // A default the clone no longer has is not started from.
        assert_eq!(
            base_ref(
                Some("refs/remotes/origin/gone"),
                &refs(&["refs/heads/master"])
            )
            .as_deref(),
            Some("refs/heads/master")
        );
        assert_eq!(base_ref(None, &refs(&["refs/heads/work"])), None);
    }

    #[test]
    fn the_ledger_is_kept_whole_and_the_audit_grows() {
        let dir = scratch("ledger");
        assert_eq!(load(&dir), Ok(Ledger::default()));
        let ledger = Ledger {
            hold: true,
            home: "/home/me/me".into(),
            ..Ledger::default()
        };
        save(&dir, &ledger).unwrap();
        save(&dir, &ledger).unwrap();
        assert_eq!(load(&dir), Ok(ledger));
        assert!(!dir.join("bot.json.tmp").exists());
        fs::write(dir.join(bot::FILE), "{\"tasks\":").unwrap();
        assert!(load(&dir).is_err());
        audit(&dir, "{\"a\":1}").unwrap();
        audit(&dir, "{\"a\":2}").unwrap();
        assert_eq!(
            fs::read_to_string(dir.join(bot::AUDIT_FILE)).unwrap(),
            "{\"a\":1}\n{\"a\":2}\n"
        );
    }

    #[test]
    fn a_folder_is_listed_with_what_is_below_it() {
        let dir = scratch("listing");
        fs::create_dir_all(dir.join("notes/deep")).unwrap();
        fs::write(dir.join("b.md"), "12345").unwrap();
        fs::write(dir.join("notes/a.txt"), "1").unwrap();
        fs::write(dir.join("notes/deep/c.txt"), "").unwrap();
        let file = |name: &str, size| File {
            name: name.into(),
            size,
        };
        assert_eq!(
            listing(&dir),
            [
                file("b.md", 5),
                file("notes/a.txt", 1),
                file("notes/deep/c.txt", 0)
            ]
        );
        assert!(listing(&dir.join("none")).is_empty());
        let mut names = folders(&dir);
        names.sort();
        assert_eq!(names, ["b.md", "notes"]);
    }

    #[test]
    fn a_process_past_its_limit_is_stopped() {
        let mut quick = Command::new("git");
        quick.arg("--version");
        let ran = run(quick, LOCAL).unwrap();
        assert!(ran.ok && !ran.stopped && ran.out.contains("git version"));
        #[cfg(windows)]
        let slow = {
            let mut c = Command::new("ping");
            c.args(["-n", "30", "127.0.0.1"]);
            c
        };
        #[cfg(not(windows))]
        let slow = {
            let mut c = Command::new("sleep");
            c.arg("30");
            c
        };
        let began = Instant::now();
        let ran = run(slow, Duration::from_millis(300)).unwrap();
        assert!(ran.stopped && !ran.ok);
        assert!(began.elapsed() < Duration::from_secs(10));
        assert!(git(Path::new("."), &["no-such-verb"], LOCAL).is_err());
    }

    // The bot whole, on a machine that is not there: git for real, the
    // sessions made up.

    #[derive(Default)]
    struct Fake {
        projects: Vec<String>,
        /// The state folder, to see what the ledger on disk said when a
        /// session was started.
        state: PathBuf,
        started: Mutex<Vec<(Start, String)>>,
        typed: Mutex<Vec<(String, Vec<u8>)>>,
        ended: Mutex<Vec<String>>,
        words: Mutex<Vec<Word>>,
    }

    impl Host for Arc<Fake> {
        fn start(&self, start: Start) -> Result<String, String> {
            let on_disk = fs::read_to_string(self.state.join(bot::FILE)).unwrap_or_default();
            let mut started = lock(&self.started);
            let id = format!("s{}", started.len() + 1);
            started.push((start, on_disk));
            Ok(id)
        }
        fn type_in(&self, session: &str, bytes: &[u8]) -> bool {
            lock(&self.typed).push((session.to_string(), bytes.to_vec()));
            true
        }
        fn end(&self, session: &str) {
            lock(&self.ended).push(session.to_string());
        }
        fn live(&self) -> Vec<String> {
            Vec::new()
        }
        fn offers(&self) -> Offers {
            Offers {
                projects: self.projects.clone(),
                roots: Vec::new(),
            }
        }
        fn session(&self, _id: &str) -> Option<Told> {
            Some(Told {
                last_turn: Some("I did it.".into()),
                ..Told::default()
            })
        }
        fn flags(&self) -> bool {
            true
        }
        fn push(&self, word: &Word) {
            lock(&self.words).push(word.clone());
        }
    }

    fn sh(dir: &Path, args: &[&str]) -> String {
        let mut all = vec![
            "-c",
            "user.name=Bot",
            "-c",
            "user.email=bot@example.invalid",
            "-c",
            "commit.gpgsign=false",
        ];
        all.extend(args);
        git(dir, &all, TREE).unwrap_or_else(|e| panic!("git {args:?}: {e}"))
    }

    /// Waits for the ledger to say `want` of task `intent`.
    fn until(bot: &Bot, intent: &str, want: impl Fn(&bot::Task) -> bool) -> bot::Task {
        let end = Instant::now() + Duration::from_secs(60);
        loop {
            let task = lock(&bot.0.ledger).task(intent).cloned();
            match task {
                Some(task) if want(&task) => return task,
                task if Instant::now() > end => panic!("still {task:?}"),
                _ => thread::sleep(Duration::from_millis(20)),
            }
        }
    }

    fn ask(intent: &str, project: &str, prompt: &str) -> Ask {
        Ask {
            intent: intent.into(),
            project: project.into(),
            prompt: prompt.into(),
            model: None,
            ..Ask::default()
        }
    }

    #[test]
    fn a_repo_task_runs_in_a_worktree_and_is_done_once_its_branch_is_on_the_remote() {
        let root = scratch("repo");
        let (repo, remote, state) = (
            root.join("widgets"),
            root.join("remote.git"),
            root.join("state"),
        );
        fs::create_dir_all(&repo).unwrap();
        sh(&root, &["init", "--quiet", "--bare", "remote.git"]);
        sh(&repo, &["init", "--quiet", "-b", "main"]);
        fs::write(repo.join("a.txt"), "a").unwrap();
        sh(&repo, &["add", "a.txt"]);
        sh(&repo, &["commit", "--quiet", "-m", "first"]);
        sh(
            &repo,
            &["remote", "add", "origin", &remote.to_string_lossy()],
        );
        sh(&repo, &["push", "--quiet", "origin", "main"]);
        let project = repo.to_string_lossy().into_owned();
        let fake = Arc::new(Fake {
            projects: vec![project.clone()],
            state: state.clone(),
            ..Fake::default()
        });
        let bot = Bot::start(Box::new(Arc::clone(&fake)), state.clone(), String::new());

        // A path the node does not offer is refused, and nothing is kept.
        let elsewhere = root.join("remote.git").to_string_lossy().into_owned();
        assert_eq!(
            bot.task(&ask("i0", &elsewhere, "Fix it"), "pc"),
            Err(NOT_OFFERED.to_string())
        );
        assert!(bot.tasks().list.is_empty());

        let tasked = bot.task(&ask("i1", &project, "Fix it"), "pc").unwrap();
        assert_eq!(
            (tasked.id.as_str(), tasked.branch.as_str()),
            ("", "bot/fix-it")
        );
        let task = until(&bot, "i1", |t| t.state == State::Working);
        assert_eq!(task.session, "s1");
        {
            let started = lock(&fake.started);
            let (start, on_disk) = &started[0];
            // Written down as starting before the session was.
            assert!(on_disk.contains("\"starting\""), "{on_disk}");
            assert_eq!(start.name, "fix-it");
            assert_eq!(
                start.cwd,
                PathBuf::from(tree_folder(&project, "bot/fix-it"))
            );
            assert_eq!(start.tree.as_ref().unwrap().branch, "bot/fix-it");
            assert_eq!(start.args[..2], ["--permission-mode", "auto"]);
            assert!(start.args[2].contains("Fix it"));
        }
        // The same press again: the same answer, and no second session.
        let again = bot.task(&ask("i1", &project, "Fix it"), "phone").unwrap();
        assert_eq!(
            (again.id.as_str(), again.branch.as_str()),
            ("s1", "bot/fix-it")
        );
        thread::sleep(Duration::from_millis(200));
        assert_eq!(lock(&fake.started).len(), 1);
        // The same words under another intent get a branch of their own.
        let other = bot.task(&ask("i2", &project, "Fix it"), "pc").unwrap();
        assert_eq!(other.branch, "bot/fix-it-2");
        until(&bot, "i2", |t| t.state == State::Working);

        // A turn with no commits is done and pushes nothing.
        bot.hear("s2", Heard::Stopped);
        let idle = until(&bot, "i2", |t| t.state == State::Done);
        assert_eq!(
            (idle.head, idle.pushed, idle.reply.as_str()),
            (None, false, "I did it.")
        );

        // A turn with a commit is done once the remote shows it.
        let tree = PathBuf::from(tree_folder(&project, "bot/fix-it"));
        fs::write(tree.join("b.txt"), "b").unwrap();
        sh(&tree, &["add", "b.txt"]);
        sh(&tree, &["commit", "--quiet", "-m", "second"]);
        let head = sh(&tree, &["rev-parse", "HEAD"]).trim().to_string();
        bot.hear("s1", Heard::Stopped);
        let done = until(&bot, "i1", |t| t.state == State::Done);
        assert_eq!(
            (done.head.as_deref(), done.pushed),
            (Some(head.as_str()), true)
        );
        let there = sh(
            &root,
            &[
                "--git-dir",
                "remote.git",
                "rev-parse",
                "refs/heads/bot/fix-it",
            ],
        );
        assert_eq!(there.trim(), head);
        // The default branch was not touched.
        assert_eq!(
            sh(
                &root,
                &["--git-dir", "remote.git", "rev-parse", "refs/heads/main"]
            ),
            sh(&repo, &["rev-parse", "refs/heads/main"])
        );

        // More words reach the session: the text, then Enter.
        let say = SayAsk {
            intent: "i1".into(),
            text: "Also the logout".into(),
        };
        bot.say(&say, "phone").unwrap();
        let end = Instant::now() + Duration::from_secs(10);
        while lock(&fake.typed).len() < 2 && Instant::now() < end {
            thread::sleep(Duration::from_millis(20));
        }
        let words = bot::said_text("Also the logout", &until(&bot, "i1", |_| true));
        assert!(words.contains("git rebase origin/bot/fix-it"));
        assert_eq!(
            *lock(&fake.typed),
            [
                ("s1".to_string(), typed(&words)),
                ("s1".to_string(), b"\r".to_vec())
            ]
        );
        assert_eq!(until(&bot, "i1", |_| true).state, State::Working);

        // Stopped by a controller: its session is ended and it is over.
        bot.stop(
            &StopAsk {
                intent: "i1".into(),
            },
            "phone",
        )
        .unwrap();
        let stopped = until(&bot, "i1", |t| t.over());
        assert_eq!(stopped.state, State::Stopped);
        assert_eq!(*lock(&fake.ended), ["s1"]);

        // The audit is written after the ledger, by the bot's own thread.
        let end = Instant::now() + Duration::from_secs(10);
        let mut lines = String::new();
        while !lines.contains("\"outcome\":\"stopped\"") && Instant::now() < end {
            thread::sleep(Duration::from_millis(20));
            lines = fs::read_to_string(state.join(bot::AUDIT_FILE)).unwrap_or_default();
        }
        for outcome in ["taken", "done", "said", "stop asked", "stopped"] {
            assert!(
                lines.contains(&format!("\"outcome\":\"{outcome}\"")),
                "{outcome}"
            );
        }
        // What the disk holds is what the bot holds.
        assert_eq!(load(&state).unwrap(), *lock(&bot.0.ledger));
    }

    #[test]
    fn a_task_from_a_base_shares_its_branch_and_a_push_the_human_got_ahead_of_is_behind() {
        let root = scratch("cowork");
        let (repo, remote, state) = (
            root.join("widgets"),
            root.join("remote.git"),
            root.join("state"),
        );
        let human = root.join("human");
        fs::create_dir_all(&repo).unwrap();
        sh(&root, &["init", "--quiet", "--bare", "remote.git"]);
        sh(&repo, &["init", "--quiet", "-b", "main"]);
        fs::write(repo.join("a.txt"), "a").unwrap();
        sh(&repo, &["add", "a.txt"]);
        sh(&repo, &["commit", "--quiet", "-m", "first"]);
        sh(
            &repo,
            &["remote", "add", "origin", &remote.to_string_lossy()],
        );
        sh(&repo, &["push", "--quiet", "origin", "main"]);
        // The human's work in progress, on a branch only the remote has.
        sh(
            &root,
            &["clone", "--quiet", &remote.to_string_lossy(), "human"],
        );
        sh(&human, &["checkout", "--quiet", "-b", "feature/export"]);
        fs::write(human.join("export.txt"), "csv").unwrap();
        sh(&human, &["add", "export.txt"]);
        sh(&human, &["commit", "--quiet", "-m", "csv"]);
        sh(&human, &["push", "--quiet", "origin", "feature/export"]);
        let feature = sh(&human, &["rev-parse", "HEAD"]).trim().to_string();

        let project = repo.to_string_lossy().into_owned();
        let fake = Arc::new(Fake {
            projects: vec![project.clone()],
            state: state.clone(),
            ..Fake::default()
        });
        let bot = Bot::start(Box::new(Arc::clone(&fake)), state.clone(), String::new());
        let mut a = ask("i1", &project, "Finish the export");
        a.base = "feature/export".into();
        a.context = "Goal: export to CSV and PDF.".into();
        bot.task(&a, "pc").unwrap();
        let task = until(&bot, "i1", |t| t.state == State::Working);
        assert_eq!(
            (task.branch.as_str(), task.base.as_str()),
            ("bot/finish-the-export", "feature/export")
        );
        let tree = PathBuf::from(tree_folder(&project, "bot/finish-the-export"));
        assert_eq!(sh(&tree, &["rev-parse", "HEAD"]).trim(), feature);
        {
            let started = lock(&fake.started);
            let prompt = started[0].0.args.last().unwrap();
            assert!(prompt.contains("Goal: export to CSV and PDF."));
            assert!(prompt.contains("starts from `feature/export`"));
        }

        // The bot's turn ends with a commit while the human pushed one of
        // their own to the same branch: the push is refused, the task is
        // done and behind, and the human's commit is on the remote still.
        sh(
            &human,
            &["checkout", "--quiet", "-b", "bot/finish-the-export"],
        );
        fs::write(human.join("human.txt"), "h").unwrap();
        sh(&human, &["add", "human.txt"]);
        sh(&human, &["commit", "--quiet", "-m", "human"]);
        sh(
            &human,
            &["push", "--quiet", "origin", "bot/finish-the-export"],
        );
        let theirs = sh(&human, &["rev-parse", "HEAD"]).trim().to_string();
        fs::write(tree.join("pdf.txt"), "pdf").unwrap();
        sh(&tree, &["add", "pdf.txt"]);
        sh(&tree, &["commit", "--quiet", "-m", "pdf"]);
        bot.hear("s1", Heard::Stopped);
        let behind = until(&bot, "i1", |t| t.state == State::Done);
        assert!(behind.behind, "{}", behind.reply);
        assert!(behind.reply.starts_with(bot::BEHIND));
        let there = sh(
            &root,
            &[
                "--git-dir",
                "remote.git",
                "rev-parse",
                "refs/heads/bot/finish-the-export",
            ],
        );
        assert_eq!(there.trim(), theirs);
        assert!(bot.tasks().list[0].behind);

        // More words: the session rebases onto the human's commit, as its
        // words tell it to, and that turn's push lands.
        bot.say(
            &SayAsk {
                intent: "i1".into(),
                text: "Go on".into(),
            },
            "phone",
        )
        .unwrap();
        let end = Instant::now() + Duration::from_secs(10);
        while lock(&fake.typed).len() < 2 && Instant::now() < end {
            thread::sleep(Duration::from_millis(20));
        }
        let words = String::from_utf8_lossy(&lock(&fake.typed)[0].1).into_owned();
        assert!(words.contains("Your last push was refused"), "{words}");
        sh(&tree, &["fetch", "--quiet", "origin"]);
        sh(
            &tree,
            &["rebase", "--quiet", "origin/bot/finish-the-export"],
        );
        let head = sh(&tree, &["rev-parse", "HEAD"]).trim().to_string();
        bot.hear("s1", Heard::Stopped);
        let done = until(&bot, "i1", |t| t.state == State::Done && t.turn == 2);
        assert_eq!((done.behind, done.pushed), (false, true), "{}", done.reply);
        let there = sh(
            &root,
            &[
                "--git-dir",
                "remote.git",
                "rev-parse",
                "refs/heads/bot/finish-the-export",
            ],
        );
        assert_eq!(there.trim(), head);
        // The human's commit is in what was pushed.
        sh(
            &root,
            &[
                "--git-dir",
                "remote.git",
                "merge-base",
                "--is-ancestor",
                &theirs,
                &head,
            ],
        );

        // A base the remote has not is a launch that fails, saying so.
        let mut gone = ask("i2", &project, "Fix it");
        gone.base = "no/such".into();
        bot.task(&gone, "pc").unwrap();
        let failed = until(&bot, "i2", |t| t.state == State::Failed);
        assert!(
            failed.reply.contains("`no/such` is not on the remote"),
            "{}",
            failed.reply
        );
    }

    #[test]
    fn a_clone_without_access_says_what_to_give() {
        let url = "https://github.com/acme/widgets.git";
        for err in [
            "fatal: could not read Username for 'https://github.com': terminal prompts disabled",
            "remote: Repository not found.",
            "git@github.com: Permission denied (publickey).",
        ] {
            assert_eq!(
                clone_failed(url, err),
                "The bot has no access to https://github.com/acme/widgets.git: give its GitHub \
                 token access to this repository."
            );
        }
        assert!(clone_failed(url, "git clone was stopped after 600 seconds").contains("stopped"));
        assert_eq!(
            project_path("/home/bot/work/", "widgets"),
            "/home/bot/work/widgets"
        );
    }

    #[test]
    fn a_schedule_runs_as_a_task_of_its_own_and_never_twice_at_once() {
        let root = scratch("clock");
        let (home, state) = (root.join("me"), root.join("state"));
        let fake = Arc::new(Fake {
            state: state.clone(),
            ..Fake::default()
        });
        let bot = Bot::start(
            Box::new(Arc::clone(&fake)),
            state.clone(),
            home.to_string_lossy().into_owned(),
        );
        let ask = ScheduleAsk {
            name: "Brief".into(),
            when: json!({"every": "hours", "hours": 3}),
            prompt: "Write my brief".into(),
            ..ScheduleAsk::default()
        };
        bot.schedule(&ask, "phone").unwrap();
        let s = bot.schedules()[0].clone();
        assert_eq!((s.by.as_str(), s.tz.as_str(), s.on), ("phone", "UTC", true));
        // Kept on the disk, as the ledger is.
        assert_eq!(load_schedules(&state).unwrap().list, bot.schedules());
        bot.schedule_run(&s.id, "phone").unwrap();
        let ran = bot.schedules()[0].clone();
        assert!(ran.last > 0);
        assert_eq!(ran.next, s.next);
        let t = until(&bot, &ran.last_intent, |t| t.state == State::Working);
        assert_eq!(t.by, format!("schedule:{}", s.id));
        // Nobody asked just now, so its session never waits on the human.
        let unattended = |session: &str| {
            let started = lock(&fake.started);
            let at = session
                .strip_prefix('s')
                .and_then(|n| n.parse::<usize>().ok())
                .unwrap();
            started[at - 1].0.unattended
        };
        assert!(unattended(&t.session));
        assert!(bot.schedule_run(&s.id, "phone").is_err());
        bot.schedule_remove(&s.id, "phone").unwrap();
        assert!(bot.schedules().is_empty());
        let audit = fs::read_to_string(state.join(bot::AUDIT_FILE)).unwrap();
        for outcome in ["schedule set", "schedule run", "schedule removed"] {
            assert!(audit.contains(outcome), "{outcome}");
        }
    }

    #[test]
    fn a_home_task_runs_in_the_home_and_lists_its_folder() {
        let root = scratch("home");
        let (home, state) = (root.join("me"), root.join("state"));
        let home_text = home.to_string_lossy().into_owned();
        let fake = Arc::new(Fake {
            state: state.clone(),
            ..Fake::default()
        });
        let bot = Bot::start(Box::new(Arc::clone(&fake)), state, home_text.clone());
        let tasked = bot.task(&ask("h1", "", "Find a dentist"), "phone").unwrap();
        assert_eq!((tasked.kind, tasked.branch.as_str()), (Kind::Files, ""));
        until(&bot, "h1", |t| t.state == State::Working);
        let folder = home.join("out").join("find-a-dentist");
        assert!(folder.is_dir());
        assert_eq!(lock(&fake.started)[0].0.cwd, home);
        assert_eq!(lock(&fake.started)[0].0.tree, None);
        fs::write(folder.join("dentists.md"), "three").unwrap();
        bot.hear("s1", Heard::Stopped);
        let done = until(&bot, "h1", |t| t.state == State::Done);
        assert_eq!(
            done.files,
            [File {
                name: "dentists.md".into(),
                size: 5
            }]
        );
        assert_eq!(done.turn, 1);
        // The phones are told, with the task's title and its reply.
        let end = Instant::now() + Duration::from_secs(10);
        while lock(&fake.words).is_empty() && Instant::now() < end {
            thread::sleep(Duration::from_millis(20));
        }
        let word = lock(&fake.words)[0].clone();
        assert_eq!(word.kind, bot::Note::Done);
        assert_eq!(
            (
                word.intent.as_str(),
                word.session.as_str(),
                word.project.as_str()
            ),
            ("h1", "s1", "")
        );
        assert_eq!(
            (word.title.as_str(), word.reply.as_str()),
            ("Find a dentist", "I did it.")
        );
        // The session ending leaves it done, and over.
        bot.gone("s1", false);
        assert!(until(&bot, "h1", |t| t.over()).state == State::Done);
        // A folder that is there is not written into by the next task.
        let next = bot.task(&ask("h2", "", "Find a dentist"), "phone").unwrap();
        assert_eq!(next.id, "");
        let second = until(&bot, "h2", |t| t.state == State::Working);
        assert_eq!(second.out, "out/find-a-dentist-2");
    }

    /// A sensor in `home` that prints `say` and exits `code`.
    fn a_sensor(home: &Path, name: &str, code: i32, say: &str) -> String {
        let dir = home.join(bot_sensor::DIR);
        fs::create_dir_all(&dir).unwrap();
        #[cfg(windows)]
        let (file, text) = (
            format!("{name}.cmd"),
            format!("@echo {say}\r\n@exit /b {code}\r\n"),
        );
        #[cfg(not(windows))]
        let (file, text) = (
            name.to_string(),
            format!("#!/bin/sh\necho '{say}'\nexit {code}\n"),
        );
        let path = dir.join(&file);
        fs::write(&path, text).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        }
        format!("{}/{}/{file}", home.to_string_lossy(), bot_sensor::DIR)
    }

    /// Waits for the run of sensor `id` asked for to be over.
    fn ran(bot: &Bot, id: &str) -> Sensor {
        let end = Instant::now() + Duration::from_secs(30);
        loop {
            let s = bot.sensor(id).unwrap();
            if !lock(&bot.0.sensing).contains(id) {
                return s;
            }
            assert!(Instant::now() < end, "never ran: {s:?}");
            thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn a_tasks_session_adds_a_sensor_that_fires_once_and_then_cools_down() {
        let root = scratch("sensor");
        let (home, state) = (root.join("me"), root.join("state"));
        let fake = Arc::new(Fake {
            state: state.clone(),
            ..Fake::default()
        });
        let bot = Bot::start(
            Box::new(Arc::clone(&fake)),
            state.clone(),
            home.to_string_lossy().into_owned(),
        );
        bot.task(&ask("h1", "", "Watch the site"), "phone").unwrap();
        until(&bot, "h1", |t| t.state == State::Working);
        // The human's own task may wait on them.
        assert!(!lock(&fake.started)[0].0.unattended);
        let path = a_sensor(&home, "errors", 1, "errors at 12 percent");
        let asked = bot.request(
            "s1",
            &json!({"kind": "sensor", "name": "Errors", "every": 5,
            "path": path, "prompt": "Find out why"}),
        );
        assert_eq!(asked["ok"], json!(true), "{asked}");
        let s = bot.sensors()[0].clone();
        let id = s["id"].as_str().unwrap().to_string();
        assert_eq!(
            (&s["by"], &s["every"], &s["cooldown"]),
            (&json!("bot:h1"), &json!(5), &json!(120))
        );
        let words = lock(&fake.words).clone();
        assert!(
            words
                .iter()
                .any(|w| w.title == "The bot added a sensor: Errors, every 5 min"),
            "{words:?}"
        );
        // Nothing outside the sensors' folder, and only a task's session.
        let outside = bot.request(
            "s1",
            &json!({"kind": "sensor", "name": "X", "every": 5,
            "path": "/usr/bin/true", "prompt": "Go"}),
        );
        assert_eq!(outside["ok"], json!(false));
        let stranger = bot.request(
            "s9",
            &json!({"kind": "sensor", "name": "X", "every": 5,
            "path": path, "prompt": "Go"}),
        );
        assert_eq!(stranger["ok"], json!(false));
        // It says look: one task, by the sensor, with what it printed.
        bot.sensor_run(&id, "phone").unwrap();
        let s = ran(&bot, &id);
        assert_eq!(
            (s.last_result, s.last_reason.as_str()),
            (Some(bot_sensor::Outcome::Fired), "errors at 12 percent")
        );
        let t = until(&bot, &s.last_intent, |t| t.state == State::Working);
        assert_eq!(t.by, format!("sensor:{id}"));
        assert!(lock(&fake.started).last().unwrap().0.unattended);
        assert!(t.prompt.contains("Find out why") && t.prompt.contains("errors at 12 percent"));
        // Again while that task works: run, but no second task.
        let fired_at = s.fired_at;
        bot.sensor_run(&id, "phone").unwrap();
        let again = ran(&bot, &id);
        assert_eq!(again.fired_at, fired_at);
        let by_it = |l: &Ledger| {
            l.tasks
                .iter()
                .filter(|t| t.by == format!("sensor:{id}"))
                .count()
        };
        assert_eq!(by_it(&lock(&bot.0.ledger)), 1);
        // The session switches it off, and the human removes it.
        let off = bot.request("s1", &json!({"kind": "sensor_off", "id": id}));
        assert_eq!(off["ok"], json!(true), "{off}");
        assert_eq!(bot.sensors()[0]["on"], json!(false));
        bot.sensor_remove(&id, "phone").unwrap();
        assert!(bot.sensors().is_empty());
        assert!(load_sensors(&state).unwrap().list.is_empty());
        let audit = fs::read_to_string(state.join(bot::AUDIT_FILE)).unwrap();
        for outcome in [
            "sensor set",
            "sensor run",
            "sensor fired",
            "sensor skipped",
            "sensor off",
            "sensor removed",
        ] {
            assert!(
                audit.contains(&format!("\"outcome\":\"{outcome}\"")),
                "{outcome}: {audit}"
            );
        }
    }

    #[test]
    fn three_errors_switch_a_sensor_off_and_the_human_is_told() {
        let root = scratch("sensor-errors");
        let (home, state) = (root.join("me"), root.join("state"));
        let fake = Arc::new(Fake {
            state: state.clone(),
            ..Fake::default()
        });
        let bot = Bot::start(
            Box::new(Arc::clone(&fake)),
            state.clone(),
            home.to_string_lossy().into_owned(),
        );
        let path = a_sensor(&home, "broken", 3, "no");
        let ask = SensorAsk {
            name: "Broken".into(),
            every: 5,
            path,
            prompt: "Look".into(),
            ..SensorAsk::default()
        };
        let home_text = home.to_string_lossy().into_owned();
        let id = bot
            .sensed(|s| bot_sensor::add(s, &ask, &home_text, "phone", 1))
            .unwrap()
            .id;
        for n in 1..=3 {
            bot.sensor_run(&id, "phone").unwrap();
            let s = ran(&bot, &id);
            assert_eq!(
                (s.last_result, s.errors),
                (Some(bot_sensor::Outcome::Error), n)
            );
            assert!(s.last_reason.contains("exited 3"), "{}", s.last_reason);
        }
        assert!(!bot.sensor(&id).unwrap().on);
        let words = lock(&fake.words).clone();
        assert!(
            words
                .iter()
                .any(|w| w.title == "A sensor was switched off: Broken"),
            "{words:?}"
        );
        let audit = fs::read_to_string(state.join(bot::AUDIT_FILE)).unwrap();
        assert_eq!(audit.matches("sensor error").count(), 3, "{audit}");
        assert!(audit.contains("sensor switched off"), "{audit}");
    }

    #[test]
    fn a_tasks_session_queues_a_follow_on_task_and_the_human_is_told() {
        let root = scratch("request");
        let (home, state) = (root.join("me"), root.join("state"));
        let fake = Arc::new(Fake {
            state: state.clone(),
            ..Fake::default()
        });
        let bot = Bot::start(
            Box::new(Arc::clone(&fake)),
            state.clone(),
            home.to_string_lossy().into_owned(),
        );
        bot.task(&ask("h1", "", "Find a dentist"), "phone").unwrap();
        until(&bot, "h1", |t| t.state == State::Working);
        let asked = bot.request(
            "s1",
            &json!({"kind": "task", "prompt": "Book the best one"}),
        );
        assert_eq!(asked["ok"], json!(true), "{asked}");
        let text = asked["text"].as_str().unwrap();
        assert!(text.contains("Book the best one"), "{text}");
        let queued = lock(&bot.0.ledger)
            .tasks
            .iter()
            .find(|t| t.by == "bot:h1")
            .cloned()
            .expect("queued by its task");
        assert_eq!(queued.depth, 1);
        let words = lock(&fake.words).clone();
        assert!(
            words
                .iter()
                .any(|w| w.title == "The bot queued: Book the best one"),
            "{words:?}"
        );
        // A project only on a bot whose sessions are another user's, a
        // task only in a registered project, and nobody but a task's
        // session.
        let refused = bot.request("s1", &json!({"kind": "project", "repo": "acme/widgets"}));
        assert_eq!(refused["ok"], json!(false));
        let refused = bot.request(
            "s1",
            &json!({"kind": "task", "project": "widgets", "prompt": "Go"}),
        );
        assert!(refused["text"]
            .as_str()
            .unwrap()
            .contains("not a registered project"));
        let refused = bot.request("s9", &json!({"kind": "task", "prompt": "Go"}));
        assert_eq!(refused["ok"], json!(false));
        let refused = bot.request("s1", &json!({"kind": "merge"}));
        assert_eq!(refused["ok"], json!(false));
        let audit = fs::read_to_string(state.join(bot::AUDIT_FILE)).unwrap_or_default();
        let end = Instant::now() + Duration::from_secs(10);
        let mut audit = audit;
        while !audit.contains("requested task") && Instant::now() < end {
            thread::sleep(Duration::from_millis(20));
            audit = fs::read_to_string(state.join(bot::AUDIT_FILE)).unwrap_or_default();
        }
        assert!(audit.contains("\"outcome\":\"requested task\""), "{audit}");
        assert_eq!(
            audit.matches("\"outcome\":\"request refused\"").count(),
            4,
            "{audit}"
        );
        assert!(audit.contains("session:s9"), "{audit}");
    }

    #[test]
    fn the_owners_the_human_trusts_are_kept_once_each() {
        let state = scratch("owners");
        assert!(owners(&state).is_empty());
        assert_eq!(add_owner(&state, "acme"), Ok(true));
        assert_eq!(add_owner(&state, "ACME"), Ok(false));
        assert_eq!(add_owner(&state, "globex"), Ok(true));
        assert!(add_owner(&state, "a/b").is_err());
        assert_eq!(owners(&state), vec!["acme", "globex"]);
        let words = |w: &[&str]| w.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(
            command(&words(&["owners", "add", "acme"])),
            Ok(Said::OwnersAdd {
                owner: "acme".into()
            })
        );
        assert_eq!(command(&words(&["owners", "list"])), Ok(Said::OwnersList));
        assert!(command(&words(&["owners", "add", "../x"])).is_err());
    }

    #[test]
    fn first_words_wait_for_the_session_to_draw_not_for_a_hook() {
        let root = scratch("drawn");
        let state = root.join("state");
        let fake = Arc::new(Fake {
            state: state.clone(),
            ..Fake::default()
        });
        let bot = Bot::start(Box::new(Arc::clone(&fake)), state, String::new());
        // Kept before it draws, typed once it does.
        bot.first_words("s1", "Hello".into());
        // Drawn before its words were kept, typed at once.
        bot.drawn("s2");
        bot.first_words("s2", "There".into());
        bot.drawn("s1");
        let end = Instant::now() + FIRST_AFTER + Duration::from_secs(10);
        while lock(&fake.typed).len() < 4 && Instant::now() < end {
            thread::sleep(Duration::from_millis(20));
        }
        let typed = lock(&fake.typed).clone();
        let to = |s: &str| -> Vec<Vec<u8>> {
            typed
                .iter()
                .filter(|t| t.0 == s)
                .map(|t| t.1.clone())
                .collect()
        };
        assert_eq!(to("s1"), [b"Hello".to_vec(), b"\r".to_vec()]);
        assert_eq!(to("s2"), [b"There".to_vec(), b"\r".to_vec()]);
        // Drawing is not hearing: a session that never speaks still fails.
        assert!(lock(&bot.0.heard).is_empty());
    }

    #[test]
    fn a_branch_the_project_has_is_met_at_the_launch_not_on_the_serving_thread() {
        let root = scratch("taken");
        let (repo, state) = (root.join("widgets"), root.join("state"));
        fs::create_dir_all(&repo).unwrap();
        sh(&repo, &["init", "--quiet", "-b", "main"]);
        sh(
            &repo,
            &["commit", "--quiet", "--allow-empty", "-m", "first"],
        );
        sh(&repo, &["branch", "bot/fix-it"]);
        let project = repo.to_string_lossy().into_owned();
        let fake = Arc::new(Fake {
            projects: vec![project.clone()],
            state: state.clone(),
            ..Fake::default()
        });
        let bot = Bot::start(Box::new(Arc::clone(&fake)), state, String::new());
        // Answered from the ledger alone, with the name it would have.
        let tasked = bot.task(&ask("i1", &project, "Fix it"), "pc").unwrap();
        assert_eq!(tasked.branch, "bot/fix-it");
        // The launch meets the branch and works on a free one.
        let task = until(&bot, "i1", |t| t.state == State::Working);
        assert_eq!(task.branch, "bot/fix-it-2");
        let tree = PathBuf::from(tree_folder(&project, "bot/fix-it-2"));
        assert_eq!(
            sh(&tree, &["branch", "--show-current"]).trim(),
            "bot/fix-it-2"
        );
        let started = lock(&fake.started);
        assert!(started[0].0.args[2].contains("`bot/fix-it-2`"));
    }

    /// A host whose start never comes back as it should.
    struct Broken;

    impl Host for Broken {
        fn start(&self, _start: Start) -> Result<String, String> {
            panic!("the launch thread dies");
        }
        fn type_in(&self, _session: &str, _bytes: &[u8]) -> bool {
            false
        }
        fn end(&self, _session: &str) {}
        fn live(&self) -> Vec<String> {
            Vec::new()
        }
        fn offers(&self) -> Offers {
            Offers::default()
        }
        fn session(&self, _id: &str) -> Option<Told> {
            None
        }
        fn flags(&self) -> bool {
            true
        }
    }

    #[test]
    fn a_launch_thread_that_dies_leaves_no_task_starting() {
        let root = scratch("broken-launch");
        let home = root.join("me").to_string_lossy().into_owned();
        let bot = Bot::start(Box::new(Broken), root.join("state"), home);
        bot.task(&ask("h1", "", "Find a dentist"), "pc").unwrap();
        let task = until(&bot, "h1", |t| t.state != State::Starting);
        assert_eq!(task.state, State::Failed);
        assert!(
            task.reply.contains("stopped before it said"),
            "{}",
            task.reply
        );
    }

    #[test]
    fn a_ledger_that_does_not_read_takes_no_task() {
        let state = scratch("broken");
        fs::write(state.join(bot::FILE), "{\"tasks\":").unwrap();
        let bot = Bot::start(
            Box::new(Arc::new(Fake::default())),
            state.clone(),
            String::new(),
        );
        let refused = bot.task(&ask("i1", "", "Do it"), "pc").unwrap_err();
        assert!(refused.contains("does not read"), "{refused}");
        assert!(bot.hold(true, "pc").is_err());
        // The file is left for a person to mend.
        assert_eq!(
            fs::read_to_string(state.join(bot::FILE)).unwrap(),
            "{\"tasks\":"
        );
    }
}
