//! `horadric node`: the bot's node, Horadric on a Linux server with no
//! tiles (see docs/plan/bot.md). The bot is the only thing Horadric
//! offers on Linux (decided by the human on 2026-12-20): a node that was
//! never told `horadric node bot on` serves, links and updates itself,
//! but starts no session.
//!
//! `horadric node` runs the same hook listener the app runs, on its port,
//! and the session hosts, and serves them to viewers on a socket of its
//! own through the same `Server` the Windows UI serves phones and
//! brothers with, this machine being its `Serve`. `horadric node --stdio`
//! is what `ssh <host> horadric node --stdio` runs: it carries frames
//! between its stdin and stdout and that socket, so `ssh` alone does the
//! keys and the encryption. `horadric node install` makes it a systemd
//! user service, with the hooks.
//!
//! It keeps its sessions and the folders they worked in on disk
//! (`node_state`), so a restart attaches the hosts that outlived it under
//! their names and brings the rest back paused, for `resume`. Sessions are
//! handed to and from a Windows PC over the same link (`handing`).
//!
//! It holds a lore as a Windows PC does (see the plan's "Lore on a
//! node"): the same memory thread keeps its sessions' transcripts and
//! answers their `lore_recall`, its agents get `horadric mcp`, and the
//! lore of each project is shared with a linked brother by repository,
//! whatever carries the link.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use horadric_core::bot;
use horadric_core::bot_clock;
use horadric_core::node::{self as framing, Decoder, PREAMBLE};
use horadric_core::portal::PushSub;
use horadric_core::serving::{answers, Job, Out, Running, Serve, Server, LOOK_EVERY, NOT_A_BOT};
use horadric_core::standing::Standing;
use horadric_core::webpush::{self, Target};
use horadric_core::worktree::Worktree;
use horadric_core::{session_id, Agent, Phase, Registry, Session};
use horadric_hooks::listener::{self, Command as Asked, NewSession, Tagged};
use horadric_hooks::{OWNER_ENV, SESSION_ENV};
use horadric_memory::service as memory;
use horadric_memory::sharing::Lores;
use horadric_pty::host::{Attached, Remote, Spec};
use horadric_pty::pipe::Pipe;
use horadric_pty::wire::{job_name, pipe_name, pipe_prefix, Message, Ring};
use serde_json::{json, Value};

use crate::node_bot;
use crate::node_push;
use crate::node_state;
use crate::node_wire as wire;

#[path = "node_control.rs"]
mod control;
#[path = "node_handing.rs"]
mod handing;
#[path = "node_keeping.rs"]
mod keeping;
#[path = "node_kin.rs"]
mod kin;
#[path = "node_relay.rs"]
mod relay;
#[path = "node_signin.rs"]
mod signin;
#[path = "node_update.rs"]
mod update;

/// What a session keeps of its output for a viewer that attaches: the
/// last MB, as docs/PORTAL.md promises.
const RING: usize = 1024 * 1024;

/// The size a session starts at, before any viewer says its own.
const COLS: u16 = 120;
const ROWS: u16 = 40;

/// How often the streams are looked at while a viewer streams one, quick
/// enough that typing over `ssh` echoes at once.
const STREAM_EVERY: Duration = Duration::from_millis(15);

/// How long the memory keeps its model with nothing asked: a server
/// mostly waits, and the model is a hundred MB it loads again in a
/// moment.
const MODEL_REST: Duration = Duration::from_secs(10 * 60);

/// How often what changed is written to disk: often enough that a crash
/// loses little, seldom enough that a busy agent's hooks do not each write.
const SAVE_EVERY: Duration = Duration::from_secs(2);

/// How a node's commands are written, for a word it does not know.
const USAGE: &str = "usage: horadric node [install | --stdio | signin [--to <name>] | signout | \
                     let-in | brothers | cast-out <name> | leave | view-only <name> [on|off] | \
                     keeper [<name>|none] [--auto|--no-auto] | bot [on|off|task|project] | \
                     push-test [<text>] | update [on|off]]";

pub fn run(args: &[String]) -> Result<(), String> {
    place_sockets();
    let rest = args.get(1..).unwrap_or_default();
    match args.first().map(String::as_str) {
        None => serve(),
        Some("--stdio") => stdio(),
        Some("install") => install(),
        Some("signin") => control::signin_command(rest),
        Some("signout") => control::signout_command(),
        Some("let-in") => control::let_in_command(),
        Some("brothers") => control::brothers_command(),
        Some("cast-out") => control::cast_out_command(rest),
        Some("leave") => control::leave_command(),
        Some("view-only") => control::view_only_command(rest),
        Some("keeper") => control::keeper_command(rest),
        Some("bot") => bot_command(rest),
        Some("push-test") => push_test(rest),
        Some("update") => update::command(rest),
        Some(update::WATCH) => update::watch_command(rest),
        Some(other) => Err(format!("unknown `node {other}`\n{USAGE}")),
    }
}

/// `horadric node push-test [<text>]`: sends one push with `text` to every
/// phone's subscription the node holds and says what each push service
/// answered, so a push that never shows can be told from one never sent.
fn push_test(args: &[String]) -> Result<(), String> {
    let dir = horadric_hooks::state_dir().ok_or("no state folder")?;
    let text = match args.join(" ").trim() {
        "" => "Test from the bot".to_string(),
        t => t.to_string(),
    };
    let payload = node_push::test_payload(&text).to_string();
    for line in node_push::Push::open(&dir).test(payload.as_bytes()) {
        println!("{line}");
    }
    Ok(())
}

/// Set by SIGTERM: the node tells its brothers it is leaving, then goes.
static LEAVING: AtomicBool = AtomicBool::new(false);

/// What the node exits with once it has left: 0 for a stop, a failure
/// when an update needs `Restart=on-failure` to start it again.
static EXIT_CODE: AtomicI32 = AtomicI32::new(0);

/// Leaves as SIGTERM does, exiting with `code`.
fn leave(code: i32) {
    EXIT_CODE.store(code, Ordering::SeqCst);
    LEAVING.store(true, Ordering::SeqCst);
}

/// Whether a restart now cuts no work off, see
/// [`horadric_core::node_update::quiet`].
fn quiet(node: &Shared) -> bool {
    let phases: Vec<Phase> = lock(node).registry.all().map(|s| s.phase.clone()).collect();
    let (states, held) = match BOT.get() {
        Some(b) => {
            let tasks = b.tasks();
            let states: Vec<bot::State> = tasks.list.iter().map(|e| e.state).collect();
            (states, tasks.hold || tasks.usage)
        }
        None => (Vec::new(), false),
    };
    horadric_core::node_update::quiet(&phases, &states, held)
}

extern "C" fn on_term(_: libc::c_int) {
    LEAVING.store(true, Ordering::SeqCst);
}

/// The node's socket, beside the hosts' in the user's private folder. Not
/// under the hosts' prefix, so it is never taken for a session.
fn socket_name() -> String {
    format!("horadric-node-{}", horadric_hooks::instance())
}

/// How this node is set as a bot, None when it is none.
fn bot_switch() -> Option<node_bot::Switch> {
    let dir = horadric_hooks::state_dir()?;
    let home = horadric_hooks::home()?;
    node_bot::switch(&dir, &node_bot::default_home(&home))
}

/// On a bot whose sessions run as another user, the sockets (the
/// viewers', the control one and every host's) go in a folder in the
/// node's own home rather than `/tmp`, where that user could make the
/// folder first. Set before anything starts, every `horadric node`
/// command finds them, and every host inherits it.
fn place_sockets() {
    let var = horadric_pty::pipe::SOCKET_DIR_ENV;
    if std::env::var_os(var).is_some() || bot_switch().and_then(|s| s.run_as).is_none() {
        return;
    }
    if let Some(home) = horadric_hooks::home() {
        std::env::set_var(
            var,
            format!("{}/.horadric-sock", home.trim_end_matches('/')),
        );
    }
}

/// The user the sessions run as, on a bot told so. Set once as the node
/// starts.
static RUN_AS: OnceLock<node_bot::RunAs> = OnceLock::new();

/// What every request to a bot's port is held to, see
/// [`listener::Guard`]. Set once as the node starts, and only on a bot.
static GUARD: OnceLock<listener::Guard> = OnceLock::new();

/// The guard of the secret in the state folder, made the first time:
/// random, and readable by the node's own user alone.
fn hook_guard() -> Option<listener::Guard> {
    use std::os::unix::fs::OpenOptionsExt;
    let dir = horadric_hooks::state_dir()?;
    if let Some(guard) = listener::Guard::of_dir(&dir) {
        return Some(guard);
    }
    std::fs::create_dir_all(&dir).ok()?;
    let mut secret = [0u8; 32];
    std::fs::File::open("/dev/urandom")
        .and_then(|mut r| r.read_exact(&mut secret))
        .ok()?;
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(dir.join(listener::SECRET_FILE))
        .ok()?;
    file.write_all(listener::hex(&secret).as_bytes()).ok()?;
    file.sync_all().ok()?;
    listener::Guard::of_dir(&dir)
}

/// Whether the process at the other end of a viewer's socket is the
/// node's own user or root: the only ones its folder lets in, and the
/// only ones who control the node through it.
fn own_peer(pipe: &Pipe) -> bool {
    let me = unsafe { libc::getuid() };
    pipe.peer_uid().is_ok_and(|uid| uid == me || uid == 0)
}

#[derive(Default)]
struct Node {
    registry: Registry,
    hosted: BTreeMap<String, Hosted>,
    /// Numbers each console a session gets, so a stream starts over with
    /// a replay when the session is in a new one.
    consoles: u64,
    /// What each session was started with, `--model` and the like, so a
    /// resume carries it on.
    args: BTreeMap<String, Vec<String>>,
    /// Folders sessions worked in, newest first.
    recent: Vec<String>,
    /// The line a session handed here starts its next prompt with.
    first: HashMap<String, String>,
    /// The roster's number of each session handed here, to say `took`
    /// again to a sender whose link dropped before it heard it.
    took: HashMap<String, u64>,
    /// Something kept on disk changed since it was written.
    dirty: bool,
}

/// A session whose console this node holds.
struct Hosted {
    remote: Remote,
    ring: Ring,
    size: (u16, u16),
    console: u64,
}

type Shared = Arc<Mutex<Node>>;

/// The bot, on a node told to be one (`horadric node bot on`). Set once
/// as the node starts and never on any other, so whatever asks finds
/// none there and the node takes no task.
static BOT: OnceLock<node_bot::Bot> = OnceLock::new();

/// Whether this node was told to be a bot, set as it starts. Read where
/// [`BOT`] is not yet set, or never is because the state folder is
/// missing, so a bot still starts sessions then.
static A_BOT: AtomicBool = AtomicBool::new(false);

/// What a node that is no bot answers a session asked of it: the plain
/// node that ran a PC's sessions on any Linux box was removed on
/// 2026-12-20, and the bot is the one Linux offering.
const NO_PLAIN_NODE: &str = "This node is not a bot, and Horadric on Linux runs sessions only \
                             as the bot: `horadric node bot on`, then restart it.";

fn the_bot() -> Result<&'static node_bot::Bot, String> {
    BOT.get().ok_or_else(|| NOT_A_BOT.to_string())
}

/// The node's own push (`node_push`), set once as it starts.
static PUSH: OnceLock<node_push::Push> = OnceLock::new();

/// Pushes `payload` to the subscriptions of the phones still let in here,
/// as the PC pushes only to phones still paired. Never waits on it.
fn push_out(payload: &Value) {
    let Some(push) = PUSH.get() else {
        return;
    };
    let (Some(dir), Some(me)) = (horadric_hooks::state_dir(), relay::me()) else {
        eprintln!(
            "horadric node: push: {} not sent: this node has no relay id yet",
            node_push::what(payload)
        );
        return;
    };
    let keep = |sub: &PushSub| {
        sub.phone.strip_prefix(relay::PHONE).is_some_and(|phone| {
            horadric_core::mesh::phone_controls(&dir, &me, &relay::LinkCrypto, phone, false)
        })
    };
    push.send(
        &node_push::what(payload),
        payload.to_string().into_bytes(),
        keep,
    );
}

/// The name a session's project goes by in a push: its checkout's
/// folder, a worktree's main one.
fn project_of(s: &Session) -> String {
    let dir = s
        .worktree
        .as_ref()
        .map_or(s.cwd.as_str(), |w| w.main.as_str());
    webpush::task_project(dir)
}

/// A thread that panicked holding the lock leaves the state as it was,
/// which is still better than a node that stops serving.
fn lock(node: &Shared) -> MutexGuard<'_, Node> {
    node.lock().unwrap_or_else(|e| e.into_inner())
}

/// This machine, as the [`Server`] serves it.
struct Machine {
    node: Shared,
    /// Where packed sessions come back from their threads.
    events: Sender<Event>,
    /// The name each viewer gave in its hello, by channel: who a handoff
    /// goes to and who one comes from.
    names: HashMap<u32, String>,
    /// What each viewer calls this node, by channel, from its hello: the
    /// name a session handed between them says it moved from or to.
    called: HashMap<u32, String>,
    hand: handing::Handing,
    /// The projects whose lore is shared, by repository, as the last
    /// brother's hello found them.
    lore: Lores,
    /// The brothers linked over the relay, this node as their client.
    kin: kin::Kin,
    keep: keeping::Keeping,
}

impl Serve for Machine {
    fn name(&self) -> String {
        machine_name()
    }

    fn sessions(&self) -> Value {
        let n = lock(&self.node);
        wire::sessions(n.registry.all().map(|s| (s, n.hosted.contains_key(&s.id))))
    }

    fn projects(&self) -> Value {
        let n = lock(&self.node);
        wire::projects(
            n.registry.all(),
            &n.recent,
            BOT.get().map(node_bot::Bot::home),
        )
    }

    fn changes(&self, id: &str, path: Option<&str>) -> Job {
        let session = lock(&self.node)
            .registry
            .get(id)
            .map(|s| (PathBuf::from(&s.cwd), s.worktree.clone()));
        let (id, path) = (id.to_string(), path.map(str::to_string));
        Box::new(move || match session {
            Some((cwd, tree)) => {
                horadric_core::changes::changes_reply(&id, &cwd, tree.as_ref(), path.as_deref())
            }
            None => json!({"t": "error", "text": "That session is not on this node."}),
        })
    }

    fn tree(&self, project: &str) -> Job {
        let dir = self.project_dir(project);
        let project = project.to_string();
        Box::new(move || match dir {
            Some(dir) => horadric_core::afar_files::tree(&project, &dir),
            None => horadric_core::serving::afar_files_error(&project, "", NOT_SHOWN),
        })
    }

    fn read(&self, project: &str, path: &str) -> Job {
        let dir = self.project_dir(project);
        let (project, path) = (project.to_string(), path.to_string());
        Box::new(move || match dir {
            Some(dir) => horadric_core::afar_files::read(&project, &dir, &path),
            None => horadric_core::serving::afar_files_error(&project, &path, NOT_SHOWN),
        })
    }

    fn folders(&self) -> Value {
        let listed = folder_roots(&self.node)
            .into_iter()
            .map(|root| {
                let list = subfolders(Path::new(&root));
                (root, list)
            })
            .collect();
        wire::folders_message(listed)
    }

    /// A task's session is left out: the bot tells of its wait itself,
    /// naming the task (`node_bot::notify`).
    fn waiting(&self) -> HashSet<String> {
        let waiting: HashSet<String> = lock(&self.node)
            .registry
            .all()
            .filter(|s| matches!(s.phase, Phase::Waiting(_)))
            .map(|s| s.id.clone())
            .collect();
        match BOT.get() {
            Some(bot) => waiting.into_iter().filter(|id| !bot.about(id)).collect(),
            None => waiting,
        }
    }

    fn start(&mut self, project: &str) -> Result<String, String> {
        start(
            &self.node,
            NewSession {
                name: None,
                cwd: project.to_string(),
                args: Vec::new(),
            },
        )
    }

    fn resume(&mut self, id: &str) -> Result<(), String> {
        // Taken over elsewhere while this node was away: it runs there.
        if let Some(line) = self.keeping_fenced(id) {
            return Err(line);
        }
        resume(&self.node, id)
    }

    /// A new folder in one of the roots `folders` offers, a git
    /// repository, with a session in it.
    fn create(&mut self, root: &str, name: &str) -> Result<(String, String), String> {
        if RUN_AS.get().is_some() {
            return Err("This bot's projects are registered by its human: \
                        `horadric node bot project add <name> <url>`."
                .to_string());
        }
        if let Some(why) = wire::bad_name(name) {
            return Err(why.to_string());
        }
        let root = root.trim_end_matches('/');
        if !folder_roots(&self.node).iter().any(|r| r == root) {
            return Err(format!(
                "{root} is not a folder this node's projects live in."
            ));
        }
        let dir = Path::new(root).join(name);
        if dir.exists() {
            return Err(format!("{name} is there already."));
        }
        std::fs::create_dir(&dir).map_err(|e| format!("Could not make {name}: {e}"))?;
        // A node without git still gets the folder and the session.
        let _ = std::process::Command::new("git")
            .args(["init", "-q"])
            .current_dir(&dir)
            .status();
        trust(&dir);
        let project = dir.to_string_lossy().into_owned();
        let id = self.start(&project)?;
        Ok((project, id))
    }

    fn running(&self, id: &str) -> Running {
        let n = lock(&self.node);
        if let Some(h) = n.hosted.get(id) {
            return Running::Here(h.console);
        }
        match n.registry.get(id) {
            Some(s) if s.phase == Phase::Paused => Running::Paused,
            _ => Running::Elsewhere,
        }
    }

    fn input(&mut self, id: &str, data: &str) {
        if let Some(h) = lock(&self.node).hosted.get(id) {
            h.remote.write(data.as_bytes().to_vec());
        }
    }

    /// A node keeps no terminal grid to read a screen from; brothers
    /// stream raw instead.
    fn screen(&self, _id: &str) -> Option<Value> {
        None
    }

    fn size(&self, id: &str) -> Option<(u16, u16)> {
        lock(&self.node).hosted.get(id).map(|h| h.size)
    }

    fn output_since(&self, id: &str, at: u64) -> Option<(Vec<u8>, u64)> {
        let n = lock(&self.node);
        let h = n.hosted.get(id)?;
        h.ring.since(at).map(|bytes| (bytes, h.ring.end()))
    }

    fn output_replay(&self, id: &str) -> (u64, Vec<u8>) {
        lock(&self.node)
            .hosted
            .get(id)
            .map_or((0, Vec::new()), |h| h.ring.replay_at())
    }

    /// Nobody types on a server itself.
    fn typed_here(&self, _id: &str) -> Option<u64> {
        None
    }

    /// With no stage to give the size back to, it stays where the last
    /// viewer left it.
    fn hold_size(&mut self, id: &str, size: Option<(u16, u16)>) {
        let Some((cols, rows)) = size else {
            return;
        };
        if let Some(h) = lock(&self.node).hosted.get_mut(id) {
            if h.size != (cols, rows) {
                h.remote.resize(cols, rows);
                h.size = (cols, rows);
            }
        }
    }

    fn rename(&mut self, id: &str, name: &str) -> Result<(), String> {
        let mut n = lock(&self.node);
        let s = n.registry.get_mut(id).ok_or("no such session here")?;
        s.name = name.to_string();
        s.renamed = true;
        n.dirty = true;
        Ok(())
    }

    /// Ends the session's program and forgets it, as closing its tile does.
    fn stop(&mut self, id: &str) -> Result<(), String> {
        end_session(&self.node, id)?;
        // A task's session ended by its human, not by the bot.
        if let Some(bot) = BOT.get() {
            bot.gone(id, true);
        }
        Ok(())
    }

    fn reply(&self, id: &str) -> Option<String> {
        session_told(&self.node, id)
            .as_ref()
            .and_then(node_bot::last_reply)
    }

    fn tasks(&self) -> Option<bot::Tasks> {
        BOT.get().map(node_bot::Bot::tasks)
    }

    fn task(&mut self, ask: &bot::Ask, by: &str) -> Result<bot::Tasked, String> {
        the_bot()?.task(ask, &self.shown(by))
    }

    fn task_say(&mut self, ask: &bot::SayAsk, by: &str) -> Result<bot::Tasked, String> {
        the_bot()?.say(ask, &self.shown(by))
    }

    fn task_stop(&mut self, ask: &bot::StopAsk, by: &str) -> Result<bot::Tasked, String> {
        the_bot()?.stop(ask, &self.shown(by))
    }

    fn task_close(&mut self, ask: &bot::CloseAsk, by: &str) -> Result<(), String> {
        the_bot()?.close(ask, &self.shown(by))
    }

    fn bot_hold(&mut self, on: bool, by: &str) -> Result<(), String> {
        the_bot()?.hold(on, &self.shown(by))
    }

    fn bot_project(&mut self, ask: &bot::ProjectAsk, by: &str) -> Result<Job, String> {
        the_bot()?.register_project(ask, &self.shown(by))
    }

    fn schedules(&self) -> Option<Vec<bot_clock::Schedule>> {
        BOT.get().map(node_bot::Bot::schedules)
    }

    fn bot_schedule(&mut self, ask: &bot_clock::ScheduleAsk, by: &str) -> Result<(), String> {
        the_bot()?.schedule(ask, &self.shown(by))
    }

    fn bot_schedule_remove(&mut self, id: &str, by: &str) -> Result<(), String> {
        the_bot()?.schedule_remove(id, &self.shown(by))
    }

    fn bot_schedule_run(&mut self, id: &str, by: &str) -> Result<(), String> {
        the_bot()?.schedule_run(id, &self.shown(by))
    }

    fn sensors(&self) -> Option<Vec<Value>> {
        BOT.get().map(node_bot::Bot::sensors)
    }

    fn bot_sensor(&mut self, id: &str, on: bool, by: &str) -> Result<(), String> {
        the_bot()?.sensor_on(id, on, &self.shown(by))
    }

    fn bot_sensor_remove(&mut self, id: &str, by: &str) -> Result<(), String> {
        the_bot()?.sensor_remove(id, &self.shown(by))
    }

    fn bot_sensor_run(&mut self, id: &str, by: &str) -> Result<(), String> {
        the_bot()?.sensor_run(id, &self.shown(by))
    }

    fn handoff(&mut self, id: &str, to: &str) -> Result<(), String> {
        if RUN_AS.get().is_some() {
            return Err(NO_HANDOFF.to_string());
        }
        self.handoff_to(id, to)
    }

    /// A handoff packs and lands a session with git in its checkout, as
    /// this node's user: never where the sessions are another user's.
    fn handing(&mut self, who: &str, msg: &Value) -> Option<Job> {
        if RUN_AS.get().is_some() {
            if !horadric_core::handing::asks_receiver(msg) {
                return None;
            }
            let id = msg["id"].as_str().unwrap_or("").to_string();
            return Some(Box::new(move || {
                horadric_core::handing::refused(&id, NO_HANDOFF)
            }));
        }
        self.serve_handing(who, msg)
    }

    /// The projects sessions here worked in that are in git, found by
    /// repository. Asked at a brother's hello, so a project worked in
    /// since is shared from the next. None where the sessions are another
    /// user's: their lore stays on the node.
    fn lore_projects(&mut self) -> Vec<(Value, Value)> {
        if RUN_AS.get().is_some() {
            return Vec::new();
        }
        self.lore = Lores::of(project_dirs(&self.node).into_iter().map(PathBuf::from));
        self.lore.told()
    }

    fn lore_export(&mut self, project: &Value, theirs: &mut Value) -> Option<Job> {
        self.lore.export(project, theirs)
    }

    fn lore_import(&mut self, project: &Value, b64: &str) {
        self.lore.import(project, b64, horadric_hooks::lore::now());
    }

    fn control(&self, who: &str, kind: horadric_core::portal::Kind) -> bool {
        self.kin_control(who, kind)
    }

    fn roster(&self) -> Vec<Value> {
        self.kin_roster()
    }

    /// Who this node is to the brotherhood, its relay id and key, so a PC
    /// that reaches it over `ssh` as well knows the two for one brother.
    fn hello(&self, answer: &mut Value) {
        let key = relay::store().me.map(|m| m.public);
        if let (Some(id), Some(key)) = (relay::me(), key) {
            answer["id"] = json!(id);
            answer["key"] = json!(key);
        }
        node_push::hello(PUSH.get(), answer);
    }

    /// Only a phone's: the subscription is the phone's, and a push goes
    /// to it only while that phone is let in.
    fn subscribe(&mut self, who: &str, sub: &Value) {
        if let (Some(push), true) = (PUSH.get(), who.starts_with(relay::PHONE)) {
            push.subscribe(who, sub);
        }
    }

    fn unsubscribe(&mut self, endpoint: &str) {
        if let Some(push) = PUSH.get() {
            push.unsubscribe(endpoint);
        }
    }

    fn push(&mut self, id: &str, waiting: usize) {
        let Some(me) = relay::me() else {
            return;
        };
        let name = machine_name();
        let payload = {
            let n = lock(&self.node);
            let Some(s) = n.registry.get(id) else {
                return;
            };
            let to = Target {
                pc: &me,
                id,
                machine: Some(name.as_str()),
            };
            webpush::payload(&to, s, &project_of(s), waiting)
        };
        push_out(&payload);
    }

    /// The pair signs every push every phone gets, so it is taken only on
    /// a bot, only over the relay (the serving loop drops one sent over
    /// `ssh`), and only from an own brother that controls this node.
    fn push_key(&mut self, who: &str, msg: &Value) {
        let (Some(push), Some(_)) = (PUSH.get(), BOT.get()) else {
            return;
        };
        let sealed =
            self.kin.peers.values().any(|p| p.id == who) && relay::store().get(who).is_some();
        let controls =
            horadric_hooks::state_dir().is_some_and(|d| Standing::load(&d).controls(who));
        if !sealed || !controls {
            eprintln!(
                "horadric node: push: the key from {} is not taken: it may not control this node",
                self.shown(who)
            );
            return;
        }
        let Some((public, d)) = webpush::read_push_key(msg) else {
            return;
        };
        match push.take_key(&public, &d) {
            Ok(true) => eprintln!(
                "horadric node: push: {} gave this node its push key",
                self.shown(who)
            ),
            Ok(false) => {}
            Err(e) => eprintln!("horadric node: push: {e}"),
        }
    }

    fn pushes(&self) -> bool {
        PUSH.get().is_some_and(node_push::Push::pushes)
    }

    fn state(&self) -> &'static str {
        if LEAVING.load(Ordering::SeqCst) {
            "leaving"
        } else {
            "awake"
        }
    }

    fn keeping(&mut self, who: &str, msg: &Value) -> Option<Job> {
        self.keeping_serve(who, msg)
    }

    fn handing_answer(&mut self, who: &str, msg: &Value) {
        self.heard_answer(who, msg);
    }
}

/// Why a brother may not read a project's files.
const NOT_SHOWN: &str = "That project is not on this node.";

/// Why a bot whose sessions are another user's hands none over.
const NO_HANDOFF: &str = "A bot's sessions are not handed over: their checkouts are its \
                          session user's, and git would run in them as the node.";

impl Machine {
    /// The folder of one of the projects this node lists, as `projects`
    /// spelled it: a brother reads the files of those and of nothing else.
    fn project_dir(&self, project: &str) -> Option<PathBuf> {
        let n = lock(&self.node);
        let known =
            n.registry.all().any(|s| s.cwd == project) || n.recent.iter().any(|r| r == project);
        (known && !project.is_empty()).then(|| PathBuf::from(project))
    }
}

/// The folders sessions here work and worked in, a worktree's as its
/// main checkout.
fn project_dirs(node: &Shared) -> Vec<String> {
    let n = lock(node);
    n.registry
        .all()
        .map(|s| {
            s.worktree
                .as_ref()
                .map_or_else(|| s.cwd.clone(), |w| w.main.clone())
        })
        .chain(n.recent.iter().cloned())
        .collect()
}

/// Ends a session's program and forgets the session, as closing its tile
/// does.
fn end_session(node: &Shared, id: &str) -> Result<(), String> {
    // Every process of it, whatever user it runs as and wherever it went
    // in its process group, before the host lets the console go.
    if RUN_AS.get().is_some() {
        kill_scope(id);
    }
    let mut n = lock(node);
    if let Some(h) = n.hosted.remove(id) {
        h.remote.kill();
    }
    n.registry.remove(id).ok_or("no such session here")?;
    n.args.remove(id);
    n.dirty = true;
    drop(n);
    keeping::ended(id);
    Ok(())
}

/// Kills every process in the systemd scope of another user's session
/// (`node_bot::scope_unit`), see `node_bot::kill_unit`.
fn kill_scope(id: &str) {
    if let Some(unit) = node_bot::scope_unit(id) {
        node_bot::kill_unit(&unit);
    }
}

/// What is known of a session for its last reply.
fn session_told(node: &Shared, id: &str) -> Option<node_bot::Told> {
    let n = lock(node);
    let s = n.registry.get(id)?;
    Some(node_bot::Told {
        cwd: s.cwd.clone(),
        conversation: s.claude_session_id.clone(),
        last_turn: s.last_turn.clone(),
    })
}

/// This node, as the bot needs it.
struct BotHost {
    node: Shared,
}

impl node_bot::Host for BotHost {
    fn start(&self, start: node_bot::Start) -> Result<String, String> {
        let asked = NewSession {
            name: Some(start.name),
            cwd: start.cwd.to_string_lossy().into_owned(),
            args: start.args,
        };
        // Only a task no human sent says so to its session.
        let env = if start.unattended {
            vec![(node_bot::UNATTENDED_ENV.to_string(), "1".to_string())]
        } else {
            Vec::new()
        };
        start_in(&self.node, asked, start.tree, env)
    }

    fn type_in(&self, session: &str, bytes: &[u8]) -> bool {
        match lock(&self.node).hosted.get(session) {
            Some(h) => {
                h.remote.write(bytes.to_vec());
                true
            }
            None => false,
        }
    }

    fn end(&self, session: &str) {
        // Gone already is as good as ended.
        let _ = end_session(&self.node, session);
    }

    fn live(&self) -> Vec<String> {
        lock(&self.node).hosted.keys().cloned().collect()
    }

    fn offers(&self) -> node_bot::Offers {
        node_bot::Offers {
            projects: project_dirs(&self.node),
            roots: folder_roots(&self.node),
        }
    }

    fn session(&self, id: &str) -> Option<node_bot::Told> {
        session_told(&self.node, id)
    }

    /// The launcher another user's sessions run through starts Claude.
    fn flags(&self) -> bool {
        RUN_AS.get().is_some() || agent_program().is_some_and(|p| wire::is_claude(&p))
    }

    fn push(&self, word: &node_bot::Word) {
        let Some(me) = relay::me() else {
            return;
        };
        let (session, waiting) = {
            let n = lock(&self.node);
            let waiting = n
                .registry
                .all()
                .filter(|s| matches!(s.phase, Phase::Waiting(_)))
                .count();
            (n.registry.get(&word.session).cloned(), waiting)
        };
        match node_push::payload(word, &me, &machine_name(), session.as_ref(), waiting) {
            Some(payload) => push_out(&payload),
            None => eprintln!(
                "horadric node: push: task {} waits, but its session is not here to say on what",
                word.intent
            ),
        }
    }
}

/// Where a session may start or a project be made: home and the parents
/// of the folders sessions work in, or on a bot whose sessions run as
/// another user, the folder that user's projects are in, since they
/// could enter no other.
fn folder_roots(node: &Shared) -> Vec<String> {
    if let Some(run) = RUN_AS.get() {
        return vec![run.work.trim_end_matches('/').to_string()];
    }
    wire::roots(&project_dirs(node), horadric_hooks::home().as_deref())
}

/// The folders in `root`, for `folders`.
fn subfolders(root: &Path) -> Vec<wire::Folder> {
    let Ok(entries) = std::fs::read_dir(root) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .map(|e| {
            let path = e.path();
            let changed = e
                .metadata()
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map_or(0, |d| d.as_secs());
            wire::Folder {
                git: path.join(".git").exists(),
                path: path.to_string_lossy().into_owned(),
                name: e.file_name().to_string_lossy().into_owned(),
                changed,
            }
        })
        .collect()
}

/// Tells Claude Code it may trust `dir`, since nobody sits at a server to
/// answer its trust prompt. Not for another user's sessions: their Claude
/// reads its own home, which that user's machine sets up.
fn trust(dir: &Path) {
    if RUN_AS.get().is_some() {
        return;
    }
    if let Some(home) = horadric_hooks::home() {
        horadric_core::trust::trust_folder(Path::new(&home), dir);
    }
}

fn state_path() -> Option<PathBuf> {
    horadric_hooks::state_dir().map(|d| d.join(node_state::FILE))
}

/// Writes what is kept, if it changed since it was last written.
fn save(node: &Shared) {
    let text = {
        let mut n = lock(node);
        if !n.dirty {
            return;
        }
        n.dirty = false;
        let state = node_state::snapshot(
            n.registry.all().map(|s| (s, n.hosted.contains_key(&s.id))),
            &n.args,
            &n.recent,
        );
        node_state::to_text(&state)
    };
    let Some(path) = state_path() else {
        return;
    };
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let tmp = path.with_extension("json.tmp");
    let written = std::fs::write(&tmp, text).and_then(|_| std::fs::rename(&tmp, &path));
    if let Err(e) = written {
        eprintln!("horadric node: cannot keep {}: {e}", path.display());
    }
}

fn serve() -> Result<(), String> {
    let port = horadric_hooks::port();
    let switch = bot_switch();
    A_BOT.store(switch.is_some(), Ordering::SeqCst);
    if switch.is_none() {
        eprintln!("horadric node: not a bot, so no session starts here: `horadric node bot on`");
    }
    // Set before anything runs git or reads a session's folder: where the
    // sessions are another user's, that user does both.
    if let Some(run) = switch.as_ref().and_then(|s| s.run_as.as_ref()) {
        horadric_core::apart::set(run.apart());
    }
    memory::set_fetch(horadric_link::http::get);
    memory::set_unload_after(MODEL_REST);
    // The code index reads every file of a project as this user, and the
    // lore shows what it read to the project's sessions.
    if !horadric_core::apart::on() {
        memory::set_code_source(crate::lore::code_files);
        memory::set_piece_source(crate::code::pieces);
    }
    // Bound before the port, so whoever sees the port up can connect a
    // viewer at once.
    let first = Pipe::serve(&socket_name(), true)
        .map_err(|e| format!("cannot serve {}: {e}", socket_name()))?;
    // A bot's port is reached by the user its sessions run as, so every
    // request is held to a token; one that cannot be kept keeps the bot
    // from starting at all.
    let guard = match switch {
        Some(_) => Some(hook_guard().ok_or("this bot cannot keep its hook secret")?),
        None => None,
    };
    if let Some(guard) = &guard {
        let _ = GUARD.set(guard.clone());
    }
    if let Some(run) = switch.as_ref().and_then(|s| s.run_as.clone()) {
        let _ = RUN_AS.set(run);
    }
    let (tx, rx) = mpsc::channel::<Tagged>();
    let (asked_tx, asked_rx) = mpsc::channel::<Asked>();
    let (ready_tx, ready_rx) = mpsc::channel::<io::Result<()>>();
    // Only a bot's sessions may ask it for a project or a task.
    let (request_tx, request_rx) = mpsc::channel::<listener::BotRequest>();
    let requests = switch.is_some().then_some(request_tx);
    thread::spawn(move || {
        let r = listener::serve_bot(port, tx, Some(asked_tx), guard, requests);
        let _ = ready_tx.send(r);
    });
    thread::spawn(move || {
        for call in request_rx {
            // A project's check and first copy take their time, and
            // the next request must not wait on them.
            thread::spawn(move || {
                // One the caller gave up on is not begun late.
                if !call.reply.wanted() {
                    return;
                }
                let answer = match BOT.get() {
                    Some(bot) => bot.request(&call.session, &call.body),
                    None => {
                        json!({"ok": false, "text": "The bot is not up yet. Ask again in a minute."})
                    }
                };
                call.reply.send(answer);
            });
        }
    });
    if let Ok(Err(e)) = ready_rx.recv_timeout(Duration::from_millis(300)) {
        return Err(format!("cannot listen on 127.0.0.1:{port}: {e}"));
    }

    let node: Shared = Arc::default();
    let instance = horadric_hooks::instance();
    let alive = horadric_pty::pipe::list(&pipe_prefix(&instance));
    let state = state_path()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .map(|t| node_state::parse(&t))
        .unwrap_or_default();
    {
        let mut n = lock(&node);
        for s in node_state::restore(&state, &alive, SystemTime::now()) {
            n.registry.add(s);
        }
        for saved in &state.sessions {
            n.args.insert(saved.id.clone(), saved.args.clone());
        }
        n.recent = state.recent.clone();
    }
    for id in alive {
        match Remote::attach(&pipe_name(&instance, &id), &job_name(&instance, &id)) {
            Ok(attached) => {
                {
                    let mut n = lock(&node);
                    if n.registry.get(&id).is_none() {
                        n.registry.add(Session::new(&id, &id, ""));
                    }
                }
                hold(&node, id, attached);
            }
            Err(e) => {
                eprintln!("horadric node: could not attach {id}: {e}");
                if let Some(s) = lock(&node).registry.get_mut(&id) {
                    s.phase = Phase::Paused;
                }
            }
        }
    }
    if let Some(dir) = horadric_hooks::state_dir() {
        let _ = PUSH.set(node_push::Push::open(&dir));
    }
    // After the hosts are attached: the bot's ledger is told at once
    // which of its sessions lived through the restart.
    start_bot(&node, switch);
    let (events, heard) = mpsc::channel::<Event>();
    {
        let events = events.clone();
        thread::spawn(move || viewers(first, events));
    }
    // The secret, the keys and the sign in live in the state folder: its
    // owner's alone.
    if let Some(dir) = horadric_hooks::state_dir() {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::create_dir_all(&dir);
        let _ = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700));
    }
    if let Err(e) = control::serve() {
        eprintln!("horadric node: {e}");
    }
    if let Err(e) = relay::start(machine_name(), events.clone()) {
        eprintln!("horadric node: no relay link: {e}");
    }
    leave_on_term(&node);
    {
        let machine = Machine {
            node: Arc::clone(&node),
            events: events.clone(),
            names: HashMap::new(),
            called: HashMap::new(),
            hand: handing::Handing::default(),
            lore: Lores::default(),
            kin: kin::Kin::default(),
            keep: keeping::Keeping::default(),
        };
        thread::spawn(move || serving(machine, heard, events));
    }
    {
        let node = Arc::clone(&node);
        thread::spawn(move || loop {
            thread::sleep(SAVE_EVERY);
            save(&node);
        });
    }
    {
        let node = Arc::clone(&node);
        thread::spawn(move || {
            // The browser is the app's; a node starts sessions, answers
            // recalls, and tells one handed here that it moved.
            for asked in asked_rx {
                match asked {
                    Asked::New(asked) => {
                        if let Err(e) = start(&node, asked) {
                            eprintln!("horadric node: {e}");
                        }
                    }
                    Asked::Recall(call) => {
                        let session = call.body["session"].as_str().unwrap_or("");
                        let line = (call.body["prompt"] == json!(true))
                            .then(|| lock(&node).first.remove(session))
                            .flatten();
                        match line {
                            Some(line) => call.reply.send(json!({ "text": line })),
                            None => memory::ask(call),
                        }
                    }
                    _ => {}
                }
            }
        });
    }
    eprintln!(
        "horadric node: hooks on 127.0.0.1:{port}, viewers on {}",
        socket_name()
    );
    // Last, so a build an update swapped in confirms only once all of
    // the above came up.
    update::on_start();
    {
        let node = Arc::clone(&node);
        thread::spawn(move || update::run(node));
    }
    for t in rx {
        // What a lore tool showed lights the app's sanctuary, which a node
        // has none of, and is no news of the session itself.
        if t.event.hook_event_name == horadric_core::HookEvent::GLOW {
            continue;
        }
        // Any session's dialogue is kept, Horadric's or not, as the app
        // keeps it.
        memory::keep_hooked(&t);
        // Nobody's conversation, as for `horadric serve`.
        if t.horadric_id.is_empty() {
            continue;
        }
        // A turn's end is when the keeper is sent the snapshot.
        if t.event.hook_event_name == "Stop" && t.event.agent_id.is_none() {
            keeping::turn_ended(&t.horadric_id, &t.event.transcript_path);
        }
        // Anything at all from a session says it is up, before its task
        // may know it is the task's.
        if let Some(bot) = BOT.get() {
            bot.alive(&t.horadric_id);
        }
        // A task's session is the bot's to follow too, by the same hooks.
        let bot = BOT.get().filter(|b| b.about(&t.horadric_id));
        let mut n = lock(&node);
        let before = phase_of(&n, &t.horadric_id);
        if n.registry
            .apply(&t.horadric_id, &t.event, SystemTime::now())
        {
            n.dirty = true;
        }
        let after = phase_of(&n, &t.horadric_id);
        drop(n);
        if let (Some(bot), Some(after)) = (bot, after) {
            if let Some(heard) = node_bot::heard(&t.event, before.as_ref(), &after) {
                bot.hear(&t.horadric_id, heard);
            }
        }
    }
    Err("the hook listener stopped".into())
}

fn phase_of(n: &Node, id: &str) -> Option<Phase> {
    n.registry.get(id).map(|s| s.phase.clone())
}

/// Makes this node a bot if it was told to be one, see
/// [`node_bot::switch`].
fn start_bot(node: &Shared, switch: Option<node_bot::Switch>) {
    let (Some(dir), Some(switch)) = (horadric_hooks::state_dir(), switch) else {
        return;
    };
    let home = switch.home.clone();
    match &switch.run_as {
        // Another user's home is theirs to make.
        Some(run) => eprintln!(
            "horadric node: this node is a bot, its home is {home}, its sessions run as {}",
            run.user
        ),
        None => {
            if let Err(e) = std::fs::create_dir_all(&home) {
                eprintln!("horadric node: bot: cannot make its home {home}: {e}");
            }
            eprintln!("horadric node: this node is a bot, its home is {home}");
        }
    }
    let host = BotHost {
        node: Arc::clone(node),
    };
    let _ = BOT.set(node_bot::Bot::start_with(Box::new(host), dir, switch));
}

/// Goes on SIGTERM, as systemd stops the node: a round of serving first
/// tells the brothers it is leaving, so its tiles there read so rather
/// than silent, and what changed is written. The hosts outlive it.
fn leave_on_term(node: &Shared) {
    let handler = on_term as extern "C" fn(libc::c_int);
    unsafe {
        libc::signal(libc::SIGTERM, handler as libc::sighandler_t);
    }
    let node = Arc::clone(node);
    thread::spawn(move || {
        while !LEAVING.load(Ordering::SeqCst) {
            thread::sleep(Duration::from_millis(100));
        }
        thread::sleep(Duration::from_millis(1500));
        lock(&node).dirty = true;
        save(&node);
        std::process::exit(EXIT_CODE.load(Ordering::SeqCst));
    });
}

/// Starts a session in a host of its own, as `horadric new` or a viewer's
/// `start` asked. Answers its id.
fn start(node: &Shared, asked: NewSession) -> Result<String, String> {
    if !A_BOT.load(Ordering::SeqCst) {
        return Err(NO_PLAIN_NODE.to_string());
    }
    start_in(node, asked, None, Vec::new())
}

/// [`start`], for a session whose folder is the worktree `tree`, kept
/// with it as a session's own worktree is, and with `env` beside what
/// every session's program is given.
fn start_in(
    node: &Shared,
    asked: NewSession,
    tree: Option<Worktree>,
    env: Vec<(String, String)>,
) -> Result<String, String> {
    let cwd = PathBuf::from(&asked.cwd);
    if !cwd.is_dir() {
        return Err(format!("{} is not a folder here", asked.cwd));
    }
    // Nobody sits at a server to answer Claude Code's trust prompt, and it
    // asks again for a folder below one already trusted.
    trust(&cwd);
    let base = asked
        .name
        .clone()
        .or_else(|| cwd.file_name().map(|n| n.to_string_lossy().into_owned()))
        .unwrap_or_else(|| "session".into());
    let id = {
        let n = lock(node);
        let first = session_id(&base, SystemTime::now());
        let mut id = first.clone();
        let mut k = 2;
        while n.registry.get(&id).is_some() || n.hosted.contains_key(&id) {
            id = format!("{first}-{k}");
            k += 1;
        }
        id
    };
    let attached = launch(&id, cwd, asked.args.clone(), env)?;
    {
        let mut n = lock(node);
        let mut s = Session::new(&id, asked.name.unwrap_or(base), asked.cwd.clone());
        // The project worked in is the checkout, not its worktree.
        let project = tree.as_ref().map_or(&asked.cwd, |t| &t.main).clone();
        s.worktree = tree;
        n.registry.add(s);
        n.args.insert(id.clone(), asked.args);
        n.recent = node_state::with_recent(&n.recent, &project);
        n.dirty = true;
    }
    hold(node, id.clone(), attached);
    Ok(id)
}

/// Runs `claude` with `args` in `cwd`, in a host of its own for session
/// `id`, with `env` beside what tells its hooks whose session it is.
fn launch(
    id: &str,
    cwd: PathBuf,
    args: Vec<String>,
    env: Vec<(String, String)>,
) -> Result<Attached, String> {
    let instance = horadric_hooks::instance();
    if !cwd.is_dir() {
        return Err(format!("{} is not a folder here", cwd.display()));
    }
    let exe = exe()?;
    let mut env_set = vec![
        (SESSION_ENV.to_string(), id.to_string()),
        (OWNER_ENV.to_string(), horadric_hooks::port().to_string()),
    ];
    env_set.extend(env);
    let token = GUARD
        .get()
        .map(|g| (listener::TOKEN_ENV.to_string(), g.session_token(id)));
    let (program, line, env_set) = match RUN_AS.get() {
        None => {
            let program = agent_program().ok_or("`claude` is not on PATH")?;
            // Claude gets the lore tools, as the app's do; a shell put in
            // its place with `HORADRIC_AGENT` would take the flags for a
            // script.
            let mut line = if wire::is_claude(&program) {
                let config = mcp_config(&exe);
                Agent::Claude.mcp_args(config.as_deref().and_then(Path::to_str))
            } else {
                Vec::new()
            };
            line.extend(args);
            env_set.extend(token);
            (program, line, env_set)
        }
        Some(run) => {
            // The config is given whole, since the node's state folder is
            // closed to that user, and it holds nothing secret.
            let config = horadric_core::agent::mcp_config(&exe.to_string_lossy()).to_string();
            let mut line = Agent::Claude.mcp_args(Some(config.as_str()));
            line.extend(args);
            // The token goes in sudo's own environment, which only it
            // reads, and never on its command line, which everyone can.
            let keep = [listener::TOKEN_ENV];
            let kept: &[&str] = if token.is_some() { &keep } else { &[] };
            let cwd_text = cwd.to_string_lossy();
            let sudo = node_bot::as_user(run, &cwd_text, &env_set, kept, &line)
                .ok_or("a session variable cannot be given through sudo")?;
            // In a scope of its own, so stopping it kills all of it.
            let unit = node_bot::scope_unit(id).ok_or("the session's id is no unit name")?;
            let scoped = node_bot::in_scope(&unit, node_bot::SUDO, &sudo);
            (
                PathBuf::from(node_bot::SYSTEMD_RUN),
                scoped,
                token.into_iter().collect(),
            )
        }
    };
    let spec = Spec {
        pipe: pipe_name(&instance, id),
        command: horadric_pty::Command {
            program,
            args: line,
            cwd,
            env_set,
            env_remove: Vec::new(),
            cols: COLS,
            rows: ROWS,
            job_name: None,
        },
    };
    Remote::start(&exe, &spec, &job_name(&instance, id))
        .map_err(|e| format!("could not start {id}: {e}"))
}

/// This program, where a reinstall left the new build.
fn exe() -> Result<PathBuf, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    Ok(PathBuf::from(wire::live_exe(&exe.to_string_lossy())))
}

/// Writes the MCP config `claude` is started with, in the state folder,
/// and answers where. Written at every start, since `exe` moves with an
/// install, as the app writes its own.
fn mcp_config(exe: &Path) -> Option<PathBuf> {
    let dir = horadric_hooks::state_dir()?;
    std::fs::create_dir_all(&dir).ok()?;
    let path = dir.join("claude-mcp.json");
    let body = horadric_core::agent::mcp_config(&exe.to_string_lossy());
    std::fs::write(&path, body.to_string()).ok()?;
    Some(path)
}

/// Carries a paused session on in its folder: its conversation resumed,
/// with what it was started with.
fn resume(node: &Shared, id: &str) -> Result<(), String> {
    let (cwd, carry) = {
        let n = lock(node);
        if n.hosted.contains_key(id) {
            return Ok(());
        }
        let s = n.registry.get(id).ok_or("no such session here")?;
        let conversation = s.claude_session_id.as_deref().filter(|_| s.prompted);
        let args = n.args.get(id).cloned().unwrap_or_default();
        (
            PathBuf::from(&s.cwd),
            Agent::Claude.carry_on(conversation, &args),
        )
    };
    let attached = launch(id, cwd, carry, Vec::new())?;
    {
        let mut n = lock(node);
        if let Some(s) = n.registry.get_mut(id) {
            s.phase = Phase::Idle;
            s.since = SystemTime::now();
        }
        n.dirty = true;
    }
    hold(node, id.to_string(), attached);
    Ok(())
}

/// The program a session runs, `claude`, or `HORADRIC_AGENT` in its
/// place as in the app, found on `PATH` unless it is a full path.
fn agent_program() -> Option<PathBuf> {
    let name = std::env::var("HORADRIC_AGENT")
        .ok()
        .filter(|a| !a.is_empty())
        .unwrap_or_else(|| Agent::Claude.program().into());
    if Path::new(&name).is_absolute() {
        return Some(PathBuf::from(name));
    }
    // systemd gives a user service a bare PATH, without the folders
    // Claude Code's own installers put it in.
    let path = std::env::var("PATH").unwrap_or_default();
    let path = wire::search_path(&path, horadric_hooks::home().as_deref());
    horadric_pty::find_program(
        &name,
        std::ffi::OsStr::new(&path),
        horadric_pty::PROGRAM_EXTS,
        Path::is_file,
    )
}

/// Keeps a host's output for the viewers, on a thread of its own, until
/// its program ends or the host is gone.
fn hold(node: &Shared, id: String, attached: Attached) {
    let Attached {
        remote,
        mut incoming,
        cols,
        rows,
    } = attached;
    let console = {
        let mut n = lock(node);
        n.consoles += 1;
        let console = n.consoles;
        n.hosted.insert(
            id.clone(),
            Hosted {
                remote,
                ring: Ring::new(RING),
                size: (cols, rows),
                console,
            },
        );
        n.dirty = true;
        console
    };
    let node = Arc::clone(node);
    thread::spawn(move || {
        let mut drawn = false;
        while let Some(m) = incoming.recv() {
            if !drawn && matches!(m, Message::Output(_)) {
                drawn = true;
                if let Some(bot) = BOT.get() {
                    bot.drawn(&id);
                }
            }
            let mut n = lock(&node);
            let Some(h) = n.hosted.get_mut(&id).filter(|h| h.console == console) else {
                break;
            };
            match m {
                Message::Output(bytes) => h.ring.push(&bytes),
                Message::Resize { cols, rows } => h.size = (cols, rows),
                Message::Exit(_) => break,
                Message::Input(_) | Message::Kill => {}
            }
        }
        let mut n = lock(&node);
        // A console let go or replaced is not this thread's to end.
        if n.hosted.get(&id).is_none_or(|h| h.console != console) {
            return;
        }
        n.hosted.remove(&id);
        if let Some(s) = n.registry.get_mut(&id) {
            // With a conversation it can be resumed, as a stopped tile can.
            s.phase = if s.prompted && s.claude_session_id.is_some() {
                Phase::Paused
            } else {
                Phase::Ended
            };
        }
        n.dirty = true;
        drop(n);
        // What its program left running goes with it.
        if RUN_AS.get().is_some() {
            kill_scope(&id);
        }
        // A task's session that is gone hears no more.
        if let Some(bot) = BOT.get() {
            bot.gone(&id, false);
        }
    });
}

/// What the viewers' threads tell the serving thread.
enum Event {
    Open(u32, Sender<Vec<u8>>),
    Heard(u32, Value),
    Closed(u32),
    /// What a job answered, later, for one viewer.
    Answer(u32, Value),
    /// A session packed for a handoff, or why it could not be.
    Packed(String, Result<Vec<u8>, String>),
    /// What the relay link says of a brother's channel.
    Relay(relay::Said),
}

/// Takes viewers one after another on the node's socket, each read on a
/// thread of its own.
fn viewers(first: Pipe, events: Sender<Event>) {
    let name = socket_name();
    let mut next = Some(first);
    let mut ch: u32 = 0;
    loop {
        let pipe = match next.take() {
            Some(p) => p,
            None => match Pipe::serve(&name, false) {
                Ok(p) => p,
                Err(_) => {
                    thread::sleep(Duration::from_secs(1));
                    continue;
                }
            },
        };
        if pipe.accept().is_ok() {
            if !own_peer(&pipe) {
                pipe.disconnect();
                continue;
            }
            ch = ch.wrapping_add(1);
            let events = events.clone();
            thread::spawn(move || viewer(ch, pipe, events));
        }
    }
}

fn viewer(ch: u32, pipe: Pipe, events: Sender<Event>) {
    let pipe = Arc::new(pipe);
    let (tx, rx) = mpsc::channel::<Vec<u8>>();
    {
        let pipe = Arc::clone(&pipe);
        // Ends once the serving thread drops the viewer and what was queued
        // for it went out, so a last answer is never cut off.
        thread::spawn(move || {
            for frame in rx {
                if pipe.write_all(&frame).is_err() {
                    break;
                }
            }
            pipe.disconnect();
        });
    }
    if events.send(Event::Open(ch, tx)).is_err() {
        return;
    }
    let mut decoder = Decoder::node();
    let mut buf = vec![0u8; 64 * 1024];
    'conn: loop {
        let n = match pipe.read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(n) => n,
        };
        decoder.push(&buf[..n]);
        loop {
            match decoder.next_frame() {
                Ok(Some(frame)) => {
                    let Ok(msg) = serde_json::from_slice::<Value>(&frame) else {
                        break 'conn;
                    };
                    let _ = events.send(Event::Heard(ch, msg));
                }
                Ok(None) => break,
                Err(_) => break 'conn,
            }
        }
    }
    let _ = events.send(Event::Closed(ch));
}

/// The one thread that serves: what viewers said goes into the
/// [`Server`], and what it answers goes out to them, framed.
fn serving(mut machine: Machine, heard: mpsc::Receiver<Event>, events: Sender<Event>) {
    let mut server = Server::default();
    let mut links: HashMap<u32, Link> = HashMap::new();
    let send = |links: &HashMap<u32, Link>, ch: u32, msg: &Value| match links.get(&ch) {
        Some(Link::Pipe(tx)) => {
            let _ = tx.send(framing::encode(msg.to_string().as_bytes()));
        }
        Some(Link::Relay(ch)) => {
            relay::reply(*ch, msg);
        }
        Some(Link::Phone(ch)) => relay::phone_reply(*ch, msg),
        None => {}
    };
    loop {
        let wait = if server.streaming() {
            STREAM_EVERY
        } else {
            LOOK_EVERY
        };
        let mut any = false;
        let mut next = heard.recv_timeout(wait);
        loop {
            match next {
                Ok(Event::Open(ch, tx)) => {
                    server.open(ch);
                    links.insert(ch, Link::Pipe(tx));
                }
                Ok(Event::Relay(said)) => {
                    relayed(&mut machine, &mut server, &mut links, said);
                    any = true;
                }
                // The push key goes over the relay's sealed link alone.
                Ok(Event::Heard(_, msg)) if msg["t"] == webpush::PUSH_KEY => {}
                Ok(Event::Heard(ch, msg)) => {
                    if msg["t"] == "hello" {
                        let name = wire::hello_name(&msg).unwrap_or_default();
                        machine.names.insert(ch, name);
                        match wire::hello_you(&msg) {
                            Some(you) => machine.called.insert(ch, you),
                            None => machine.called.remove(&ch),
                        };
                    }
                    let who = machine.names.get(&ch).cloned().unwrap_or_default();
                    let now = SystemTime::now()
                        .duration_since(UNIX_EPOCH)
                        .unwrap_or_default();
                    let back = server.heard(ch, &who, &msg, now.as_micros() as u64, || {
                        wire::fresh_s(now.as_nanos(), ch)
                    });
                    for m in back {
                        send(&links, ch, &m);
                    }
                    any = true;
                }
                Ok(Event::Closed(ch)) => {
                    server.close(ch);
                    links.remove(&ch);
                    machine.names.remove(&ch);
                    machine.called.remove(&ch);
                }
                // A lore catch up is several messages, and a job with
                // nothing to say answers null, which is no message.
                Ok(Event::Answer(ch, msg)) => {
                    for m in answers(msg) {
                        send(&links, ch, &m);
                    }
                }
                Ok(Event::Packed(id, packed)) => machine.packed(&id, packed),
                Err(RecvTimeoutError::Timeout) => break,
                Err(RecvTimeoutError::Disconnected) => return,
            }
            next = heard.try_recv().map_err(|e| match e {
                mpsc::TryRecvError::Empty => RecvTimeoutError::Timeout,
                mpsc::TryRecvError::Disconnected => RecvTimeoutError::Disconnected,
            });
        }
        let out: Out = if any {
            let secs = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| d.as_secs());
            server.answer(&mut machine, secs)
        } else {
            server.tick(&mut machine)
        };
        for (ch, msg) in &out.msgs {
            send(&links, *ch, msg);
        }
        for (ch, job) in out.later {
            let events = events.clone();
            thread::spawn(move || {
                let _ = events.send(Event::Answer(ch, job()));
            });
        }
        machine.handing_tick();
        machine.keeping_tick();
        machine.kin_lore_tick();
        for (to, msg) in std::mem::take(&mut machine.hand.outbox) {
            // A brother over the relay hears it as an ask of its own
            // server, stamped by this node's client of it.
            if machine.kin.ready(&to) || relay::store().get(&to).is_some() {
                machine.kin.tell(&to, msg);
                continue;
            }
            // The newest link of that name, should it be there twice.
            let ch = machine
                .names
                .iter()
                .filter(|(_, n)| **n == to)
                .map(|(ch, _)| *ch)
                .max();
            if let Some(ch) = ch {
                send(&links, ch, &msg);
            }
        }
    }
}

/// How the serving thread reaches a channel.
enum Link {
    /// A viewer on the unix socket, framed.
    Pipe(Sender<Vec<u8>>),
    /// A brother over the relay, on this relay channel, sealed.
    Relay(u32),
    /// A phone the word vouches for, on this relay channel, sealed with
    /// the key derived for it.
    Phone(u32),
}

/// What the relay link said of a brother's channel, done on the serving
/// thread: a linked brother is served as a viewer is, and greeted as a
/// brother by this node's client of it.
fn relayed(
    machine: &mut Machine,
    server: &mut Server,
    links: &mut HashMap<u32, Link>,
    said: relay::Said,
) {
    match said {
        relay::Said::Up { ch, id, name } => {
            let ich = relay::inner(ch);
            server.open(ich);
            links.insert(ich, Link::Relay(ch));
            machine.kin_up(ich, ch, &id, &name);
        }
        relay::Said::Asked { ch, id, mut msg } => {
            let ich = relay::inner(ch);
            // Only a brother's key opens this channel, whatever its hello
            // says it is.
            if msg["t"] == "hello" {
                msg["kind"] = json!("brother");
            }
            let now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default();
            let back = server.heard(ich, &id, &msg, now.as_micros() as u64, || {
                wire::fresh_s(now.as_nanos(), ich)
            });
            for m in back {
                relay::reply(ch, &m);
            }
        }
        relay::Said::Heard { ch, msg } => machine.kin_heard(relay::inner(ch), &msg),
        relay::Said::Down { ch } => {
            let ich = relay::inner(ch);
            server.close(ich);
            links.remove(&ich);
            machine.kin_down(ich);
            machine.called.remove(&ich);
        }
        relay::Said::Gone { id } => {
            eprintln!(
                "horadric node: {} is no brother of this node now",
                machine.shown(&id)
            );
            machine.kin.heard.remove(&id);
        }
        relay::Said::Moved { owners } => machine.keeping_moved(owners),
        relay::Said::Phone { ch, id, mut msg } => {
            let ich = relay::inner(ch);
            // A phone's key opened it, whatever its hello says it is.
            if msg["t"] == "hello" {
                msg["kind"] = json!("phone");
            }
            if let std::collections::hash_map::Entry::Vacant(e) = links.entry(ich) {
                server.open(ich);
                e.insert(Link::Phone(ch));
            }
            let who = format!("{}{id}", relay::PHONE);
            let now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default();
            let back = server.heard(ich, &who, &msg, now.as_micros() as u64, || {
                wire::fresh_s(now.as_nanos(), ich)
            });
            for m in back {
                relay::phone_reply(ch, &m);
            }
        }
        relay::Said::PhoneDown { ch } => {
            let ich = relay::inner(ch);
            if links.remove(&ich).is_some() {
                server.close(ich);
            }
        }
    }
}

/// What the node calls itself in its hello and on the relay:
/// `HORADRIC_PC_NAME`, as a PC's, else the name chosen with `horadric
/// name`, else the machine's host name.
fn machine_name() -> String {
    let env = std::env::var("HORADRIC_PC_NAME").ok();
    let chosen = horadric_hooks::state_dir().and_then(|d| horadric_core::naming::chosen(&d));
    let host = std::fs::read_to_string("/proc/sys/kernel/hostname").ok();
    wire::node_name(env.as_deref(), chosen.as_deref(), host.as_deref())
}

/// `horadric node --stdio`: the preamble, then frames both ways between
/// stdin and stdout and the node, unread. Ends when either side does.
fn stdio() -> Result<(), String> {
    let mut out = io::stdout().lock();
    out.write_all(PREAMBLE).map_err(|e| e.to_string())?;
    let pipe = match Pipe::connect(&socket_name()) {
        Ok(p) => Arc::new(p),
        Err(e) => {
            let why = format!("no node runs here (start `horadric node`): {e}");
            let frame =
                framing::encode(json!({ "t": "error", "text": why }).to_string().as_bytes());
            let _ = out.write_all(&frame);
            let _ = out.flush();
            return Err(why);
        }
    };
    out.flush().map_err(|e| e.to_string())?;
    {
        let pipe = Arc::clone(&pipe);
        thread::spawn(move || {
            let mut stdin = io::stdin().lock();
            let mut buf = vec![0u8; 64 * 1024];
            loop {
                match stdin.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        if pipe.write_all(&buf[..n]).is_err() {
                            break;
                        }
                    }
                }
            }
            // `ssh` went away, and what the node still says has no reader.
            std::process::exit(0);
        });
    }
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        match pipe.read(&mut buf) {
            Ok(0) => return Ok(()),
            Ok(n) => {
                out.write_all(&buf[..n]).map_err(|e| e.to_string())?;
                out.flush().map_err(|e| e.to_string())?;
            }
            Err(e) => return Err(format!("the node: {e}")),
        }
    }
}

/// `horadric node install`: the systemd user unit, started now and at
/// every boot, with lingering so it runs logged out, and the hooks.
fn install() -> Result<(), String> {
    let home = horadric_hooks::home().ok_or("cannot find your home directory")?;
    let exe = std::env::current_exe()
        .and_then(|e| e.canonicalize())
        .map_err(|e| e.to_string())?;
    let exe = exe.to_str().ok_or("this program's path is not UTF-8")?;
    let unit = PathBuf::from(framing::unit_path(
        std::env::var("XDG_CONFIG_HOME").ok().as_deref(),
        &home,
    ));
    if let Some(dir) = unit.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    let text = node_bot::unit_with_port(
        &framing::unit_text(exe),
        std::env::var("HORADRIC_PORT").ok().as_deref(),
    );
    std::fs::write(&unit, text).map_err(|e| format!("{}: {e}", unit.display()))?;
    let settings =
        horadric_hooks::install::settings_path().ok_or("cannot find your home directory")?;
    horadric_hooks::install::install(&settings, horadric_hooks::port())
        .map_err(|e| format!("{}: {e}", settings.display()))?;
    let user = user_name()?;
    let mut lingers = true;
    for words in framing::install_commands(&user) {
        let ok = std::process::Command::new(&words[0])
            .args(&words[1..])
            .status()
            .is_ok_and(|s| s.success());
        if ok {
            continue;
        }
        if words[0] == "loginctl" {
            lingers = false;
        } else {
            return Err(format!("`{}` failed", words.join(" ")));
        }
    }
    println!("installed the Horadric node: {}", unit.display());
    println!("  Running now, and at every boot");
    println!("  Claude Code hooks in {}", settings.display());
    println!("  From another machine: ssh <this host> {exe} node --stdio");
    if !lingers {
        println!("{}", framing::linger_note(&user));
    }
    Ok(())
}

fn user_name() -> Result<String, String> {
    if let Some(u) = std::env::var("USER").ok().filter(|u| !u.is_empty()) {
        return Ok(u);
    }
    let out = std::process::Command::new("id")
        .arg("-un")
        .output()
        .map_err(|e| format!("cannot tell who you are: {e}"))?;
    let name = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if name.is_empty() {
        return Err("cannot tell who you are".into());
    }
    Ok(name)
}

/// `horadric node bot`: whether this node takes tasks, said or changed
/// here by its human, and a task sent from this terminal.
fn bot_command(args: &[String]) -> Result<(), String> {
    let dir = horadric_hooks::state_dir().ok_or("cannot find the state folder")?;
    let user_home = horadric_hooks::home().ok_or("cannot find your home directory")?;
    let fallback = node_bot::default_home(&user_home);
    match node_bot::command(args)? {
        node_bot::Said::Show => {
            match node_bot::switch(&dir, &fallback) {
                Some(s) => {
                    println!("This node is a bot. Its home is {}.", s.home);
                    if let Some(run) = &s.run_as {
                        println!(
                            "  Its sessions run as {} through {}, its projects are in {}.",
                            run.user, run.launcher, run.work
                        );
                    }
                }
                None => println!("This node is not a bot: `horadric node bot on`."),
            }
            Ok(())
        }
        node_bot::Said::On(mut on) => {
            if let Some(given) = on.home.take() {
                let home = std::path::absolute(&given).map_err(|e| format!("{given}: {e}"))?;
                on.home = Some(home.to_string_lossy().into_owned());
            }
            let switch = on.switch(&fallback)?;
            let home = &switch.home;
            // Another user's home is theirs to make: their machine does.
            if switch.run_as.is_none() {
                std::fs::create_dir_all(home).map_err(|e| format!("cannot make {home}: {e}"))?;
            }
            node_bot::set_switch(&dir, Some(&switch)).map_err(|e| e.to_string())?;
            println!("This node is a bot from its next start. Its home is {home}.");
            if let Some(run) = &switch.run_as {
                println!(
                    "  Its sessions run as {} through `sudo -u {} {}`, in projects in {}.",
                    run.user, run.user, run.launcher, run.work
                );
                println!("  Its copies of their remotes are kept in {}.", run.mirrors);
            }
            println!("  systemctl --user restart horadric");
            Ok(())
        }
        node_bot::Said::Off => {
            node_bot::set_switch(&dir, None).map_err(|e| e.to_string())?;
            println!("This node takes no tasks from its next start. Its tasks are kept.");
            println!("  systemctl --user restart horadric");
            Ok(())
        }
        node_bot::Said::Task(task) => bot_task(&task),
        node_bot::Said::Schedule(said) => bot_schedule(&dir, said),
        node_bot::Said::Sensor(said) => {
            let tz = node_bot::switch(&dir, &fallback)
                .map(|s| s.tz)
                .unwrap_or_default();
            bot_sensor(said, &tz)
        }
        said @ (node_bot::Said::Say { .. } | node_bot::Said::Stop { .. }) => bot_follow(&said),
        said @ node_bot::Said::Close { .. } => bot_close(&said),
        node_bot::Said::ProjectAdd { name, url } => {
            let work = node_bot::switch(&dir, &fallback)
                .and_then(|s| s.run_as)
                .map_or_else(|| "<work>".to_string(), |r| r.work);
            let work = work.trim_end_matches('/');
            // Through the running node, so it copies the remote now and
            // its `tasks` lists the project; written here only when no
            // bot node runs to take it.
            match NodeTalk::open() {
                Ok(mut talk) => bot_project_add(&mut talk, &name, &url)?,
                Err(why) => {
                    node_bot::register(&dir, &name, &url)?;
                    println!("{name}\tnone\t{url}\t{work}/{name}");
                    println!(
                        "  The node was not asked ({why}): it copies the remote at the first task."
                    );
                }
            }
            println!("Tasks may name {name} or {work}/{name}; its branches go to {url}.");
            Ok(())
        }
        node_bot::Said::OwnersAdd { owner } => {
            if node_bot::add_owner(&dir, &owner)? {
                println!("The bot's sessions may register repositories of {owner} from now on.");
            } else {
                println!("{owner} was trusted already.");
            }
            Ok(())
        }
        node_bot::Said::OwnersList => {
            let kept = node_bot::owners(&dir);
            let had: Vec<(String, String)> = node_bot::registered(&dir)
                .into_iter()
                .map(|r| (r.name, r.url))
                .collect();
            for owner in bot::trusted_owners(&kept, &had) {
                let named = kept.iter().any(|k| k.eq_ignore_ascii_case(&owner));
                println!(
                    "{owner}\t{}",
                    if named {
                        "named"
                    } else {
                        "a registered project's"
                    }
                );
            }
            Ok(())
        }
        node_bot::Said::ProjectList => {
            // The copies' state is the running node's, as its `tasks`
            // carries it; the file alone says only what is registered.
            match NodeTalk::open().and_then(|mut t| t.tasks()) {
                Ok(tasks) => {
                    for p in &tasks.projects {
                        println!("{}", node_bot::project_row(p));
                    }
                }
                Err(why) => {
                    println!("The copies' state is not known: {why}.");
                    for r in node_bot::registered(&dir) {
                        println!("{}\t?\t{}", r.name, r.url);
                    }
                }
            }
            Ok(())
        }
    }
}

/// A talk with the running node over the viewers' socket, as a
/// controller's. The human at the node's own terminal controls it, as
/// whoever reaches it over `ssh` does.
struct NodeTalk {
    pipe: Arc<Pipe>,
    rx: mpsc::Receiver<Value>,
    hello: Value,
    n: u64,
}

impl NodeTalk {
    /// Says hello to a node that takes tasks. Err when none runs here or
    /// it is no bot.
    fn open() -> Result<NodeTalk, String> {
        let pipe = Pipe::connect(&socket_name())
            .map_err(|e| format!("no node runs here (start `horadric node`): {e}"))?;
        let pipe = Arc::new(pipe);
        let (tx, rx) = mpsc::channel::<Value>();
        {
            let pipe = Arc::clone(&pipe);
            thread::spawn(move || {
                let mut decoder = Decoder::node();
                let mut buf = vec![0u8; 64 * 1024];
                while let Ok(n) = pipe.read(&mut buf) {
                    if n == 0 {
                        break;
                    }
                    decoder.push(&buf[..n]);
                    while let Ok(Some(frame)) = decoder.next_frame() {
                        if let Ok(msg) = serde_json::from_slice::<Value>(&frame) {
                            let _ = tx.send(msg);
                        }
                    }
                }
            });
        }
        let mut talk = NodeTalk {
            pipe,
            rx,
            hello: Value::Null,
            n: 0,
        };
        talk.write(&json!({"t": "hello", "v": 3, "kind": "brother", "name": "terminal"}))?;
        let until = Instant::now() + TASK_ANSWER;
        talk.hello = loop {
            let msg = talk.next(until)?;
            if msg["t"] == "hello" {
                break msg;
            }
        };
        if talk.hello[bot::HELLO].is_null() {
            return Err(
                "this node is not a bot: `horadric node bot on`, then restart it \
                 (`systemctl --user restart horadric`)"
                    .into(),
            );
        }
        Ok(talk)
    }

    fn write(&self, msg: &Value) -> Result<(), String> {
        self.pipe
            .write_all(&framing::encode(msg.to_string().as_bytes()))
            .map_err(|e| format!("the node went away: {e}"))
    }

    /// Sends a controller's message, numbered as the session's next.
    fn send(&mut self, mut msg: Value) -> Result<(), String> {
        self.n += 1;
        msg["s"] = self.hello["s"].clone();
        msg["n"] = json!(self.n);
        self.write(&msg)
    }

    fn next(&self, until: Instant) -> Result<Value, String> {
        self.rx
            .recv_timeout(until.saturating_duration_since(Instant::now()))
            .map_err(|_| "the node did not answer".to_string())
    }

    /// The bot's `tasks`, which the node streams to a viewer after its
    /// hello.
    fn tasks(&mut self) -> Result<bot::Tasks, String> {
        let msg = self.tasks_message()?;
        serde_json::from_value(msg).map_err(|e| format!("its tasks do not read: {e}"))
    }

    /// The next `tasks` as it came, schedules and all.
    fn tasks_message(&mut self) -> Result<Value, String> {
        let until = Instant::now() + TASK_ANSWER;
        loop {
            let msg = self.next(until)?;
            if msg["t"] == "tasks" {
                return Ok(msg);
            }
        }
    }

    /// Sends `msg`, a `task`, `task_say` or `task_stop` for `intent`, and
    /// prints the `tasked` that answers it.
    fn tasked(&mut self, msg: Value, intent: &str) -> Result<(), String> {
        let word = msg["t"].as_str().unwrap_or("").to_string();
        self.send(msg)?;
        let until = Instant::now() + TASK_ANSWER;
        loop {
            let msg = self.next(until)?;
            if msg["t"] == "tasked" && msg["intent"] == intent {
                println!("{msg}");
                return Ok(());
            }
            if msg["t"] == "error" && msg["for"] == word.as_str() {
                return Err(msg["text"].as_str().unwrap_or("refused").to_string());
            }
        }
    }
}

/// How long `horadric node bot project add` waits for the node's copy of
/// the remote: the node gives a clone ten minutes.
const PROJECT_ANSWER: Duration = Duration::from_secs(11 * 60);

/// Registers a project with the running node as a controller's
/// `bot_project` does, and prints its row once the node's copy of the
/// remote is made or failed.
fn bot_project_add(talk: &mut NodeTalk, name: &str, url: &str) -> Result<(), String> {
    talk.send(json!({"t": "bot_project", "name": name, "url": url}))?;
    eprintln!("The node is copying {url}; this can take a while.");
    let until = Instant::now() + PROJECT_ANSWER;
    loop {
        let msg = talk.next(until)?;
        if msg["t"] == "bot_projected" && msg["name"] == name {
            let project = bot::Project {
                name: name.to_string(),
                url: msg["url"].as_str().unwrap_or(url).to_string(),
                project: msg["project"].as_str().unwrap_or("").to_string(),
                mirror: bot::Mirror::Ready,
                why: String::new(),
            };
            println!("{}", node_bot::project_row(&project));
            return Ok(());
        }
        if msg["t"] == "error" && msg["for"] == "bot_project" {
            let why = msg["text"].as_str().unwrap_or("refused");
            println!("{name}\tfailed: {why}\t{url}");
            return Err(why.to_string());
        }
    }
}

/// `horadric node bot say` and `stop`, sent as the PC's `task_say` and
/// `task_stop` are.
fn bot_follow(said: &node_bot::Said) -> Result<(), String> {
    let msg = node_bot::follow_message(said).ok_or("not a follow up")?;
    let intent = msg["intent"].as_str().unwrap_or("").to_string();
    NodeTalk::open()?.tasked(msg, &intent)
}

/// How long `horadric node bot close` waits for an `error` when nothing
/// it closes is listed: a close that changes no list is answered by
/// nothing at all.
const CLOSE_QUIET: Duration = Duration::from_secs(3);

/// `horadric node bot close`, sent as the PC's `task_close` is. Prints
/// the tasks left in the list, one a line.
fn bot_close(said: &node_bot::Said) -> Result<(), String> {
    let msg = node_bot::follow_message(said).ok_or("not a close")?;
    let mut talk = NodeTalk::open()?;
    let before = talk.tasks()?;
    let intent = msg["intent"].as_str().unwrap_or("");
    let finished = |e: &bot::Entry| {
        matches!(
            e.state,
            bot::State::Done | bot::State::Failed | bot::State::Stopped
        )
    };
    // The answer is the next `tasks`, sent only when the list changed.
    let changes = before.list.iter().any(|e| {
        if intent.is_empty() {
            finished(e)
        } else {
            e.intent == intent
        }
    });
    talk.send(msg)?;
    let until = Instant::now() + if changes { TASK_ANSWER } else { CLOSE_QUIET };
    let after = loop {
        match talk.next(until) {
            Ok(m) if m["t"] == "tasks" => {
                break serde_json::from_value::<bot::Tasks>(m)
                    .map_err(|e| format!("its tasks do not read: {e}"))?;
            }
            Ok(m) if m["t"] == "error" && m["for"] == "task_close" => {
                return Err(m["text"].as_str().unwrap_or("refused").to_string());
            }
            Ok(_) => {}
            Err(_) if !changes => break before.clone(),
            Err(e) => return Err(e),
        }
    };
    let closed = before.list.len().saturating_sub(after.list.len());
    println!("Closed {closed}. {} left:", after.list.len());
    for e in &after.list {
        let state = serde_json::to_value(e.state).unwrap_or_default();
        println!(
            "{}\t{}\t{}",
            e.intent,
            state.as_str().unwrap_or(""),
            e.title
        );
    }
    Ok(())
}

/// The schedules of a `tasks` message.
fn schedules_of(tasks: &Value) -> Result<Vec<bot_clock::Schedule>, String> {
    serde_json::from_value(tasks["schedules"].clone())
        .map_err(|e| format!("its schedules do not read: {e}"))
}

/// `horadric node bot schedule ...`: through the running node, as the
/// phone and the desktop manage them, but for the zone, which is the
/// switch's.
fn bot_schedule(dir: &std::path::Path, said: node_bot::ScheduleSaid) -> Result<(), String> {
    use node_bot::ScheduleSaid;
    if let ScheduleSaid::Tz(zone) = &said {
        node_bot::load_zone(zone)?;
        node_bot::set_zone(dir, zone)?;
        println!(
            "The bot's schedules are on {zone} unless one names another, from its next start."
        );
        println!("  systemctl --user restart horadric");
        return Ok(());
    }
    let mut talk = NodeTalk::open()?;
    if talk.hello[bot_clock::HELLO].is_null() {
        return Err("this node keeps no schedules: update it".into());
    }
    // Its first `tasks` comes after the hello, before any answer.
    let before = schedules_of(&talk.tasks_message()?)?;
    let msg = match said {
        ScheduleSaid::List | ScheduleSaid::Tz(_) => {
            print_schedules(&before);
            return Ok(());
        }
        ScheduleSaid::Add(ask) => {
            serde_json::to_value(bot::Heard::BotSchedule(ask)).map_err(|e| e.to_string())?
        }
        ScheduleSaid::Remove(id) => json!({"t": "bot_schedule_remove", "id": id}),
        ScheduleSaid::Run(id) => json!({"t": "bot_schedule_run", "id": id}),
        ScheduleSaid::On(id, on) => {
            let s = before
                .iter()
                .find(|s| s.id == id)
                .ok_or("The bot has no such schedule.")?;
            if s.on == on {
                print_schedules(&before);
                return Ok(());
            }
            let ask = bot_clock::ScheduleAsk {
                id: s.id.clone(),
                name: s.name.clone(),
                when: serde_json::to_value(&s.when).map_err(|e| e.to_string())?,
                tz: Some(s.tz.clone()),
                prompt: s.prompt.clone(),
                project: s.project.clone(),
                on: Some(on),
            };
            serde_json::to_value(bot::Heard::BotSchedule(ask)).map_err(|e| e.to_string())?
        }
    };
    let word = msg["t"].as_str().unwrap_or("").to_string();
    talk.send(msg)?;
    let until = Instant::now() + TASK_ANSWER;
    loop {
        let m = talk.next(until)?;
        // A `tasks` sent for another change may cross the message on its
        // way: the answer is the first whose schedules moved, and every
        // change here moves them.
        if m["t"] == "tasks" {
            let after = schedules_of(&m)?;
            if after != before {
                print_schedules(&after);
                return Ok(());
            }
        }
        if m["t"] == "error" && m["for"] == word.as_str() {
            return Err(m["text"].as_str().unwrap_or("refused").to_string());
        }
    }
}

/// The sensors of a `tasks` message.
fn sensors_of(tasks: &Value) -> Vec<Value> {
    tasks["sensors"].as_array().cloned().unwrap_or_default()
}

/// How long `horadric node bot sensor run` waits for the run's outcome:
/// a run may take a minute, and a tick may run two others first.
const SENSOR_ANSWER: Duration = Duration::from_secs(150);

/// `horadric node bot sensor ...`: through the running node, as the
/// phone and the desktop manage them. A run is printed once it ran.
fn bot_sensor(said: node_bot::SensorSaid, tz: &str) -> Result<(), String> {
    use node_bot::SensorSaid;
    let zone = node_bot::load_zone(tz).unwrap_or_else(|_| bot_clock::Zone::utc());
    let print = |list: &[Value]| {
        if list.is_empty() {
            println!("No sensors.");
        }
        for v in list {
            println!("{}", node_bot::sensor_row(v, &zone));
        }
    };
    let mut talk = NodeTalk::open()?;
    if talk.hello[horadric_core::bot_sensor::HELLO].is_null() {
        return Err("this node runs no sensors: update it".into());
    }
    let before = sensors_of(&talk.tasks_message()?);
    let find = |id: &str| before.iter().find(|v| v["id"] == id).cloned();
    let (msg, wait) = match &said {
        SensorSaid::List => {
            print(&before);
            return Ok(());
        }
        SensorSaid::On(id, on) => {
            let v = find(id).ok_or("The bot has no such sensor.")?;
            if v["on"] == json!(*on) {
                print(&before);
                return Ok(());
            }
            (json!({"t": "bot_sensor", "id": id, "on": on}), TASK_ANSWER)
        }
        SensorSaid::Remove(id) => (json!({"t": "bot_sensor_remove", "id": id}), TASK_ANSWER),
        SensorSaid::Run(id) => {
            // A run is seen by its `last`, in seconds: one in the second of
            // the last would not move it.
            let last = find(id).and_then(|v| v["last"].as_u64()).unwrap_or(0);
            let secs = || {
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map_or(0, |d| d.as_secs())
            };
            while secs() <= last {
                std::thread::sleep(Duration::from_millis(100));
            }
            (json!({"t": "bot_sensor_run", "id": id}), SENSOR_ANSWER)
        }
    };
    // A run is over when its `last` moves; any other change moves the list.
    let moved = |after: &[Value]| match &said {
        SensorSaid::Run(id) => {
            let last = |l: &[Value]| {
                l.iter()
                    .find(|v| v["id"] == id.as_str())
                    .map(|v| v["last"].clone())
            };
            last(after) != last(&before)
        }
        _ => after != before.as_slice(),
    };
    let word = msg["t"].as_str().unwrap_or("").to_string();
    talk.send(msg)?;
    let until = Instant::now() + wait;
    loop {
        let m = talk.next(until)?;
        if m["t"] == "tasks" {
            let after = sensors_of(&m);
            if moved(&after) {
                print(&after);
                return Ok(());
            }
        }
        if m["t"] == "error" && m["for"] == word.as_str() {
            return Err(m["text"].as_str().unwrap_or("refused").to_string());
        }
    }
}

fn print_schedules(list: &[bot_clock::Schedule]) {
    if list.is_empty() {
        println!("No schedules.");
    }
    for s in list {
        let zone = node_bot::load_zone(&s.tz).unwrap_or_else(|_| bot_clock::Zone::utc());
        println!("{}", node_bot::schedule_row(s, &zone));
    }
}

/// How long `horadric node bot task` waits for the node's answer.
const TASK_ANSWER: Duration = Duration::from_secs(20);

/// Sends the running node a task as a controller does, over the viewers'
/// socket, and prints its `tasked`.
fn bot_task(task: &node_bot::TaskArgs) -> Result<(), String> {
    let mut talk = NodeTalk::open()?;
    // Made once for this run of the command, which is one press.
    let intent = task.intent.clone().unwrap_or_else(|| {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        format!("t{nanos:x}")
    });
    let msg = node_bot::task_message(task, &intent);
    talk.tasked(msg, &intent)
}
