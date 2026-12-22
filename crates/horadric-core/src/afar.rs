//! Sessions on a brother, as this PC sees them: the client's half of
//! Town Portal protocol v3 (`docs/PORTAL.md`). A brother's sessions join
//! the registry under ids of their own, in clusters of their own, and
//! their panes are drawn from the raw output the brother streams. Pure:
//! the link, the grid and the clock are the caller's.
//!
//! Where the key comes from is not this file's business: a phone's
//! pairing ticket now, the key two joined brothers share later. Either
//! way the link is sealed the same and speaks the same messages.

use std::collections::{HashMap, HashSet};
use std::time::{Duration, SystemTime};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::agent::Agent;
use crate::bot;
use crate::session::{Phase, Session, WaitReason};

/// What a cluster key of a brother's project starts with. A local key is
/// a folder, so it never does.
const KEY_PREFIX: &str = "brother:";

/// The protocol this client speaks.
pub const VERSION: u64 = 3;

/// The cluster key of `project` on the brother keyed `brother` (see
/// [`OnBrother::id`]). Its own key even for a repository this PC has too:
/// they are two working trees.
pub fn key(brother: &str, project: &str) -> String {
    format!("{KEY_PREFIX}{}/{project}", brother.replace('/', " "))
}

/// The brother and project of a cluster key, None for a local one.
pub fn split_key(key: &str) -> Option<(&str, &str)> {
    key.strip_prefix(KEY_PREFIX)?.split_once('/')
}

/// What a brother's cluster is titled: the project, then where it lives.
pub fn title(brother: &str, project: &str) -> String {
    format!("{project} \u{b7} {brother}")
}

/// The id a brother's session has here. Its own id may be one a local
/// session has too, so the brother's key is part of it.
pub fn local_id(brother: &str, id: &str) -> String {
    format!("{id}@{brother}")
}

/// The id on the brother of a session shown here, given whose it is.
pub fn remote_id<'a>(local: &'a str, brother: &str) -> Option<&'a str> {
    local.strip_suffix(brother)?.strip_suffix('@')
}

/// A pairing link, the ticket a phone trades for its key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ticket {
    pub relay: String,
    pub id: String,
    pub key: String,
    /// Unix seconds it is good until.
    pub until: u64,
    pub name: String,
}

/// Reads `https://.../#r=<relay>&id=<id>&p=<ticket>&x=<until>&n=<name>`.
pub fn ticket(link: &str) -> Option<Ticket> {
    let (_, fragment) = link.split_once('#')?;
    let mut fields: HashMap<&str, String> = HashMap::new();
    for part in fragment.split('&') {
        let (k, v) = part.split_once('=')?;
        fields.insert(k, uri_decode(v)?);
    }
    let field = |k: &str| fields.get(k).cloned().filter(|v| !v.is_empty());
    Some(Ticket {
        relay: field("r")?,
        id: field("id")?,
        key: field("p")?,
        until: field("x")?.parse().ok()?,
        name: field("n").unwrap_or_default(),
    })
}

fn uri_decode(s: &str) -> Option<String> {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' => {
                let hex = std::str::from_utf8(bytes.get(i + 1..i + 3)?).ok()?;
                out.push(u8::from_str_radix(hex, 16).ok()?);
                i += 3;
            }
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8(out).ok()
}

/// The key a Linux node goes by here: its name, which `nodes.json` keeps
/// unique, marked so it is never a PC's relay id, and without the `@` and
/// `/` that ids and cluster keys are split at.
pub fn node_key(name: &str) -> String {
    format!("node-{}", name.replace(['@', '/'], "-"))
}

/// The brother a Linux node reached over `ssh` is, by what its hello says
/// of itself: its relay id, when this machine holds that brother under the
/// very key the hello names (`held`, id to public key). Then the node and
/// that brother are one machine, shown once. A hello naming an id held
/// under another key is no one this machine knows.
pub fn folds_into(
    hello: &Value,
    held: &std::collections::BTreeMap<String, String>,
) -> Option<String> {
    let id = hello.get("id")?.as_str()?;
    let key = hello.get("key")?.as_str()?;
    (!key.is_empty() && held.get(id).map(String::as_str) == Some(key)).then(|| id.to_string())
}

/// What brother `peer` lists that is its to show: a session the roster says
/// another brother owns now (taken over or handed on while `peer` was
/// silent, its last list still kept) is shown there and not here too, but
/// one another brother made up under the same id never hides `peer`'s.
/// `relay` says `peer` is a brother of the roster at all; a node reached
/// only over `ssh` is not, and its list stands as it is.
pub fn shown_list(
    list: &[Entry],
    peer: &str,
    roster: &crate::brotherhood::Roster,
    relay: bool,
) -> Vec<Entry> {
    list.iter()
        .filter(|e| !relay || !crate::mesh::shown_elsewhere(roster, &e.id, peer))
        .cloned()
        .collect()
}

/// The names to show for brothers, `(key, name)`, so two that share a name
/// are told apart: each of those gets the start of its key beside it.
pub fn distinct_names(named: &[(String, String)]) -> Vec<(String, String)> {
    named
        .iter()
        .map(|(key, name)| {
            let shared = named.iter().any(|(k, n)| k != key && n == name);
            let shown = if shared {
                let tag: String = key.trim_start_matches("node-").chars().take(4).collect();
                format!("{name} ({tag})")
            } else {
                name.clone()
            };
            (key.clone(), shown)
        })
        .collect()
}

/// The URL a client dials for the PC with this id.
pub fn phone_url(relay: &str, id: &str) -> String {
    format!("{}/phone?id={id}", relay.trim_end_matches('/'))
}

/// One session in a brother's `sessions` list.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub id: String,
    pub name: String,
    pub project: String,
    pub phase: Phase,
    pub line: String,
    pub paused: bool,
    /// When it took its phase there, Unix seconds. None from a brother
    /// older than the field.
    pub since: Option<u64>,
    /// The agent it runs, None for a plain shell or another agent's
    /// session, which cannot be handed off. Claude Code from a brother
    /// older than the field.
    pub agent: Option<Agent>,
    /// Whether it has a conversation to carry on, which handing it off
    /// needs. True from a brother older than the field.
    pub talked: bool,
    /// It works in a worktree of its own there, so what it changed is its
    /// own to show on its tile. False from a brother older than the field.
    pub worktree: bool,
}

/// What one message from a brother says.
#[derive(Debug, Clone, PartialEq)]
pub enum Heard {
    /// The answer to hello: its name, whether this PC may type into it,
    /// and the version it speaks.
    Hello {
        name: String,
        control: bool,
        v: u64,
    },
    Sessions(Vec<Entry>),
    /// Its projects, (path, name), in its tiles' order.
    Projects(Vec<(String, String)>),
    Out {
        id: String,
        seq: u64,
        bytes: Vec<u8>,
        reset: bool,
    },
    Size {
        id: String,
        cols: u16,
        rows: u16,
    },
    Started {
        project: String,
        id: String,
    },
    Error {
        id: Option<String>,
        text: String,
    },
    /// What it says it is doing: awake, about to sleep, or leaving.
    State(crate::brotherhood::Said),
    /// Lore this PC lacks for `project`, the repository this PC named in
    /// its own `lore`: packed entries, b64url.
    Entries {
        project: Value,
        b64: String,
    },
    /// What it holds of the lore of `project`, its repository, by
    /// writing brother: said after hello by a node, which links to no one
    /// itself, so this PC sends it what it lacks.
    Lore {
        project: Value,
        have: Value,
    },
    /// Its accounts' limits, see [`crate::usage::usage_message`].
    Usage(Vec<crate::usage::Told>),
    /// It forgot this PC: the key opens nothing any more.
    Unpaired,
    Other,
}

/// Reads one message, opened.
pub fn hear(msg: &Value) -> Heard {
    let text = |k: &str| msg.get(k).and_then(Value::as_str).map(str::to_string);
    let num = |k: &str| msg.get(k).and_then(Value::as_u64);
    match msg.get("t").and_then(Value::as_str) {
        Some("hello") => Heard::Hello {
            name: text("brother").or_else(|| text("pc")).unwrap_or_default(),
            control: msg.get("control").and_then(Value::as_bool).unwrap_or(false),
            v: num("v").unwrap_or(1),
        },
        Some("sessions") => Heard::Sessions(
            msg.get("list")
                .and_then(Value::as_array)
                .map(|l| l.iter().filter_map(entry).collect())
                .unwrap_or_default(),
        ),
        Some("projects") => Heard::Projects(
            msg.get("list")
                .and_then(Value::as_array)
                .map(|l| {
                    l.iter()
                        .filter_map(|p| {
                            let path = p.get("path")?.as_str()?;
                            let name = p.get("name")?.as_str()?;
                            Some((path.to_string(), name.to_string()))
                        })
                        .collect()
                })
                .unwrap_or_default(),
        ),
        Some("out") => match (text("id"), num("seq")) {
            (Some(id), Some(seq)) => Heard::Out {
                id,
                seq,
                bytes: text("b64")
                    .and_then(|b| crate::portal::unb64url(&b))
                    .unwrap_or_default(),
                reset: msg.get("reset").and_then(Value::as_bool).unwrap_or(false),
            },
            _ => Heard::Other,
        },
        Some("size") => match (text("id"), num("cols"), num("rows")) {
            (Some(id), Some(cols), Some(rows)) if cols > 0 && rows > 0 => Heard::Size {
                id,
                cols: cols.min(u16::MAX as u64) as u16,
                rows: rows.min(u16::MAX as u64) as u16,
            },
            _ => Heard::Other,
        },
        Some("started") => match (text("project"), text("id")) {
            (Some(project), Some(id)) => Heard::Started { project, id },
            _ => Heard::Other,
        },
        Some("error") => Heard::Error {
            id: text("id"),
            text: text("text").unwrap_or_default(),
        },
        Some("usage") => Heard::Usage(crate::usage::told(msg)),
        Some("state") => match msg.get("state").cloned().map(serde_json::from_value) {
            Some(Ok(said)) => Heard::State(said),
            _ => Heard::Other,
        },
        Some("entries") => match (msg.get("project"), text("b64")) {
            (Some(project), Some(b64)) if !project.is_null() && !b64.is_empty() => Heard::Entries {
                project: project.clone(),
                b64,
            },
            _ => Heard::Other,
        },
        Some("lore") => match msg.get("project") {
            Some(project) if !project.is_null() => Heard::Lore {
                project: project.clone(),
                have: msg.get("have").cloned().unwrap_or(Value::Null),
            },
            _ => Heard::Other,
        },
        Some("unpaired") => Heard::Unpaired,
        _ => Heard::Other,
    }
}

fn entry(v: &Value) -> Option<Entry> {
    let text = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    let id = text("id");
    if id.is_empty() {
        return None;
    }
    let paused = v.get("paused").and_then(Value::as_bool).unwrap_or(false);
    let ask = v
        .get("ask")
        .and_then(|a| a.get("kind"))
        .and_then(Value::as_str);
    let phase = match (paused, text("phase").as_str()) {
        (true, _) => Phase::Paused,
        (_, "working") => Phase::Working,
        (_, "waiting") if ask == Some("permission") => Phase::Waiting(WaitReason::Permission),
        (_, "waiting") => Phase::Waiting(WaitReason::Input),
        (_, "ended") => Phase::Ended,
        _ => Phase::Idle,
    };
    Some(Entry {
        id,
        name: text("name"),
        project: text("project"),
        phase,
        line: text("line"),
        paused,
        since: v.get("since").and_then(Value::as_u64).filter(|s| *s > 0),
        // An older brother may still run another agent's session, which
        // cannot be handed to Claude, so it is taken like a shell's.
        agent: match (
            v.get("shell").and_then(Value::as_bool),
            v.get("agent").and_then(Value::as_str),
        ) {
            (Some(true), _) => None,
            (_, None | Some("claude")) => Some(Agent::Claude),
            _ => None,
        },
        talked: v.get("talked").and_then(Value::as_bool).unwrap_or(true),
        worktree: v.get("worktree").and_then(Value::as_bool).unwrap_or(false),
    })
}

/// Where a brother's session lives, on its tile.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OnBrother {
    /// The brother, by the key this PC knows it by: a PC's relay id, or a
    /// node's [`node_key`]. Two brothers may share a name, never a key, so
    /// ids and clusters go by this.
    pub id: String,
    /// The brother's name, as shown.
    pub name: String,
    /// The project's name there, which is its cluster.
    pub project: String,
    /// Whether the brother answers now. Out of reach, its tiles keep
    /// their last phase, dimmed.
    pub reach: bool,
    /// The cluster the tile keeps its place in when the session was handed
    /// to this brother from where it was shown before: None for one shown
    /// in the brother's own cluster.
    pub home: Option<String>,
}

impl OnBrother {
    /// The cluster the tile is in.
    pub fn cluster(&self) -> String {
        self.home
            .clone()
            .unwrap_or_else(|| key(&self.id, &self.project))
    }
}

/// A tile that went, kept a while so the same session arriving on
/// another brother takes its place rather than a new one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Left {
    /// Its cluster.
    pub home: String,
    /// Its place in that cluster's order.
    pub slot: Option<usize>,
    pub created: SystemTime,
    /// When it went.
    pub at: SystemTime,
}

/// How long a tile that went holds its place for the session to arrive
/// elsewhere, and how long one that arrived waits for the tile it was to
/// go: a handoff's two lists cross within its own 180 second limit.
pub const LEFT_FOR: Duration = Duration::from_secs(180);

/// The place the session `remote`, new on a brother, takes: that of the
/// tile it had until a moment ago, when one went within [`LEFT_FOR`]. Not
/// by name as well: a handoff renames it (the receiver names it after its
/// folder), and ids are only shared by sessions started in folders of one
/// name in the same second, which then also have to go and come together.
pub fn place_of<'a>(
    left: &'a HashMap<String, Left>,
    remote: &str,
    now: SystemTime,
) -> Option<&'a Left> {
    left.get(remote)
        .filter(|l| now.duration_since(l.at).is_ok_and(|d| d < LEFT_FOR))
}

/// Moves brother's tile `s`, which arrived a moment before the tile it
/// was went, into that tile's place. Nothing for one back in its own
/// brother's cluster.
pub fn take_place(s: &mut Session, left: &Left) {
    let Some(b) = s.brother.as_mut() else {
        return;
    };
    if left.home == key(&b.id, &b.project) || b.home.is_some() {
        return;
    }
    b.home = Some(left.home.clone());
    s.last_line = placed_line(&b.name, &s.last_line);
    s.created = left.created;
}

/// What a tile that kept its place says under its name: where the
/// session runs now, then what it does.
pub fn placed_line(name: &str, line: &str) -> String {
    if line.is_empty() {
        format!("on {name}")
    } else {
        format!("on {name}: {line}")
    }
}

/// The session a brother's entry is, here. `brother` is where it lives,
/// its `home` the place a tile that came from elsewhere keeps. `was` is
/// the tile as it stood, so a phase that did not change keeps its age and
/// its unread mark.
pub fn session(brother: &OnBrother, e: &Entry, was: Option<&Session>, now: SystemTime) -> Session {
    // The brother's clock says when, so a tile keeps its age when this
    // client starts again. Never later than now: the clocks may differ.
    let since = e
        .since
        .map(|secs| (SystemTime::UNIX_EPOCH + Duration::from_secs(secs)).min(now))
        .unwrap_or(now);
    let mut s = was.cloned().unwrap_or_else(|| {
        let mut s = Session::new(local_id(&brother.id, &e.id), e.name.clone(), "");
        s.since = since;
        s.created = since;
        s
    });
    s.name = e.name.clone();
    s.renamed = true;
    s.shell = e.agent.is_none();
    s.prompted = e.talked;
    // A phone hears a finished turn as idle, so done here is idle there.
    let same = s.phase == e.phase || (s.phase == Phase::Done && e.phase == Phase::Idle);
    if !same {
        // A turn that ended there is unread here too, as a local one is.
        s.unseen = e.phase == Phase::Idle && s.phase.mid_turn();
        s.phase = if s.unseen {
            Phase::Done
        } else {
            e.phase.clone()
        };
        s.since = since;
    } else if e.since.is_some() {
        s.since = since;
    }
    let home = was
        .and_then(|w| w.brother.as_ref())
        .and_then(|b| b.home.clone())
        .or_else(|| brother.home.clone())
        // Back where it was first shown, it is the brother's own again.
        .filter(|h| *h != key(&brother.id, &e.project));
    s.last_line = match home {
        Some(_) => placed_line(&brother.name, &e.line),
        None => e.line.clone(),
    };
    s.brother = Some(OnBrother {
        project: e.project.clone(),
        reach: true,
        home,
        ..brother.clone()
    });
    s
}

/// The project folder on the brother a name stands for, when its
/// projects list names one folder so. A name two folders share is not
/// guessed between.
pub fn project_path<'a>(projects: &'a [(String, String)], name: &str) -> Option<&'a str> {
    let mut found = projects.iter().filter(|(_, n)| n == name);
    let first = found.next()?;
    found.next().is_none().then_some(first.0.as_str())
}

/// The client's side of one link: the connection id the brother gave
/// and the count every message after hello carries, so the relay cannot
/// play one back.
#[derive(Debug, Default, Clone)]
pub struct Client {
    s: Option<String>,
    n: u64,
}

impl Client {
    /// The first message on a connection. It starts a new count.
    pub fn hello(&mut self) -> Value {
        self.s = None;
        self.n = 0;
        json!({"t": "hello", "v": VERSION, "kind": "brother"})
    }

    /// Takes the answer to hello's connection id.
    pub fn heard_hello(&mut self, answer: &Value) {
        self.s = answer.get("s").and_then(Value::as_str).map(str::to_string);
    }

    /// Whether hello has been answered on this connection.
    pub fn ready(&self) -> bool {
        self.s.is_some()
    }

    /// `msg` with the connection id and the next count, as every message
    /// after hello must be.
    pub fn stamp(&mut self, mut msg: Value) -> Value {
        if let (Some(s), Some(o)) = (&self.s, msg.as_object_mut()) {
            self.n += 1;
            o.insert("s".into(), json!(s));
            o.insert("n".into(), json!(self.n));
        }
        msg
    }
}

/// How an `out` fits the stream as drawn so far.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fit {
    /// Start a fresh terminal, then draw it.
    Reset,
    /// Draw it.
    Next,
    /// Already drawn: a repeat.
    Old,
    /// Something between was lost: ask for the stream again.
    Gap,
}

/// Where each attached stream has got to, by the brother's session id.
#[derive(Debug, Default, Clone)]
pub struct Streams {
    next: HashMap<String, u64>,
}

impl Streams {
    pub fn fit(&mut self, id: &str, seq: u64, len: usize, reset: bool) -> Fit {
        let end = seq + len as u64;
        if reset {
            self.next.insert(id.to_string(), end);
            return Fit::Reset;
        }
        match self.next.get_mut(id) {
            None => Fit::Gap,
            Some(next) if seq == *next => {
                *next = end;
                Fit::Next
            }
            Some(next) if end <= *next => Fit::Old,
            Some(_) => Fit::Gap,
        }
    }

    /// The stream stopped, or is asked for again from its start.
    pub fn forget(&mut self, id: &str) {
        self.next.remove(id);
    }

    pub fn clear(&mut self) {
        self.next.clear();
    }
}

/// Whether this machine takes in the lore entries a brother sent its
/// client. Entries are written into this machine's lore, which its agents
/// read with full rights, so taking them is acting on this machine, not
/// watching it: the rule is this machine's own control switch for that
/// brother, the one that lets it type here. A relay brother this machine
/// holds a key for counts only while it may control this machine, `held`
/// and `controls`; one it holds no key for (a PC through the phone door)
/// never does. A node reached over `ssh` and nothing else is the human's
/// own machine by their own ssh key, as trusted as a viewer is over its
/// own socket, and has no switch to read.
pub fn takes_entries(over_ssh: bool, held: bool, controls: bool) -> bool {
    if held {
        controls
    } else {
        over_ssh
    }
}

// The bot: a brother that takes tasks while its human is away
// (`docs/PORTAL.md`, "Protocol v3: the bot"). What the node decides is
// `crate::bot`; this is what a PC hears of it and says to it.

/// Whether a hello answer is a bot's. Nothing of the bot is sent to or
/// offered for a brother that did not say so: one that does not know the
/// messages ignores them without a word.
pub fn is_bot(hello: &Value) -> bool {
    hello
        .get(bot::HELLO)
        .and_then(Value::as_u64)
        .is_some_and(|v| v >= 1)
}

/// Whether a bot's hello says it takes projects and works on one branch
/// with its human (bot contract v2): `bot_project`, and `task` with
/// `base` or `context`, go only to a bot that said so.
pub fn is_cowork(hello: &Value) -> bool {
    is_bot(hello)
        && hello
            .get("cowork")
            .and_then(Value::as_u64)
            .is_some_and(|v| v >= 1)
}

/// What a home task's project is called, since it has none.
pub const HOME: &str = "Me";

/// One task in a bot's `tasks`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Task {
    pub intent: String,
    /// Its session's id there, empty while it has none.
    pub id: String,
    pub state: bot::State,
    /// A path there, empty for a home task.
    pub project: String,
    pub title: String,
    pub branch: String,
    pub kind: bot::Kind,
    pub files: Vec<bot::File>,
    pub reply: String,
    pub reply_cut: bool,
    pub turn: u32,
    pub by: String,
    /// When it took its state, Unix seconds by the bot's clock.
    pub at: u64,
    /// Its session is gone: nothing more can be said to it.
    pub ended: bool,
    /// The branch it started from, empty for the default.
    #[serde(default)]
    pub base: String,
    /// Its human pushed to its branch during the turn, so the bot's push
    /// was refused: a follow up rebases.
    #[serde(default)]
    pub behind: bool,
    /// Its branch on GitHub, empty when it has none there.
    #[serde(default)]
    pub branch_url: String,
}

/// A project registered on a bot with `bot_project`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BotProject {
    pub name: String,
    pub url: String,
    /// The path a `task` names to work there.
    pub project: String,
    /// The bot's copy of the remote: `none`, `cloning`, `ready` or
    /// `failed`.
    pub mirror: String,
    pub why: String,
}

/// A bot's `tasks` as last heard.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Tasks {
    pub hold: bool,
    pub usage: bool,
    pub list: Vec<Task>,
    #[serde(default)]
    pub projects: Vec<BotProject>,
    /// Its recurring tasks, `[]` from a bot whose hello did not say
    /// `"schedules":1`.
    #[serde(default)]
    pub schedules: Vec<Schedule>,
    /// Its sensors, `[]` from a bot whose hello did not say
    /// `"sensors":1`.
    #[serde(default)]
    pub sensors: Vec<Sensor>,
}

impl Tasks {
    /// Whether the bot takes nothing new now.
    pub fn held(&self) -> bool {
        self.hold || self.usage
    }
}

/// What a bot says that is the bot's own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BotHeard {
    Tasks(Tasks),
    /// A `task`, `task_say` or `task_stop` was taken.
    Tasked {
        intent: String,
        id: String,
        kind: bot::Kind,
        branch: String,
    },
    /// A `bot_project` was taken and the bot has its copy: a task names
    /// `project` to work there.
    Projected {
        name: String,
        url: String,
        project: String,
    },
    /// One of the bot's messages was not taken. `what` is its `t`, and
    /// `intent` is missing when the link may only watch. For a
    /// `bot_project` it is the project's name, for a `bot_schedule` and
    /// its kin the schedule's id.
    Refused {
        what: String,
        intent: Option<String>,
        text: String,
    },
    /// The whole of a session's last reply, asked for with `reply`.
    Reply {
        id: String,
        text: String,
    },
}

/// The messages a bot answers a controller's with.
const BOT_ASKS: [&str; 12] = [
    "task",
    "task_say",
    "task_stop",
    "bot_hold",
    "bot_project",
    "task_close",
    "bot_schedule",
    "bot_schedule_remove",
    "bot_schedule_run",
    "bot_sensor",
    "bot_sensor_remove",
    "bot_sensor_run",
];

/// Reads a bot's own message, None for any other. A task a newer bot
/// tells in a way this build does not read is left out, not guessed at.
pub fn hear_bot(msg: &Value) -> Option<BotHeard> {
    let text = |k: &str| msg.get(k).and_then(Value::as_str).map(str::to_string);
    let flag = |k: &str| msg.get(k).and_then(Value::as_bool).unwrap_or(false);
    match msg.get("t").and_then(Value::as_str)? {
        "tasks" => Some(BotHeard::Tasks(Tasks {
            hold: flag("hold"),
            usage: flag("usage"),
            list: msg
                .get("list")
                .and_then(Value::as_array)
                .map(|l| l.iter().filter_map(task).collect())
                .unwrap_or_default(),
            projects: msg
                .get("projects")
                .and_then(Value::as_array)
                .map(|l| l.iter().filter_map(bot_project).collect())
                .unwrap_or_default(),
            // One a newer bot tells in a way this build does not read is
            // left out, as a task is.
            schedules: msg
                .get("schedules")
                .and_then(Value::as_array)
                .map(|l| {
                    (l.iter())
                        .filter_map(|v| serde_json::from_value(v.clone()).ok())
                        .collect()
                })
                .unwrap_or_default(),
            sensors: listed(msg, "sensors"),
        })),
        "bot_projected" => Some(BotHeard::Projected {
            name: text("name").filter(|n| !n.is_empty())?,
            url: text("url").unwrap_or_default(),
            project: text("project").filter(|p| !p.is_empty())?,
        }),
        "tasked" => Some(BotHeard::Tasked {
            intent: text("intent").filter(|i| !i.is_empty())?,
            id: text("id").unwrap_or_default(),
            kind: kind(msg),
            branch: text("branch").unwrap_or_default(),
        }),
        "error" => {
            let what = text("for").filter(|w| BOT_ASKS.contains(&w.as_str()))?;
            let named = match what.as_str() {
                "bot_project" => "name",
                w if w.starts_with("bot_schedule") || w.starts_with("bot_sensor") => "id",
                _ => "intent",
            };
            Some(BotHeard::Refused {
                what,
                intent: text(named).filter(|i| !i.is_empty()),
                text: text("text").unwrap_or_default(),
            })
        }
        "reply" => Some(BotHeard::Reply {
            id: text("id").filter(|i| !i.is_empty())?,
            text: text("text")?,
        }),
        _ => None,
    }
}

/// The entries of list `k` this build reads; one a newer bot tells in a
/// way it does not is left out, as a task is.
fn listed<T: serde::de::DeserializeOwned>(msg: &Value, k: &str) -> Vec<T> {
    (msg.get(k).and_then(Value::as_array))
        .map(|l| {
            (l.iter())
                .filter_map(|v| serde_json::from_value(v.clone()).ok())
                .collect()
        })
        .unwrap_or_default()
}

fn kind(v: &Value) -> bot::Kind {
    v.get("kind")
        .cloned()
        .and_then(|k| serde_json::from_value(k).ok())
        .unwrap_or(bot::Kind::None)
}

fn task(v: &Value) -> Option<Task> {
    let text = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    let flag = |k: &str| v.get(k).and_then(Value::as_bool).unwrap_or(false);
    let intent = text("intent");
    if intent.is_empty() {
        return None;
    }
    Some(Task {
        intent,
        id: text("id"),
        state: serde_json::from_value(v.get("state")?.clone()).ok()?,
        project: text("project"),
        title: text("title"),
        branch: text("branch"),
        kind: kind(v),
        files: v
            .get("files")
            .cloned()
            .and_then(|f| serde_json::from_value(f).ok())
            .unwrap_or_default(),
        reply: text("reply"),
        reply_cut: flag("reply_cut"),
        turn: v.get("turn").and_then(Value::as_u64).unwrap_or(0) as u32,
        by: text("by"),
        at: v.get("at").and_then(Value::as_u64).unwrap_or(0),
        ended: flag("ended"),
        base: text("base"),
        behind: flag("behind"),
        branch_url: text("branch_url"),
    })
}

fn bot_project(v: &Value) -> Option<BotProject> {
    let text = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    let name = text("name");
    if name.is_empty() {
        return None;
    }
    Some(BotProject {
        name,
        url: text("url"),
        project: text("project"),
        mirror: text("mirror"),
        why: text("why"),
    })
}

/// An intent for one press of the human's: the moment and a count the
/// caller keeps, so two presses in one millisecond still differ.
pub fn intent(millis: u64, count: u64) -> String {
    format!("pc-{millis:x}-{count:x}")
}

/// `task`: a home task when `project` is None or empty.
pub fn task_message(
    intent: &str,
    project: Option<&str>,
    prompt: &str,
    model: Option<&str>,
) -> Value {
    told(bot::Heard::Task(bot::Ask {
        intent: intent.to_string(),
        project: project.unwrap_or("").to_string(),
        prompt: prompt.to_string(),
        model: model.map(str::to_string).filter(|m| !m.trim().is_empty()),
        base: String::new(),
        context: String::new(),
    }))
}

/// `task_say`: more words for the task of `intent`, its own intent.
pub fn say_message(intent: &str, text: &str) -> Value {
    told(bot::Heard::TaskSay(bot::SayAsk {
        intent: intent.to_string(),
        text: text.to_string(),
    }))
}

/// `task_stop`.
pub fn stop_message(intent: &str) -> Value {
    told(bot::Heard::TaskStop(bot::StopAsk {
        intent: intent.to_string(),
    }))
}

/// `bot_hold`.
pub fn hold_message(on: bool) -> Value {
    told(bot::Heard::BotHold(bot::HoldAsk { on }))
}

// `task_close` is built by hand rather than through `bot::Heard`, so the
// PC's half does not wait on the node's: the shape is the contract.

/// `task_close` for one task: stopped first when it runs, its session
/// ended when it is over, and gone from the next `tasks`.
pub fn close_message(intent: &str) -> Value {
    serde_json::json!({"t": "task_close", "intent": intent})
}

/// `task_close` for every task that is over.
pub fn close_finished_message() -> Value {
    serde_json::json!({"t": "task_close", "finished": true})
}

/// Whether a task is over: what "Close finished tasks" takes.
pub fn finished(t: &Task) -> bool {
    matches!(
        t.state,
        bot::State::Done | bot::State::Failed | bot::State::Stopped
    )
}

/// Whether closing a task asks first: one still at work, or waiting on
/// its human, loses that work, while one that is over only leaves view.
pub fn close_asks(t: &Task) -> bool {
    !finished(t)
}

// Schedules: tasks a bot starts by itself on a rhythm. Built by hand as
// `task_close` is, so the PC's half does not wait on the node's: the
// shape is the contract.

/// Whether a bot's hello says it keeps schedules. None is shown for or
/// sent to a bot that did not say so: it would ignore them without a word.
pub fn is_schedules(hello: &Value) -> bool {
    is_bot(hello)
        && hello
            .get("schedules")
            .and_then(Value::as_u64)
            .is_some_and(|v| v >= 1)
}

/// When a schedule runs, as a bot tells it. `at` is "HH:MM" in the
/// schedule's own zone, `day` is "mon" to "sun".
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "every", rename_all = "snake_case")]
pub enum When {
    Day { at: String },
    Weekdays { at: String },
    Week { day: String, at: String },
    Hours { hours: u32 },
}

/// One recurring task of a bot's.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Schedule {
    pub id: String,
    pub name: String,
    pub when: When,
    /// The IANA zone `at` is in.
    #[serde(default)]
    pub tz: String,
    pub prompt: String,
    /// A path there, None or empty for a home task.
    #[serde(default)]
    pub project: Option<String>,
    #[serde(default)]
    pub on: bool,
    /// The next run and the last, Unix seconds, 0 for none.
    #[serde(default)]
    pub next: u64,
    #[serde(default)]
    pub last: u64,
    #[serde(default)]
    pub last_intent: String,
    /// A human, or `bot:<intent>` when a task of the bot's made it.
    #[serde(default)]
    pub by: String,
}

impl Schedule {
    /// Whether a task of the bot's made it rather than a human.
    pub fn by_bot(&self) -> bool {
        self.by.starts_with("bot:")
    }

    /// The schedule as it would be sent again, to change one thing of it.
    pub fn draft(&self) -> ScheduleDraft {
        ScheduleDraft {
            id: Some(self.id.clone()),
            name: self.name.clone(),
            when: self.when.clone(),
            tz: self.tz.clone(),
            prompt: self.prompt.clone(),
            project: self.project.clone().filter(|p| !p.is_empty()),
            on: Some(self.on),
        }
    }
}

/// A `bot_schedule` to send: a new schedule when `id` is None, else the
/// whole of the one it names, replaced.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScheduleDraft {
    pub id: Option<String>,
    pub name: String,
    pub when: When,
    /// Empty leaves the zone to the bot.
    pub tz: String,
    pub prompt: String,
    pub project: Option<String>,
    pub on: Option<bool>,
}

/// `bot_schedule`.
pub fn schedule_message(d: &ScheduleDraft) -> Value {
    let mut msg = json!({"t": "bot_schedule", "name": d.name, "when": d.when, "prompt": d.prompt});
    if let Some(id) = d.id.as_deref().filter(|i| !i.is_empty()) {
        msg["id"] = Value::from(id);
    }
    if !d.tz.is_empty() {
        msg["tz"] = Value::from(d.tz.as_str());
    }
    if let Some(project) = d.project.as_deref().filter(|p| !p.is_empty()) {
        msg["project"] = Value::from(project);
    }
    if let Some(on) = d.on {
        msg["on"] = Value::from(on);
    }
    msg
}

/// `bot_schedule_remove`.
pub fn schedule_remove_message(id: &str) -> Value {
    json!({"t": "bot_schedule_remove", "id": id})
}

/// `bot_schedule_run`: runs it now, its rhythm kept.
pub fn schedule_run_message(id: &str) -> Value {
    json!({"t": "bot_schedule_run", "id": id})
}

// Sensors: cheap checks the bot writes and registers itself, which start
// a task when something is off. The human only watches them and switches,
// runs or removes one, so nothing here makes one. Built by hand as the
// schedules are.

/// Whether a bot's hello says it runs sensors. None is shown for or sent
/// to a bot that did not say so.
pub fn is_sensors(hello: &Value) -> bool {
    is_bot(hello)
        && hello
            .get("sensors")
            .and_then(Value::as_u64)
            .is_some_and(|v| v >= 1)
}

/// What a sensor's last run said.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SensorResult {
    Ok,
    /// It exited 1, whether or not that started a task.
    Fired,
    Error,
}

/// One sensor of a bot's.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sensor {
    pub id: String,
    pub name: String,
    /// Minutes between runs.
    pub every: u32,
    /// Minutes after it started a task before it starts another.
    #[serde(default)]
    pub cooldown: u32,
    #[serde(default)]
    pub path: String,
    /// A path there, None for the bot's home.
    #[serde(default)]
    pub project: Option<String>,
    #[serde(default)]
    pub on: bool,
    /// When it last ran and last started a task, Unix seconds, 0 for never.
    #[serde(default)]
    pub last: u64,
    /// None before its first run.
    #[serde(default)]
    pub last_result: Option<SensorResult>,
    /// What it printed when it fired, or why it was an error.
    #[serde(default)]
    pub last_reason: String,
    #[serde(default)]
    pub fired_at: u64,
    /// A human, or `bot:<intent>` when a task of the bot's added it.
    #[serde(default)]
    pub by: String,
    #[serde(default)]
    pub made: u64,
}

impl Sensor {
    pub fn by_bot(&self) -> bool {
        self.by.starts_with("bot:")
    }
}

/// "Every 5 minutes", "Every hour", "Every 3 hours": how often a sensor
/// looks, in plain words.
pub fn every_words(minutes: u32) -> String {
    match minutes {
        1 => "Every minute".into(),
        60 => "Every hour".into(),
        m if m > 60 && m % 60 == 0 => format!("Every {} hours", m / 60),
        m => format!("Every {m} minutes"),
    }
}

/// `bot_sensor`: switches it on or off.
pub fn sensor_switch_message(id: &str, on: bool) -> Value {
    json!({"t": "bot_sensor", "id": id, "on": on})
}

/// `bot_sensor_remove`.
pub fn sensor_remove_message(id: &str) -> Value {
    json!({"t": "bot_sensor_remove", "id": id})
}

/// `bot_sensor_run`: runs it once now, an off one too.
pub fn sensor_run_message(id: &str) -> Value {
    json!({"t": "bot_sensor_run", "id": id})
}

const DAYS: [(&str, &str); 7] = [
    ("mon", "Monday"),
    ("tue", "Tuesday"),
    ("wed", "Wednesday"),
    ("thu", "Thursday"),
    ("fri", "Friday"),
    ("sat", "Saturday"),
    ("sun", "Sunday"),
];

/// A rhythm in plain words: "Weekdays at 07:30".
pub fn rhythm_words(w: &When) -> String {
    match w {
        When::Day { at } => format!("Every day at {at}"),
        When::Weekdays { at } => format!("Weekdays at {at}"),
        When::Week { day, at } => match DAYS.iter().find(|(d, _)| d == day) {
            Some((_, name)) => format!("{name}s at {at}"),
            None => format!("Every week on {day} at {at}"),
        },
        When::Hours { hours: 1 } => "Every hour".into(),
        When::Hours { hours } => format!("Every {hours} hours"),
    }
}

/// A rhythm as it is typed, which [`parse_rhythm`] reads back.
pub fn rhythm_input(w: &When) -> String {
    match w {
        When::Day { at } => format!("every day {at}"),
        When::Weekdays { at } => format!("weekdays {at}"),
        When::Week { day, at } => {
            let name = DAYS
                .iter()
                .find(|(d, _)| d == day)
                .map_or(day.as_str(), |(_, n)| n);
            format!("{} {at}", name.to_lowercase())
        }
        When::Hours { hours: 1 } => "every hour".into(),
        When::Hours { hours } => format!("every {hours} hours"),
    }
}

/// What the rhythm field says when it cannot read what was typed.
pub const RHYTHM_HELP: &str =
    "Say when, like: every day 07:30, weekdays 07:30, monday 09:00 or every 4 hours.";

/// A time of day typed as "7", "7:30", "07.30", "7pm" or "7:30 am", as
/// "HH:MM".
fn typed_clock(word: &str) -> Option<String> {
    let (word, half) = match (word.strip_suffix("am"), word.strip_suffix("pm")) {
        (Some(w), _) => (w, Some(false)),
        (_, Some(w)) => (w, Some(true)),
        _ => (word, None),
    };
    let (h, m) = match word.split_once([':', '.']) {
        Some((h, m)) if m.len() == 2 => (h, m),
        Some(_) => return None,
        None => (word, "00"),
    };
    if h.is_empty() || h.len() > 2 {
        return None;
    }
    let (mut h, m): (u32, u32) = (h.parse().ok()?, m.parse().ok()?);
    match half {
        Some(_) if !(1..=12).contains(&h) => return None,
        Some(pm) => h = h % 12 + if pm { 12 } else { 0 },
        None => {}
    }
    (h < 24 && m < 60).then(|| format!("{h:02}:{m:02}"))
}

/// Reads a rhythm as the human types it, loosely: "every day 07:30",
/// "daily 7:30", "weekdays 8am", "mon 09:00", "every 4 hours", "hourly".
/// A time alone is every day.
pub fn parse_rhythm(text: &str) -> Result<When, String> {
    let lower = text.to_lowercase().replace(',', " ");
    let mut words: Vec<String> = Vec::new();
    for w in lower.split_whitespace() {
        match (w, words.last_mut()) {
            ("am" | "pm", Some(last)) => last.push_str(w),
            ("every" | "each" | "at" | "on", _) => {}
            _ => words.push(w.to_string()),
        }
    }
    let hourly = |w: &str| matches!(w, "hour" | "hours" | "h" | "hourly");
    match words.as_slice() {
        [w] if hourly(w) => return Ok(When::Hours { hours: 1 }),
        [n, w] if hourly(w) => {
            let hours = n
                .parse()
                .ok()
                .filter(|h| (1..=24).contains(h))
                .ok_or(RHYTHM_HELP)?;
            return Ok(When::Hours { hours });
        }
        [w] if w.ends_with('h') && w[..w.len() - 1].parse::<u32>().is_ok() => {
            let hours = w[..w.len() - 1]
                .parse()
                .ok()
                .filter(|h| (1..=24).contains(h));
            return hours
                .map(|hours| When::Hours { hours })
                .ok_or_else(|| RHYTHM_HELP.into());
        }
        _ => {}
    }
    let mut at = None;
    let mut kind = None;
    for w in &words {
        if let Some(c) = typed_clock(w) {
            if at.replace(c).is_some() {
                return Err(RHYTHM_HELP.into());
            }
            continue;
        }
        let k = match w.as_str() {
            "day" | "days" | "daily" => "day",
            "weekday" | "weekdays" | "workday" | "workdays" => "weekdays",
            w if w.len() >= 3 => {
                let day = DAYS.iter().find(|(d, name)| {
                    let name = name.to_lowercase();
                    w.starts_with(d)
                        && (name.starts_with(w) || w.strip_suffix('s') == Some(name.as_str()))
                });
                day.map(|(d, _)| *d).ok_or(RHYTHM_HELP)?
            }
            _ => return Err(RHYTHM_HELP.into()),
        };
        if kind.replace(k).is_some() {
            return Err(RHYTHM_HELP.into());
        }
    }
    let at = at.ok_or(RHYTHM_HELP)?;
    Ok(match kind.unwrap_or("day") {
        "day" => When::Day { at },
        "weekdays" => When::Weekdays { at },
        day => When::Week {
            day: day.to_string(),
            at,
        },
    })
}

/// The schedule among `list` that `word` names: its id, else a name only
/// one has, case aside.
pub fn find_schedule<'a>(list: &'a [Schedule], word: &str) -> Result<&'a Schedule, String> {
    let word = word.trim();
    if let Some(s) = list.iter().find(|s| s.id == word) {
        return Ok(s);
    }
    let named: Vec<&Schedule> = list
        .iter()
        .filter(|s| s.name.eq_ignore_ascii_case(word))
        .collect();
    match named.as_slice() {
        [s] => Ok(s),
        [] if list.is_empty() => Err("The bot has no schedules.".into()),
        [] => Err(format!(
            "No schedule is `{word}`. There is: {}.",
            list.iter()
                .map(|s| s.name.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        )),
        _ => Err(format!(
            "Several schedules are called `{word}`. Say which by its id."
        )),
    }
}

/// When `at` is, in local time `offset` seconds ahead of UTC, as seen at
/// `now`: "today 07:30", "tomorrow 07:30", "Wed 07:30" within the week,
/// else "14 Dec 07:30". Empty for 0, a time not set.
pub fn local_when(at: u64, now: u64, offset: i64) -> String {
    if at == 0 {
        return String::new();
    }
    let local = at as i64 + offset;
    let (day, secs) = (local.div_euclid(86_400), local.rem_euclid(86_400));
    let clock = format!("{:02}:{:02}", secs / 3600, secs % 3600 / 60);
    let today = (now as i64 + offset).div_euclid(86_400);
    match day - today {
        0 => format!("today {clock}"),
        1 => format!("tomorrow {clock}"),
        -1 => format!("yesterday {clock}"),
        2..=6 => {
            // 1 January 1970 was a Thursday.
            let (_, name) = DAYS[(day + 3).rem_euclid(7) as usize];
            format!("{} {clock}", &name[..3])
        }
        _ => {
            const MONTHS: [&str; 12] = [
                "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
            ];
            // Days to a civil date, proleptic Gregorian.
            let z = day + 719_468;
            let era = z.div_euclid(146_097);
            let doe = z - era * 146_097;
            let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
            let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
            let mp = (5 * doy + 2) / 153;
            let date = doy - (153 * mp + 2) / 5 + 1;
            let month = if mp < 10 { mp + 3 } else { mp - 9 };
            format!("{date} {} {clock}", MONTHS[month as usize - 1])
        }
    }
}

/// Windows' zone names to IANA's, for the zones most PCs are in. A bot
/// runs on Linux, which knows only IANA's.
const ZONES: [(&str, &str); 52] = [
    ("Romance Standard Time", "Europe/Copenhagen"),
    ("W. Europe Standard Time", "Europe/Berlin"),
    ("Central Europe Standard Time", "Europe/Budapest"),
    ("Central European Standard Time", "Europe/Warsaw"),
    ("GMT Standard Time", "Europe/London"),
    ("Greenwich Standard Time", "Atlantic/Reykjavik"),
    ("FLE Standard Time", "Europe/Kiev"),
    ("GTB Standard Time", "Europe/Bucharest"),
    ("E. Europe Standard Time", "Europe/Chisinau"),
    ("Russian Standard Time", "Europe/Moscow"),
    ("Turkey Standard Time", "Europe/Istanbul"),
    ("Israel Standard Time", "Asia/Jerusalem"),
    ("South Africa Standard Time", "Africa/Johannesburg"),
    ("Egypt Standard Time", "Africa/Cairo"),
    ("Arabian Standard Time", "Asia/Dubai"),
    ("Arab Standard Time", "Asia/Riyadh"),
    ("India Standard Time", "Asia/Kolkata"),
    ("Pakistan Standard Time", "Asia/Karachi"),
    ("Bangladesh Standard Time", "Asia/Dhaka"),
    ("SE Asia Standard Time", "Asia/Bangkok"),
    ("Singapore Standard Time", "Asia/Singapore"),
    ("China Standard Time", "Asia/Shanghai"),
    ("Taipei Standard Time", "Asia/Taipei"),
    ("Tokyo Standard Time", "Asia/Tokyo"),
    ("Korea Standard Time", "Asia/Seoul"),
    ("W. Australia Standard Time", "Australia/Perth"),
    ("Cen. Australia Standard Time", "Australia/Adelaide"),
    ("AUS Eastern Standard Time", "Australia/Sydney"),
    ("E. Australia Standard Time", "Australia/Brisbane"),
    ("New Zealand Standard Time", "Pacific/Auckland"),
    ("Hawaiian Standard Time", "Pacific/Honolulu"),
    ("Alaskan Standard Time", "America/Anchorage"),
    ("Pacific Standard Time", "America/Los_Angeles"),
    ("US Mountain Standard Time", "America/Phoenix"),
    ("Mountain Standard Time", "America/Denver"),
    ("Central Standard Time", "America/Chicago"),
    ("Central America Standard Time", "America/Guatemala"),
    ("Central Standard Time (Mexico)", "America/Mexico_City"),
    ("Canada Central Standard Time", "America/Regina"),
    ("Eastern Standard Time", "America/New_York"),
    ("US Eastern Standard Time", "America/Indianapolis"),
    ("Atlantic Standard Time", "America/Halifax"),
    ("Newfoundland Standard Time", "America/St_Johns"),
    ("SA Pacific Standard Time", "America/Bogota"),
    ("Pacific SA Standard Time", "America/Santiago"),
    ("Argentina Standard Time", "America/Buenos_Aires"),
    ("E. South America Standard Time", "America/Sao_Paulo"),
    ("Venezuela Standard Time", "America/Caracas"),
    ("Morocco Standard Time", "Africa/Casablanca"),
    ("W. Central Africa Standard Time", "Africa/Lagos"),
    ("E. Africa Standard Time", "Africa/Nairobi"),
    ("UTC", "UTC"),
];

/// The IANA zone of a PC whose Windows zone is `windows`, `offset`
/// seconds ahead of UTC now. A zone in the table gets its name, so a
/// schedule follows summer time there. One not in it gets a fixed
/// offset, right at least until the clocks change.
pub fn pc_zone(windows: Option<&str>, offset: i64) -> String {
    if let Some((_, iana)) = windows.and_then(|w| ZONES.iter().find(|(name, _)| *name == w)) {
        return iana.to_string();
    }
    let hours = offset / 3600;
    match hours {
        _ if offset % 3600 != 0 || !(-12..=14).contains(&hours) => "UTC".into(),
        0 => "UTC".into(),
        // The Etc zones count the other way round: GMT-1 is an hour ahead.
        h => format!("Etc/GMT{:+}", -h),
    }
}

fn told(msg: bot::Heard) -> Value {
    serde_json::to_value(msg).unwrap_or(Value::Null)
}

// Bot contract v2 (`docs/PORTAL.md`, "Projects and cowork"): a project
// of this PC sent to the bot, a session handed over to it, and its
// branch pulled back to work on beside it.

/// The most bytes of `context` a bot takes.
pub const CONTEXT_MOST: usize = 32_768;

/// `task` with what a handed over session adds: the branch its work
/// starts from and the background of the session. Neither goes when
/// empty, so a bot that does not know them reads a plain task.
pub fn handed_message(task: Value, base: Option<&str>, context: Option<&str>) -> Value {
    let mut msg = task;
    if let Some(base) = base.map(str::trim).filter(|b| !b.is_empty()) {
        msg["base"] = Value::from(base);
    }
    if let Some(context) = context.filter(|c| !c.trim().is_empty()) {
        msg["context"] = Value::from(cut_bytes(context, CONTEXT_MOST));
    }
    msg
}

/// `bot_project`: registers the repository at `url` on the bot as `name`.
pub fn project_message(name: &str, url: &str) -> Value {
    json!({"t": "bot_project", "name": name, "url": url})
}

/// The GitHub repository among a project's remotes, `(name, url)`, as a
/// bot takes it, and the name it goes by there: the repository's own,
/// cut to what a bot's folder may be called. None for a project that is
/// not on GitHub.
pub fn bot_repo(remotes: &[(String, String)]) -> Option<(String, String)> {
    let url = crate::cloud::repo_url(remotes)?;
    let repo = url.rsplit('/').next()?;
    let name: String = repo
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
        .skip_while(|c| !c.is_ascii_alphanumeric())
        .take(100)
        .collect();
    (!name.is_empty()).then_some((name, url))
}

/// The project a bot has registered for the repository at `url`, when it
/// can be worked in: one whose copy failed is registered again, which is
/// how a bot given access since tries anew.
pub fn registered<'a>(projects: &'a [BotProject], url: &str) -> Option<&'a BotProject> {
    projects
        .iter()
        .find(|p| same_repo(&p.url, url) && !p.project.is_empty() && p.mirror != "failed")
}

/// Whether two GitHub URLs name one repository, as GitHub takes them:
/// case, a trailing slash and `.git` aside.
pub fn same_repo(a: &str, b: &str) -> bool {
    let plain = |u: &str| {
        let u = u.trim().trim_end_matches('/');
        u.strip_suffix(".git").unwrap_or(u).to_ascii_lowercase()
    };
    plain(a) == plain(b)
}

/// Why a session's branch cannot be handed to the bot yet, None when it
/// can: the bot starts from what GitHub has, so a branch with commits
/// the remote lacks, or none there at all, is pushed first. `ahead` is
/// how many commits the branch has that `origin`'s lacks, None when
/// `origin` has no such branch.
pub fn push_first(branch: &str, ahead: Option<u64>) -> Option<String> {
    match ahead {
        Some(0) => None,
        Some(n) => {
            let commits = if n == 1 { "commit" } else { "commits" };
            Some(format!(
                "Push {branch} first: it has {n} {commits} GitHub lacks, and the bot starts                  from what GitHub has."
            ))
        }
        None => Some(format!(
            "Push {branch} first: it is not on GitHub, and the bot starts from what GitHub has."
        )),
    }
}

/// The background a handed over session gives the bot: its goal, its
/// branch and the last thing it said, at most [`CONTEXT_MOST`] bytes. The
/// reply is cut, never the lines above it.
pub fn handover(goal: &str, branch: &str, reply: &str) -> String {
    let mut head = String::from(
        "Handed over from a session on the human's PC.
",
    );
    if !goal.trim().is_empty() {
        head.push_str(&format!(
            "Its goal: {}
",
            goal.trim()
        ));
    }
    if !branch.is_empty() {
        head.push_str(&format!(
            "Its branch: {branch}
"
        ));
    }
    let reply = reply.trim();
    if reply.is_empty() {
        return cut_bytes(&head, CONTEXT_MOST);
    }
    head.push_str(
        "Its last reply:

",
    );
    let room = CONTEXT_MOST.saturating_sub(head.len());
    head.push_str(&cut_bytes(reply, room));
    head
}

/// `text` cut to at most `most` bytes, on a whole character.
fn cut_bytes(text: &str, most: usize) -> String {
    if text.len() <= most {
        return text.to_string();
    }
    let mut end = most;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_string()
}

/// Where a bot's branch is worked on beside the project whose main
/// working tree is `main`: as a session's own worktree is placed, with
/// the branch's slash made a hyphen so it is one folder, `app.bot-fix`.
pub fn pull_folder(main: &str, branch: &str) -> String {
    crate::worktree::folder(main, &branch.replace(['/', '\\'], "-"))
}

/// Whether a task's work can be pulled to this PC: it is on a branch of
/// a project, not a home task's files.
pub fn pullable(t: &Task) -> bool {
    t.kind == bot::Kind::Branch && !t.branch.is_empty() && !t.project.is_empty() && t.turn > 0
}

/// How long a `task` not answered waits before it is sent again on a
/// link that stayed up, in seconds. The bot answers a repeat of an intent
/// with what it has for it and starts nothing.
pub const ASK_AGAIN: u64 = 30;

/// How long a `task` is sent again for, in seconds. One held for a bot
/// out of reach all night would start work its human gave up on.
pub const ASK_FOR: u64 = 600;

/// A `task` sent and not answered yet.
#[derive(Debug, Clone, PartialEq)]
pub struct Asked {
    pub intent: String,
    /// The message as first sent: a resend is this, unchanged.
    pub msg: Value,
    /// When the human pressed, Unix seconds.
    pub at: u64,
    /// When it was last sent.
    pub sent: u64,
}

/// The tasks one bot was sent and has not answered: each is sent again
/// with its intent unchanged, so one press never becomes two sessions,
/// until `tasked`, a refusal or the task in `tasks` settles it.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Asks {
    open: Vec<Asked>,
}

impl Asks {
    /// Keeps a `task` message until it is answered. The caller sends it.
    pub fn ask(&mut self, msg: &Value, now: u64) {
        let intent = msg["intent"].as_str().unwrap_or("").to_string();
        if intent.is_empty() || self.open.iter().any(|a| a.intent == intent) {
            return;
        }
        self.open.push(Asked {
            intent,
            msg: msg.clone(),
            at: now,
            sent: now,
        });
    }

    /// The messages to send again now: all of them when the link just
    /// came up, `relinked`, since what was sent on the last one may be
    /// lost, else those unanswered for [`ASK_AGAIN`]. Then those given up
    /// on, [`ASK_FOR`] after their press, which are forgotten.
    pub fn again(&mut self, now: u64, relinked: bool) -> (Vec<Value>, Vec<Asked>) {
        let (kept, lapsed): (Vec<Asked>, Vec<Asked>) = std::mem::take(&mut self.open)
            .into_iter()
            .partition(|a| now.saturating_sub(a.at) < ASK_FOR);
        self.open = kept;
        let mut send = Vec::new();
        for a in &mut self.open {
            if relinked || now.saturating_sub(a.sent) >= ASK_AGAIN {
                a.sent = now;
                send.push(a.msg.clone());
            }
        }
        (send, lapsed)
    }

    /// The task of `intent` was answered. True when it was open.
    pub fn settle(&mut self, intent: &str) -> bool {
        let before = self.open.len();
        self.open.retain(|a| a.intent != intent);
        self.open.len() != before
    }

    /// A task the bot lists was taken, whether or not its `tasked` got
    /// through. Gives the intents this settled.
    pub fn listed(&mut self, tasks: &Tasks) -> Vec<String> {
        let (taken, open): (Vec<Asked>, Vec<Asked>) = std::mem::take(&mut self.open)
            .into_iter()
            .partition(|a| tasks.list.iter().any(|t| t.intent == a.intent));
        self.open = open;
        taken.into_iter().map(|a| a.intent).collect()
    }

    pub fn is_empty(&self) -> bool {
        self.open.is_empty()
    }
}

/// What the tile of a task with no session of its own goes by among its
/// bot's sessions. No session id there starts so: those are hex or a
/// folder's name with a time.
const TASK_TILE: &str = "bot-task:";

/// The id, on the bot, of the tile of the task of `intent`.
pub fn task_tile(intent: &str) -> String {
    format!("{TASK_TILE}{intent}")
}

/// Whether a session id on a bot is a task's own tile, not a session.
pub fn is_task_tile(remote: &str) -> bool {
    remote.starts_with(TASK_TILE)
}

/// The task the tile `remote` stands for: its own tile, or its session's.
pub fn tile_task<'a>(tasks: &'a [Task], remote: &str) -> Option<&'a Task> {
    match remote.strip_prefix(TASK_TILE) {
        Some(intent) => tasks.iter().find(|t| t.intent == intent),
        None => tasks
            .iter()
            .rev()
            .find(|t| !t.id.is_empty() && t.id == remote),
    }
}

/// What the bot's own tile goes by among its sessions. No session id
/// there is so, and no task's tile ([`TASK_TILE`]) either.
const BOT_TILE: &str = "bot-home";

/// Whether a session id on a bot is the bot's own tile.
pub fn is_bot_tile(remote: &str) -> bool {
    remote == BOT_TILE
}

/// The bot's own tile, named `name`, under [`HOME`]. It stands for the
/// bot rather than for a task, so it is there with no task at all: once
/// every task is closed, it is still where the bot is opened and given
/// work.
pub fn bot_tile(name: &str, tasks: &Tasks) -> Entry {
    Entry {
        id: BOT_TILE.to_string(),
        name: name.to_string(),
        project: HOME.to_string(),
        // Its tasks light their own tiles; this one lighting too would
        // call the human twice for one thing.
        phase: Phase::Idle,
        line: bot_line(tasks),
        paused: false,
        since: None,
        agent: None,
        talked: false,
        worktree: false,
    }
}

/// What the bot's own tile says: whether it is held, and how many of its
/// tasks wait for the human or are at work.
pub fn bot_line(tasks: &Tasks) -> String {
    let waits = tasks
        .list
        .iter()
        .filter(|t| t.state == bot::State::Waiting)
        .count();
    let works = (tasks.list.iter())
        .filter(|t| {
            matches!(
                t.state,
                bot::State::Queued | bot::State::Starting | bot::State::Working
            )
        })
        .count();
    let mut parts = Vec::new();
    if tasks.usage {
        parts.push("On hold (usage limit)".to_string());
    } else if tasks.hold {
        parts.push("On hold".to_string());
    }
    if waits > 0 {
        parts.push(format!("{waits} waiting for you"));
    }
    if works > 0 {
        parts.push(format!("{works} at work"));
    }
    if parts.is_empty() {
        return "Ready for a task".into();
    }
    parts.join(", ")
}

/// A bot's tiles: its own ([`bot_tile`]) first, then its sessions with
/// its tasks worked in ([`with_tasks`]).
pub fn bot_tiles(
    name: &str,
    list: &[Entry],
    tasks: &Tasks,
    name_of: &dyn Fn(&str) -> Option<String>,
    now: u64,
) -> Vec<Entry> {
    let mut out = vec![bot_tile(name, tasks)];
    out.extend(with_tasks(list, &tasks.list, name_of, now));
    out
}

/// How long the tile of a task that is done, and has no session left to
/// show it, stays: a bot keeps forty of them, and yesterday's are not
/// what the human looks for among today's work. A failed one stays until
/// it is closed, here or by the bot: gone after a day, a failure nobody
/// had seen would never be seen.
pub const SHOWN_FOR: u64 = 24 * 60 * 60;

/// How much of a reply a tile's line shows, in characters.
const LINE_MOST: usize = 160;

/// The start of a reply, on one line.
pub fn reply_start(reply: &str) -> String {
    let line = reply.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.chars().count() <= LINE_MOST {
        return line;
    }
    let mut cut: String = line.chars().take(LINE_MOST - 1).collect();
    cut.push('\u{2026}');
    cut
}

/// What a task's tile says under its title, given what its session's own
/// line is (empty for a task with no session listed).
pub fn task_line(t: &Task, line: &str) -> String {
    let said = reply_start(&t.reply);
    let or = |word: &str| {
        if line.is_empty() {
            word.to_string()
        } else {
            line.to_string()
        }
    };
    match t.state {
        bot::State::Queued => "Queued".into(),
        bot::State::Starting => or("Starting"),
        bot::State::Working => or("Working"),
        bot::State::Waiting => or("Waits for you"),
        bot::State::Done if said.is_empty() => or("Done"),
        bot::State::Done => said,
        bot::State::Failed if said.is_empty() => "Failed".into(),
        bot::State::Failed => format!("Failed: {said}"),
        bot::State::Stopped => or("Stopped"),
    }
}

/// How the tile of a task with no session listed stands, in the tiles'
/// own states: working shows its runes, waiting lights, done is a turn
/// that ended, and failed is the turn that will not go on by itself.
/// None for one that shows no tile: its human stopped it.
pub fn task_phase(t: &Task) -> Option<Phase> {
    Some(match t.state {
        bot::State::Queued => Phase::Idle,
        bot::State::Starting | bot::State::Working => Phase::Working,
        bot::State::Waiting => Phase::Waiting(WaitReason::Input),
        bot::State::Done => Phase::Done,
        bot::State::Failed => Phase::Waiting(WaitReason::Error(reply_start(&t.reply))),
        bot::State::Stopped => return None,
    })
}

/// A bot's sessions with its tasks worked in, as its tiles show them. A
/// task whose session is listed is that session's tile, under the task's
/// title with how the task stands, in the task's cluster
/// ([`task_project`]) rather than the one the session's folder is named
/// for: a home task's session runs in the bot's home folder (`me` there),
/// and going by that would split it from the bot's own tile and from the
/// tile it has once its session is gone. Never a second tile. Any other gets a
/// tile of its own ([`task_tile`]) in its project's cluster, [`HOME`] for
/// a home task, unless it was stopped or has been done for [`SHOWN_FOR`].
/// `name_of` gives the name of the bot's project at a path.
pub fn with_tasks(
    list: &[Entry],
    tasks: &[Task],
    name_of: &dyn Fn(&str) -> Option<String>,
    now: u64,
) -> Vec<Entry> {
    let mut out: Vec<Entry> = list
        .iter()
        .map(|e| match tile_task(tasks, &e.id) {
            Some(t) => Entry {
                name: t.title.clone(),
                project: task_project(&t.project, name_of),
                line: task_line(t, &e.line),
                ..e.clone()
            },
            None => e.clone(),
        })
        .collect();
    for t in tasks {
        if list.iter().any(|e| !t.id.is_empty() && e.id == t.id) {
            continue;
        }
        let Some(phase) = task_phase(t) else {
            continue;
        };
        if t.state == bot::State::Done && now.saturating_sub(t.at) >= SHOWN_FOR {
            continue;
        }
        out.push(Entry {
            id: task_tile(&t.intent),
            name: t.title.clone(),
            project: task_project(&t.project, name_of),
            phase,
            line: task_line(t, ""),
            paused: false,
            since: Some(t.at).filter(|at| *at > 0),
            // Nothing here can be handed off or resumed: it is a tile,
            // not a session.
            agent: None,
            talked: false,
            worktree: false,
        });
    }
    out
}

/// The cluster a task's own tile is in: its project's name there, the
/// folder's name for a path the bot's `projects` does not list, and
/// [`HOME`] for a home task.
pub fn task_project(path: &str, name_of: &dyn Fn(&str) -> Option<String>) -> String {
    if path.is_empty() {
        return HOME.to_string();
    }
    name_of(path).unwrap_or_else(|| {
        let folder = path.trim_end_matches(['/', '\\']);
        let name = folder.rsplit(['/', '\\']).next().unwrap_or(folder);
        if name.is_empty() { path } else { name }.to_string()
    })
}

/// The task `word` names: its intent, else its title, else the one task
/// whose title holds the word. Err says why none is named.
pub fn find_task<'a>(list: &'a [Task], word: &str) -> Result<&'a Task, String> {
    let word = word.trim();
    if let Some(t) = list.iter().find(|t| t.intent == word) {
        return Ok(t);
    }
    let lower = word.to_lowercase();
    let titled: Vec<&Task> = list
        .iter()
        .filter(|t| t.title.to_lowercase() == lower)
        .collect();
    let found = if titled.is_empty() && !lower.is_empty() {
        list.iter()
            .filter(|t| t.title.to_lowercase().contains(&lower))
            .collect()
    } else {
        titled
    };
    match found.as_slice() {
        [] => Err(format!("No task is called `{word}`.")),
        [t] => Ok(t),
        many => Err(format!(
            "{} tasks are called so. Say which by its intent: {}.",
            many.len(),
            many.iter()
                .map(|t| t.intent.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        )),
    }
}

// What `horadric bot` asks of the running app, and what the app keeps
// for it to read. Files in the state folder, since the app already reads
// that folder at every check and a command line has no link of its own.

/// The folder `horadric bot` leaves its wishes in, one file each, named
/// by an id of its own with `.json`. The app answers in a file of the
/// same id ending [`ANSWER`].
pub const INBOX: &str = "bot-inbox";

/// What an answer's file ends with, after the wish's id.
pub const ANSWER: &str = ".answer.json";

/// The file the app keeps every bot and its tasks in, as last heard.
pub const BOARD: &str = "bot-tasks.json";

/// The tiles, by their ids here, of the failed tasks a board written by an
/// earlier run of the app shows: the human was told of those then. Only
/// one whose session was over had a tile saying it failed.
pub fn failures_told(board: &[BoardBot]) -> HashSet<String> {
    let told = |b: &BoardBot| {
        (b.tasks.list.iter())
            .filter(|t| t.state == bot::State::Failed && t.ended)
            .map(|t| local_id(&b.key, &task_tile(&t.intent)))
            .collect::<Vec<_>>()
    };
    board.iter().flat_map(told).collect()
}

/// How long a wish waits for the app before it is too old to act on, in
/// seconds: one left while no app ran must not fire hours later.
pub const WISH_FOR: u64 = 60;

/// One thing `horadric bot` asks for. `on` names the bot, by name or
/// key, and may be left out while there is only one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "snake_case")]
pub enum Wish {
    Task {
        #[serde(default)]
        on: Option<String>,
        /// A project there by name or path, None for a home task.
        #[serde(default)]
        project: Option<String>,
        prompt: String,
        #[serde(default)]
        model: Option<String>,
    },
    Say {
        #[serde(default)]
        on: Option<String>,
        /// The task, as [`find_task`] takes it.
        task: String,
        text: String,
    },
    Stop {
        #[serde(default)]
        on: Option<String>,
        task: String,
    },
    Hold {
        #[serde(default)]
        on: Option<String>,
        hold: bool,
    },
    /// Closes one task, as [`find_task`] takes it.
    Close {
        #[serde(default)]
        on: Option<String>,
        task: String,
    },
    /// Closes every task that is over.
    CloseFinished {
        #[serde(default)]
        on: Option<String>,
    },
    /// Makes a schedule. `rhythm` is as [`parse_rhythm`] reads it, and the
    /// app adds the PC's zone.
    ScheduleAdd {
        #[serde(default)]
        on: Option<String>,
        name: String,
        rhythm: String,
        prompt: String,
        #[serde(default)]
        project: Option<String>,
    },
    /// Removes a schedule, as [`find_schedule`] takes it.
    ScheduleRemove {
        #[serde(default)]
        on: Option<String>,
        schedule: String,
    },
    /// Runs a schedule now.
    ScheduleRun {
        #[serde(default)]
        on: Option<String>,
        schedule: String,
    },
    /// Switches a schedule on or off.
    ScheduleSwitch {
        #[serde(default)]
        on: Option<String>,
        schedule: String,
        enable: bool,
    },
}

impl Wish {
    pub fn on(&self) -> Option<&str> {
        match self {
            Wish::Task { on, .. }
            | Wish::Say { on, .. }
            | Wish::Stop { on, .. }
            | Wish::Hold { on, .. }
            | Wish::Close { on, .. }
            | Wish::CloseFinished { on }
            | Wish::ScheduleAdd { on, .. }
            | Wish::ScheduleRemove { on, .. }
            | Wish::ScheduleRun { on, .. }
            | Wish::ScheduleSwitch { on, .. } => on.as_deref(),
        }
    }

    /// Whether the app puts this wish to the human first. Any program of
    /// this user can write the inbox, and the bot acts in the human's
    /// name. Only what stops work or clears finished work from view goes
    /// unasked, a schedule switched off too: none starts nor loses anything.
    pub fn asks_first(&self) -> bool {
        !matches!(
            self,
            Wish::Hold { hold: true, .. }
                | Wish::CloseFinished { .. }
                | Wish::ScheduleSwitch { enable: false, .. }
        )
    }
}

/// The app's answer to a wish.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Granted {
    pub ok: bool,
    pub text: String,
}

/// One bot on the board.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BoardBot {
    pub key: String,
    pub name: String,
    /// It answers now.
    pub linked: bool,
    /// This PC may give it tasks, not only watch.
    pub control: bool,
    pub tasks: Tasks,
}

/// The bot a wish is for among `bots`, (key, name): the one named, by
/// key or by a name only one has, or the only one there is.
pub fn wished_bot(bots: &[(String, String)], on: Option<&str>) -> Result<String, String> {
    let names = || {
        bots.iter()
            .map(|(_, n)| n.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    };
    match on.map(str::trim).filter(|o| !o.is_empty()) {
        Some(on) => {
            if let Some((key, _)) = bots.iter().find(|(k, _)| k == on) {
                return Ok(key.clone());
            }
            let named: Vec<&(String, String)> = bots
                .iter()
                .filter(|(_, n)| n.eq_ignore_ascii_case(on))
                .collect();
            match named.as_slice() {
                [(key, _)] => Ok(key.clone()),
                [] if bots.is_empty() => Err("No bot is joined to this PC.".into()),
                [] => Err(format!("No bot is called `{on}`. There is: {}.", names())),
                _ => Err(format!(
                    "Several bots are called `{on}`. Say which by its key."
                )),
            }
        }
        None => match bots {
            [] => Err("No bot is joined to this PC.".into()),
            [(key, _)] => Ok(key.clone()),
            _ => Err(format!("Say which bot with --on: {}.", names())),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lore_is_taken_only_from_a_brother_that_may_control_this_machine() {
        // A relay brother, held, with control and without.
        assert!(takes_entries(false, true, true));
        assert!(!takes_entries(false, true, false));
        // The same brother reached over ssh too is still its switch.
        assert!(!takes_entries(true, true, false));
        // Through the phone door, held by nobody here.
        assert!(!takes_entries(false, false, true));
        // A node over ssh alone.
        assert!(takes_entries(true, false, false));
    }

    #[test]
    fn a_brothers_project_has_a_key_of_its_own() {
        let k = key("vps", "horadric.dev");
        assert_eq!(split_key(&k), Some(("vps", "horadric.dev")));
        assert_ne!(k, "c:/users/me/horadric.dev");
        assert_eq!(split_key("c:/users/me/horadric.dev"), None);
        assert_eq!(title("vps", "horadric.dev"), "horadric.dev \u{b7} vps");
        // A slash in a name cannot move the split.
        assert_eq!(split_key(&key("a/b", "p")), Some(("a b", "p")));
    }

    #[test]
    fn a_node_over_ssh_folds_into_the_brother_it_says_it_is() {
        let held = std::collections::BTreeMap::from([("r1".to_string(), "K1".to_string())]);
        let hello = |id: &str, key: &str| json!({"t": "hello", "v": 3, "id": id, "key": key});
        assert_eq!(folds_into(&hello("r1", "K1"), &held), Some("r1".into()));
        // Another key under that id, an id not held, or no word at all:
        // it stays a node of its own.
        assert_eq!(folds_into(&hello("r1", "K2"), &held), None);
        assert_eq!(folds_into(&hello("r2", "K1"), &held), None);
        assert_eq!(folds_into(&hello("r1", ""), &held), None);
        assert_eq!(folds_into(&json!({"t": "hello"}), &held), None);
    }

    #[test]
    fn a_session_another_brother_owns_now_is_shown_there_alone() {
        let entry = |id: &str| Entry {
            id: id.into(),
            name: id.into(),
            project: "p".into(),
            phase: Phase::Idle,
            line: String::new(),
            paused: false,
            since: None,
            agent: None,
            talked: true,
            worktree: false,
        };
        let list = vec![entry("s1"), entry("s2"), entry("s3")];
        let owner = |b: &str| crate::brotherhood::Owner {
            n: 2,
            brother: b.into(),
            since: 0,
        };
        let roster = crate::brotherhood::Roster {
            sessions: crate::brotherhood::Owners::from([
                ("lap/s1".to_string(), owner("vps")),
                ("lap/s2".to_string(), owner("lap")),
                // Another brother made up s2 too: lap's own still shows.
                ("vps/s2".to_string(), owner("vps")),
            ]),
            ..Default::default()
        };
        let ids = |l: Vec<Entry>| l.into_iter().map(|e| e.id).collect::<Vec<_>>();
        assert_eq!(ids(shown_list(&list, "lap", &roster, true)), ["s2", "s3"]);
        // A node over ssh alone is no brother of the roster: all of it.
        assert_eq!(ids(shown_list(&list, "node-x", &roster, false)).len(), 3);
    }

    #[test]
    fn two_brothers_of_one_name_are_shown_apart() {
        let named = vec![
            ("a1b2c3".to_string(), "vps".to_string()),
            ("node-vps".to_string(), "vps".to_string()),
            ("ffee".to_string(), "Desk".to_string()),
        ];
        let shown = distinct_names(&named);
        assert_eq!(shown[0].1, "vps (a1b2)");
        assert_eq!(shown[1].1, "vps (vps)");
        assert_eq!(shown[2].1, "Desk");
        assert_ne!(shown[0].1, shown[1].1);
    }

    fn on(id: &str) -> OnBrother {
        OnBrother {
            id: id.into(),
            name: id.to_uppercase(),
            project: String::new(),
            reach: true,
            home: None,
        }
    }

    #[test]
    fn a_node_key_is_never_split() {
        let k = node_key("agent@exit1/eu");
        assert_eq!(k, "node-agent-exit1-eu");
        let id = local_id(&k, "x-1");
        assert_eq!(remote_id(&id, &k), Some("x-1"));
        assert_eq!(split_key(&key(&k, "p")), Some((k.as_str(), "p")));
    }

    #[test]
    fn two_brothers_of_one_name_keep_apart() {
        let a = OnBrother {
            name: "Alpha".into(),
            ..on("a1")
        };
        let b = OnBrother {
            name: "Alpha".into(),
            ..on("b2")
        };
        let e = Entry {
            id: "demo-1".into(),
            name: "x".into(),
            project: "demo".into(),
            phase: Phase::Idle,
            line: String::new(),
            paused: false,
            since: None,
            agent: Some(Agent::Claude),
            talked: true,
            worktree: false,
        };
        let t = SystemTime::UNIX_EPOCH;
        let (sa, sb) = (session(&a, &e, None, t), session(&b, &e, None, t));
        assert_ne!(sa.id, sb.id);
        assert_ne!(sa.brother.unwrap().cluster(), sb.brother.unwrap().cluster());
    }

    fn e0() -> Entry {
        Entry {
            id: "s1".into(),
            name: "fix".into(),
            project: "p".into(),
            phase: Phase::Working,
            line: "Bash".into(),
            paused: false,
            since: None,
            agent: Some(Agent::Claude),
            talked: true,
            worktree: false,
        }
    }

    #[test]
    fn a_handed_off_tile_keeps_its_place() {
        let t0 = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000);
        let mut left = HashMap::new();
        left.insert(
            "s1".to_string(),
            Left {
                home: "c:/work/app".into(),
                slot: Some(2),
                created: SystemTime::UNIX_EPOCH,
                at: t0,
            },
        );
        assert_eq!(
            place_of(&left, "s1", t0 + Duration::from_secs(5))
                .unwrap()
                .slot,
            Some(2)
        );
        assert!(place_of(&left, "s1", t0 + LEFT_FOR).is_none());
        assert!(place_of(&left, "s2", t0).is_none());
        // Arrived before the tile it was went: it moves into its place.
        let mut early = session(
            &on("d1"),
            &Entry {
                project: "app".into(),
                ..e0()
            },
            None,
            t0,
        );
        take_place(&mut early, &left["s1"]);
        assert_eq!(early.brother.as_ref().unwrap().cluster(), "c:/work/app");
        assert_eq!(
            (early.last_line.as_str(), early.created),
            ("on D1: Bash", SystemTime::UNIX_EPOCH)
        );
        // Not when the place was its own brother's cluster.
        let mut own = session(
            &on("d1"),
            &Entry {
                project: "app".into(),
                ..e0()
            },
            None,
            t0,
        );
        let back = Left {
            home: key("d1", "app"),
            ..left["s1"].clone()
        };
        take_place(&mut own, &back);
        assert_eq!(own.brother.unwrap().home, None);
        let desk = OnBrother {
            name: "Desktop".into(),
            home: Some("c:/work/app".into()),
            ..on("d1")
        };
        let e = Entry {
            id: "s1".into(),
            name: "fix".into(),
            project: "app".into(),
            phase: Phase::Working,
            line: "Bash".into(),
            paused: false,
            since: None,
            agent: Some(Agent::Claude),
            talked: true,
            worktree: false,
        };
        let s = session(&desk, &e, None, t0);
        let b = s.brother.clone().unwrap();
        assert_eq!(b.cluster(), "c:/work/app");
        assert_eq!(s.last_line, "on Desktop: Bash");
        // The place stays with the tile while it lists, whatever the
        // caller passes next time.
        let again = session(&on("d1"), &e, Some(&s), t0);
        assert_eq!(again.brother.unwrap().cluster(), "c:/work/app");
        // One that never moved is in its brother's own cluster.
        let own = session(&on("d1"), &e, None, t0);
        assert_eq!(own.brother.unwrap().cluster(), key("d1", "app"));
        assert_eq!(own.last_line, "Bash");
        assert_eq!(placed_line("vps", ""), "on vps");
        // Handed back to the brother whose cluster it kept, it is its own.
        let back = OnBrother {
            home: Some(key("d1", "app")),
            ..on("d1")
        };
        let home = session(&back, &e, None, t0);
        assert_eq!(
            (home.brother.unwrap().home, home.last_line.as_str()),
            (None, "Bash")
        );
    }

    #[test]
    fn a_brothers_session_id_names_the_brother() {
        let id = local_id("vps", "x-2");
        assert_eq!(id, "x-2@vps");
        assert_eq!(remote_id(&id, "vps"), Some("x-2"));
        assert_eq!(remote_id(&id, "laptop"), None);
        assert_eq!(remote_id("x-2", "vps"), None);
    }

    #[test]
    fn a_pairing_link_reads() {
        let link = "https://portal.horadric.dev/#r=wss%3A%2F%2Fportal.horadric.dev\
                    &id=abc&p=KEY_x-y&x=1760000300&n=My%20PC";
        let t = ticket(link).unwrap();
        assert_eq!(t.relay, "wss://portal.horadric.dev");
        assert_eq!(t.id, "abc");
        assert_eq!(t.key, "KEY_x-y");
        assert_eq!(t.until, 1_760_000_300);
        assert_eq!(t.name, "My PC");
        assert_eq!(ticket("https://portal.horadric.dev/"), None);
        assert_eq!(ticket("https://x/#r=a&id=b&x=1"), None);
        assert_eq!(
            phone_url("wss://portal.horadric.dev/", "abc"),
            "wss://portal.horadric.dev/phone?id=abc"
        );
    }

    #[test]
    fn a_brother_is_heard() {
        let hello = json!({"t":"hello","v":3,"pc":"PC","brother":"Alpha","control":true,"s":"S"});
        assert_eq!(
            hear(&hello),
            Heard::Hello {
                name: "Alpha".into(),
                control: true,
                v: 3
            }
        );
        let list = json!({"t":"sessions","list":[
            {"id":"a","name":"A","project":"p","phase":"working","line":"Bash","paused":false},
            {"id":"b","name":"B","project":"p","phase":"waiting","line":"ok?","paused":false,
             "ask":{"kind":"permission"}},
            {"id":"c","name":"C","project":"q","phase":"idle","line":"","paused":true},
            {"name":"no id"}
        ]});
        let Heard::Sessions(l) = hear(&list) else {
            panic!("not sessions");
        };
        assert_eq!(l.len(), 3);
        assert_eq!(l[0].phase, Phase::Working);
        assert_eq!(l[1].phase, Phase::Waiting(WaitReason::Permission));
        assert_eq!(l[2].phase, Phase::Paused);
        assert_eq!(l[0].since, None);
        let timed = json!({"t":"sessions","list":[{"id":"a","since":1700000000}]});
        let Heard::Sessions(l) = hear(&timed) else {
            panic!("not sessions");
        };
        assert_eq!(l[0].since, Some(1_700_000_000));
        let out = json!({"t":"out","id":"a","seq":5,"b64":"aGk","reset":true});
        assert_eq!(
            hear(&out),
            Heard::Out {
                id: "a".into(),
                seq: 5,
                bytes: b"hi".to_vec(),
                reset: true
            }
        );
        assert_eq!(
            hear(&json!({"t":"size","id":"a","cols":80,"rows":0})),
            Heard::Other
        );
        assert_eq!(
            hear(&json!({"t":"state","state":"sleeping"})),
            Heard::State(crate::brotherhood::Said::Sleeping)
        );
        assert_eq!(
            hear(&json!({"t":"state","state":"awake"})),
            Heard::State(crate::brotherhood::Said::Awake)
        );
        assert_eq!(hear(&json!({"t":"state","state":"dreaming"})), Heard::Other);
        let repo = json!({"remotes": ["git@x:r.git"], "roots": []});
        assert_eq!(
            hear(&json!({"t":"entries","project":repo,"b64":"eA","from":1})),
            Heard::Entries {
                project: repo.clone(),
                b64: "eA".into()
            }
        );
        // A catch up with nothing in it carries no entries to take.
        assert_eq!(
            hear(&json!({"t":"entries","project":repo,"b64":""})),
            Heard::Other
        );
        assert_eq!(
            hear(&json!({"t":"lore","project":repo,"have":{"a":3}})),
            Heard::Lore {
                project: repo.clone(),
                have: json!({"a": 3})
            }
        );
        assert_eq!(hear(&json!({"t":"lore","have":{}})), Heard::Other);
        assert_eq!(
            hear(&json!({"t":"projects","list":[{"path":"C:/p","name":"p"}]})),
            Heard::Projects(vec![("C:/p".into(), "p".into())])
        );
        assert_eq!(
            hear(&json!({"t":"error","id":"a","text":"paused"})),
            Heard::Error {
                id: Some("a".into()),
                text: "paused".into()
            }
        );
    }

    #[test]
    fn every_message_after_hello_is_stamped() {
        let mut c = Client::default();
        assert_eq!(c.hello()["kind"], "brother");
        assert!(!c.ready());
        assert_eq!(c.stamp(json!({"t":"x"})), json!({"t":"x"}));
        c.heard_hello(&json!({"t":"hello","s":"S"}));
        assert!(c.ready());
        assert_eq!(c.stamp(json!({"t":"x"}))["n"], 1);
        let second = c.stamp(json!({"t":"y"}));
        assert_eq!(
            (second["s"].as_str(), second["n"].as_u64()),
            (Some("S"), Some(2))
        );
        // A new connection counts again.
        c.hello();
        assert!(!c.ready());
    }

    #[test]
    fn a_stream_is_drawn_in_order() {
        let mut s = Streams::default();
        assert_eq!(s.fit("a", 10, 3, false), Fit::Gap);
        assert_eq!(s.fit("a", 10, 3, true), Fit::Reset);
        assert_eq!(s.fit("a", 13, 2, false), Fit::Next);
        assert_eq!(s.fit("a", 13, 2, false), Fit::Old);
        assert_eq!(s.fit("a", 20, 1, false), Fit::Gap);
        s.forget("a");
        assert_eq!(s.fit("a", 15, 1, false), Fit::Gap);
    }

    #[test]
    fn a_brothers_entry_becomes_a_tile() {
        let t0 = SystemTime::UNIX_EPOCH;
        let t1 = t0 + std::time::Duration::from_secs(60);
        let e = Entry {
            id: "a".into(),
            name: "A".into(),
            project: "p".into(),
            phase: Phase::Working,
            line: "Bash".into(),
            paused: false,
            since: None,
            agent: Some(Agent::Claude),
            talked: true,
            worktree: false,
        };
        let s = session(&on("vps"), &e, None, t0);
        assert_eq!(s.id, "a@vps");
        assert_eq!(s.cwd, "", "no folder here: it is the brother's");
        assert_eq!(s.label(), "A");
        assert_eq!(s.brother.as_ref().unwrap().project, "p");
        // The same phase keeps its age.
        let again = session(&on("vps"), &e, Some(&s), t1);
        assert_eq!(again.since, t0);
        // A turn that ended there is unread here.
        let idle = Entry {
            phase: Phase::Idle,
            ..e.clone()
        };
        let done = session(&on("vps"), &idle, Some(&again), t1);
        assert_eq!(
            (done.phase.clone(), done.unseen, done.since),
            (Phase::Done, true, t1)
        );
        // And stays so while the brother says idle.
        let later = t1 + std::time::Duration::from_secs(5);
        let still = session(&on("vps"), &idle, Some(&done), later);
        assert_eq!((still.phase, still.since), (Phase::Done, t1));
    }

    #[test]
    fn a_tile_takes_its_age_from_the_brother() {
        let t0 = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_000);
        let e = Entry {
            id: "a".into(),
            name: "A".into(),
            project: "p".into(),
            phase: Phase::Working,
            line: String::new(),
            paused: false,
            since: Some(400),
            agent: Some(Agent::Claude),
            talked: true,
            worktree: false,
        };
        // A client that just started still shows when the phase began.
        let s = session(&on("vps"), &e, None, t0);
        let at = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(400);
        assert_eq!((s.since, s.created), (at, at));
        // A brother clock ahead of this one is held to now.
        let ahead = Entry {
            since: Some(5_000),
            agent: Some(Agent::Claude),
            talked: true,
            worktree: false,
            ..e.clone()
        };
        assert_eq!(session(&on("vps"), &ahead, None, t0).since, t0);
        // A phase that changed there takes the brother's time too.
        let idle = Entry {
            phase: Phase::Idle,
            since: Some(900),
            agent: Some(Agent::Claude),
            talked: true,
            worktree: false,
            ..e.clone()
        };
        let done = session(&on("vps"), &idle, Some(&s), t0);
        let at = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(900);
        assert_eq!((done.phase, done.since), (Phase::Done, at));
    }

    #[test]
    fn a_project_is_found_by_a_name_only_one_folder_has() {
        let p = vec![
            ("C:/a/x".to_string(), "x".to_string()),
            ("C:/a/y".to_string(), "y".to_string()),
            ("D:/y".to_string(), "y".to_string()),
        ];
        assert_eq!(project_path(&p, "x"), Some("C:/a/x"));
        assert_eq!(project_path(&p, "y"), None);
        assert_eq!(project_path(&p, "z"), None);
    }

    #[test]
    fn a_brother_says_which_tiles_run_claude_code() {
        let list = json!({"t":"sessions","list":[
            {"id":"a"},
            {"id":"b","agent":"claude","shell":false},
            {"id":"c","agent":"codex","shell":false},
            {"id":"d","agent":"claude","shell":true},
            {"id":"e","agent":"claude","shell":false,"talked":false}
        ]});
        let Heard::Sessions(l) = hear(&list) else {
            panic!("not sessions");
        };
        let agents: Vec<_> = l.iter().map(|e| e.agent).collect();
        assert_eq!(
            agents,
            [
                Some(Agent::Claude),
                Some(Agent::Claude),
                None,
                None,
                Some(Agent::Claude)
            ]
        );
        assert!(l[0].talked && !l[4].talked);
        let t0 = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000);
        let shell = session(&on("b"), &l[3], None, t0);
        assert!(shell.shell);
        assert!(session(&on("b"), &l[2], None, t0).shell);
        assert!(!session(&on("b"), &l[4], None, t0).prompted);
    }

    /// The `tasks` example of `docs/PORTAL.md`.
    fn told_tasks() -> Value {
        json!({"t":"tasks","hold":false,"usage":false,"list":[
          {"intent":"7f3a9c","id":"0b6e","state":"done","project":"/home/me/widgets",
           "title":"Fix the login redirect","branch":"bot/fix-the-login-redirect",
           "kind":"branch","files":[],"reply":"I fixed it.","reply_cut":false,
           "turn":1,"by":"phone-1","at":1800000000u64,"ended":false},
          {"intent":"7f3a9d","id":"41c2","state":"done","project":"",
           "title":"Find three dentists near home and compare them","branch":"",
           "kind":"files","files":[{"name":"dentists.md","size":2140}],
           "reply":"Three compared, see dentists.md.","reply_cut":false,
           "turn":2,"by":"pc","at":1800000300u64,"ended":false}]})
    }

    fn tasks() -> Tasks {
        match hear_bot(&told_tasks()) {
            Some(BotHeard::Tasks(t)) => t,
            other => panic!("not tasks: {other:?}"),
        }
    }

    #[test]
    fn a_bot_says_so_in_its_hello() {
        assert!(is_bot(
            &json!({"t":"hello","v":3,"control":true,"s":"S","bot":1})
        ));
        assert!(!is_bot(&json!({"t":"hello","v":3,"control":true,"s":"S"})));
        assert!(!is_bot(&json!({"t":"hello","v":3,"bot":0})));
        assert!(!is_bot(&json!({"t":"hello","v":3,"bot":"yes"})));
    }

    #[test]
    fn a_bots_tasks_are_heard_as_the_protocol_tells_them() {
        let t = tasks();
        assert!(!t.hold && !t.usage && !t.held());
        assert_eq!(t.list.len(), 2);
        let repo = &t.list[0];
        assert_eq!(repo.intent, "7f3a9c");
        assert_eq!(repo.id, "0b6e");
        assert_eq!(repo.state, bot::State::Done);
        assert_eq!(repo.project, "/home/me/widgets");
        assert_eq!(repo.title, "Fix the login redirect");
        assert_eq!(repo.branch, "bot/fix-the-login-redirect");
        assert_eq!(repo.kind, bot::Kind::Branch);
        assert_eq!((repo.turn, repo.at, repo.ended), (1, 1_800_000_000, false));
        assert_eq!(repo.by, "phone-1");
        let home = &t.list[1];
        assert_eq!((home.project.as_str(), home.kind), ("", bot::Kind::Files));
        assert_eq!(
            home.files,
            [bot::File {
                name: "dentists.md".into(),
                size: 2140
            }]
        );
        assert_eq!(home.reply, "Three compared, see dentists.md.");
        // What the node's own types say reads the same.
        let node = bot::Told::Tasks(bot::Tasks {
            hold: true,
            usage: true,
            projects: Vec::new(),
            list: Vec::new(),
        });
        assert_eq!(
            hear_bot(&node.message()),
            Some(BotHeard::Tasks(Tasks {
                hold: true,
                usage: true,
                list: Vec::new(),
                projects: Vec::new(),
                schedules: Vec::new(),
                sensors: Vec::new(),
            }))
        );
        // A task without an intent, or in a state a newer bot made up, is
        // left out and the rest stands.
        let odd = json!({"t":"tasks","hold":true,"list":[
            {"id":"a","state":"done"},
            {"intent":"i1","state":"pondering"},
            {"intent":"i2","state":"queued"}]});
        let Some(BotHeard::Tasks(t)) = hear_bot(&odd) else {
            panic!("not tasks");
        };
        assert!(t.held());
        assert_eq!(t.list.len(), 1);
        assert_eq!(
            (t.list[0].intent.as_str(), t.list[0].state),
            ("i2", bot::State::Queued)
        );
        assert_eq!(t.list[0].kind, bot::Kind::None);
    }

    #[test]
    fn a_bots_answers_name_the_intent_they_are_for() {
        let tasked = json!({"t":"tasked","intent":"7f3a9c","id":"","kind":"branch",
            "branch":"bot/fix-the-login-redirect"});
        assert_eq!(
            hear_bot(&tasked),
            Some(BotHeard::Tasked {
                intent: "7f3a9c".into(),
                id: String::new(),
                kind: bot::Kind::Branch,
                branch: "bot/fix-the-login-redirect".into()
            })
        );
        let refused = bot::refused_message("task", "7f3a9c", "The bot is on hold.");
        assert_eq!(
            hear_bot(&refused),
            Some(BotHeard::Refused {
                what: "task".into(),
                intent: Some("7f3a9c".into()),
                text: "The bot is on hold.".into()
            })
        );
        assert_eq!(
            hear_bot(&json!({"t":"error","text":"view only","for":"bot_hold"})),
            Some(BotHeard::Refused {
                what: "bot_hold".into(),
                intent: None,
                text: "view only".into()
            })
        );
        // Any other error is the session client's to hear.
        assert_eq!(
            hear_bot(&json!({"t":"error","id":"a","text":"paused"})),
            None
        );
        assert_eq!(
            hear_bot(&json!({"t":"error","text":"view only","for":"start"})),
            None
        );
        assert_eq!(hear_bot(&json!({"t":"tasked","id":"a"})), None);
        assert_eq!(hear_bot(&json!({"t":"sessions","list":[]})), None);
        assert_eq!(
            hear_bot(&json!({"t":"reply","id":"0b6e","text":"All of it."})),
            Some(BotHeard::Reply {
                id: "0b6e".into(),
                text: "All of it.".into()
            })
        );
    }

    #[test]
    fn what_is_said_to_a_bot_is_as_the_protocol_says() {
        assert_eq!(
            task_message(
                "7f3a9c",
                Some("/home/me/widgets"),
                "Fix the login redirect",
                Some("opus")
            ),
            json!({"t":"task","intent":"7f3a9c","project":"/home/me/widgets",
                "prompt":"Fix the login redirect","model":"opus"})
        );
        // A home task names no project at all.
        let home = "Find three dentists near home and compare them";
        assert_eq!(
            task_message("7f3a9d", None, home, None),
            json!({"t":"task","intent":"7f3a9d","prompt":home})
        );
        assert_eq!(
            task_message("i", Some(""), "x", Some(" ")),
            json!({"t":"task","intent":"i","prompt":"x"})
        );
        assert_eq!(
            say_message("7f3a9c", "Also fix the logout"),
            json!({"t":"task_say","intent":"7f3a9c","text":"Also fix the logout"})
        );
        assert_eq!(
            stop_message("7f3a9c"),
            json!({"t":"task_stop","intent":"7f3a9c"})
        );
        assert_eq!(hold_message(true), json!({"t":"bot_hold","on":true}));
        // The node reads each of them as its own.
        assert!(matches!(
            bot::Heard::read(&task_message("i", None, "x", None)),
            Some(bot::Heard::Task(a)) if a.project.is_empty()
        ));
        assert!(bot::Heard::read(&say_message("i", "x")).is_some());
        assert!(bot::Heard::read(&stop_message("i")).is_some());
        assert!(bot::Heard::read(&hold_message(false)).is_some());
        let i = intent(1_800_000_000_000, 3);
        assert!(!i.is_empty() && i.len() <= bot::INTENT_MOST);
        assert_ne!(i, intent(1_800_000_000_000, 4));
    }

    #[test]
    fn a_cowork_bot_says_so_and_tells_its_projects_and_branches() {
        assert!(is_cowork(&json!({"t":"hello","v":3,"bot":1,"cowork":1})));
        assert!(!is_cowork(&json!({"t":"hello","v":3,"bot":1})));
        // Cowork means nothing on a machine that takes no tasks.
        assert!(!is_cowork(&json!({"t":"hello","v":3,"cowork":1})));
        // The example of "Projects and cowork".
        let told = json!({"t":"tasks","hold":false,"usage":false,
         "projects":[{"name":"widgets","url":"https://github.com/acme/widgets.git",
           "project":"/home/bot/work/widgets","mirror":"ready","why":""}],
         "list":[{"intent":"7f3a9e","id":"5d10","state":"done","project":"/home/bot/work/widgets",
           "title":"Finish the export dialog","branch":"bot/finish-the-export-dialog",
           "kind":"branch","files":[],"reply":"PDF export works.",
           "reply_cut":false,"turn":1,"by":"pc","at":1800000600u64,"ended":false,
           "base":"feature/export","behind":true,
           "branch_url":"https://github.com/acme/widgets/tree/bot/finish-the-export-dialog"}]});
        let Some(BotHeard::Tasks(t)) = hear_bot(&told) else {
            panic!("not tasks");
        };
        assert_eq!(t.projects[0].project, "/home/bot/work/widgets");
        assert_eq!(t.projects[0].mirror, "ready");
        let task = &t.list[0];
        assert_eq!((task.base.as_str(), task.behind), ("feature/export", true));
        assert!(task
            .branch_url
            .ends_with("/tree/bot/finish-the-export-dialog"));
        assert!(pullable(task));
        // An older bot's tasks read as before.
        assert!(tasks().projects.is_empty() && !tasks().list[0].behind);
        assert_eq!(
            hear_bot(&json!({"t":"bot_projected","name":"widgets",
                "url":"https://github.com/acme/widgets.git","project":"/home/bot/work/widgets","ok":true})),
            Some(BotHeard::Projected {
                name: "widgets".into(),
                url: "https://github.com/acme/widgets.git".into(),
                project: "/home/bot/work/widgets".into()
            })
        );
        // A refused project is named by its name, as it has no intent.
        assert_eq!(
            hear_bot(
                &json!({"t":"error","for":"bot_project","name":"widgets","text":"No access."})
            ),
            Some(BotHeard::Refused {
                what: "bot_project".into(),
                intent: Some("widgets".into()),
                text: "No access.".into()
            })
        );
    }

    #[test]
    fn a_project_goes_to_the_bot_only_from_github() {
        let remotes = |list: &[(&str, &str)]| -> Vec<(String, String)> {
            list.iter()
                .map(|(n, u)| (n.to_string(), u.to_string()))
                .collect()
        };
        assert_eq!(
            bot_repo(&remotes(&[("origin", "git@github.com:acme/widgets.git")])),
            Some(("widgets".into(), "https://github.com/acme/widgets".into()))
        );
        assert_eq!(
            bot_repo(&remotes(&[(
                "origin",
                "https://gitlab.com/acme/widgets.git"
            )])),
            None
        );
        assert_eq!(bot_repo(&[]), None);
        // A name a folder there may not start with is cut to one it may.
        assert_eq!(
            bot_repo(&remotes(&[("origin", "https://github.com/acme/.dotfiles")])).map(|r| r.0),
            Some("dotfiles".into())
        );
        let project = |url: &str, mirror: &str| BotProject {
            name: "widgets".into(),
            url: url.into(),
            project: "/home/bot/work/widgets".into(),
            mirror: mirror.into(),
            why: String::new(),
        };
        let url = "https://github.com/acme/widgets";
        let known = [project("https://github.com/Acme/Widgets.git", "ready")];
        assert_eq!(registered(&known, url), Some(&known[0]));
        // Not yet copied is fine, the first task makes the copy; a failed
        // copy is registered again.
        assert!(registered(&[project(url, "none")], url).is_some());
        assert!(registered(&[project(url, "failed")], url).is_none());
        assert!(registered(&[project("https://github.com/acme/other", "ready")], url).is_none());
    }

    #[test]
    fn a_handed_session_goes_with_its_branch_and_background() {
        let task = task_message(
            "i",
            Some("/home/bot/work/widgets"),
            "Take over: export",
            None,
        );
        assert_eq!(
            handed_message(task.clone(), Some("feature/export"), Some("Goal: export.")),
            json!({"t":"task","intent":"i","project":"/home/bot/work/widgets",
                "prompt":"Take over: export","base":"feature/export","context":"Goal: export."})
        );
        assert_eq!(handed_message(task.clone(), Some(" "), Some("")), task);
        assert_eq!(
            project_message("widgets", "https://github.com/acme/widgets"),
            json!({"t":"bot_project","name":"widgets","url":"https://github.com/acme/widgets"})
        );
        let text = handover("Export to PDF", "feature/export", "CSV works, PDF is next.");
        assert!(text.contains("Its goal: Export to PDF\n"));
        assert!(text.contains("Its branch: feature/export\n"));
        assert!(text.ends_with("CSV works, PDF is next."));
        // A long reply is cut to what the bot takes, on a whole character.
        let long = "\u{e6}".repeat(CONTEXT_MOST);
        let cut = handover("Goal", "main", &long);
        assert!(cut.len() <= CONTEXT_MOST && cut.contains("Its goal: Goal"));
        assert!(handed_message(task, None, Some(&long))["context"]
            .as_str()
            .is_some_and(|c| c.len() <= CONTEXT_MOST));
        assert!(!handover("Goal", "", "").contains("reply"));
    }

    #[test]
    fn a_branch_is_pushed_before_the_bot_takes_it_over() {
        assert_eq!(push_first("feature/export", Some(0)), None);
        assert!(
            push_first("feature/export", Some(2)).is_some_and(|w| w
                .starts_with("Push feature/export first")
                && w.contains("2 commits"))
        );
        assert!(push_first("feature/export", None).is_some_and(|w| w.contains("not on GitHub")));
    }

    #[test]
    fn the_bots_branch_is_worked_on_beside_the_project() {
        assert_eq!(
            pull_folder("C:/code/app", "bot/fix-login"),
            "C:/code/app.bot-fix-login"
        );
        assert_eq!(
            pull_folder("C:\\code\\app\\", "bot/fix-login"),
            "C:/code/app.bot-fix-login"
        );
        let mut t = tasks().list.remove(0);
        assert!(pullable(&t));
        t.turn = 0;
        assert!(!pullable(&t), "nothing is pushed before a turn ends");
        // A home task's work is files, not a branch.
        assert!(!pullable(&tasks().list[1]));
    }

    #[test]
    fn a_task_is_sent_again_with_its_intent_until_it_is_answered() {
        let mut asks = Asks::default();
        let first = task_message("i1", None, "One", None);
        asks.ask(&first, 100);
        asks.ask(&task_message("i2", None, "Two", None), 100);
        // The same press kept twice is still one.
        asks.ask(&first, 101);
        // Nothing to send while the link holds and the answer is young.
        assert_eq!(asks.again(110, false), (Vec::new(), Vec::new()));
        // The link dropped and came back: both go again, unchanged.
        let (send, lapsed) = asks.again(112, true);
        assert_eq!(send[0], first);
        assert_eq!(send.len(), 2);
        assert!(lapsed.is_empty());
        assert!(asks.settle("i1"));
        assert!(!asks.settle("i1"));
        // No answer on a link that held: sent again after a while.
        assert!(asks.again(112 + ASK_AGAIN - 1, false).0.is_empty());
        let (send, _) = asks.again(112 + ASK_AGAIN, false);
        assert_eq!(send.len(), 1);
        assert_eq!(send[0]["intent"], "i2");
        // A refusal settles it as an answer does, and it is never sent again.
        assert!(asks.settle("i2"));
        assert!(asks.is_empty());
        assert!(asks.again(10_000, true).0.is_empty());
    }

    #[test]
    fn a_task_the_bot_lists_is_answered_and_one_never_answered_is_given_up() {
        let mut asks = Asks::default();
        asks.ask(
            &task_message("7f3a9c", None, "Fix the login redirect", None),
            100,
        );
        asks.ask(&task_message("lost", None, "Lost", None), 100);
        // Its `tasked` was lost with the link, but the list shows it.
        assert_eq!(asks.listed(&tasks()), ["7f3a9c"]);
        let (send, lapsed) = asks.again(100 + ASK_FOR, true);
        assert!(send.is_empty());
        assert_eq!(lapsed.len(), 1);
        assert_eq!(lapsed[0].intent, "lost");
        assert!(asks.is_empty());
    }

    fn listed(id: &str, phase: Phase, line: &str) -> Entry {
        Entry {
            id: id.into(),
            name: "widgets".into(),
            project: "widgets".into(),
            phase,
            line: line.into(),
            paused: false,
            since: None,
            agent: Some(Agent::Claude),
            talked: true,
            worktree: true,
        }
    }

    fn names(path: &str) -> Option<String> {
        (path == "/home/me/widgets").then(|| "widgets".to_string())
    }

    #[test]
    fn a_task_with_a_session_is_that_sessions_tile_and_never_a_second() {
        let t = tasks();
        let now = 1_800_000_400;
        let list = [
            listed("0b6e", Phase::Idle, ""),
            listed("other", Phase::Working, "Bash"),
        ];
        let shown = with_tasks(&list, &t.list, &names, now);
        assert_eq!(shown.len(), 3);
        // The session's tile, under the task's title, with its reply.
        assert_eq!(shown[0].id, "0b6e");
        assert_eq!(shown[0].name, "Fix the login redirect");
        assert_eq!(shown[0].line, "I fixed it.");
        assert_eq!(shown[0].phase, Phase::Idle);
        assert_eq!(shown[0].agent, Some(Agent::Claude));
        // A session no task is about is left as it is.
        assert_eq!(shown[1], list[1]);
        // The home task's session is gone: a tile of its own, under Me.
        let home = &shown[2];
        assert_eq!(home.id, task_tile("7f3a9d"));
        assert!(is_task_tile(&home.id) && !is_task_tile("0b6e"));
        assert_eq!(home.project, HOME);
        assert_eq!(home.name, "Find three dentists near home and compare them");
        assert_eq!(home.phase, Phase::Done);
        assert_eq!(home.line, "Three compared, see dentists.md.");
        assert_eq!(home.since, Some(1_800_000_300));
        assert_eq!(home.agent, None);
        // Each tile leads back to its task.
        assert_eq!(
            tile_task(&t.list, "0b6e").map(|t| t.intent.as_str()),
            Some("7f3a9c")
        );
        assert_eq!(
            tile_task(&t.list, &home.id).map(|t| t.intent.as_str()),
            Some("7f3a9d")
        );
        assert_eq!(tile_task(&t.list, "other"), None);
        assert_eq!(tile_task(&t.list, ""), None);
    }

    #[test]
    fn a_home_tasks_session_shares_the_bots_own_cluster() {
        let mut t = tasks();
        t.list[1].id = "9c1d".into();
        t.list[1].state = bot::State::Working;
        // Its session runs in the bot's home folder and is listed by it.
        let session = Entry {
            id: "9c1d".into(),
            project: "me".into(),
            ..listed("9c1d", Phase::Working, "Bash")
        };
        let shown = bot_tiles("vps", &[session], &t, &names, t.list[1].at);
        let own = shown
            .iter()
            .find(|e| is_bot_tile(&e.id))
            .map(|e| e.project.clone());
        let home = shown
            .iter()
            .find(|e| e.id == "9c1d")
            .map(|e| e.project.clone());
        assert_eq!(own.as_deref(), Some(HOME));
        assert_eq!(home, own);
        // Once its session is gone, its tile stays in that cluster.
        let gone = bot_tiles("vps", &[], &t, &names, t.list[1].at);
        let tile = gone.iter().find(|e| e.id == task_tile(&t.list[1].intent));
        assert_eq!(tile.map(|e| e.project.as_str()), Some(HOME));
    }

    #[test]
    fn a_tasks_tile_stands_as_the_task_does() {
        let task = |state: bot::State, reply: &str| Task {
            state,
            reply: reply.into(),
            ..tasks().list.remove(0)
        };
        use bot::State::*;
        let phase = |s| task_phase(&task(s, "It broke."));
        assert_eq!(phase(Queued), Some(Phase::Idle));
        assert_eq!(phase(Starting), Some(Phase::Working));
        assert_eq!(phase(Working), Some(Phase::Working));
        assert_eq!(phase(Waiting), Some(Phase::Waiting(WaitReason::Input)));
        assert_eq!(phase(Done), Some(Phase::Done));
        assert_eq!(
            phase(Failed),
            Some(Phase::Waiting(WaitReason::Error("It broke.".into())))
        );
        assert_eq!(phase(Stopped), None);
        assert_eq!(task_line(&task(Queued, ""), ""), "Queued");
        assert_eq!(task_line(&task(Working, ""), ""), "Working");
        // A session at work says more than the word does.
        assert_eq!(task_line(&task(Working, "old reply"), "Bash"), "Bash");
        assert_eq!(task_line(&task(Waiting, ""), "Allow Bash?"), "Allow Bash?");
        assert_eq!(task_line(&task(Waiting, ""), ""), "Waits for you");
        assert_eq!(
            task_line(&task(Done, "All\n\n  done   now."), "idle"),
            "All done now."
        );
        assert_eq!(task_line(&task(Done, ""), ""), "Done");
        assert_eq!(
            task_line(&task(Failed, "No route."), "x"),
            "Failed: No route."
        );
        let long = task_line(&task(Done, &"word ".repeat(200)), "");
        assert_eq!(long.chars().count(), LINE_MOST);
        assert!(long.ends_with('\u{2026}'));
    }

    #[test]
    fn a_stopped_task_and_one_long_over_show_no_tile() {
        let mut t = tasks().list;
        t[0].id = String::new();
        t[1].state = bot::State::Stopped;
        let at = t[0].at;
        let shown = with_tasks(&[], &t, &names, at + 60);
        assert_eq!(shown.len(), 1);
        assert_eq!(shown[0].id, task_tile("7f3a9c"));
        assert_eq!(shown[0].project, "widgets");
        assert!(with_tasks(&[], &t, &names, at + SHOWN_FOR).is_empty());
        // A failure waits to be seen for as long as the bot keeps it.
        t[0].state = bot::State::Failed;
        assert_eq!(with_tasks(&[], &t, &names, at + SHOWN_FOR * 3).len(), 1);
        // One still at work is shown however long it takes.
        t[0].state = bot::State::Working;
        assert_eq!(with_tasks(&[], &t, &names, at + SHOWN_FOR * 3).len(), 1);
        // A project the bot does not list goes by its folder's name.
        assert_eq!(task_project("/srv/shop/", &names), "shop");
        assert_eq!(task_project("C:\\work\\app", &names), "app");
        assert_eq!(task_project("", &names), HOME);
    }

    #[test]
    fn only_a_failure_the_board_had_was_told_before() {
        let mut t = tasks();
        t.list[0].state = bot::State::Failed;
        t.list[0].ended = true;
        let mut b = BoardBot {
            key: "node-vps".into(),
            name: "vps".into(),
            linked: true,
            control: true,
            tasks: t,
        };
        let id = local_id("node-vps", &task_tile("7f3a9c"));
        assert_eq!(failures_told(&[b.clone()]), HashSet::from([id]));
        // Its session still up, its tile never said that it failed.
        b.tasks.list[0].ended = false;
        assert!(failures_told(&[b]).is_empty());
    }

    #[test]
    fn a_bot_keeps_its_own_tile_with_every_task_closed() {
        let mut t = tasks();
        t.list.clear();
        let shown = bot_tiles("vps", &[], &t, &names, 1_800_000_000);
        assert_eq!(shown.len(), 1);
        let own = &shown[0];
        assert!(is_bot_tile(&own.id) && !is_task_tile(&own.id));
        assert_eq!((own.name.as_str(), own.project.as_str()), ("vps", HOME));
        assert_eq!(own.line, "Ready for a task");
        assert_eq!(own.phase, Phase::Idle);
        // It stands for no task, so no task's menu is offered on it.
        assert_eq!(tile_task(&tasks().list, &own.id), None);
        // With tasks it comes first and says how they stand.
        let mut t = tasks();
        t.list[0].state = bot::State::Waiting;
        t.list[1].state = bot::State::Working;
        t.hold = true;
        let shown = bot_tiles("vps", &[], &t, &names, t.list[0].at);
        assert_eq!(shown.len(), 3);
        assert!(is_bot_tile(&shown[0].id));
        assert_eq!(shown[0].line, "On hold, 1 waiting for you, 1 at work");
        t.usage = true;
        t.list.clear();
        assert_eq!(bot_line(&t), "On hold (usage limit)");
    }

    #[test]
    fn a_task_is_found_by_its_intent_or_its_title() {
        let t = tasks().list;
        let found = |w: &str| find_task(&t, w).map(|t| t.intent.clone());
        assert_eq!(found("7f3a9d"), Ok("7f3a9d".into()));
        assert_eq!(found("fix the login redirect"), Ok("7f3a9c".into()));
        assert_eq!(found("dentists"), Ok("7f3a9d".into()));
        assert!(found("nothing like it").unwrap_err().contains("No task"));
        // A word two titles hold names neither.
        let both = found("e").unwrap_err();
        assert!(both.contains("7f3a9c") && both.contains("7f3a9d"));
        assert!(found("").is_err());
    }

    #[test]
    fn a_wish_reads_back_and_finds_its_bot() {
        let wish = Wish::Task {
            on: None,
            project: Some("widgets".into()),
            prompt: "Fix it".into(),
            model: None,
        };
        let text = serde_json::to_string(&wish).unwrap();
        assert!(text.contains("\"do\":\"task\""));
        assert_eq!(serde_json::from_str::<Wish>(&text).unwrap(), wish);
        let bare: Wish = serde_json::from_str(r#"{"do":"hold","hold":true}"#).unwrap();
        assert_eq!(
            bare,
            Wish::Hold {
                on: None,
                hold: true
            }
        );
        assert_eq!(bare.on(), None);
        let one = [("node-vps".to_string(), "vps".to_string())];
        let two = [one[0].clone(), ("abc".to_string(), "Desk".to_string())];
        assert_eq!(wished_bot(&one, None), Ok("node-vps".into()));
        assert_eq!(wished_bot(&two, Some("desk")), Ok("abc".into()));
        assert_eq!(wished_bot(&two, Some("node-vps")), Ok("node-vps".into()));
        assert!(wished_bot(&two, None).unwrap_err().contains("--on"));
        assert!(wished_bot(&two, Some("laptop"))
            .unwrap_err()
            .contains("vps, Desk"));
        assert!(wished_bot(&[], None).unwrap_err().contains("No bot"));
    }

    #[test]
    fn closing_a_task_asks_only_while_it_works() {
        assert_eq!(
            close_message("7f3a9c"),
            json!({"t":"task_close","intent":"7f3a9c"})
        );
        assert_eq!(
            close_finished_message(),
            json!({"t":"task_close","finished":true})
        );
        let t = |state| Task {
            intent: "i".into(),
            id: String::new(),
            state,
            project: String::new(),
            title: "x".into(),
            branch: String::new(),
            kind: bot::Kind::None,
            files: Vec::new(),
            reply: String::new(),
            reply_cut: false,
            turn: 0,
            by: String::new(),
            at: 0,
            ended: false,
            base: String::new(),
            behind: false,
            branch_url: String::new(),
        };
        for state in [bot::State::Done, bot::State::Failed, bot::State::Stopped] {
            assert!(finished(&t(state)) && !close_asks(&t(state)), "{state:?}");
        }
        for state in [
            bot::State::Queued,
            bot::State::Starting,
            bot::State::Working,
            bot::State::Waiting,
        ] {
            assert!(!finished(&t(state)) && close_asks(&t(state)), "{state:?}");
        }
        // A refusal names what it refused, the intent when it had one.
        let one = json!({"t":"error","for":"task_close","intent":"i","text":"No task is i."});
        assert_eq!(
            hear_bot(&one),
            Some(BotHeard::Refused {
                what: "task_close".into(),
                intent: Some("i".into()),
                text: "No task is i.".into(),
            })
        );
        let all = json!({"t":"error","for":"task_close","text":"busy"});
        assert!(matches!(
            hear_bot(&all),
            Some(BotHeard::Refused { intent: None, .. })
        ));
    }

    #[test]
    fn a_close_wish_reads_back_and_only_one_asks() {
        let one = Wish::Close {
            on: Some("vps".into()),
            task: "Fix it".into(),
        };
        let text = serde_json::to_string(&one).unwrap();
        assert!(text.contains("\"do\":\"close\""));
        assert_eq!(serde_json::from_str::<Wish>(&text).unwrap(), one);
        let all: Wish = serde_json::from_str(r#"{"do":"close_finished"}"#).unwrap();
        assert_eq!(all, Wish::CloseFinished { on: None });
        assert_eq!(one.on(), Some("vps"));
        assert!(one.asks_first());
        assert!(!all.asks_first());
        assert!(!Wish::Hold {
            on: None,
            hold: true
        }
        .asks_first());
        assert!(Wish::Hold {
            on: None,
            hold: false
        }
        .asks_first());
    }
    #[test]
    fn a_bots_schedules_are_heard_and_said_as_the_contract_says() {
        let hello = json!({"t":"hello","v":3,"bot":1,"schedules":1});
        assert!(is_schedules(&hello));
        assert!(!is_schedules(&json!({"t":"hello","v":3,"bot":1})));
        assert!(!is_schedules(&json!({"t":"hello","v":3,"schedules":1})));
        let told = json!({"t":"tasks","hold":false,"usage":false,"list":[],"schedules":[
            {"id":"s1","name":"Morning brief","when":{"every":"weekdays","at":"07:30"},
             "tz":"Europe/Copenhagen","prompt":"Brief me","on":true,"next":1800000000u64,
             "last":0,"last_intent":"","by":"pc"},
            {"id":"s2","name":"Tidy","when":{"every":"hours","hours":4},"tz":"UTC",
             "prompt":"Tidy up","project":"/home/bot/work/widgets","on":false,"next":0,
             "last":1799990000u64,"last_intent":"i9","by":"bot:7f3a9c"},
            {"id":"s3","name":"Odd","when":{"every":"fortnight"},"prompt":"x"}]});
        let Some(BotHeard::Tasks(t)) = hear_bot(&told) else {
            panic!("not tasks");
        };
        assert_eq!(t.schedules.len(), 2, "one a newer bot made up is left out");
        let (brief, tidy) = (&t.schedules[0], &t.schedules[1]);
        assert_eq!(brief.when, When::Weekdays { at: "07:30".into() });
        assert!(brief.on && !brief.by_bot() && brief.project.is_none());
        assert!(tidy.by_bot() && !tidy.on);
        assert_eq!(tidy.when, When::Hours { hours: 4 });
        // Switching one off sends it whole, under its id.
        let mut off = brief.draft();
        off.on = Some(false);
        assert_eq!(
            schedule_message(&off),
            json!({"t":"bot_schedule","id":"s1","name":"Morning brief",
                   "when":{"every":"weekdays","at":"07:30"},"tz":"Europe/Copenhagen",
                   "prompt":"Brief me","on":false})
        );
        let new = ScheduleDraft {
            id: None,
            name: "Weekly".into(),
            when: When::Week {
                day: "mon".into(),
                at: "09:00".into(),
            },
            tz: String::new(),
            prompt: "Plan the week".into(),
            project: Some("/home/bot/work/widgets".into()),
            on: None,
        };
        assert_eq!(
            schedule_message(&new),
            json!({"t":"bot_schedule","name":"Weekly","when":{"every":"week","day":"mon","at":"09:00"},
                   "prompt":"Plan the week","project":"/home/bot/work/widgets"})
        );
        assert_eq!(
            schedule_remove_message("s1"),
            json!({"t":"bot_schedule_remove","id":"s1"})
        );
        assert_eq!(
            schedule_run_message("s1"),
            json!({"t":"bot_schedule_run","id":"s1"})
        );
        // A refusal names the schedule by its id.
        assert_eq!(
            hear_bot(
                &json!({"t":"error","for":"bot_schedule","id":"s1","text":"No such schedule."})
            ),
            Some(BotHeard::Refused {
                what: "bot_schedule".into(),
                intent: Some("s1".into()),
                text: "No such schedule.".into(),
            })
        );
        assert_eq!(
            find_schedule(&t.schedules, "tidy").map(|s| s.id.as_str()),
            Ok("s2")
        );
        assert_eq!(
            find_schedule(&t.schedules, "s1").map(|s| s.id.as_str()),
            Ok("s1")
        );
        assert!(find_schedule(&t.schedules, "nope")
            .unwrap_err()
            .contains("Morning brief, Tidy"));
    }

    #[test]
    fn a_rhythm_reads_as_typed_and_says_itself_in_plain_words() {
        let day = |at: &str| When::Day { at: at.into() };
        let week = |d: &str, at: &str| When::Week {
            day: d.into(),
            at: at.into(),
        };
        for (typed, when) in [
            ("every day 07:30", day("07:30")),
            ("Daily at 7:30", day("07:30")),
            ("7.30", day("07:30")),
            ("every day at 7:30 pm", day("19:30")),
            ("12am", day("00:00")),
            ("weekdays 8am", When::Weekdays { at: "08:00".into() }),
            ("Monday 09:00", week("mon", "09:00")),
            ("on mondays at 9", week("mon", "09:00")),
            ("tues 17:15", week("tue", "17:15")),
            ("every 4 hours", When::Hours { hours: 4 }),
            ("hourly", When::Hours { hours: 1 }),
            ("every hour", When::Hours { hours: 1 }),
            ("6h", When::Hours { hours: 6 }),
        ] {
            assert_eq!(parse_rhythm(typed), Ok(when.clone()), "{typed}");
            assert_eq!(
                parse_rhythm(&rhythm_input(&when)),
                Ok(when),
                "{typed} round trip"
            );
        }
        for bad in [
            "",
            "daily",
            "25:00",
            "7:3",
            "monday tuesday 9",
            "every 0 hours",
            "13pm",
            "soon 9",
        ] {
            assert_eq!(parse_rhythm(bad), Err(RHYTHM_HELP.into()), "{bad}");
        }
        assert_eq!(rhythm_words(&day("07:30")), "Every day at 07:30");
        assert_eq!(
            rhythm_words(&When::Weekdays { at: "07:30".into() }),
            "Weekdays at 07:30"
        );
        assert_eq!(rhythm_words(&week("wed", "18:00")), "Wednesdays at 18:00");
        assert_eq!(rhythm_words(&When::Hours { hours: 1 }), "Every hour");
        assert_eq!(rhythm_words(&When::Hours { hours: 3 }), "Every 3 hours");
    }

    #[test]
    fn a_run_is_told_in_local_time() {
        // Sunday 13 December 2026, 12:00 UTC; an hour ahead in Copenhagen.
        let now = 1_797_163_200;
        let cph = 3600;
        assert_eq!(local_when(now + 2 * 3600, now, cph), "today 15:00");
        assert_eq!(
            local_when(now + 19 * 3600 + 30 * 60, now, cph),
            "tomorrow 08:30"
        );
        assert_eq!(local_when(now + 3 * 86_400, now, cph), "Wed 13:00");
        assert_eq!(local_when(now + 20 * 86_400, now, cph), "2 Jan 13:00");
        assert_eq!(local_when(now - 86_400, now, cph), "yesterday 13:00");
        assert_eq!(local_when(0, now, cph), "");
    }

    #[test]
    fn the_pcs_zone_is_named_as_a_bot_on_linux_knows_it() {
        assert_eq!(
            pc_zone(Some("Romance Standard Time"), 3600),
            "Europe/Copenhagen"
        );
        assert_eq!(
            pc_zone(Some("Eastern Standard Time"), -5 * 3600),
            "America/New_York"
        );
        assert_eq!(
            pc_zone(Some("Nowhere Standard Time"), 2 * 3600),
            "Etc/GMT-2"
        );
        assert_eq!(pc_zone(None, -3 * 3600), "Etc/GMT+3");
        assert_eq!(pc_zone(None, 0), "UTC");
        assert_eq!(pc_zone(None, 5 * 3600 + 1800), "UTC");
    }

    #[test]
    fn a_bots_sensors_are_heard_and_said_as_the_contract_says() {
        assert!(is_sensors(&json!({"t":"hello","v":3,"bot":1,"sensors":1})));
        assert!(!is_sensors(&json!({"t":"hello","v":3,"bot":1})));
        assert!(!is_sensors(&json!({"t":"hello","v":3,"sensors":1})));
        let told = json!({"t":"tasks","hold":false,"usage":false,"list":[],"sensors":[
            {"id":"9b3e01c4","name":"exit1 errors","every":5,"cooldown":120,
             "path":"/home/bot/me/sensors/errors.sh","project":"site","on":true,
             "last":1800000300u64,"last_result":"fired","last_reason":"5xx at 4.1%",
             "fired_at":1800000300u64,"by":"bot:t1a2b","made":1799990000u64},
            {"id":"n2","name":"ci","every":60,"cooldown":120,"path":"/home/bot/me/sensors/ci.sh",
             "on":false,"last":0,"last_result":null,"last_reason":"","fired_at":0,"by":"phone","made":1},
            {"id":"n3","name":"odd","every":5,"on":true,"last_result":"pondering"}]});
        let Some(BotHeard::Tasks(t)) = hear_bot(&told) else {
            panic!("not tasks");
        };
        assert_eq!(t.sensors.len(), 2, "one a newer bot made up is left out");
        let (errors, ci) = (&t.sensors[0], &t.sensors[1]);
        assert_eq!(errors.last_result, Some(SensorResult::Fired));
        assert_eq!(errors.project.as_deref(), Some("site"));
        assert!(errors.by_bot() && !ci.by_bot());
        assert_eq!(
            (ci.last_result, ci.project.as_deref(), ci.on),
            (None, None, false)
        );
        assert_eq!(
            sensor_switch_message("n2", true),
            json!({"t":"bot_sensor","id":"n2","on":true})
        );
        assert_eq!(
            sensor_remove_message("n2"),
            json!({"t":"bot_sensor_remove","id":"n2"})
        );
        assert_eq!(
            sensor_run_message("n2"),
            json!({"t":"bot_sensor_run","id":"n2"})
        );
        assert_eq!(
            hear_bot(
                &json!({"t":"error","for":"bot_sensor_run","id":"n2","text":"It is running now."})
            ),
            Some(BotHeard::Refused {
                what: "bot_sensor_run".into(),
                intent: Some("n2".into()),
                text: "It is running now.".into(),
            })
        );
        assert_eq!(every_words(5), "Every 5 minutes");
        assert_eq!(every_words(60), "Every hour");
        assert_eq!(every_words(180), "Every 3 hours");
        assert_eq!(every_words(90), "Every 90 minutes");
    }

    #[test]
    fn a_schedule_wish_asks_first_unless_it_switches_one_off() {
        let off = Wish::ScheduleSwitch {
            on: None,
            schedule: "s1".into(),
            enable: false,
        };
        assert!(!off.asks_first());
        let text = serde_json::to_string(&off).unwrap();
        assert_eq!(serde_json::from_str::<Wish>(&text).unwrap(), off);
        for asks in [
            Wish::ScheduleSwitch {
                on: None,
                schedule: "s1".into(),
                enable: true,
            },
            Wish::ScheduleRun {
                on: None,
                schedule: "s1".into(),
            },
            Wish::ScheduleRemove {
                on: Some("vps".into()),
                schedule: "s1".into(),
            },
            Wish::ScheduleAdd {
                on: None,
                name: "Brief".into(),
                rhythm: "weekdays 07:30".into(),
                prompt: "Brief me".into(),
                project: None,
            },
        ] {
            assert!(asks.asks_first(), "{asks:?}");
        }
    }
}
