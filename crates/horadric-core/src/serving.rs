//! Serving Town Portal's clients, phones and brothers alike, whatever
//! machine does it: the Windows UI and a headless Linux node both run a
//! [`Server`], each answering through its own [`Serve`]. The server holds
//! what each connection asked for and said; the [`Serve`] is the machine,
//! with its sessions, consoles and folders. Neither knows the transport:
//! messages come in opened and go out as `(channel, message)` pairs, for
//! the relay's link to seal or a stdio pipe to frame.
//!
//! What goes over the wire is `docs/PORTAL.md`, protocol v3 included.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::bot;
use crate::bot_clock;
use crate::brotherhood::{gate, HEARTBEAT_SECS, VIEW_ONLY};
use crate::folio::wire::{self, Act};
use crate::portal::{
    answer_version, asked_size, fingerprint, fresh_message, newly_waiting, out_messages,
    session_name, size_message, size_owner, Kind, Viewer,
};
use crate::team::Kin;

/// Work that would hold the server up, such as git over a big tree: run
/// it off the serving thread and send what it answers to the channel. A
/// job that answers null sends nothing, and one that answers an array
/// sends each of its items in turn.
pub type Job = Box<dyn FnOnce() -> Value + Send>;

/// How often the lists and watched screens are looked at, while the raw
/// streams are looked at on every tick.
pub const LOOK_EVERY: Duration = Duration::from_millis(240);
/// The least time between two pushes, so a burst of waiting sessions
/// buzzes the phone once.
pub const PUSH_GAP: Duration = Duration::from_secs(60);
/// How often new lore is looked for to send a linked brother.
pub const LORE_EVERY: Duration = Duration::from_secs(2);
/// The least time between two `folio` messages to one phone, so a
/// streaming reply goes about four times a second, as the screen does,
/// however often the phone's own messages make the server look. Not 250:
/// the timer looks every 240 ms or a little more, and a look a hair early
/// would wait for the next, halving the pace.
pub const FOLIO_PACE: Duration = LOOK_EVERY;
/// How often a phone's control is asked again, so "Phones can type
/// here" switched off, or its voucher losing control, bites on a phone
/// already connected. Not every look: the asking reads files.
pub const CONTROL_EVERY: Duration = Duration::from_secs(2);

/// Where a session's output is, as far as this machine can serve it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Running {
    /// In a console here. The number names that console: a session
    /// resumed into a new one has a new number, and its streams start over
    /// with a replay.
    Here(u64),
    /// Known here, with no live host; `resume` starts it again.
    Paused,
    /// Not a session this machine can serve.
    Elsewhere,
}

/// The machine a [`Server`] serves from. The first part is what every
/// server needs; the rest has defaults that refuse or do nothing, so a
/// headless node can leave out what only a phone on a PC asks for.
pub trait Serve {
    /// This machine's name, as the hello answers it.
    fn name(&self) -> String;
    /// The `sessions` message: every session known here.
    fn sessions(&self) -> Value;
    /// The `projects` message: the projects sessions may be started in.
    fn projects(&self) -> Value;
    /// The `folders` message: where new projects may be made and started.
    fn folders(&self) -> Value;
    /// The sessions waiting for the human now, for the push.
    fn waiting(&self) -> HashSet<String>;
    /// Starts a session in a project the projects or folders offer.
    /// Answers its id.
    fn start(&mut self, project: &str) -> Result<String, String>;
    /// Resumes a [`Running::Paused`] session.
    fn resume(&mut self, id: &str) -> Result<(), String>;
    /// Makes folder `name` in `root`, one the folders offer, and starts a
    /// session there. Answers the project's path and the session's id.
    fn create(&mut self, root: &str, name: &str) -> Result<(String, String), String>;
    fn running(&self, id: &str) -> Running;
    /// Types into a session that is [`Running::Here`], as typed elsewhere:
    /// never as the stage's own typing. Never empty.
    fn input(&mut self, id: &str, data: &str);
    /// The `screen` message for a session that is [`Running::Here`], or
    /// None when it cannot be read just now.
    fn screen(&self, id: &str) -> Option<Value>;
    /// The size a running session's pseudo terminal has.
    fn size(&self, id: &str) -> Option<(u16, u16)>;
    /// A running session's raw output from offset `at`, with the offset
    /// after it. None when `at` was dropped already or is not yet written,
    /// and a replay is due.
    fn output_since(&self, id: &str, at: u64) -> Option<(Vec<u8>, u64)>;
    /// What a running session's output keeps, with its first byte's
    /// offset.
    fn output_replay(&self, id: &str) -> (u64, Vec<u8>);
    /// When this machine's own human last typed in the session, in
    /// microseconds since 1970, for [`size_owner`].
    fn typed_here(&self, id: &str) -> Option<u64>;
    /// Gives the session's size to a viewer elsewhere, or with None back
    /// to this machine. Called often with the same size.
    fn hold_size(&mut self, id: &str, size: Option<(u16, u16)>);

    /// A Folio session as a phone that knows Folios draws it, made once
    /// for every phone watching. None for a terminal session, which is
    /// served its `screen`.
    fn folio(&self, _id: &str) -> Option<Arc<wire::View>> {
        None
    }
    /// Carries out a phone's command on a Folio that is
    /// [`Running::Here`]. Err with what to answer, such as
    /// [`wire::NOT_WAITING`].
    fn folio_act(&mut self, _id: &str, _act: &Act) -> Result<(), String> {
        Err(wire::NOT_RUNNING.to_string())
    }

    /// Whether `who` may type, start and resume, or only look. Asked at
    /// each hello, for a brother again when the roster changes and for a
    /// phone every [`CONTROL_EVERY`].
    fn control(&self, _who: &str, _kind: Kind) -> bool {
        true
    }
    /// Adds what this machine says in its hello beyond the protocol's own
    /// fields.
    fn hello(&self, _answer: &mut Value) {}
    /// Whether this machine shows its screen to phones: switched on, and
    /// capture works. A phone's hello says so, and a `display_watch`
    /// while it is not is answered off.
    fn display_offered(&self) -> bool {
        false
    }
    /// Starts streaming the screen to the phone on `ch`, drawn to fit
    /// within `max`, or moves the one stream there and starts it over.
    fn display_watch(&mut self, _ch: u32, _max: (u32, u32)) {}
    /// The phone watching asked for a keyframe now.
    fn display_key(&mut self) {}
    /// Stops the stream, the phone having stopped watching or gone.
    fn display_stop(&mut self) {}
    /// Whether a phone may talk with the Hireling here by voice. A
    /// phone's hello says so.
    fn hireling_offered(&self) -> bool {
        false
    }
    /// Starts the Hireling's voice session with the phone on `ch`. Only
    /// one phone has it at a time; the server closes the one before first.
    fn hireling_open(&mut self, _ch: u32) {}
    /// Ends the voice session with the phone on `ch`: it closed it, went,
    /// said hello again or lost control.
    fn hireling_close(&mut self, _ch: u32) {}
    /// What the phone holding the voice session said in it.
    fn hireling(&mut self, _ch: u32, _heard: &Hireling) {}
    /// The `quests` message, None where there are no quest logs.
    fn quests(&self) -> Option<Value> {
        None
    }
    /// Adds a quest to a project's log. Answers the title as written.
    fn quest_add(&mut self, _project: &str, _title: &str, _notes: &str) -> Result<String, String> {
        Err("There are no quest logs here.".to_string())
    }
    fn rename(&mut self, _id: &str, _name: &str) -> Result<(), String> {
        Err("That session is gone.".to_string())
    }
    /// A phone's `account_switch`: switch Claude Code's login to the kept
    /// account `id`.
    fn account_switch(&mut self, _id: &str) -> Result<(), String> {
        Err("This machine does not switch accounts.".to_string())
    }
    /// A phone's `model_set`: the model new sessions start on, None for
    /// Claude's own default.
    fn model_set(&mut self, _model: Option<String>) -> Result<(), String> {
        Err("This machine does not set a model.".to_string())
    }
    fn stop(&mut self, _id: &str) -> Result<(), String> {
        Err("That session is gone.".to_string())
    }
    /// A session's last reply, to copy.
    fn reply(&self, _id: &str) -> Option<String> {
        None
    }
    /// Saves a photo for a session. Answers where it went.
    fn photo(&mut self, _id: &str, _name: &str, _data: &str, _now: u64) -> Result<String, String> {
        Err("Photos cannot be sent here.".to_string())
    }
    /// What a session changed (`path` None) or one file's diff.
    fn changes(&self, _id: &str, _path: Option<&str>) -> Job {
        Box::new(|| json!({"t": "error", "text": "Changes cannot be seen here."}))
    }
    /// The files tile of a project this machine serves, as `afar_files`
    /// sends it. Read only.
    fn tree(&self, project: &str) -> Job {
        let project = project.to_string();
        Box::new(move || afar_files_error(&project, "", NO_FILES))
    }
    /// One file of a project this machine serves, if git lists it.
    fn read(&self, project: &str, path: &str) -> Job {
        let (project, path) = (project.to_string(), path.to_string());
        Box::new(move || afar_files_error(&project, &path, NO_FILES))
    }
    /// Keeps a phone's push subscription, the page's JSON.
    fn subscribe(&mut self, _who: &str, _sub: &Value) {}
    fn unsubscribe(&mut self, _endpoint: &str) {}
    /// Session `id` started waiting, with `waiting` waiting in all: push.
    fn push(&mut self, _id: &str, _waiting: usize) {}
    /// A controlling brother's `push_key` (see `crate::webpush::PUSH_KEY`):
    /// the VAPID pair to push with. Only a machine that pushes for itself
    /// keeps it, and only from a link it trusts with that.
    fn push_key(&mut self, _who: &str, _msg: &Value) {}
    /// Whether this machine pushes to the phones itself, so a brother
    /// that pushes for it stops: said in its hello as `"pushes":1` and to
    /// its brothers again whenever it changes.
    fn pushes(&self) -> bool {
        false
    }
    /// The roster's messages, sent in order: the `roster` itself, then its
    /// signed word in parts (see `crate::rostering::messages`). None while
    /// this machine has no brothers.
    fn roster(&self) -> Vec<Value> {
        Vec::new()
    }
    /// The `usage` message: the limits of the accounts in use here (see
    /// `crate::usage::usage_message`). None while none were heard.
    fn usage(&self) -> Option<Value> {
        None
    }
    /// What this machine says it is doing: "awake", "sleeping" or
    /// "leaving".
    fn state(&self) -> &'static str {
        "awake"
    }
    /// Each project whose lore is shared, by its repository id, with this
    /// machine's `have` of it.
    fn lore_projects(&mut self) -> Vec<(Value, Value)> {
        Vec::new()
    }
    /// A job answering the `entries` message with what `theirs` lacks of a
    /// project's lore, or null when it lacks nothing; None when there is
    /// surely nothing to send. `theirs` then counts what is sent, so the
    /// same entries do not go twice; it is the implementor's to shape,
    /// starting as the `have` the brother's `lore` carried.
    fn lore_export(&mut self, _project: &Value, _theirs: &mut Value) -> Option<Job> {
        None
    }
    /// Takes in the entries a brother sent, `b64` as `entries` carries it.
    fn lore_import(&mut self, _project: &Value, _b64: &str) {}
    /// Whose machine brother `who` is, which decides what lore crosses:
    /// all of it with the human's own, with a teammate's only through
    /// [`Serve::lore_export_team`] and [`Serve::lore_import_team`].
    fn lore_kin(&self, _who: &str) -> Kin {
        Kin::Own
    }
    /// [`Serve::lore_export`] for a teammate's machine: only this
    /// machine's own notes and quest summaries, never a conversation, and
    /// only of a project switched on for teammates. None by default.
    fn lore_export_team(&mut self, _project: &Value, _theirs: &mut Value) -> Option<Job> {
        None
    }
    /// [`Serve::lore_import`] for a teammate's machine, which takes only
    /// its notes, and only for a project switched on for teammates.
    fn lore_import_team(&mut self, _project: &Value, _b64: &str) {}
    /// `handoff`: hand session `id` to the brother named `to` once its
    /// turn ends (see `crate::handing`).
    fn handoff(&mut self, _id: &str, _to: &str) -> Result<(), String> {
        Err("This machine cannot hand sessions off.".into())
    }
    /// A brother's `bases` ask or `bundle` part, from `who`: a job whose
    /// answer goes back, or None while there is nothing to answer yet.
    fn handing(&mut self, _who: &str, _msg: &Value) -> Option<Job> {
        None
    }
    /// A brother's answer to a handoff this machine sends it, `took` or a
    /// refusal, heard on the link it serves. Only a Linux node hears them
    /// here: it sends its handoffs on the one pipe its viewer reached it
    /// by, where a Windows PC hears answers on its client side.
    fn handing_answer(&mut self, _who: &str, _msg: &Value) {}
    /// A brother's `keep` part or `takeover`, from `who` (see
    /// `crate::keeping`): a job whose answer goes back, or None.
    fn keeping(&mut self, _who: &str, _msg: &Value) -> Option<Job> {
        None
    }

    /// The `tasks` message of a machine that takes tasks, a bot (see
    /// `crate::bot`), and None on every other. This alone says whether
    /// the machine is one: Some puts `"bot":1` in its hello and sends
    /// each viewer the tasks, so a machine cannot say it is a bot and
    /// show none, nor show tasks it would not take.
    fn tasks(&self) -> Option<bot::Tasks> {
        None
    }
    /// A controller's `task` from `by`. Answers what `tasked` says, the
    /// same for an intent taken before, or why it is not taken.
    fn task(&mut self, _ask: &bot::Ask, _by: &str) -> Result<bot::Tasked, String> {
        Err(NOT_A_BOT.to_string())
    }
    /// A controller's `task_say` from `by`: more words for a task whose
    /// turn ended.
    fn task_say(&mut self, _ask: &bot::SayAsk, _by: &str) -> Result<bot::Tasked, String> {
        Err(NOT_A_BOT.to_string())
    }
    /// A controller's `task_stop` from `by`.
    fn task_stop(&mut self, _ask: &bot::StopAsk, _by: &str) -> Result<bot::Tasked, String> {
        Err(NOT_A_BOT.to_string())
    }
    /// A controller's `task_close` from `by`. What it closed is told by
    /// the `tasks` that follows.
    fn task_close(&mut self, _ask: &bot::CloseAsk, _by: &str) -> Result<(), String> {
        Err(NOT_A_BOT.to_string())
    }
    /// A controller's `bot_hold` from `by`. What it changed is told by
    /// the `tasks` that follows.
    fn bot_hold(&mut self, _on: bool, _by: &str) -> Result<(), String> {
        Err(NOT_A_BOT.to_string())
    }
    /// A controller's `bot_project` from `by`: refused at once, or a job
    /// that makes the node's copy of the remote, off the serving thread,
    /// and answers `bot_projected` or the `error` saying why not.
    fn bot_project(&mut self, _ask: &bot::ProjectAsk, _by: &str) -> Result<Job, String> {
        Err(NOT_A_BOT.to_string())
    }
    /// The bot's schedules (`crate::bot_clock`), sent as the `schedules`
    /// of its `tasks`. None on a machine that keeps none.
    fn schedules(&self) -> Option<Vec<bot_clock::Schedule>> {
        None
    }
    /// A controller's `bot_schedule` from `by`. What it changed is told
    /// by the `tasks` that follows.
    fn bot_schedule(&mut self, _ask: &bot_clock::ScheduleAsk, _by: &str) -> Result<(), String> {
        Err(NOT_A_BOT.to_string())
    }
    /// A controller's `bot_schedule_remove` from `by`.
    fn bot_schedule_remove(&mut self, _id: &str, _by: &str) -> Result<(), String> {
        Err(NOT_A_BOT.to_string())
    }
    /// A controller's `bot_schedule_run` from `by`: one run now.
    fn bot_schedule_run(&mut self, _id: &str, _by: &str) -> Result<(), String> {
        Err(NOT_A_BOT.to_string())
    }
    /// The bot's sensors (`crate::bot_sensor`), as the `sensors` of its
    /// `tasks` list them. None on a machine that runs none.
    fn sensors(&self) -> Option<Vec<Value>> {
        None
    }
    /// A controller's `bot_sensor` from `by`: one switched on or off.
    fn bot_sensor(&mut self, _id: &str, _on: bool, _by: &str) -> Result<(), String> {
        Err(NOT_A_BOT.to_string())
    }
    /// A controller's `bot_sensor_remove` from `by`.
    fn bot_sensor_remove(&mut self, _id: &str, _by: &str) -> Result<(), String> {
        Err(NOT_A_BOT.to_string())
    }
    /// A controller's `bot_sensor_run` from `by`: one run now, whose
    /// outcome the `tasks` that follow show.
    fn bot_sensor_run(&mut self, _id: &str, _by: &str) -> Result<(), String> {
        Err(NOT_A_BOT.to_string())
    }
}

/// What a machine that is not a bot answers whatever is asked of one.
pub const NOT_A_BOT: &str = "This machine takes no tasks.";

/// What a server sends: messages now, and jobs whose answers go later.
#[derive(Default)]
pub struct Out {
    pub msgs: Vec<(u32, Value)>,
    pub later: Vec<(u32, Job)>,
}

impl Out {
    fn send(&mut self, ch: u32, msg: Value) {
        self.msgs.push((ch, msg));
    }
}

/// One connection, by its channel.
#[derive(Default)]
struct Client {
    /// Who the transport says it is: a paired phone's id, or a brother's.
    who: String,
    /// This connection's `s`, made at hello; every later message must
    /// carry it. Empty before hello.
    s: String,
    /// The last message count heard on this connection.
    n: u64,
    watch: Option<String>,
    /// The screen last sent, so an unchanged one is not sent again; 0 once
    /// it was told the watched session is not here.
    screen: Option<u64>,
    /// The Folio block format its hello agreed, 0 for none: a phone that
    /// draws Folios is sent `folio` rather than `screen` for them.
    folio: u64,
    /// What it holds of the Folio it watches, and when it was last sent.
    folio_sent: wire::Sent,
    folio_at: Option<Instant>,
    /// It asked for the quest logs, so it hears them again when they change.
    quests: bool,
    quests_sent: Option<u64>,
    kind: Kind,
    /// The version its hello is answered in.
    v: u64,
    control: bool,
    /// The sessions it streams raw, by id.
    streams: HashMap<String, Stream>,
    roster_sent: Option<u64>,
    usage_sent: Option<u64>,
    /// What this brother holds of each shared project's lore, as it said
    /// and as was sent it since.
    lore: HashMap<String, (Value, Value)>,
    /// The size it watches this PC's screen at most, while it does.
    display: Option<(u32, u32)>,
    /// It holds the Hireling's voice session.
    hireling: bool,
}

impl Client {
    fn hello(&self) -> bool {
        !self.s.is_empty()
    }

    fn brother(&self) -> bool {
        self.hello() && self.kind == Kind::Brother
    }
}

/// One session streamed raw to one viewer.
#[derive(Default)]
struct Stream {
    /// The console it streams, so a session resumed into a new console
    /// starts over with a replay.
    console: Option<u64>,
    /// The offset of the next byte to send, None until the replay went.
    next: Option<u64>,
    /// The size last told, so a change is told once.
    told: Option<(u16, u16)>,
    /// The size it would draw at, if it sets the size.
    want: Option<(u16, u16)>,
    /// When it last typed or clicked in the session, in microseconds.
    active: Option<u64>,
    /// It was told the session is not running here.
    missing: bool,
}

/// What clients asked for that needs the machine, kept from when they are
/// heard to when they are answered, in the order they are answered.
#[derive(Default)]
struct Asked {
    hellos: Vec<u32>,
    inputs: Vec<(u32, String, String)>,
    /// A phone's Folio commands: channel, session, its `t`, the command.
    acts: Vec<(u32, String, String, Act)>,
    /// `folio_more`: channel, session, the index older blocks are below.
    mores: Vec<(u32, String, usize)>,
    starts: Vec<(u32, String)>,
    resumes: Vec<(u32, String)>,
    folders: Vec<u32>,
    /// Channel, root, folder name.
    creates: Vec<(u32, String, String)>,
    /// Channel, session, and a path for one file's diff.
    changes: Vec<(u32, String, Option<String>)>,
    /// A brother's `tree` and `read`: channel, project, and the path read.
    files: Vec<(u32, String, Option<String>)>,
    /// Channel, project path, title, notes.
    quest_adds: Vec<(u32, String, String, String)>,
    renames: Vec<(u32, String, String)>,
    stops: Vec<(u32, String)>,
    /// A phone's `account_switch`: channel, the account.
    account_switches: Vec<(u32, String)>,
    /// A phone's `model_set`: channel, the model or why it is refused.
    model_sets: Vec<(u32, Result<Option<String>, String>)>,
    replies: Vec<(u32, String)>,
    /// Channel, session, file name, base64url bytes.
    photos: Vec<(u32, String, String, String)>,
    /// Who, the subscription.
    subs: Vec<(String, Value)>,
    unsubs: Vec<String>,
    /// A brother's `push_key`: who, the message.
    push_keys: Vec<(String, Value)>,
    /// A brother's `lore`: channel, project.
    lores: Vec<(u32, String)>,
    /// A brother's `entries`: who, project, b64.
    entries: Vec<(String, Value, String)>,
    /// Channel, session, the brother to hand it to.
    handoffs: Vec<(u32, String, String)>,
    /// A brother's `bases` and `bundle`: channel, who, the message.
    handing: Vec<(u32, String, Value)>,
    /// Answers to this machine's own handoffs, by who sent them.
    handed: Vec<(String, Value)>,
    /// A brother's `keep` and `takeover`: channel, who, the message.
    keeping: Vec<(u32, String, Value)>,
    /// What a controller sent the bot: channel, who, the message.
    bot: Vec<(u32, String, bot::Heard)>,
    /// A phone's `display_watch`: channel, and the size, None when it
    /// gave none usable.
    display_watches: Vec<(u32, Option<(u32, u32)>)>,
    /// Channels that asked for a keyframe.
    display_keys: Vec<u32>,
    /// A phone's voice session messages, in the order heard, so audio
    /// never comes before the open it belongs to.
    hireling: Vec<(u32, Hireling)>,
}

/// Every connection one machine serves, and what was sent them.
#[derive(Default)]
pub struct Server {
    clients: HashMap<u32, Client>,
    asked: Asked,
    /// The session list last sent, so an unchanged one is not sent again.
    sent: Option<u64>,
    projects_sent: Option<u64>,
    /// The bot's tasks last sent, None on a machine that is not one.
    tasks_sent: Option<u64>,
    /// The sessions waiting at the last look, None before the first, so
    /// sessions already waiting when serving began push nothing.
    waiting: Option<HashSet<String>>,
    pushed: Option<Instant>,
    /// Whether this machine pushes for itself, as its brothers were last
    /// told, None before any was.
    pushes_told: Option<bool>,
    looked: Option<Instant>,
    /// Sessions whose size a viewer elsewhere holds, to give back once
    /// that viewer goes.
    held: HashSet<String>,
    /// The state last told the brothers and when, for the heartbeat.
    told: Option<(&'static str, Instant)>,
    lore_looked: Option<Instant>,
    control_looked: Option<Instant>,
    /// The channel the screen streams to: one stream at a time, so the
    /// capture and the encoder are never run twice.
    display_ch: Option<u32>,
    /// The channel holding the Hireling's voice session: one at a time,
    /// as there is one microphone's worth of Hireling.
    hireling_ch: Option<u32>,
}

impl Server {
    /// A new connection on `ch`, or one that must start over as nobody.
    pub fn open(&mut self, ch: u32) {
        self.clients.insert(ch, Client::default());
    }

    pub fn close(&mut self, ch: u32) {
        self.clients.remove(&ch);
    }

    /// Every connection went, as when the relay dropped.
    pub fn clear(&mut self) {
        self.clients.clear();
    }

    /// How many connections said hello.
    pub fn greeted(&self) -> usize {
        self.clients.values().filter(|c| c.hello()).count()
    }

    /// Whether the connection on `ch` said hello.
    pub fn greeted_on(&self, ch: u32) -> bool {
        self.clients.get(&ch).is_some_and(Client::hello)
    }

    /// Whether any raw stream is attached, when the transport should tick
    /// fast enough for typing elsewhere to echo at once.
    pub fn streaming(&self) -> bool {
        self.clients
            .values()
            .any(|c| c.hello() && !c.streams.is_empty())
    }

    /// Takes one opened message from `who` on `ch`. What only the server
    /// needs is done now; what needs the machine waits for [`Server::answer`].
    /// Answers what must go back at once. `micros` is now, in microseconds
    /// since 1970; `fresh` makes a new connection's `s`.
    pub fn heard(
        &mut self,
        ch: u32,
        who: &str,
        msg: &Value,
        micros: u64,
        fresh: impl FnOnce() -> String,
    ) -> Vec<Value> {
        let c = self.clients.entry(ch).or_default();
        c.who = who.to_string();
        let asked = &mut self.asked;
        let text = |k: &str| msg[k].as_str().map(str::to_string);
        if msg["t"] == "hello" {
            c.s = fresh();
            c.n = 0;
            c.kind = Kind::of_hello(msg);
            c.v = answer_version(msg);
            // Brothers draw raw streams and are never served blocks.
            c.folio = match c.kind {
                Kind::Phone => msg["folio"].as_u64().unwrap_or(0).min(wire::FORMAT),
                Kind::Brother => 0,
            };
            c.folio_sent.reset();
            c.streams.clear();
            c.roster_sent = None;
            c.usage_sent = None;
            c.lore.clear();
            c.display = None;
            c.hireling = false;
            asked.hellos.push(ch);
            return Vec::new();
        }
        if !c.hello() || !fresh_message(msg, &c.s, &mut c.n) {
            return Vec::new();
        }
        let t = msg["t"].as_str().unwrap_or_default();
        if let Err(why) = gate(msg, c.control) {
            return vec![json!({"t": "error", "text": why, "for": t})];
        }
        if !c.control && crate::handing::asks_placing(msg) {
            return vec![json!({"t": "error", "text": VIEW_ONLY, "for": t})];
        }
        match t {
            "watch" => {
                c.watch = text("id");
                c.screen = None;
                c.folio_sent.reset();
            }
            "unwatch" => {
                c.watch = None;
                c.screen = None;
                c.folio_sent.reset();
            }
            "folio_sync" => {
                if text("id").is_some() && text("id") == c.watch {
                    c.folio_sent.reset();
                }
            }
            "folio_more" => {
                if let (Some(id), Some(before)) = (text("id"), msg["before"].as_u64()) {
                    asked.mores.push((ch, id, before as usize));
                }
            }
            t if wire::ACTS.contains(&t) => {
                let id = text("id").unwrap_or_default();
                match wire::act(msg) {
                    Some(Ok(act)) => asked.acts.push((ch, id, t.to_string(), act)),
                    Some(Err(why)) => return vec![folio_error(&id, t, why)],
                    None => {}
                }
            }
            "input" => {
                if let (Some(id), Some(data)) = (text("id"), text("data")) {
                    if let Some(st) = c.streams.get_mut(&id) {
                        st.active = Some(micros);
                    }
                    asked.inputs.push((ch, id, data));
                }
            }
            "detach" => {
                if let Some(id) = text("id") {
                    c.streams.remove(&id);
                }
            }
            "resize" => {
                let size = asked_size(msg);
                if let (Some(st), Kind::Brother) =
                    (text("id").and_then(|id| c.streams.get_mut(&id)), c.kind)
                {
                    st.want = size.or(st.want);
                }
            }
            "start" => {
                if let Some(project) = text("project") {
                    asked.starts.push((ch, project));
                }
            }
            "resume" => {
                if let Some(id) = text("id") {
                    asked.resumes.push((ch, id));
                }
            }
            "folders" => asked.folders.push(ch),
            "changes" => {
                if let Some(id) = text("id") {
                    asked.changes.push((ch, id, None));
                }
            }
            "diff" => {
                if let (Some(id), Some(path)) = (text("id"), text("path")) {
                    asked.changes.push((ch, id, Some(path)));
                }
            }
            // Only a brother: a phone has no files tile, and a project's
            // files are more than its sessions show.
            "tree" if c.kind == Kind::Brother => {
                if let Some(project) = text("project") {
                    asked.files.push((ch, project, None));
                }
            }
            "read" if c.kind == Kind::Brother => {
                if let (Some(project), Some(path)) = (text("project"), text("path")) {
                    asked.files.push((ch, project, Some(path)));
                }
            }
            "quests" => {
                c.quests = true;
                c.quests_sent = None;
            }
            "quest_add" => {
                if let (Some(project), Some(title)) = (text("project"), text("title")) {
                    let notes = text("notes").unwrap_or_default();
                    asked.quest_adds.push((ch, project, title, notes));
                }
            }
            "rename" => {
                if let (Some(id), Some(name)) = (text("id"), text("name")) {
                    asked.renames.push((ch, id, session_name(&name)));
                }
            }
            "stop" => {
                if let Some(id) = text("id") {
                    asked.stops.push((ch, id));
                }
            }
            // Only a phone: a brother has its own login and model.
            "account_switch" if c.kind == Kind::Phone => {
                if let Some(id) = text("id") {
                    asked.account_switches.push((ch, id));
                }
            }
            "model_set" if c.kind == Kind::Phone => {
                asked.model_sets.push((ch, crate::portal::model_pick(msg)));
            }
            "reply" => {
                if let Some(id) = text("id") {
                    asked.replies.push((ch, id));
                }
            }
            // With `data` it is a photo (0.24); without, a raw stream (v3).
            "attach" => {
                if let (Some(id), Some(data)) = (text("id"), text("data")) {
                    let name = text("name").unwrap_or_default();
                    asked.photos.push((ch, id, name, data));
                } else if let Some(id) = text("id") {
                    let want = asked_size(msg).filter(|_| c.kind == Kind::Brother);
                    c.streams.insert(
                        id,
                        Stream {
                            want,
                            ..Stream::default()
                        },
                    );
                }
            }
            "create" => {
                if let (Some(root), Some(name)) = (text("root"), text("name")) {
                    asked.creates.push((ch, root, name));
                }
            }
            "push" => asked.subs.push((c.who.clone(), msg["sub"].clone())),
            "unpush" => {
                if let Some(endpoint) = text("endpoint") {
                    asked.unsubs.push(endpoint);
                }
            }
            // Never a phone's: the key signs every push to every phone.
            "push_key" if c.kind == Kind::Brother => {
                asked.push_keys.push((c.who.clone(), msg.clone()));
            }
            "lore" if c.kind == Kind::Brother => {
                let project = &msg["project"];
                if !project.is_null() {
                    let key = project.to_string();
                    c.lore
                        .insert(key.clone(), (project.clone(), msg["have"].clone()));
                    asked.lores.push((ch, key));
                }
            }
            "handoff" => {
                if let (Some(id), Some(to)) = (text("id"), text("to")) {
                    asked.handoffs.push((ch, id, to));
                }
            }
            "bases" | "bundle" if c.kind == Kind::Brother => {
                asked.handing.push((ch, c.who.clone(), msg.clone()));
            }
            "took" if c.kind == Kind::Brother => {
                asked.handed.push((c.who.clone(), msg.clone()));
            }
            "error" if c.kind == Kind::Brother && msg["for"] == "bundle" => {
                asked.handed.push((c.who.clone(), msg.clone()));
            }
            "keep" | "takeover" if c.kind == Kind::Brother => {
                asked.keeping.push((ch, c.who.clone(), msg.clone()));
            }
            // One with a field missing reads as nothing and is dropped,
            // as any message this machine does not know.
            "task"
            | "task_say"
            | "task_stop"
            | "task_close"
            | "bot_hold"
            | "bot_project"
            | "bot_schedule"
            | "bot_schedule_remove"
            | "bot_schedule_run"
            | "bot_sensor"
            | "bot_sensor_remove"
            | "bot_sensor_run" => {
                if let Some(heard) = bot::Heard::read(msg) {
                    asked.bot.push((ch, c.who.clone(), heard));
                }
            }
            // Only a phone: a brother sees this PC's sessions, not its screen.
            "display_watch" if c.kind == Kind::Phone => {
                asked.display_watches.push((ch, crate::display::watch(msg)));
            }
            "display_unwatch" if c.kind == Kind::Phone => c.display = None,
            "display_key" if c.kind == Kind::Phone => asked.display_keys.push(ch),
            // Only a phone: the Hireling hears its human, not a brother.
            t if c.kind == Kind::Phone && t.starts_with("hireling_") => {
                if let Some(heard) = Hireling::read(msg) {
                    asked.hireling.push((ch, heard));
                }
            }
            "entries" if c.kind == Kind::Brother => {
                if let (false, Some(b64)) = (msg["project"].is_null(), text("b64")) {
                    asked
                        .entries
                        .push((c.who.clone(), msg["project"].clone(), b64));
                }
            }
            _ => {}
        }
        Vec::new()
    }

    /// Answers what was heard since the last answer, then sends the
    /// streams and what changed.
    pub fn answer(&mut self, serve: &mut impl Serve, now: u64) -> Out {
        let asked = std::mem::take(&mut self.asked);
        let mut out = Out::default();
        for (who, sub) in &asked.subs {
            serve.subscribe(who, sub);
        }
        for endpoint in &asked.unsubs {
            serve.unsubscribe(endpoint);
        }
        for (who, msg) in &asked.push_keys {
            serve.push_key(who, msg);
        }
        for (ch, project) in asked.starts {
            let reply = match serve.start(&project) {
                Ok(id) => json!({"t": "started", "project": project, "id": id}),
                Err(e) => error(&e),
            };
            out.send(ch, reply);
        }
        if !asked.folders.is_empty() {
            let folders = serve.folders();
            for ch in asked.folders {
                out.send(ch, folders.clone());
            }
        }
        for (ch, root, name) in asked.creates {
            let reply = match serve.create(&root, &name) {
                Ok((project, id)) => json!({"t": "started", "project": project, "id": id}),
                Err(e) => error(&e),
            };
            out.send(ch, reply);
        }
        for (ch, project, title, notes) in asked.quest_adds {
            let reply = match serve.quest_add(&project, &title, &notes) {
                Ok(title) => json!({"t": "quest_added", "project": project, "title": title}),
                Err(e) => error(&e),
            };
            out.send(ch, reply);
        }
        for (ch, id) in asked.resumes {
            let result = match serve.running(&id) {
                Running::Paused => serve.resume(&id),
                Running::Here(_) => Ok(()),
                Running::Elsewhere => Err("That session cannot be resumed from here.".to_string()),
            };
            if let Err(e) = result {
                out.send(ch, error(&e));
            }
            if let Some(c) = self.clients.get_mut(&ch) {
                c.screen = None;
                c.folio_sent.reset();
            }
        }
        for (ch, id, path) in asked.changes {
            out.later.push((ch, serve.changes(&id, path.as_deref())));
        }
        for (ch, project, path) in asked.files {
            let job = match path {
                None => serve.tree(&project),
                Some(path) => serve.read(&project, &path),
            };
            out.later.push((ch, job));
        }
        for (ch, id, name) in asked.renames {
            if let Err(e) = serve.rename(&id, &name) {
                out.send(ch, error(&e));
            }
        }
        for (ch, id) in asked.stops {
            if let Err(e) = serve.stop(&id) {
                out.send(ch, error(&e));
            }
        }
        for (ch, id) in asked.account_switches {
            if let Err(e) = serve.account_switch(&id) {
                out.send(
                    ch,
                    json!({"t": "error", "for": "account_switch", "text": e}),
                );
            }
        }
        for (ch, pick) in asked.model_sets {
            if let Err(e) = pick.and_then(|m| serve.model_set(m)) {
                out.send(ch, json!({"t": "error", "for": "model_set", "text": e}));
            }
        }
        for (ch, id) in asked.replies {
            let text = serve.reply(&id);
            out.send(ch, json!({"t": "reply", "id": id, "text": text}));
        }
        for (ch, id, name, data) in asked.photos {
            let reply = match serve.photo(&id, &name, &data, now) {
                Ok(path) => json!({"t": "attached", "id": id, "name": name, "path": path}),
                Err(e) => error(&e),
            };
            out.send(ch, reply);
        }
        for (ch, id, to) in asked.handoffs {
            if let Err(e) = serve.handoff(&id, &to) {
                out.send(
                    ch,
                    json!({"t": "error", "for": "handoff", "id": id, "text": e}),
                );
            }
        }
        // Before the lists are looked at below, so the `tasks` that
        // follows an answer already shows what it changed.
        for (ch, who, heard) in &asked.bot {
            if let bot::Heard::BotProject(ask) = heard {
                match serve.bot_project(ask, who) {
                    Ok(job) => out.later.push((*ch, job)),
                    Err(why) => out.send(*ch, bot::project_refused(&ask.name, &why)),
                }
            } else if let Some(reply) = bot_answer(serve, who, heard) {
                out.send(*ch, reply);
            }
        }
        for (ch, who, msg) in &asked.handing {
            if let Some(job) = serve.handing(who, msg) {
                out.later.push((*ch, job));
            }
        }
        for (who, msg) in &asked.handed {
            serve.handing_answer(who, msg);
        }
        for (ch, who, msg) in &asked.keeping {
            if let Some(job) = serve.keeping(who, msg) {
                out.later.push((*ch, job));
            }
        }
        for (who, project, b64) in &asked.entries {
            match serve.lore_kin(who) {
                Kin::Own => serve.lore_import(project, b64),
                Kin::Team => serve.lore_import_team(project, b64),
            }
        }
        for (ch, key) in asked.lores {
            let Some(c) = self.clients.get_mut(&ch) else {
                continue;
            };
            let kin = serve.lore_kin(&c.who);
            let Some((project, theirs)) = c.lore.get_mut(&key) else {
                continue;
            };
            if let Some(job) = export_lore(serve, kin, project, theirs) {
                out.later.push((ch, job));
            }
        }
        if !asked.hellos.is_empty() {
            self.greet(serve, &asked.hellos, &mut out);
        }
        for (ch, id, data) in asked.inputs {
            match serve.running(&id) {
                // Empty is a click elsewhere, which counts for the size.
                Running::Here(_) if data.is_empty() => {}
                Running::Here(_) => serve.input(&id, &data),
                _ => out.send(ch, error("That session is not running on the PC.")),
            }
        }
        for (ch, id, t, act) in asked.acts {
            let reply = match serve.running(&id) {
                Running::Here(_) => match serve.folio_act(&id, &act) {
                    Ok(()) => json!({"t": "folio_done", "id": id, "for": t}),
                    Err(why) => folio_error(&id, &t, &why),
                },
                _ => folio_error(&id, &t, wire::NOT_RUNNING),
            };
            out.send(ch, reply);
        }
        // Always answered, so a page waiting on older blocks never waits
        // for good.
        for (ch, id, before) in asked.mores {
            let Some(c) = self.clients.get_mut(&ch) else {
                continue;
            };
            let t = "folio_more";
            let view = if c.folio == 0 || c.watch.as_deref() != Some(id.as_str()) {
                Err(wire::NOT_WATCHED)
            } else {
                match serve.running(&id) {
                    Running::Here(_) => serve.folio(&id).ok_or(wire::NO_FOLIO),
                    Running::Paused => Err(wire::PAUSED),
                    Running::Elsewhere => Err(wire::NOT_RUNNING),
                }
            };
            let view = match view {
                Ok(view) => view,
                Err(why) => {
                    out.send(ch, folio_error(&id, t, why));
                    continue;
                }
            };
            if !c.folio_sent.more(before, &view) {
                out.send(ch, json!({"t": "folio_done", "id": id, "for": t}));
                continue;
            }
            c.folio_at = Some(Instant::now());
            for m in c.folio_sent.messages(&id, &view) {
                out.send(ch, m);
            }
        }
        self.streams(serve, &mut out);
        self.look(serve, &mut out);
        self.displaying(serve, asked.display_watches, asked.display_keys, &mut out);
        self.hirelings(serve, asked.hireling, &mut out);
        out
    }

    /// What the transport's timer does: the raw streams every time, the
    /// rest at most every [`LOOK_EVERY`].
    pub fn tick(&mut self, serve: &mut impl Serve) -> Out {
        let mut out = Out::default();
        self.streams(serve, &mut out);
        if self.looked.is_none_or(|at| at.elapsed() >= LOOK_EVERY) {
            self.look(serve, &mut out);
        }
        self.displaying(serve, Vec::new(), Vec::new(), &mut out);
        self.hirelings(serve, Vec::new(), &mut out);
        out
    }

    /// Starts, moves and stops the screen's one stream to match what the
    /// phones asked: the newest watch wins and the phone it took the
    /// stream from is told. A phone that went, said hello again or
    /// unwatched stops it, and so does the switch going off.
    fn displaying(
        &mut self,
        serve: &mut impl Serve,
        watches: Vec<(u32, Option<(u32, u32)>)>,
        keys: Vec<u32>,
        out: &mut Out,
    ) {
        let offered = serve.display_offered();
        for (ch, max) in watches {
            let Some(c) = self.clients.get_mut(&ch) else {
                continue;
            };
            let Some(max) = max.filter(|_| offered) else {
                c.display = None;
                let why = if offered {
                    "no size to draw at"
                } else {
                    "switched off"
                };
                out.send(ch, crate::display::off(why));
                continue;
            };
            c.display = Some(max);
            if let Some(was) = self.display_ch.filter(|&was| was != ch) {
                if let Some(c) = self.clients.get_mut(&was).filter(|c| c.display.is_some()) {
                    c.display = None;
                    out.send(was, crate::display::off("watched from another phone"));
                }
            }
            self.display_ch = Some(ch);
            serve.display_watch(ch, max);
        }
        let Some(ch) = self.display_ch else {
            return;
        };
        let watching = self
            .clients
            .get(&ch)
            .is_some_and(|c| c.hello() && c.display.is_some());
        if watching && !offered {
            out.send(ch, crate::display::off("switched off"));
        }
        if !watching || !offered {
            if let Some(c) = self.clients.get_mut(&ch) {
                c.display = None;
            }
            self.display_ch = None;
            serve.display_stop();
            return;
        }
        if keys.contains(&ch) {
            serve.display_key();
        }
    }

    /// Gives back every size a viewer held, as serving stops.
    pub fn release(&mut self, serve: &mut impl Serve) {
        for id in self.held.drain() {
            serve.hold_size(&id, None);
        }
        if let Some(ch) = self.hireling_ch.take() {
            serve.hireling_close(ch);
        }
    }

    /// Hands the phones' voice session messages to the Hireling, keeping
    /// the one session with the newest phone to open it, and closes it
    /// once its phone went, said hello again or may no longer control.
    fn hirelings(&mut self, serve: &mut impl Serve, heard: Vec<(u32, Hireling)>, out: &mut Out) {
        let offered = serve.hireling_offered();
        for (ch, heard) in heard {
            let Some(c) = self.clients.get_mut(&ch) else {
                continue;
            };
            match heard {
                Hireling::Open if !offered => {
                    out.send(ch, error_for("hireling_open", "not offered here"));
                }
                Hireling::Open => {
                    c.hireling = true;
                    if let Some(was) = self.hireling_ch.filter(|&was| was != ch) {
                        if let Some(c) = self.clients.get_mut(&was).filter(|c| c.hireling) {
                            c.hireling = false;
                            out.send(was, hireling_closed("opened on another phone"));
                        }
                        serve.hireling_close(was);
                    }
                    self.hireling_ch = Some(ch);
                    serve.hireling_open(ch);
                }
                _ if self.hireling_ch != Some(ch) || !c.hireling => {
                    // Audio comes 25 times a second: one word is enough.
                    if !matches!(heard, Hireling::Audio(_)) {
                        out.send(ch, hireling_closed("not open"));
                    }
                }
                Hireling::Close => {
                    c.hireling = false;
                    self.hireling_ch = None;
                    serve.hireling_close(ch);
                }
                heard => serve.hireling(ch, &heard),
            }
        }
        let Some(ch) = self.hireling_ch else {
            return;
        };
        let c = self.clients.get_mut(&ch);
        let why = match &c {
            Some(c) if c.hello() && c.hireling && !c.control => Some("view only"),
            Some(c) if c.hello() && c.hireling && !offered => Some("switched off"),
            Some(c) if c.hello() && c.hireling => return,
            _ => None,
        };
        if let Some(c) = c {
            c.hireling = false;
        }
        if let Some(why) = why {
            out.send(ch, hireling_closed(why));
        }
        self.hireling_ch = None;
        serve.hireling_close(ch);
    }

    fn greet(&mut self, serve: &mut impl Serve, hellos: &[u32], out: &mut Out) {
        let name = serve.name();
        let list = serve.sessions();
        let projects = serve.projects();
        let brothers = hellos.iter().any(|ch| {
            self.clients
                .get(ch)
                .is_some_and(|c| c.kind == Kind::Brother)
        });
        let roster = if brothers { serve.roster() } else { Vec::new() };
        let lore = if brothers {
            serve.lore_projects()
        } else {
            Vec::new()
        };
        let usage = if brothers { serve.usage() } else { None };
        let state = serve.state();
        let tasks = tasks_message(serve);
        let pushes = serve.pushes();
        for &ch in hellos {
            let Some(c) = self.clients.get_mut(&ch) else {
                continue;
            };
            c.control = serve.control(&c.who, c.kind);
            let mut hello = json!({
                "t": "hello",
                "v": c.v,
                "pc": name,
                "brother": name,
                "control": c.control,
                "s": c.s,
            });
            if c.folio > 0 {
                hello["folio"] = json!(c.folio);
            }
            if tasks.is_some() {
                bot::hello(&mut hello);
            }
            if pushes {
                hello[crate::webpush::PUSHES] = json!(1);
            }
            if c.kind == Kind::Phone && serve.display_offered() {
                hello["display"] = json!(true);
            }
            if c.kind == Kind::Phone && serve.hireling_offered() {
                hello["hireling"] = json!(true);
            }
            serve.hello(&mut hello);
            out.send(ch, hello);
            out.send(ch, list.clone());
            out.send(ch, projects.clone());
            if let Some(tasks) = &tasks {
                out.send(ch, tasks.clone());
            }
            if c.kind == Kind::Brother {
                if !roster.is_empty() {
                    c.roster_sent = Some(fingerprint(&Value::Array(roster.clone())));
                    for m in &roster {
                        out.send(ch, m.clone());
                    }
                }
                out.send(ch, state_message(state));
                if let Some(u) = &usage {
                    c.usage_sent = Some(fingerprint(u));
                    out.send(ch, u.clone());
                }
                for (project, have) in &lore {
                    out.send(ch, lore_message(project, have));
                }
            }
        }
        self.sent = Some(fingerprint(&list));
        self.projects_sent = Some(fingerprint(&projects));
        // Only what the others have heard too counts as sent: a change
        // since the last look still goes to them at the next.
        if let Some(tasks) = tasks.filter(|_| self.tasks_sent.is_none()) {
            self.tasks_sent = Some(fingerprint(&tasks));
        }
        if brothers && self.pushes_told.is_none() {
            self.pushes_told = Some(pushes);
        }
        // A brother just heard the state, so the heartbeat counts from
        // now; a change the others have not heard still goes to them.
        if brothers && self.told.is_none_or(|(was, _)| was == state) {
            self.told = Some((state, Instant::now()));
        }
    }

    /// Sends what raw streams have not had yet: the size first whenever it
    /// changed, then a replay for a new stream and what came since for the
    /// rest. Before that, gives each streamed session's size to whoever
    /// typed in it last.
    fn streams(&mut self, serve: &mut impl Serve, out: &mut Out) {
        let ids: HashSet<String> = self
            .clients
            .values()
            .filter(|c| c.hello())
            .flat_map(|c| c.streams.keys().cloned())
            .collect();
        for id in self.held.iter().filter(|id| !ids.contains(*id)) {
            serve.hold_size(id, None);
        }
        self.held.retain(|id| ids.contains(id));
        let mut ids: Vec<String> = ids.into_iter().collect();
        ids.sort();
        for id in ids {
            let running = serve.running(&id);
            if let Running::Here(_) = running {
                let mut viewers = Vec::new();
                let mut wants = Vec::new();
                for c in self.clients.values().filter(|c| c.hello()) {
                    if let Some(st) = c.streams.get(&id) {
                        viewers.push(Viewer {
                            kind: c.kind,
                            active: st.active,
                        });
                        wants.push(st.want);
                    }
                }
                match size_owner(serve.typed_here(&id), &viewers).and_then(|i| wants[i]) {
                    Some(size) => {
                        serve.hold_size(&id, Some(size));
                        self.held.insert(id.clone());
                    }
                    None => {
                        serve.hold_size(&id, None);
                        self.held.remove(&id);
                    }
                }
            }
            for (&ch, c) in self.clients.iter_mut().filter(|(_, c)| c.hello()) {
                let Some(st) = c.streams.get_mut(&id) else {
                    continue;
                };
                stream(&*serve, &id, running, st, |m| out.send(ch, m));
            }
        }
    }

    /// Sends the session and project lists, the quest logs, the roster and
    /// state, new lore and the watched screens where they changed, and
    /// pushes when a session has started waiting.
    fn look(&mut self, serve: &mut impl Serve, out: &mut Out) {
        self.looked = Some(Instant::now());
        let greeted: Vec<u32> = self
            .clients
            .iter()
            .filter(|(_, c)| c.hello())
            .map(|(&ch, _)| ch)
            .collect();
        let list = serve.sessions();
        let projects = serve.projects();
        let waiting = serve.waiting();
        if self.clients.values().any(|c| c.quests) {
            if let Some(quests) = serve.quests() {
                let print = fingerprint(&quests);
                for (&ch, c) in self.clients.iter_mut() {
                    if c.quests && c.quests_sent != Some(print) {
                        c.quests_sent = Some(print);
                        out.send(ch, quests.clone());
                    }
                }
            }
        }
        let print = fingerprint(&list);
        if self.sent != Some(print) && !greeted.is_empty() {
            for &ch in &greeted {
                out.send(ch, list.clone());
            }
            self.sent = Some(print);
        }
        let print = fingerprint(&projects);
        if self.projects_sent != Some(print) && !greeted.is_empty() {
            for &ch in &greeted {
                out.send(ch, projects.clone());
            }
            // A project new since hello shares its lore now, not at the
            // next hello, which on a node's link may be days away. Those
            // told before are told again, which costs a send of nothing.
            if self.projects_sent.is_some() {
                self.lore_again(serve, out);
            }
            self.projects_sent = Some(print);
        }
        if let Some(tasks) = tasks_message(serve).filter(|_| !greeted.is_empty()) {
            let print = fingerprint(&tasks);
            if self.tasks_sent != Some(print) {
                for &ch in &greeted {
                    out.send(ch, tasks.clone());
                }
                self.tasks_sent = Some(print);
            }
        }
        let edge = self
            .waiting
            .as_ref()
            .and_then(|before| newly_waiting(before, &waiting));
        let count = waiting.len();
        self.waiting = Some(waiting);
        if let Some(id) = edge.filter(|_| self.pushed.is_none_or(|at| at.elapsed() >= PUSH_GAP)) {
            self.pushed = Some(Instant::now());
            serve.push(&id, count);
        }
        self.brothers(serve, out);
        self.phones_control(serve);
        for (&ch, c) in self.clients.iter_mut() {
            let Some(id) = c.watch.clone() else {
                continue;
            };
            let running = serve.running(&id);
            if !matches!(running, Running::Here(_)) {
                if c.screen != Some(0) {
                    c.screen = Some(0);
                    let text = if running == Running::Paused {
                        wire::PAUSED
                    } else {
                        "Open this session once on the PC, then watch it here."
                    };
                    out.send(ch, error(text));
                    // A page that draws blocks learns it runs again from
                    // the next `folio`, which must come at once and even
                    // if the Folio is as it was.
                    c.folio_sent.again();
                    c.folio_at = None;
                }
                continue;
            }
            if let Some(view) = (c.folio > 0).then(|| serve.folio(&id)).flatten() {
                // The screen's fingerprint is not used for blocks, but
                // the pause above is told only while it is not Some(0).
                c.screen = None;
                let due = c.folio_at.is_none_or(|at| at.elapsed() >= FOLIO_PACE);
                if c.folio_sent.fresh() || due {
                    let msgs = c.folio_sent.messages(&id, &view);
                    if !msgs.is_empty() {
                        c.folio_at = Some(Instant::now());
                    }
                    for m in msgs {
                        out.send(ch, m);
                    }
                }
                continue;
            }
            let Some(msg) = serve.screen(&id) else {
                continue;
            };
            let print = fingerprint(&msg);
            if c.screen != Some(print) {
                c.screen = Some(print);
                out.send(ch, msg);
            }
        }
    }

    /// Tells each brother what this machine holds of every shared lore,
    /// as hello does.
    fn lore_again(&mut self, serve: &mut impl Serve, out: &mut Out) {
        if !self.clients.values().any(Client::brother) {
            return;
        }
        let lore = serve.lore_projects();
        for (&ch, _) in self.clients.iter().filter(|(_, c)| c.brother()) {
            for (project, have) in &lore {
                out.send(ch, lore_message(project, have));
            }
        }
    }

    /// Asks again whether each phone may act. A brother's is asked when
    /// the roster changes, which a phone is never sent.
    fn phones_control(&mut self, serve: &mut impl Serve) {
        if self
            .control_looked
            .is_some_and(|at| at.elapsed() < CONTROL_EVERY)
        {
            return;
        }
        self.control_looked = Some(Instant::now());
        for c in self.clients.values_mut() {
            if c.hello() && !c.brother() {
                c.control = serve.control(&c.who, c.kind);
            }
        }
    }

    /// What only brothers hear: the roster when it changed, the state when
    /// it changed and as a heartbeat, and lore written since.
    fn brothers(&mut self, serve: &mut impl Serve, out: &mut Out) {
        if !self.clients.values().any(Client::brother) {
            return;
        }
        let roster = serve.roster();
        if !roster.is_empty() {
            let print = fingerprint(&Value::Array(roster.clone()));
            for (&ch, c) in self.clients.iter_mut().filter(|(_, c)| c.brother()) {
                if c.roster_sent != Some(print) {
                    c.roster_sent = Some(print);
                    // The roster holds who may control this machine, so a
                    // switch the human flipped bites on links already up
                    // rather than at their next hello.
                    c.control = serve.control(&c.who, c.kind);
                    for m in &roster {
                        out.send(ch, m.clone());
                    }
                }
            }
        }
        if let Some(usage) = serve.usage() {
            let print = fingerprint(&usage);
            for (&ch, c) in self.clients.iter_mut().filter(|(_, c)| c.brother()) {
                if c.usage_sent != Some(print) {
                    c.usage_sent = Some(print);
                    out.send(ch, usage.clone());
                }
            }
        }
        // A bot gets its key and its first subscription long after the
        // hello its brothers heard, and a link lasts days.
        let pushes = serve.pushes();
        if self.pushes_told != Some(pushes) {
            self.pushes_told = Some(pushes);
            for (&ch, _) in self.clients.iter().filter(|(_, c)| c.brother()) {
                out.send(ch, crate::webpush::pushes_message(pushes));
            }
        }
        let state = serve.state();
        if heartbeat_due(self.told, state, Instant::now()) {
            self.told = Some((state, Instant::now()));
            for (&ch, _) in self.clients.iter().filter(|(_, c)| c.brother()) {
                out.send(ch, state_message(state));
            }
        }
        if self.lore_looked.is_some_and(|at| at.elapsed() < LORE_EVERY) {
            return;
        }
        self.lore_looked = Some(Instant::now());
        for (&ch, c) in self.clients.iter_mut().filter(|(_, c)| c.brother()) {
            // The kin is asked here too: this timer once sent a teammate
            // everything once it had told a `lore`.
            let kin = serve.lore_kin(&c.who);
            for (project, theirs) in c.lore.values_mut() {
                if let Some(job) = export_lore(serve, kin, project, theirs) {
                    out.later.push((ch, job));
                }
            }
        }
    }
}

/// The export a brother of `kin` gets for a project it told its `lore` of.
fn export_lore(
    serve: &mut impl Serve,
    kin: Kin,
    project: &Value,
    theirs: &mut Value,
) -> Option<Job> {
    match kin {
        Kin::Own => serve.lore_export(project, theirs),
        Kin::Team => serve.lore_export_team(project, theirs),
    }
}

/// Sends one stream what it has not had: the size whenever it changed,
/// then a replay for a new stream or a new console, else what came since.
fn stream(
    serve: &impl Serve,
    id: &str,
    running: Running,
    st: &mut Stream,
    mut send: impl FnMut(Value),
) {
    let Running::Here(console) = running else {
        if !st.missing {
            st.missing = true;
            st.next = None;
            let text = if running == Running::Paused {
                "paused"
            } else {
                "That session is not running on the PC."
            };
            send(json!({"t": "error", "id": id, "text": text}));
        }
        return;
    };
    st.missing = false;
    if st.console != Some(console) {
        st.console = Some(console);
        st.next = None;
    }
    if let Some(size) = serve.size(id) {
        if st.told != Some(size) {
            st.told = Some(size);
            send(size_message(id, size.0, size.1));
        }
    }
    let since = st
        .next
        .and_then(|at| serve.output_since(id, at).map(|got| (at, got)));
    match since {
        Some((at, (bytes, end))) => {
            for m in out_messages(id, at, &bytes, false) {
                send(m);
            }
            st.next = Some(end);
        }
        None => {
            let (start, bytes) = serve.output_replay(id);
            for m in out_messages(id, start, &bytes, true) {
                send(m);
            }
            st.next = Some(start + bytes.len() as u64);
        }
    }
}

/// Why a machine answers no `tree` or `read`.
const NO_FILES: &str = "Files cannot be seen here.";

/// A `tree` or `read` refused, naming what was asked so the asker knows
/// which tile or view it was for.
pub fn afar_files_error(project: &str, path: &str, why: &str) -> Value {
    let what = if path.is_empty() { "tree" } else { "read" };
    json!({"t": "error", "for": what, "project": project, "path": path, "text": why})
}

/// What a phone says in its voice session with the Hireling. One with a
/// field missing reads as None and is dropped.
#[derive(Debug, Clone, PartialEq)]
pub enum Hireling {
    Open,
    Close,
    /// The microphone: base64url of s16le mono at 16 kHz, unpadded.
    Audio(String),
    /// A sentence typed rather than said.
    Say(String),
    /// `hush`, `stop`, `mic_on` or `mic_off`.
    Event(String),
    /// The answer to a yes or no question, by the question's id, which
    /// the Hireling may have made a number.
    Answer(String, bool),
}

impl Hireling {
    pub fn read(msg: &Value) -> Option<Hireling> {
        let text = |k: &str| msg[k].as_str().map(str::to_string);
        Some(match msg["t"].as_str()? {
            "hireling_open" => Hireling::Open,
            "hireling_close" => Hireling::Close,
            "hireling_audio" => Hireling::Audio(text("pcm")?),
            "hireling_say" => Hireling::Say(text("text")?),
            "hireling_event" => Hireling::Event(text("e")?),
            "hireling_answer" => {
                let id = match &msg["id"] {
                    Value::String(s) => s.clone(),
                    Value::Number(n) => n.to_string(),
                    _ => return None,
                };
                Hireling::Answer(id, msg["yes"].as_bool()?)
            }
            _ => return None,
        })
    }
}

/// Tells a phone its voice session with the Hireling is over.
pub fn hireling_closed(why: &str) -> Value {
    json!({"t": "hireling_closed", "why": why})
}

fn error_for(t: &str, text: &str) -> Value {
    json!({"t": "error", "text": text, "for": t})
}

fn error(text: &str) -> Value {
    json!({"t": "error", "text": text})
}

/// A Folio command refused, naming the session and the command.
fn folio_error(id: &str, t: &str, why: &str) -> Value {
    json!({"t": "error", "id": id, "for": t, "text": why})
}

/// The `state` message.
pub fn state_message(state: &str) -> Value {
    json!({"t": "state", "state": state})
}

/// The `lore` message: what this machine holds of a project's lore.
/// What a job's answer sends: nothing for null, each item of an array
/// (a long lore catch up goes as several `entries`), else itself.
pub fn answers(v: Value) -> Vec<Value> {
    match v {
        Value::Null => Vec::new(),
        Value::Array(list) => list,
        one => vec![one],
    }
}

pub fn lore_message(project: &Value, have: &Value) -> Value {
    json!({"t": "lore", "project": project, "have": have})
}

/// Carries out what a controller sent the bot and answers it: `tasked`,
/// or an `error` naming the message and the intent it was about. A hold
/// or a close that was taken has no answer of its own.
fn bot_answer(serve: &mut impl Serve, who: &str, heard: &bot::Heard) -> Option<Value> {
    let (intent, result) = match heard {
        bot::Heard::Task(ask) => (ask.intent.as_str(), serve.task(ask, who)),
        bot::Heard::TaskSay(ask) => (ask.intent.as_str(), serve.task_say(ask, who)),
        bot::Heard::TaskStop(ask) => (ask.intent.as_str(), serve.task_stop(ask, who)),
        bot::Heard::TaskClose(ask) => match serve.task_close(ask, who) {
            Ok(()) => return None,
            Err(why) => (ask.intent.as_str(), Err(why)),
        },
        bot::Heard::BotHold(ask) => match serve.bot_hold(ask.on, who) {
            Ok(()) => return None,
            Err(why) => ("", Err(why)),
        },
        // Answered by its job, see `Server::answer`.
        bot::Heard::BotProject(_) => return None,
        bot::Heard::BotSchedule(ask) => {
            return schedule_answer(heard, &ask.id, serve.bot_schedule(ask, who))
        }
        bot::Heard::BotScheduleRemove(ask) => {
            return schedule_answer(heard, &ask.id, serve.bot_schedule_remove(&ask.id, who))
        }
        bot::Heard::BotScheduleRun(ask) => {
            return schedule_answer(heard, &ask.id, serve.bot_schedule_run(&ask.id, who))
        }
        bot::Heard::BotSensor(ask) => {
            return schedule_answer(heard, &ask.id, serve.bot_sensor(&ask.id, ask.on, who))
        }
        bot::Heard::BotSensorRemove(ask) => {
            return schedule_answer(heard, &ask.id, serve.bot_sensor_remove(&ask.id, who))
        }
        bot::Heard::BotSensorRun(ask) => {
            return schedule_answer(heard, &ask.id, serve.bot_sensor_run(&ask.id, who))
        }
    };
    Some(match result {
        Ok(tasked) => bot::Told::Tasked(tasked).message(),
        Err(why) => bot::refused_message(heard.word(), intent, &why),
    })
}

/// A schedule's or a sensor's message taken has no answer of its own,
/// the `tasks` that follows shows it; one refused is an `error` naming
/// the schedule or the sensor.
fn schedule_answer(heard: &bot::Heard, id: &str, result: Result<(), String>) -> Option<Value> {
    result
        .err()
        .map(|why| bot_clock::refused(heard.word(), id, &why))
}

/// The `tasks` message of a bot, with its schedules and sensors where it
/// keeps them.
fn tasks_message(serve: &impl Serve) -> Option<Value> {
    let mut msg = bot::Told::Tasks(serve.tasks()?).message();
    if let Some(list) = serve.schedules() {
        msg["schedules"] = serde_json::to_value(list).unwrap_or(Value::Null);
    }
    if let Some(list) = serve.sensors() {
        msg["sensors"] = Value::Array(list);
    }
    Some(msg)
}

/// Whether the state goes to the brothers now: when it changed, and
/// otherwise every [`HEARTBEAT_SECS`], so silence means a brother is gone.
pub fn heartbeat_due(told: Option<(&str, Instant)>, state: &str, now: Instant) -> bool {
    match told {
        Some((was, at)) => {
            was != state || now.duration_since(at) >= Duration::from_secs(HEARTBEAT_SECS)
        }
        None => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::portal::b64url;

    /// A machine with one running session, `s1`, one paused, `p1`.
    #[derive(Default)]
    struct Fake {
        typed: Vec<(String, String)>,
        held: HashMap<String, Option<(u16, u16)>>,
        output: Vec<u8>,
        started: Vec<String>,
        resumed: Vec<String>,
        stage: Option<u64>,
        answers: Vec<(String, Value)>,
        state: &'static str,
        imported: Vec<(String, String)>,
        pushed: Vec<String>,
        waiting: HashSet<String>,
        handed: Vec<(String, String)>,
        handing: Vec<(String, Value)>,
        kept: Vec<(String, Value)>,
        /// The human switched control off for every brother.
        locked: bool,
        /// Its projects' paths.
        projects: Vec<&'static str>,
        /// The session limit used, in percent, when one was heard.
        used: Option<u32>,
        /// It shows its screen, and what the stream was told, in order.
        display: bool,
        displayed: Vec<String>,
        /// It offers the Hireling by voice, and what the Hireling heard.
        hireling: bool,
        hired: Vec<String>,
        /// `s1` is a Folio with these replies.
        replies: Option<Vec<String>>,
        acted: Vec<(String, Act)>,
        /// `s1` is paused too.
        s1_paused: bool,
        /// The ledger of a machine that takes tasks, None on one that
        /// does not.
        bot: Option<bot::Ledger>,
        /// The schedules of a bot that keeps them.
        clock: Option<bot_clock::Schedules>,
        /// The sensors of a bot that runs them, and the runs asked for.
        sensors: Option<crate::bot_sensor::Sensors>,
        sensed: Vec<String>,
        /// The intents whose sessions were launched.
        launched: Vec<String>,
        /// It pushes for itself.
        pushes: bool,
        /// The `push_key`s it was given, by whom.
        keys: Vec<(String, Value)>,
    }

    impl Fake {
        /// A machine that takes tasks, with a home.
        fn bot() -> Fake {
            Fake {
                bot: Some(bot::Ledger {
                    home: "/home/bot".into(),
                    ..bot::Ledger::default()
                }),
                ..Fake::default()
            }
        }

        /// A bot that keeps schedules too.
        fn clocked() -> Fake {
            Fake {
                clock: Some(bot_clock::Schedules::default()),
                ..Fake::bot()
            }
        }

        /// Keeps the ledger a call of the bot's answered with, and counts
        /// its launches.
        fn kept<T>(
            &mut self,
            (ledger, answer, effects): (bot::Ledger, Result<T, bot::Refused>, Vec<bot::Effect>),
        ) -> Result<T, String> {
            self.bot = Some(ledger);
            for e in effects {
                if let bot::Effect::Launch { intent, .. } = e {
                    self.launched.push(intent);
                }
            }
            answer.map_err(bot::Refused::why)
        }
    }

    impl Serve for Fake {
        fn name(&self) -> String {
            "Desk".into()
        }
        fn display_offered(&self) -> bool {
            self.display
        }
        fn display_watch(&mut self, ch: u32, max: (u32, u32)) {
            self.displayed
                .push(format!("watch {ch} {}x{}", max.0, max.1));
        }
        fn display_key(&mut self) {
            self.displayed.push("key".into());
        }
        fn display_stop(&mut self) {
            self.displayed.push("stop".into());
        }
        fn hireling_offered(&self) -> bool {
            self.hireling
        }
        fn hireling_open(&mut self, ch: u32) {
            self.hired.push(format!("open {ch}"));
        }
        fn hireling_close(&mut self, ch: u32) {
            self.hired.push(format!("close {ch}"));
        }
        fn hireling(&mut self, ch: u32, heard: &Hireling) {
            self.hired.push(format!("{ch} {heard:?}"));
        }
        fn sessions(&self) -> Value {
            json!({"t": "sessions", "list": [{"id": "s1"}]})
        }
        fn projects(&self) -> Value {
            let list: Vec<Value> = self
                .projects
                .iter()
                .map(|p| json!({"path": p, "name": p}))
                .collect();
            json!({"t": "projects", "list": list})
        }
        fn folders(&self) -> Value {
            json!({"t": "folders", "roots": []})
        }
        fn waiting(&self) -> HashSet<String> {
            self.waiting.clone()
        }
        fn start(&mut self, project: &str) -> Result<String, String> {
            self.started.push(project.into());
            Ok("new1".into())
        }
        fn resume(&mut self, id: &str) -> Result<(), String> {
            self.resumed.push(id.into());
            Ok(())
        }
        fn create(&mut self, _root: &str, _name: &str) -> Result<(String, String), String> {
            Err("no".into())
        }
        fn running(&self, id: &str) -> Running {
            match id {
                "s1" if !self.s1_paused => Running::Here(1),
                "s1" | "p1" => Running::Paused,
                _ => Running::Elsewhere,
            }
        }
        fn input(&mut self, id: &str, data: &str) {
            self.typed.push((id.into(), data.into()));
        }
        fn screen(&self, id: &str) -> Option<Value> {
            Some(json!({"t": "screen", "id": id}))
        }
        fn size(&self, _id: &str) -> Option<(u16, u16)> {
            Some((80, 24))
        }
        fn output_since(&self, _id: &str, at: u64) -> Option<(Vec<u8>, u64)> {
            let at = at as usize;
            (at <= self.output.len())
                .then(|| (self.output[at..].to_vec(), self.output.len() as u64))
        }
        fn output_replay(&self, _id: &str) -> (u64, Vec<u8>) {
            (0, self.output.clone())
        }
        fn typed_here(&self, _id: &str) -> Option<u64> {
            self.stage
        }
        fn hold_size(&mut self, id: &str, size: Option<(u16, u16)>) {
            self.held.insert(id.into(), size);
        }
        fn folio(&self, id: &str) -> Option<Arc<wire::View>> {
            let replies = self.replies.as_ref().filter(|_| id == "s1")?;
            let mut f = crate::folio::Folio::new();
            for r in replies {
                f.blocks.push(crate::folio::Block::Reply(r.clone()));
            }
            Some(Arc::new(wire::view(&f)))
        }
        fn folio_act(&mut self, id: &str, act: &Act) -> Result<(), String> {
            self.acted.push((id.into(), act.clone()));
            Ok(())
        }
        fn control(&self, who: &str, _kind: Kind) -> bool {
            who != "viewer" && !self.locked
        }
        fn state(&self) -> &'static str {
            if self.state.is_empty() {
                "awake"
            } else {
                self.state
            }
        }
        fn roster(&self) -> Vec<Value> {
            vec![json!({"t": "roster", "n": 1, "locked": self.locked})]
        }
        fn usage(&self) -> Option<Value> {
            self.used.map(|u| json!({"t": "usage", "used": u}))
        }
        fn lore_projects(&mut self) -> Vec<(Value, Value)> {
            vec![(json!("repo"), json!({"me": 3}))]
        }
        fn lore_export(&mut self, project: &Value, theirs: &mut Value) -> Option<Job> {
            let had = theirs["me"].as_u64().unwrap_or(0);
            let project = project.clone();
            (had < 3).then(|| {
                *theirs = json!({"me": 3});
                let job: Job = Box::new(
                    move || json!({"t": "entries", "project": project, "b64": "", "from": had}),
                );
                job
            })
        }
        fn lore_import(&mut self, project: &Value, b64: &str) {
            self.imported.push((project.to_string(), b64.into()));
        }
        fn push(&mut self, id: &str, _waiting: usize) {
            self.pushed.push(id.into());
        }
        fn push_key(&mut self, who: &str, msg: &Value) {
            self.keys.push((who.into(), msg.clone()));
        }
        fn pushes(&self) -> bool {
            self.pushes
        }
        fn handoff(&mut self, id: &str, to: &str) -> Result<(), String> {
            if id != "s1" {
                return Err("not here".into());
            }
            self.handed.push((id.into(), to.into()));
            Ok(())
        }
        fn handing(&mut self, who: &str, msg: &Value) -> Option<Job> {
            self.handing.push((who.into(), msg.clone()));
            let id = msg["id"].clone();
            (msg["t"] == "bundle")
                .then(|| -> Job { Box::new(move || json!({"t": "took", "id": id, "number": 2})) })
        }
        fn handing_answer(&mut self, who: &str, msg: &Value) {
            self.answers.push((who.into(), msg.clone()));
        }
        fn lore_kin(&self, who: &str) -> Kin {
            if who == "Mate" {
                Kin::Team
            } else {
                Kin::Own
            }
        }
        fn tree(&self, project: &str) -> Job {
            let project = project.to_string();
            Box::new(move || crate::afar_files::tree_message(&project, &["a.rs".to_string()], &[]))
        }
        fn read(&self, project: &str, path: &str) -> Job {
            let (project, path) = (project.to_string(), path.to_string());
            Box::new(move || {
                crate::afar_files::file_message(
                    &project,
                    &path,
                    b"text
"
                    .to_vec(),
                )
            })
        }
        fn tasks(&self) -> Option<bot::Tasks> {
            self.bot.as_ref().map(bot::Ledger::tasks)
        }
        fn task(&mut self, ask: &bot::Ask, by: &str) -> Result<bot::Tasked, String> {
            let ledger = self.bot.clone().ok_or(NOT_A_BOT)?;
            self.kept(bot::take(ledger, ask, by, &[], 7))
        }
        fn task_say(&mut self, ask: &bot::SayAsk, by: &str) -> Result<bot::Tasked, String> {
            let ledger = self.bot.clone().ok_or(NOT_A_BOT)?;
            self.kept(bot::say(ledger, ask, by, 7))
        }
        fn task_stop(&mut self, ask: &bot::StopAsk, by: &str) -> Result<bot::Tasked, String> {
            let ledger = self.bot.clone().ok_or(NOT_A_BOT)?;
            self.kept(bot::halt(ledger, ask, by, 7))
        }
        fn task_close(&mut self, ask: &bot::CloseAsk, by: &str) -> Result<(), String> {
            let ledger = self.bot.clone().ok_or(NOT_A_BOT)?;
            self.kept(bot::close(ledger, ask, by, 7)).map(|_| ())
        }
        fn bot_hold(&mut self, on: bool, by: &str) -> Result<(), String> {
            let ledger = self.bot.clone().ok_or(NOT_A_BOT)?;
            let event = bot::Event::Hold {
                on,
                by: by.to_string(),
            };
            self.bot = Some(bot::step(ledger, &event, 7).0);
            Ok(())
        }
        fn bot_project(&mut self, ask: &bot::ProjectAsk, _by: &str) -> Result<Job, String> {
            self.bot.as_ref().ok_or(NOT_A_BOT)?;
            bot::registering(&[], &ask.name, &ask.url)?;
            let projected = bot::Projected {
                name: ask.name.clone(),
                url: ask.url.clone(),
                project: format!("/work/{}", ask.name),
                ok: true,
            };
            Ok(Box::new(move || {
                bot::Told::BotProjected(projected).message()
            }))
        }
        fn schedules(&self) -> Option<Vec<bot_clock::Schedule>> {
            self.clock.as_ref().map(|c| c.list.clone())
        }
        fn bot_schedule(&mut self, ask: &bot_clock::ScheduleAsk, by: &str) -> Result<(), String> {
            let clock = self.clock.clone().ok_or(NOT_A_BOT)?;
            let tz = ask.tz.clone().unwrap_or_else(|| bot_clock::UTC.into());
            let zone = bot_clock::Zone::utc();
            self.clock = Some(bot_clock::put(clock, ask, &tz, &zone, by, 7)?.0);
            Ok(())
        }
        fn bot_schedule_remove(&mut self, id: &str, _by: &str) -> Result<(), String> {
            let clock = self.clock.clone().ok_or(NOT_A_BOT)?;
            self.clock = Some(bot_clock::remove(clock, id)?);
            Ok(())
        }
        fn bot_schedule_run(&mut self, id: &str, _by: &str) -> Result<(), String> {
            let (clock, ledger) = (
                self.clock.clone().ok_or(NOT_A_BOT)?,
                self.bot.clone().ok_or(NOT_A_BOT)?,
            );
            let intent = bot_clock::run_now(&clock, &ledger, id, 7)?;
            let s = clock.get(id).cloned().ok_or(NOT_A_BOT)?;
            self.kept(bot::take_scheduled(
                ledger,
                &s.ask(&intent),
                &s.runs_by(),
                &[],
                7,
            ))?;
            self.clock = Some(bot_clock::ran(
                clock,
                id,
                &intent,
                &bot_clock::Zone::utc(),
                7,
                false,
            ));
            Ok(())
        }
        fn sensors(&self) -> Option<Vec<Value>> {
            self.sensors.as_ref().map(crate::bot_sensor::Sensors::shown)
        }
        fn bot_sensor(&mut self, id: &str, on: bool, _by: &str) -> Result<(), String> {
            let s = self.sensors.clone().ok_or(NOT_A_BOT)?;
            self.sensors = Some(crate::bot_sensor::set_on(s, id, on)?);
            Ok(())
        }
        fn bot_sensor_remove(&mut self, id: &str, _by: &str) -> Result<(), String> {
            let s = self.sensors.clone().ok_or(NOT_A_BOT)?;
            self.sensors = Some(crate::bot_sensor::remove(s, id)?);
            Ok(())
        }
        fn bot_sensor_run(&mut self, id: &str, _by: &str) -> Result<(), String> {
            let s = self.sensors.as_ref().ok_or(NOT_A_BOT)?;
            crate::bot_sensor::run_now(s, id, &HashSet::new())?;
            self.sensed.push(id.to_string());
            Ok(())
        }
        fn keeping(&mut self, who: &str, msg: &Value) -> Option<Job> {
            self.kept.push((who.into(), msg.clone()));
            let id = msg["id"].clone();
            (msg["t"] == "keep").then(|| -> Job {
                Box::new(move || json!({"t": "kept", "id": id, "snapshot": 1, "ok": true}))
            })
        }
    }

    /// A server with one client on channel 1 that said hello, and what
    /// it was told.
    fn greeted(serve: &mut Fake, who: &str, hello: Value) -> (Server, Vec<Value>) {
        let mut server = Server::default();
        server.open(1);
        server.heard(1, who, &hello, 0, || "S".into());
        let out = server.answer(serve, 0);
        let msgs = out.msgs.into_iter().map(|(_, m)| m).collect();
        (server, msgs)
    }

    /// Sends one message as the client on channel 1, the `n`th, and
    /// answers it.
    fn say(server: &mut Server, serve: &mut Fake, n: u64, mut msg: Value, at: u64) -> Vec<Value> {
        msg["s"] = json!("S");
        msg["n"] = json!(n);
        let mut now = server.heard(1, "phone", &msg, at, || unreachable!());
        now.extend(sent(server.answer(serve, 0)));
        now
    }

    /// What goes out, the jobs' answers too, as a transport sends it.
    fn sent(out: Out) -> Vec<Value> {
        let mut msgs: Vec<Value> = out.msgs.into_iter().map(|(_, m)| m).collect();
        msgs.extend(out.later.into_iter().flat_map(|(_, job)| answers(job())));
        msgs
    }

    #[test]
    fn a_jobs_answer_sends_nothing_each_item_or_itself() {
        assert!(answers(Value::Null).is_empty());
        let two = json!([{"t": "entries"}, {"t": "entries"}]);
        assert_eq!(answers(two).len(), 2);
        assert_eq!(answers(json!({"t": "bases"})), [json!({"t": "bases"})]);
    }

    #[test]
    fn the_screen_is_offered_only_when_switched_on() {
        let mut serve = Fake::default();
        let (mut server, msgs) = greeted(&mut serve, "phone", json!({"t": "hello", "v": 3}));
        assert!(msgs[0].get("display").is_none());
        let said = say(
            &mut server,
            &mut serve,
            1,
            json!({"t": "display_watch", "w": 800, "h": 600}),
            0,
        );
        assert_eq!(of(&said, "display")[0]["state"], "off");
        assert!(serve.displayed.is_empty());
        serve.display = true;
        let (_, msgs) = greeted(&mut serve, "phone", json!({"t": "hello", "v": 3}));
        assert_eq!(msgs[0]["display"], true);
        let (_, msgs) = greeted(
            &mut serve,
            "b",
            json!({"t": "hello", "v": 3, "kind": "brother"}),
        );
        assert!(msgs[0].get("display").is_none());
    }

    #[test]
    fn a_watched_screen_stops_when_the_phone_unwatches_leaves_or_says_hello() {
        let mut serve = Fake {
            display: true,
            ..Fake::default()
        };
        let (mut server, _) = greeted(&mut serve, "phone", json!({"t": "hello", "v": 3}));
        let said = say(
            &mut server,
            &mut serve,
            1,
            json!({"t": "display_watch", "w": 800, "h": 600}),
            0,
        );
        assert!(of(&said, "display").is_empty());
        say(&mut server, &mut serve, 2, json!({"t": "display_key"}), 0);
        say(
            &mut server,
            &mut serve,
            3,
            json!({"t": "display_unwatch"}),
            0,
        );
        assert_eq!(serve.displayed, ["watch 1 800x600", "key", "stop"]);
        // A key with nothing watched asks nothing.
        say(&mut server, &mut serve, 4, json!({"t": "display_key"}), 0);
        assert_eq!(serve.displayed.len(), 3);

        say(
            &mut server,
            &mut serve,
            5,
            json!({"t": "display_watch", "w": 400, "h": 300}),
            0,
        );
        server.close(1);
        server.answer(&mut serve, 0);
        assert_eq!(serve.displayed[3..], ["watch 1 400x300", "stop"]);

        let (mut server, _) = greeted(&mut serve, "phone", json!({"t": "hello", "v": 3}));
        say(
            &mut server,
            &mut serve,
            1,
            json!({"t": "display_watch", "w": 400, "h": 300}),
            0,
        );
        server.heard(1, "phone", &json!({"t": "hello", "v": 3}), 0, || "S".into());
        server.answer(&mut serve, 0);
        assert_eq!(serve.displayed.last().unwrap(), "stop");
    }

    #[test]
    fn the_switch_going_off_stops_the_stream_and_says_so() {
        let mut serve = Fake {
            display: true,
            ..Fake::default()
        };
        let (mut server, _) = greeted(&mut serve, "phone", json!({"t": "hello", "v": 3}));
        say(
            &mut server,
            &mut serve,
            1,
            json!({"t": "display_watch", "w": 800, "h": 600}),
            0,
        );
        serve.display = false;
        let told = sent(server.tick(&mut serve));
        assert_eq!(of(&told, "display")[0]["why"], "switched off");
        assert_eq!(serve.displayed.last().unwrap(), "stop");
        // Told once, stopped once.
        assert!(of(&sent(server.tick(&mut serve)), "display").is_empty());
        assert_eq!(serve.displayed, ["watch 1 800x600", "stop"]);
    }

    #[test]
    fn the_newest_phone_to_watch_takes_the_stream() {
        let mut serve = Fake {
            display: true,
            ..Fake::default()
        };
        let mut server = Server::default();
        for ch in [1, 2] {
            server.open(ch);
            server.heard(ch, "phone", &json!({"t": "hello", "v": 3}), 0, || {
                "S".into()
            });
        }
        server.answer(&mut serve, 0);
        let watch = |n| json!({"t": "display_watch", "w": 800, "h": 600, "s": "S", "n": n});
        server.heard(1, "phone", &watch(1), 0, || unreachable!());
        server.answer(&mut serve, 0);
        server.heard(2, "phone", &watch(1), 0, || unreachable!());
        let out = server.answer(&mut serve, 0);
        let told: Vec<_> = out
            .msgs
            .iter()
            .filter(|(_, m)| m["t"] == "display")
            .collect();
        assert_eq!(told.len(), 1);
        assert_eq!(told[0].0, 1);
        assert_eq!(told[0].1["why"], "watched from another phone");
        assert_eq!(serve.displayed, ["watch 1 800x600", "watch 2 800x600"]);
        // The first phone going now stops nothing.
        server.close(1);
        server.answer(&mut serve, 0);
        assert_eq!(serve.displayed.len(), 2);
    }

    #[test]
    fn the_newest_phone_to_open_the_hireling_takes_it_and_a_hello_ends_it() {
        let mut serve = Fake {
            hireling: true,
            ..Fake::default()
        };
        let mut server = Server::default();
        for ch in [1, 2] {
            server.open(ch);
            server.heard(ch, "phone", &json!({"t": "hello", "v": 3}), 0, || {
                "S".into()
            });
        }
        let out = server.answer(&mut serve, 0);
        assert!(out
            .msgs
            .iter()
            .all(|(_, m)| m["t"] != "hello" || m["hireling"] == true));
        let m = |n: u64, v: Value| {
            let mut v = v;
            v["s"] = json!("S");
            v["n"] = json!(n);
            v
        };
        // Audio before any open is dropped without a word.
        server.heard(
            1,
            "phone",
            &m(1, json!({"t": "hireling_audio", "seq": 0, "pcm": "AAA"})),
            0,
            || unreachable!(),
        );
        server.heard(
            1,
            "phone",
            &m(2, json!({"t": "hireling_open"})),
            0,
            || unreachable!(),
        );
        server.heard(
            1,
            "phone",
            &m(3, json!({"t": "hireling_audio", "seq": 1, "pcm": "AAA"})),
            0,
            || unreachable!(),
        );
        server.heard(
            1,
            "phone",
            &m(4, json!({"t": "hireling_answer", "id": 7, "yes": true})),
            0,
            || unreachable!(),
        );
        assert!(server.answer(&mut serve, 0).msgs.is_empty());
        server.heard(
            2,
            "phone",
            &m(1, json!({"t": "hireling_open"})),
            0,
            || unreachable!(),
        );
        let out = server.answer(&mut serve, 0);
        assert_eq!(out.msgs.len(), 1);
        assert_eq!(out.msgs[0].0, 1);
        assert_eq!(out.msgs[0].1["why"], "opened on another phone");
        // The phone that lost it is told it is not open.
        server.heard(
            1,
            "phone",
            &m(5, json!({"t": "hireling_say", "text": "hi"})),
            0,
            || unreachable!(),
        );
        assert_eq!(
            server.answer(&mut serve, 0).msgs[0].1["t"],
            "hireling_closed"
        );
        server.heard(2, "phone", &json!({"t": "hello", "v": 3}), 0, || "T".into());
        server.answer(&mut serve, 0);
        assert_eq!(
            serve.hired,
            [
                "open 1",
                "1 Audio(\"AAA\")",
                "1 Answer(\"7\", true)",
                "close 1",
                "open 2",
                "close 2",
            ]
        );
    }

    fn of<'a>(msgs: &'a [Value], t: &str) -> Vec<&'a Value> {
        msgs.iter().filter(|m| m["t"] == t).collect()
    }

    #[test]
    fn a_hello_is_answered_with_the_name_the_lists_and_control() {
        let mut serve = Fake::default();
        let (server, msgs) = greeted(&mut serve, "phone", json!({"t": "hello", "v": 2}));
        assert_eq!(msgs[0]["t"], "hello");
        assert_eq!(msgs[0]["v"], 2);
        assert_eq!(msgs[0]["pc"], "Desk");
        assert_eq!(msgs[0]["brother"], "Desk");
        assert_eq!(msgs[0]["control"], true);
        assert_eq!(msgs[0]["s"], "S");
        assert_eq!(msgs[1]["t"], "sessions");
        assert_eq!(msgs[2]["t"], "projects");
        // A phone hears nothing of brothers.
        assert!(of(&msgs, "roster").is_empty() && of(&msgs, "state").is_empty());
        assert_eq!(server.greeted(), 1);
    }

    #[test]
    fn a_message_without_this_connections_s_is_dropped() {
        let mut serve = Fake::default();
        let (mut server, _) = greeted(&mut serve, "phone", json!({"t": "hello"}));
        let stale = json!({"t": "input", "id": "s1", "data": "x", "s": "old", "n": 9});
        assert!(server
            .heard(1, "phone", &stale, 0, || unreachable!())
            .is_empty());
        say(
            &mut server,
            &mut serve,
            1,
            json!({"t": "input", "id": "s1", "data": "a"}),
            0,
        );
        // A replayed count is old news.
        say(
            &mut server,
            &mut serve,
            1,
            json!({"t": "input", "id": "s1", "data": "b"}),
            0,
        );
        assert_eq!(serve.typed, vec![("s1".to_string(), "a".to_string())]);
    }

    #[test]
    fn a_view_only_link_is_refused_what_acts_and_still_watches() {
        let mut serve = Fake::default();
        let (mut server, msgs) = greeted(&mut serve, "viewer", json!({"t": "hello"}));
        assert_eq!(msgs[0]["control"], false);
        let mut msg = json!({"t": "start", "project": "C:/p", "s": "S", "n": 1});
        let now = server.heard(1, "viewer", &msg, 0, || unreachable!());
        assert_eq!(
            now,
            vec![json!({"t": "error", "text": "view only", "for": "start"})]
        );
        msg = json!({"t": "watch", "id": "s1", "s": "S", "n": 2});
        assert!(server
            .heard(1, "viewer", &msg, 0, || unreachable!())
            .is_empty());
        let out = server.answer(&mut serve, 0);
        assert!(serve.started.is_empty());
        assert!(out.msgs.iter().any(|(_, m)| m["t"] == "screen"));
    }

    #[test]
    fn typing_reaches_a_running_session_and_errs_for_one_that_is_not() {
        let mut serve = Fake::default();
        let (mut server, _) = greeted(&mut serve, "phone", json!({"t": "hello"}));
        let msgs = say(
            &mut server,
            &mut serve,
            1,
            json!({"t": "input", "id": "x", "data": "a"}),
            0,
        );
        assert_eq!(
            of(&msgs, "error")[0]["text"],
            "That session is not running on the PC."
        );
        // Empty is a click: it types nothing.
        say(
            &mut server,
            &mut serve,
            2,
            json!({"t": "input", "id": "s1", "data": ""}),
            0,
        );
        assert!(serve.typed.is_empty());
    }

    #[test]
    fn start_and_resume_answer_and_only_a_paused_session_resumes() {
        let mut serve = Fake::default();
        let (mut server, _) = greeted(&mut serve, "phone", json!({"t": "hello"}));
        let msgs = say(
            &mut server,
            &mut serve,
            1,
            json!({"t": "start", "project": "C:/p"}),
            0,
        );
        assert_eq!(
            of(&msgs, "started")[0],
            &json!({"t": "started", "project": "C:/p", "id": "new1"})
        );
        say(
            &mut server,
            &mut serve,
            2,
            json!({"t": "resume", "id": "s1"}),
            0,
        );
        say(
            &mut server,
            &mut serve,
            3,
            json!({"t": "resume", "id": "p1"}),
            0,
        );
        let msgs = say(
            &mut server,
            &mut serve,
            4,
            json!({"t": "resume", "id": "x"}),
            0,
        );
        assert_eq!(serve.resumed, vec!["p1".to_string()]);
        assert_eq!(of(&msgs, "error").len(), 1);
    }

    #[test]
    fn an_attach_sends_the_size_then_a_replay_then_what_came_since() {
        let mut serve = Fake {
            output: b"hello".to_vec(),
            ..Fake::default()
        };
        let (mut server, _) = greeted(&mut serve, "phone", json!({"t": "hello", "v": 3}));
        let msgs = say(
            &mut server,
            &mut serve,
            1,
            json!({"t": "attach", "id": "s1"}),
            0,
        );
        assert!(server.streaming());
        assert_eq!(of(&msgs, "size")[0], &size_message("s1", 80, 24));
        let out = of(&msgs, "out");
        assert_eq!(out[0]["reset"], true);
        assert_eq!(out[0]["b64"], b64url(b"hello"));
        serve.output.extend(b" there");
        let msgs: Vec<Value> = server
            .tick(&mut serve)
            .msgs
            .into_iter()
            .map(|(_, m)| m)
            .collect();
        let out = of(&msgs, "out");
        assert_eq!(out.len(), 1);
        assert_eq!(out[0]["seq"], 5);
        assert!(out[0].get("reset").is_none());
        // The size is told once.
        assert!(of(&msgs, "size").is_empty());
        say(
            &mut server,
            &mut serve,
            2,
            json!({"t": "detach", "id": "s1"}),
            0,
        );
        assert!(!server.streaming());
    }

    #[test]
    fn a_stream_of_a_paused_session_says_so_once() {
        let mut serve = Fake::default();
        let (mut server, _) = greeted(&mut serve, "phone", json!({"t": "hello", "v": 3}));
        let msgs = say(
            &mut server,
            &mut serve,
            1,
            json!({"t": "attach", "id": "p1"}),
            0,
        );
        assert_eq!(of(&msgs, "error")[0]["text"], "paused");
        assert_eq!(of(&msgs, "error")[0]["id"], "p1");
        assert!(server.tick(&mut serve).msgs.is_empty());
    }

    #[test]
    fn a_brother_that_typed_last_holds_the_size_until_it_detaches() {
        let mut serve = Fake::default();
        let hello = json!({"t": "hello", "v": 3, "kind": "brother"});
        let (mut server, _) = greeted(&mut serve, "phone", hello);
        let attach = json!({"t": "attach", "id": "s1", "cols": 100, "rows": 30});
        say(&mut server, &mut serve, 1, attach, 0);
        // Nobody typed yet: the stage keeps it.
        assert_eq!(serve.held["s1"], None);
        say(
            &mut server,
            &mut serve,
            2,
            json!({"t": "input", "id": "s1", "data": ""}),
            10,
        );
        assert_eq!(serve.held["s1"], Some((100, 30)));
        serve.stage = Some(20);
        server.tick(&mut serve);
        assert_eq!(serve.held["s1"], None);
        say(
            &mut server,
            &mut serve,
            3,
            json!({"t": "resize", "id": "s1", "cols": 90, "rows": 20}),
            0,
        );
        say(
            &mut server,
            &mut serve,
            4,
            json!({"t": "input", "id": "s1", "data": ""}),
            30,
        );
        assert_eq!(serve.held["s1"], Some((90, 20)));
        say(
            &mut server,
            &mut serve,
            5,
            json!({"t": "detach", "id": "s1"}),
            0,
        );
        assert_eq!(serve.held["s1"], None);
    }

    #[test]
    fn a_phone_never_takes_the_size() {
        let mut serve = Fake::default();
        let (mut server, _) = greeted(&mut serve, "phone", json!({"t": "hello", "v": 3}));
        say(
            &mut server,
            &mut serve,
            1,
            json!({"t": "attach", "id": "s1", "cols": 40, "rows": 10}),
            0,
        );
        say(
            &mut server,
            &mut serve,
            2,
            json!({"t": "input", "id": "s1", "data": ""}),
            10,
        );
        assert_eq!(serve.held["s1"], None);
    }

    #[test]
    fn a_new_hello_stops_every_stream() {
        let mut serve = Fake::default();
        let (mut server, _) = greeted(&mut serve, "phone", json!({"t": "hello", "v": 3}));
        say(
            &mut server,
            &mut serve,
            1,
            json!({"t": "attach", "id": "s1"}),
            0,
        );
        server.heard(1, "phone", &json!({"t": "hello"}), 0, || "T".into());
        server.answer(&mut serve, 0);
        assert!(!server.streaming());
    }

    #[test]
    fn a_watched_screen_goes_when_it_changes_and_a_missing_one_errs_once() {
        let mut serve = Fake::default();
        let (mut server, _) = greeted(&mut serve, "phone", json!({"t": "hello"}));
        let msgs = say(
            &mut server,
            &mut serve,
            1,
            json!({"t": "watch", "id": "s1"}),
            0,
        );
        assert_eq!(of(&msgs, "screen").len(), 1);
        server.looked = None;
        assert!(server.tick(&mut serve).msgs.is_empty());
        let msgs = say(
            &mut server,
            &mut serve,
            2,
            json!({"t": "watch", "id": "x"}),
            0,
        );
        assert_eq!(
            of(&msgs, "error")[0]["text"],
            "Open this session once on the PC, then watch it here."
        );
        server.looked = None;
        assert!(server.tick(&mut serve).msgs.is_empty());
    }

    #[test]
    fn a_session_that_starts_waiting_pushes_once() {
        let mut serve = Fake::default();
        let (mut server, _) = greeted(&mut serve, "phone", json!({"t": "hello"}));
        serve.waiting.insert("s1".into());
        server.looked = None;
        server.tick(&mut serve);
        serve.waiting.insert("s2".into());
        server.looked = None;
        server.tick(&mut serve);
        // The second came within the gap.
        assert_eq!(serve.pushed, vec!["s1".to_string()]);
    }

    #[test]
    fn a_push_key_is_taken_from_a_controlling_brother_only() {
        let brother = json!({"t": "hello", "v": 3, "kind": "brother"});
        let key = crate::webpush::push_key_message("PUB", "D");
        let mut serve = Fake::default();
        let (mut server, _) = greeted(&mut serve, "b", brother.clone());
        say(&mut server, &mut serve, 1, key.clone(), 0);
        assert_eq!(serve.keys.len(), 1);
        assert_eq!(serve.keys[0].1, {
            let mut sent = key.clone();
            sent["s"] = json!("S");
            sent["n"] = json!(1);
            sent
        });
        // A phone never hands a key.
        let (mut server, _) = greeted(&mut serve, "phone", json!({"t": "hello", "v": 3}));
        say(&mut server, &mut serve, 1, key.clone(), 0);
        assert_eq!(serve.keys.len(), 1);
        // A brother that only watches is told so.
        let (mut server, _) = greeted(&mut serve, "viewer", brother);
        let back = say(&mut server, &mut serve, 1, key, 0);
        assert_eq!(back[0]["text"], VIEW_ONLY);
        assert_eq!(serve.keys.len(), 1);
    }

    #[test]
    fn a_machine_that_pushes_for_itself_says_so_at_hello_and_when_it_changes() {
        let brother = json!({"t": "hello", "v": 3, "kind": "brother"});
        let mut serve = Fake::default();
        let (mut server, msgs) = greeted(&mut serve, "b", brother.clone());
        assert!(msgs[0].get("pushes").is_none());
        let quiet = say(&mut server, &mut serve, 1, json!({"t": "unwatch"}), 0);
        assert!(of(&quiet, "pushes").is_empty());
        serve.pushes = true;
        let told = say(&mut server, &mut serve, 2, json!({"t": "unwatch"}), 0);
        assert_eq!(of(&told, "pushes"), [&json!({"t": "pushes", "on": true})]);
        let again = say(&mut server, &mut serve, 3, json!({"t": "unwatch"}), 0);
        assert!(of(&again, "pushes").is_empty());
        let (_, msgs) = greeted(&mut serve, "b", brother);
        assert_eq!(msgs[0]["pushes"], 1);
        assert!(of(&msgs, "pushes").is_empty());
        // A phone is not told.
        let (mut server, _) = greeted(&mut serve, "phone", json!({"t": "hello", "v": 3}));
        serve.pushes = false;
        let msgs = say(&mut server, &mut serve, 1, json!({"t": "unwatch"}), 0);
        assert!(of(&msgs, "pushes").is_empty());
    }

    #[test]
    fn a_brother_hears_the_roster_the_state_and_what_lore_is_held() {
        let mut serve = Fake::default();
        let hello = json!({"t": "hello", "v": 3, "kind": "brother"});
        let (mut server, msgs) = greeted(&mut serve, "b", hello);
        assert_eq!(of(&msgs, "roster")[0]["n"], 1);
        assert_eq!(of(&msgs, "state"), [&state_message("awake")]);
        assert_eq!(
            of(&msgs, "lore")[0],
            &lore_message(&json!("repo"), &json!({"me": 3}))
        );
        // The same roster does not go again; a new state does at once.
        serve.state = "sleeping";
        server.looked = None;
        let msgs: Vec<Value> = server
            .tick(&mut serve)
            .msgs
            .into_iter()
            .map(|(_, m)| m)
            .collect();
        assert!(of(&msgs, "roster").is_empty());
        assert_eq!(of(&msgs, "state")[0]["state"], "sleeping");
    }

    #[test]
    fn brothers_hear_the_usage_at_hello_and_when_it_changes_phones_never() {
        let mut serve = Fake {
            used: Some(10),
            ..Fake::default()
        };
        let hello = json!({"t": "hello", "v": 3, "kind": "brother"});
        let (mut server, msgs) = greeted(&mut serve, "b", hello);
        assert_eq!(of(&msgs, "usage")[0]["used"], 10);
        server.open(2);
        server.heard(2, "phone", &json!({"t": "hello", "v": 3}), 0, || "P".into());
        let to_phone = sent(server.answer(&mut serve, 0));
        assert!(of(&to_phone, "usage").is_empty());
        server.looked = None;
        assert!(of(&sent(server.tick(&mut serve)), "usage").is_empty());
        serve.used = Some(20);
        server.looked = None;
        let told = server.tick(&mut serve).msgs;
        let usage: Vec<u32> = told
            .iter()
            .filter(|(_, m)| m["t"] == "usage")
            .map(|(ch, _)| *ch)
            .collect();
        assert_eq!(usage, [1]);
    }

    #[test]
    fn a_project_new_since_hello_tells_its_lore_to_brothers_only() {
        let mut serve = Fake::default();
        let hello = json!({"t": "hello", "v": 3, "kind": "brother"});
        let (mut server, _) = greeted(&mut serve, "b", hello);
        server.open(2);
        server.heard(2, "phone", &json!({"t": "hello", "v": 3}), 0, || "P".into());
        let _ = server.answer(&mut serve, 0);
        fn tick(serve: &mut Fake, server: &mut Server) -> Vec<(u32, Value)> {
            server.looked = None;
            server.tick(serve).msgs
        }
        // Nothing changed, nothing is told again.
        let quiet = tick(&mut serve, &mut server);
        assert!(quiet.iter().all(|(_, m)| m["t"] != "lore"));
        serve.projects = vec!["/p"];
        let told = tick(&mut serve, &mut server);
        let lore: Vec<u32> = told
            .iter()
            .filter(|(_, m)| m["t"] == "lore")
            .map(|(ch, _)| *ch)
            .collect();
        assert_eq!(lore, [1]);
        assert!(told.iter().any(|(ch, m)| *ch == 2 && m["t"] == "projects"));
    }

    #[test]
    fn a_brothers_have_is_answered_with_what_it_lacks_once() {
        let mut serve = Fake::default();
        let hello = json!({"t": "hello", "v": 3, "kind": "brother"});
        let (mut server, _) = greeted(&mut serve, "b", hello);
        let lore = json!({"t": "lore", "project": "repo", "have": {"me": 1}});
        let msgs = say(&mut server, &mut serve, 1, lore, 0);
        assert_eq!(of(&msgs, "entries")[0]["from"], 1);
        server.looked = None;
        server.lore_looked = None;
        let msgs = sent(server.tick(&mut serve));
        assert!(of(&msgs, "entries").is_empty());
        let entries = json!({"t": "entries", "project": "repo", "b64": "eA"});
        say(&mut server, &mut serve, 2, entries, 0);
        assert_eq!(
            serve.imported,
            vec![("\"repo\"".to_string(), "eA".to_string())]
        );
    }

    #[test]
    fn a_teammates_machine_gets_and_gives_lore_only_the_team_way() {
        let mut serve = Fake::default();
        let hello = json!({"t": "hello", "v": 3, "kind": "brother"});
        let (mut server, _) = greeted(&mut serve, "Mate", hello);
        let as_mate = |server: &mut Server, serve: &mut Fake, n: u64, mut msg: Value| {
            msg["s"] = json!("S");
            msg["n"] = json!(n);
            server.heard(1, "Mate", &msg, 0, || unreachable!());
            sent(server.answer(serve, 0))
        };
        let lore = json!({"t": "lore", "project": "repo", "have": {"me": 1}});
        let msgs = as_mate(&mut server, &mut serve, 1, lore);
        assert!(of(&msgs, "entries").is_empty());
        let entries = json!({"t": "entries", "project": "repo", "b64": "eA"});
        as_mate(&mut server, &mut serve, 2, entries);
        assert!(serve.imported.is_empty());
        // Nor does the timer send it the whole lore later.
        server.lore_looked = None;
        let mut out = Out::default();
        server.look(&mut serve, &mut out);
        assert!(out.later.is_empty());
    }

    #[test]
    fn a_brother_even_view_only_reads_a_projects_files_and_a_phone_never() {
        let mut serve = Fake {
            locked: true,
            ..Fake::default()
        };
        let hello = json!({"t": "hello", "v": 3, "kind": "brother"});
        let (mut server, _) = greeted(&mut serve, "Desk", hello);
        let tree = say(
            &mut server,
            &mut serve,
            1,
            json!({"t": "tree", "project": "/p"}),
            0,
        );
        assert_eq!(of(&tree, "tree")[0]["files"], json!(["a.rs"]));
        let read = json!({"t": "read", "project": "/p", "path": "a.rs"});
        let file = say(&mut server, &mut serve, 2, read, 0);
        assert_eq!(
            of(&file, "file")[0]["text"],
            "text
"
        );

        let mut serve = Fake::default();
        let (mut server, _) = greeted(&mut serve, "phone", json!({"t": "hello", "v": 3}));
        let tree = say(
            &mut server,
            &mut serve,
            1,
            json!({"t": "tree", "project": "/p"}),
            0,
        );
        assert!(of(&tree, "tree").is_empty());
        let read = json!({"t": "read", "project": "/p", "path": "a.rs"});
        assert!(of(&say(&mut server, &mut serve, 2, read, 0), "file").is_empty());
    }

    #[test]
    fn answers_to_the_machines_own_handoffs_reach_it_from_a_brother_only() {
        let mut serve = Fake::default();
        let hello = json!({"t": "hello", "v": 3, "kind": "brother"});
        let (mut server, _) = greeted(&mut serve, "Desk", hello);
        let took = json!({"t": "took", "id": "s1", "number": 3});
        assert!(say(&mut server, &mut serve, 1, took, 0).is_empty());
        let no = json!({"t": "error", "for": "bundle", "id": "s1", "text": "no"});
        say(&mut server, &mut serve, 2, no, 0);
        let other = json!({"t": "error", "for": "start", "text": "x"});
        say(&mut server, &mut serve, 3, other, 0);
        assert_eq!(serve.answers.len(), 2);
        // `say` speaks as "phone", whatever the hello was.
        assert_eq!(serve.answers[0].0, "phone");
        assert_eq!(serve.answers[1].1["text"], "no");
        assert!(serve.handing.is_empty());

        let mut serve = Fake::default();
        let (mut server, _) = greeted(&mut serve, "phone", json!({"t": "hello", "v": 3}));
        let took = json!({"t": "took", "id": "s1", "number": 3});
        say(&mut server, &mut serve, 1, took, 0);
        assert!(serve.answers.is_empty());
    }

    #[test]
    fn a_handoff_is_asked_of_the_machine_and_only_a_brother_sends_bundles() {
        let mut serve = Fake::default();
        let hello = json!({"t": "hello", "v": 3, "kind": "brother"});
        let (mut server, _) = greeted(&mut serve, "Laptop", hello);
        let ask = json!({"t": "handoff", "id": "s1", "to": "Desk"});
        assert!(say(&mut server, &mut serve, 1, ask, 0).is_empty());
        assert_eq!(serve.handed, vec![("s1".to_string(), "Desk".to_string())]);
        let ask = json!({"t": "handoff", "id": "p1", "to": "Desk"});
        let msgs = say(&mut server, &mut serve, 2, ask, 0);
        assert_eq!(of(&msgs, "error")[0]["for"], "handoff");
        let bases = json!({"t": "bases", "id": "s1", "repo": {}});
        assert!(say(&mut server, &mut serve, 3, bases, 0).is_empty());
        let part = json!({"t": "bundle", "id": "s1", "part": 0, "of": 1, "b64": ""});
        let msgs = say(&mut server, &mut serve, 4, part, 0);
        assert_eq!(of(&msgs, "took")[0]["number"], 2);
        assert_eq!(serve.handing.len(), 2);

        let mut serve = Fake::default();
        let (mut server, _) = greeted(&mut serve, "phone", json!({"t": "hello", "v": 3}));
        let part = json!({"t": "bundle", "id": "s1", "part": 0, "of": 1, "b64": ""});
        assert!(say(&mut server, &mut serve, 1, part, 0).is_empty());
        assert!(serve.handing.is_empty());
    }

    #[test]
    fn only_a_brother_keeps_and_takes_over_and_never_a_view_only_one_takes_over() {
        let mut serve = Fake::default();
        let hello = json!({"t": "hello", "v": 3, "kind": "brother"});
        let (mut server, _) = greeted(&mut serve, "Laptop", hello);
        let part = json!({"t": "keep", "id": "s1", "part": 0, "of": 1, "b64": ""});
        let msgs = say(&mut server, &mut serve, 1, part, 0);
        assert_eq!(of(&msgs, "kept")[0]["ok"], true);
        let takeover = json!({"t": "takeover", "sessions": {}});
        assert!(say(&mut server, &mut serve, 2, takeover, 0).is_empty());
        assert_eq!(serve.kept.len(), 2);

        let mut serve = Fake::default();
        let (mut server, _) = greeted(&mut serve, "phone", json!({"t": "hello", "v": 3}));
        let part = json!({"t": "keep", "id": "s1", "part": 0, "of": 1, "b64": ""});
        assert!(say(&mut server, &mut serve, 1, part, 0).is_empty());
        assert!(serve.kept.is_empty());

        let mut serve = Fake::default();
        let hello = json!({"t": "hello", "v": 3, "kind": "brother"});
        let (mut server, _) = greeted(&mut serve, "viewer", hello);
        let takeover = json!({"t": "takeover", "sessions": {}});
        let msgs = say(&mut server, &mut serve, 1, takeover, 0);
        assert_eq!(of(&msgs, "error")[0]["text"], crate::brotherhood::VIEW_ONLY);
        assert!(serve.kept.is_empty());
    }

    /// A `bases` ask that carries a place makes a node clone and a PC ask
    /// its human: a view only brother may ask for commits, never that.
    #[test]
    fn a_view_only_brother_cannot_make_this_machine_place_a_project() {
        let place =
            json!({"t": "bases", "id": "s1", "repo": {}, "place": {"url": "https://x/y.git"}});
        let commits = json!({"t": "bases", "id": "s1", "repo": {}});
        let hello = json!({"t": "hello", "v": 3, "kind": "brother"});
        let mut serve = Fake::default();
        let (mut server, _) = greeted(&mut serve, "viewer", hello.clone());
        let msgs = say(&mut server, &mut serve, 1, place.clone(), 0);
        assert_eq!(of(&msgs, "error")[0]["text"], crate::brotherhood::VIEW_ONLY);
        assert_eq!(of(&msgs, "error")[0]["for"], "bases");
        assert!(serve.handing.is_empty());
        say(&mut server, &mut serve, 2, commits, 0);
        assert_eq!(serve.handing.len(), 1);

        let mut serve = Fake::default();
        let (mut server, _) = greeted(&mut serve, "Laptop", hello);
        say(&mut server, &mut serve, 1, place, 0);
        assert_eq!(serve.handing.len(), 1);
    }

    #[test]
    fn control_switched_off_bites_on_a_link_already_up() {
        let mut serve = Fake::default();
        let hello = json!({"t": "hello", "v": 3, "kind": "brother"});
        let (mut server, _) = greeted(&mut serve, "Laptop", hello);
        let input = json!({"t": "input", "id": "s1", "data": "a"});
        say(&mut server, &mut serve, 1, input.clone(), 0);
        assert_eq!(serve.typed.len(), 1);
        serve.locked = true;
        // The next round sends the changed roster and reads control again.
        server.answer(&mut serve, 0);
        let msgs = say(&mut server, &mut serve, 2, input, 0);
        assert_eq!(of(&msgs, "error")[0]["text"], crate::brotherhood::VIEW_ONLY);
        assert_eq!(serve.typed.len(), 1);
        for (n, t) in [(3, "stop"), (4, "rename"), (5, "keep")] {
            let msgs = say(&mut server, &mut serve, n, json!({"t": t, "id": "s1"}), 0);
            assert_eq!(of(&msgs, "error")[0]["for"], t);
        }
        let photo = json!({"t": "attach", "id": "s1", "data": "AAAA", "name": "a.png"});
        let msgs = say(&mut server, &mut serve, 6, photo, 0);
        assert_eq!(of(&msgs, "error")[0]["for"], "attach");
    }

    #[test]
    fn phones_typing_switched_off_bites_on_a_phone_already_connected() {
        let mut serve = Fake::default();
        let (mut server, _) = greeted(&mut serve, "phone", json!({"t": "hello", "v": 3}));
        let input = json!({"t": "input", "id": "s1", "data": "a"});
        say(&mut server, &mut serve, 1, input.clone(), 0);
        assert_eq!(serve.typed.len(), 1);
        serve.locked = true;
        server.control_looked = None;
        server.answer(&mut serve, 0);
        let msgs = say(&mut server, &mut serve, 2, input, 0);
        assert_eq!(of(&msgs, "error")[0]["for"], "input");
        assert_eq!(serve.typed.len(), 1);
    }

    #[test]
    fn a_phone_is_told_no_lore_and_its_lore_is_not_taken() {
        let mut serve = Fake::default();
        let (mut server, _) = greeted(&mut serve, "phone", json!({"t": "hello", "v": 3}));
        let entries = json!({"t": "entries", "project": "repo", "b64": "eA"});
        say(&mut server, &mut serve, 1, entries, 0);
        let lore = json!({"t": "lore", "project": "repo", "have": {}});
        let msgs = say(&mut server, &mut serve, 2, lore, 0);
        assert!(serve.imported.is_empty() && of(&msgs, "entries").is_empty());
    }

    #[test]
    fn the_state_beats_every_fifteen_seconds_and_at_once_on_a_change() {
        let at = Instant::now();
        let later = |s: u64| at + Duration::from_secs(s);
        assert!(heartbeat_due(None, "awake", at));
        assert!(!heartbeat_due(Some(("awake", at)), "awake", later(14)));
        assert!(heartbeat_due(Some(("awake", at)), "awake", later(15)));
        assert!(heartbeat_due(Some(("awake", at)), "leaving", later(1)));
    }

    #[test]
    fn only_a_phone_that_asks_is_answered_folio() {
        let mut serve = Fake::default();
        let (_, msgs) = greeted(&mut serve, "phone", json!({"t": "hello", "folio": 7}));
        assert_eq!(msgs[0]["folio"], wire::FORMAT);
        let (_, msgs) = greeted(&mut serve, "phone", json!({"t": "hello"}));
        assert!(msgs[0].get("folio").is_none());
        let hello = json!({"t": "hello", "kind": "brother", "folio": 1});
        let (_, msgs) = greeted(&mut serve, "Laptop", hello);
        assert!(msgs[0].get("folio").is_none());
    }

    #[test]
    fn a_watched_folio_streams_blocks_to_a_phone_that_draws_them() {
        let mut serve = Fake {
            replies: Some(vec!["hi".into()]),
            ..Fake::default()
        };
        let (mut server, _) = greeted(&mut serve, "phone", json!({"t": "hello", "folio": 1}));
        let msgs = say(
            &mut server,
            &mut serve,
            1,
            json!({"t": "watch", "id": "s1"}),
            0,
        );
        assert!(of(&msgs, "screen").is_empty());
        let folio = of(&msgs, "folio");
        assert_eq!(folio[0]["seq"], 1);
        assert_eq!(
            folio[0]["blocks"][0],
            json!({"i": 0, "type": "reply", "md": "hi"})
        );
        // Nothing changed, nothing sent; a sync starts over.
        server.looked = None;
        assert!(of(&sent(server.tick(&mut serve)), "folio").is_empty());
        let msgs = say(
            &mut server,
            &mut serve,
            2,
            json!({"t": "folio_sync", "id": "s1"}),
            0,
        );
        assert_eq!(of(&msgs, "folio")[0]["seq"], 1);
        // A page that never said folio is served the screen.
        let (mut server, _) = greeted(&mut serve, "phone", json!({"t": "hello"}));
        let msgs = say(
            &mut server,
            &mut serve,
            1,
            json!({"t": "watch", "id": "s1"}),
            0,
        );
        assert_eq!(of(&msgs, "screen").len(), 1);
        assert!(of(&msgs, "folio").is_empty());
    }

    #[test]
    fn folio_more_is_always_answered() {
        let mut serve = Fake {
            replies: Some(vec!["hi".into()]),
            ..Fake::default()
        };
        let (mut server, _) = greeted(&mut serve, "phone", json!({"t": "hello", "folio": 1}));
        let more = |id: &str| json!({"t": "folio_more", "id": id, "before": 0});
        let error = |msgs: &[Value]| of(msgs, "error")[0]["text"].clone();
        let msgs = say(&mut server, &mut serve, 1, more("s1"), 0);
        assert_eq!(error(&msgs), wire::NOT_WATCHED);
        say(
            &mut server,
            &mut serve,
            2,
            json!({"t": "watch", "id": "s1"}),
            0,
        );
        let msgs = say(&mut server, &mut serve, 3, more("s1"), 0);
        assert_eq!(
            of(&msgs, "folio_done")[0],
            &json!({"t": "folio_done", "id": "s1", "for": "folio_more"})
        );
        serve.s1_paused = true;
        let msgs = say(&mut server, &mut serve, 4, more("s1"), 0);
        assert_eq!(of(&msgs, "error")[0]["for"], "folio_more");
        assert!(of(&msgs, "error").iter().any(|e| e["text"] == wire::PAUSED));
        serve.s1_paused = false;
        serve.replies = None;
        let msgs = say(&mut server, &mut serve, 5, more("s1"), 0);
        assert_eq!(error(&msgs), wire::NO_FOLIO);
    }

    #[test]
    fn a_watched_folio_paused_again_says_so_again_and_comes_back_with_a_folio() {
        let mut serve = Fake {
            replies: Some(vec!["hi".into()]),
            ..Fake::default()
        };
        let (mut server, _) = greeted(&mut serve, "phone", json!({"t": "hello", "folio": 1}));
        say(
            &mut server,
            &mut serve,
            1,
            json!({"t": "watch", "id": "s1"}),
            0,
        );
        let mut look = |serve: &mut Fake| {
            server.looked = None;
            sent(server.tick(serve))
        };
        for _ in 0..2 {
            serve.s1_paused = true;
            let msgs = look(&mut serve);
            assert_eq!(of(&msgs, "error")[0]["text"], wire::PAUSED);
            assert!(of(&look(&mut serve), "error").is_empty());
            serve.s1_paused = false;
            // Nothing in the Folio changed, yet the page hears it runs.
            assert_eq!(of(&look(&mut serve), "folio").len(), 1);
        }
    }

    #[test]
    fn folio_commands_need_control_and_are_answered() {
        let mut serve = Fake::default();
        let (mut server, _) = greeted(&mut serve, "viewer", json!({"t": "hello", "folio": 1}));
        let stop = json!({"t": "folio_stop", "id": "s1", "s": "S", "n": 1});
        let now = server.heard(1, "viewer", &stop, 0, || unreachable!());
        assert_eq!(now[0]["text"], VIEW_ONLY);
        let (mut server, _) = greeted(&mut serve, "phone", json!({"t": "hello", "folio": 1}));
        let msgs = say(
            &mut server,
            &mut serve,
            1,
            json!({"t": "folio_stop", "id": "s1"}),
            0,
        );
        assert_eq!(
            of(&msgs, "folio_done")[0],
            &json!({"t": "folio_done", "id": "s1", "for": "folio_stop"})
        );
        assert_eq!(serve.acted, [("s1".to_string(), Act::Stop)]);
        let msgs = say(
            &mut server,
            &mut serve,
            2,
            json!({"t": "folio_stop", "id": "p1"}),
            0,
        );
        assert_eq!(of(&msgs, "error")[0]["text"], wire::NOT_RUNNING);
        let bad = json!({"t": "folio_send", "id": "s1", "images": [{"media": "image/png", "data": "eA=="}]});
        let msgs = say(&mut server, &mut serve, 3, bad, 0);
        assert_eq!(
            of(&msgs, "error")[0],
            &json!({"t": "error", "id": "s1", "for": "folio_send", "text": wire::BAD_IMAGE})
        );
        assert_eq!(serve.acted.len(), 1);
    }

    /// What a controller may send a bot, one of each.
    fn bot_messages() -> [Value; 6] {
        [
            json!({"t": "task", "intent": "i1", "prompt": "Find a dentist"}),
            json!({"t": "task_say", "intent": "i1", "text": "Go on"}),
            json!({"t": "task_stop", "intent": "i1"}),
            json!({"t": "bot_hold", "on": true}),
            json!({"t": "task_close", "intent": "i1"}),
            json!({"t": "task_close", "finished": true}),
        ]
    }

    #[test]
    fn a_view_only_link_is_refused_all_the_bot_takes() {
        let mut serve = Fake::bot();
        let (mut server, msgs) = greeted(&mut serve, "viewer", json!({"t": "hello", "v": 3}));
        // It still hears that this is a bot, and its tasks.
        assert_eq!(msgs[0]["bot"], 1);
        assert_eq!(of(&msgs, "tasks").len(), 1);
        let before = serve.bot.clone();
        for (n, mut msg) in bot_messages().into_iter().enumerate() {
            let t = msg["t"].clone();
            msg["s"] = json!("S");
            msg["n"] = json!(n + 1);
            let now = server.heard(1, "viewer", &msg, 0, || unreachable!());
            assert_eq!(
                now,
                vec![json!({"t": "error", "text": "view only", "for": t})]
            );
            assert!(sent(server.answer(&mut serve, 0)).is_empty(), "{t}");
        }
        assert!(serve.launched.is_empty());
        assert_eq!(serve.bot, before);
    }

    #[test]
    fn an_intent_sent_twice_starts_one_session_and_answers_the_same() {
        let mut serve = Fake::bot();
        let (mut server, _) = greeted(&mut serve, "phone", json!({"t": "hello", "v": 3}));
        let task = json!({"t": "task", "intent": "i1", "project": "/p", "prompt": "Fix it"});
        let first = say(&mut server, &mut serve, 1, task.clone(), 0);
        let tasked = json!({"t": "tasked", "intent": "i1", "id": "", "kind": "branch",
            "branch": "bot/fix-it"});
        assert_eq!(of(&first, "tasked"), [&tasked]);
        let again = say(&mut server, &mut serve, 2, task, 0);
        assert_eq!(of(&again, "tasked"), [&tasked]);
        assert_eq!(serve.launched, ["i1"]);
        // It is taken as from whoever the transport says sent it.
        assert_eq!(serve.bot.as_ref().unwrap().tasks[0].by, "phone");
        // One with no prompt reads as nothing: no answer, no task.
        let bare = json!({"t": "task", "intent": "i2"});
        assert!(say(&mut server, &mut serve, 3, bare, 0).is_empty());
        assert_eq!(serve.bot.as_ref().unwrap().tasks.len(), 1);
    }

    #[test]
    fn the_bot_answers_what_is_said_stopped_and_held() {
        let mut serve = Fake::bot();
        let (mut server, _) = greeted(&mut serve, "phone", json!({"t": "hello", "v": 3}));
        let [task, more, stop, hold, _, _] = bot_messages();
        let msgs = say(&mut server, &mut serve, 1, task, 0);
        assert_eq!(of(&msgs, "tasked")[0]["kind"], "files");
        // Its turn has not ended, so more words are refused by intent.
        let msgs = say(&mut server, &mut serve, 2, more, 0);
        assert_eq!(
            of(&msgs, "error"),
            [&bot::refused_message(
                "task_say",
                "i1",
                &bot::Refused::AtWork.why()
            )]
        );
        let msgs = say(&mut server, &mut serve, 3, stop, 0);
        assert_eq!(of(&msgs, "tasked")[0]["intent"], "i1");
        assert!(serve.bot.as_ref().unwrap().tasks[0].halt);
        // A hold has no answer of its own: the tasks that follow say it.
        let msgs = say(&mut server, &mut serve, 4, hold, 0);
        assert_eq!(msgs.len(), 1);
        assert_eq!(
            (&msgs[0]["t"], &msgs[0]["hold"]),
            (&json!("tasks"), &json!(true))
        );
    }

    #[test]
    fn a_close_is_answered_by_the_tasks_that_follow_or_an_error_by_intent() {
        let mut serve = Fake::bot();
        let (mut server, _) = greeted(&mut serve, "phone", json!({"t": "hello", "v": 3}));
        let [task, _, _, _, close, close_all] = bot_messages();
        say(&mut server, &mut serve, 1, task, 0);
        let msgs = say(&mut server, &mut serve, 2, close, 0);
        assert_eq!(msgs.len(), 1);
        assert_eq!(msgs[0]["t"], "tasks");
        assert_eq!(msgs[0]["list"], json!([]));
        assert!(serve.bot.as_ref().unwrap().tasks[0].closed);
        // Nothing left that is finished: nothing changed, nothing sent.
        assert!(say(&mut server, &mut serve, 3, close_all, 0).is_empty());
        let unknown = json!({"t": "task_close", "intent": "nope"});
        let msgs = say(&mut server, &mut serve, 4, unknown, 0);
        assert_eq!(
            msgs,
            [bot::refused_message(
                "task_close",
                "nope",
                &bot::Refused::Unknown.why()
            )]
        );
    }

    #[test]
    fn a_schedule_is_made_run_and_removed_and_the_tasks_that_follow_show_it() {
        let mut serve = Fake::clocked();
        let (mut server, msgs) = greeted(&mut serve, "phone", json!({"t": "hello", "v": 3}));
        assert_eq!(msgs[0]["schedules"], 1);
        assert_eq!(of(&msgs, "tasks")[0]["schedules"], json!([]));
        let make = json!({"t": "bot_schedule", "name": "Brief", "prompt": "Brief me",
            "when": {"every": "hours", "hours": 3}});
        let msgs = say(&mut server, &mut serve, 1, make, 0);
        assert_eq!(msgs.len(), 1);
        let s = &of(&msgs, "tasks")[0]["schedules"][0];
        assert_eq!(
            (&s["name"], &s["by"], &s["on"], &s["tz"]),
            (
                &json!("Brief"),
                &json!("phone"),
                &json!(true),
                &json!("UTC")
            )
        );
        assert_eq!(
            (&s["next"], &s["last"], &s["when"]),
            (
                &json!(7 + 3 * 3600),
                &json!(0),
                &json!({"every": "hours", "hours": 3})
            )
        );
        let id = s["id"].as_str().unwrap().to_string();
        // Run once now: an ordinary task by the schedule, its time kept.
        let run = json!({"t": "bot_schedule_run", "id": id});
        let msgs = say(&mut server, &mut serve, 2, run.clone(), 0);
        let tasks = of(&msgs, "tasks")[0];
        assert_eq!(tasks["list"][0]["by"], format!("schedule:{id}"));
        assert_eq!(
            (
                &tasks["schedules"][0]["last"],
                &tasks["schedules"][0]["next"]
            ),
            (&json!(7), &json!(7 + 3 * 3600))
        );
        assert_eq!(serve.launched.len(), 1);
        // Never two runs at once.
        let msgs = say(&mut server, &mut serve, 3, run, 0);
        assert_eq!(
            (&msgs[0]["t"], &msgs[0]["for"], &msgs[0]["id"]),
            (&json!("error"), &json!("bot_schedule_run"), &json!(id))
        );
        assert_eq!(serve.launched.len(), 1);
        // A `when` that is wrong is answered, not dropped.
        let bad =
            json!({"t": "bot_schedule", "name": "B", "prompt": "p", "when": {"every": "month"}});
        let msgs = say(&mut server, &mut serve, 4, bad, 0);
        assert_eq!(
            (&msgs[0]["t"], &msgs[0]["for"]),
            (&json!("error"), &json!("bot_schedule"))
        );
        assert!(msgs[0].get("id").is_none());
        let remove = json!({"t": "bot_schedule_remove", "id": id});
        let msgs = say(&mut server, &mut serve, 5, remove.clone(), 0);
        assert_eq!(of(&msgs, "tasks")[0]["schedules"], json!([]));
        let msgs = say(&mut server, &mut serve, 6, remove, 0);
        assert_eq!(
            msgs,
            [bot_clock::refused(
                "bot_schedule_remove",
                &id,
                "The bot has no such schedule."
            )]
        );
    }

    #[test]
    fn a_sensor_is_switched_run_and_removed_and_the_tasks_that_follow_show_it() {
        use crate::bot_sensor;
        let ask = bot_sensor::SensorAsk {
            name: "Errors".into(),
            every: 5,
            path: "/home/bot/sensors/errors.sh".into(),
            prompt: "Find out why".into(),
            ..bot_sensor::SensorAsk::default()
        };
        let (sensors, added) = bot_sensor::add(
            bot_sensor::Sensors::default(),
            &ask,
            "/home/bot",
            "bot:t1",
            7,
        )
        .unwrap();
        let id = added.id;
        let mut serve = Fake {
            sensors: Some(sensors),
            ..Fake::clocked()
        };
        let (mut server, msgs) = greeted(&mut serve, "phone", json!({"t": "hello", "v": 3}));
        assert_eq!(msgs[0]["sensors"], 1);
        let shown = &of(&msgs, "tasks")[0]["sensors"][0];
        assert_eq!(
            (
                &shown["id"],
                &shown["every"],
                &shown["cooldown"],
                &shown["on"]
            ),
            (&json!(id), &json!(5), &json!(120), &json!(true))
        );
        let off = json!({"t": "bot_sensor", "id": id, "on": false});
        let msgs = say(&mut server, &mut serve, 1, off, 0);
        assert_eq!(of(&msgs, "tasks")[0]["sensors"][0]["on"], false);
        let run = json!({"t": "bot_sensor_run", "id": id});
        say(&mut server, &mut serve, 2, run, 0);
        assert_eq!(serve.sensed, std::slice::from_ref(&id));
        let remove = json!({"t": "bot_sensor_remove", "id": id});
        let msgs = say(&mut server, &mut serve, 3, remove.clone(), 0);
        assert_eq!(of(&msgs, "tasks")[0]["sensors"], json!([]));
        let msgs = say(&mut server, &mut serve, 4, remove, 0);
        assert_eq!(
            msgs,
            [
                json!({"t": "error", "for": "bot_sensor_remove", "id": id, "text": "The bot has no such sensor."})
            ]
        );
        // A view only link changes none.
        let (mut server, _) = greeted(&mut serve, "viewer", json!({"t": "hello", "v": 3}));
        let msg = json!({"t": "bot_sensor_run", "id": "x", "s": "S", "n": 1});
        let now = server.heard(1, "viewer", &msg, 0, || unreachable!());
        assert_eq!(
            now,
            vec![json!({"t": "error", "text": "view only", "for": "bot_sensor_run"})]
        );
    }

    #[test]
    fn a_view_only_link_changes_no_schedule() {
        let mut serve = Fake::clocked();
        let (mut server, _) = greeted(&mut serve, "viewer", json!({"t": "hello", "v": 3}));
        for (n, t) in ["bot_schedule", "bot_schedule_remove", "bot_schedule_run"]
            .into_iter()
            .enumerate()
        {
            let msg = json!({"t": t, "id": "x", "name": "B", "prompt": "p",
                "when": {"every": "day", "at": "08:00"}, "s": "S", "n": n + 1});
            let now = server.heard(1, "viewer", &msg, 0, || unreachable!());
            assert_eq!(
                now,
                vec![json!({"t": "error", "text": "view only", "for": t})]
            );
        }
        assert_eq!(serve.clock, Some(bot_clock::Schedules::default()));
    }

    #[test]
    fn a_project_is_answered_by_its_job_or_refused_by_name_at_once() {
        let mut serve = Fake::bot();
        let (mut server, msgs) = greeted(&mut serve, "phone", json!({"t": "hello", "v": 3}));
        assert_eq!(msgs[0]["cowork"], 1);
        let url = "https://github.com/acme/widgets.git";
        let ask = json!({"t": "bot_project", "name": "widgets", "url": url});
        let msgs = say(&mut server, &mut serve, 1, ask, 0);
        assert_eq!(
            of(&msgs, "bot_projected"),
            [&json!({"t": "bot_projected", "name": "widgets", "url": url,
                "project": "/work/widgets", "ok": true})]
        );
        let local = json!({"t": "bot_project", "name": "w", "url": "/srv/w.git"});
        let msgs = say(&mut server, &mut serve, 2, local, 0);
        let refused = of(&msgs, "error");
        assert_eq!(
            (&refused[0]["for"], &refused[0]["name"]),
            (&json!("bot_project"), &json!("w"))
        );
        // A link that may only watch registers nothing.
        let (mut server, _) = greeted(&mut serve, "viewer", json!({"t": "hello", "v": 3}));
        let msg = json!({"t": "bot_project", "name": "widgets", "url": url, "s": "S", "n": 1});
        let now = server.heard(1, "viewer", &msg, 0, || unreachable!());
        assert_eq!(
            now,
            vec![json!({"t": "error", "text": "view only", "for": "bot_project"})]
        );
        assert!(sent(server.answer(&mut serve, 0)).is_empty());
    }

    #[test]
    fn tasks_go_out_after_hello_and_only_when_they_change() {
        let mut serve = Fake::bot();
        let (mut server, msgs) = greeted(&mut serve, "phone", json!({"t": "hello", "v": 3}));
        let empty =
            json!({"t": "tasks", "hold": false, "usage": false, "list": [], "projects": []});
        assert_eq!(of(&msgs, "tasks"), [&empty]);
        for _ in 0..3 {
            assert!(of(&sent(server.answer(&mut serve, 0)), "tasks").is_empty());
        }
        let task = json!({"t": "task", "intent": "i1", "prompt": "Find a dentist"});
        let msgs = say(&mut server, &mut serve, 1, task, 0);
        // The answer first, then the list that shows it.
        let kinds: Vec<&str> = msgs.iter().filter_map(|m| m["t"].as_str()).collect();
        assert_eq!(kinds, ["tasked", "tasks"]);
        assert_eq!(msgs[1]["list"][0]["state"], "starting");
        assert_eq!(msgs[1]["list"][0]["project"], "");
        assert!(of(&sent(server.answer(&mut serve, 0)), "tasks").is_empty());
        // A second viewer hears them at its hello, the first not again.
        server.open(2);
        server.heard(2, "viewer", &json!({"t": "hello", "v": 3}), 0, || {
            "V".into()
        });
        let out = server.answer(&mut serve, 0);
        let to: Vec<u32> = out
            .msgs
            .iter()
            .filter(|(_, m)| m["t"] == "tasks")
            .map(|(ch, _)| *ch)
            .collect();
        assert_eq!(to, [2]);
    }

    #[test]
    fn a_machine_that_is_no_bot_says_so_and_takes_no_task() {
        let mut serve = Fake::default();
        let (mut server, msgs) = greeted(&mut serve, "phone", json!({"t": "hello", "v": 3}));
        assert!(msgs[0].get("bot").is_none());
        assert!(of(&msgs, "tasks").is_empty());
        for (n, msg) in bot_messages().into_iter().enumerate() {
            let t = msg["t"].clone();
            let msgs = say(&mut server, &mut serve, n as u64 + 1, msg, 0);
            assert_eq!(msgs.len(), 1, "{t}");
            assert_eq!(msgs[0]["t"], "error");
            assert_eq!(msgs[0]["for"], t);
            assert_eq!(msgs[0]["text"], NOT_A_BOT);
        }
        assert!(serve.launched.is_empty());
    }
}
