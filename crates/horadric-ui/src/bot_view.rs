//! The bot from this PC: a brother whose hello says `"bot":1` takes
//! tasks while its human is away (`docs/PORTAL.md`, "Protocol v3: the
//! bot"). Its tasks show among its tiles, and the tiles' menus give it a
//! task, say more to one, stop one and hold the bot. What the messages
//! mean and how a task becomes a tile is `horadric_core::afar`; this is
//! what the menus hold, the questions asked, and the glue.
//!
//! `horadric bot` reaches the bot through here too: it leaves a wish in
//! the state folder, which is read at every check, and reads the answer
//! and the board of tasks this keeps there.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use horadric_core::afar::{self, BotHeard, Granted, Wish};
use horadric_core::bot::{Kind as Delivery, State};
use serde_json::json;
use windows::core::{BOOL, HSTRING};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::WindowsAndMessaging::{
    EnumThreadWindows, KillTimer, MessageBoxW, PostMessageW, SetTimer, IDCANCEL, IDOK,
    MB_DEFBUTTON2, MB_ICONQUESTION, MB_OKCANCEL, MB_TOPMOST, WM_COMMAND,
};

use super::super::{ask_beside, unix_now, with_app, App, Run};
use crate::ask;
use crate::dialog::{Dialog, Tone};
use crate::menu::Item;
use crate::toast::Kind;

/// The tile menu's ids for the bot's own lines.
const BOT_TASK: usize = 2460;
const BOT_HOLD: usize = 2461;
const TASK_SAY: usize = 2462;
const TASK_STOP: usize = 2463;
/// A local project's menu: send it to the bot.
const SEND_BOT: usize = 2464;
/// A local session's tile menu: hand it to the bot.
const HAND_BOT: usize = 2465;
/// A bot task's tile menu: pull its branch here.
const PULL_BOT: usize = 2466;
/// A bot task's tile menu: close the task.
const TASK_CLOSE: usize = 2467;
/// A bot's cluster menu: close every task that is over.
const CLOSE_DONE: usize = 2468;
/// A bot's cluster menu: a new schedule there.
const NEW_SCHEDULE: usize = 2469;
/// A local project's menu: a new schedule of the bot's in it.
const SCHEDULE_HERE: usize = 2470;
/// A bot's cluster menu: the rows of its schedules, each
/// [`SCHEDULE_ACTS`] ids from here.
const SCHEDULE_ROWS: usize = 2500;
const SCHEDULE_ACTS: usize = 4;
/// How many schedules the menu lists; `horadric bot schedule list` has
/// the rest.
const SCHEDULES_SHOWN: usize = 40;
/// A bot's cluster menu: the rows of its sensors, each [`SENSOR_ACTS`]
/// ids from here.
const SENSOR_ROWS: usize = 2700;
const SENSOR_ACTS: usize = 3;
/// A bot keeps at most 20 sensors; the rest of the range is spare.
const SENSORS_SHOWN: usize = 40;

/// How long a fetch of the bot's branch may take, so a remote that hangs
/// never leaves the pull waiting for ever.
const FETCH_FOR: Duration = Duration::from_secs(90);

/// How long a task waits for its project to be registered on the bot,
/// which copies the repository for up to 10 minutes first.
const PROJECT_FOR: u64 = 11 * 60;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// How long a wish's answer is kept for `horadric bot` to read, and a
/// wish's place waits for the bot's answer.
const ANSWER_FOR: Duration = Duration::from_secs(600);

/// How long a wish of `horadric bot` waits for the human's yes before it
/// is thrown away as a no.
const ASK_FOR: Duration = Duration::from_secs(600);

/// How much of a wish's text the box shows.
const ASK_SHOWS: usize = 200;

/// What the bots need kept that is no one brother's.
#[derive(Default)]
pub(super) struct Bots {
    /// Counts the intents made, so two in one millisecond differ.
    count: u64,
    /// Counts the boxes put to the human, each answer's token.
    asks: u64,
    /// Wishes of `horadric bot` waiting for the human's yes, by token.
    asked: HashMap<u64, Asked>,
    /// Wishes of `horadric bot` that wait for the bot's answer: by the
    /// message asked and the task's intent, the wish's id and when.
    wishes: HashMap<(&'static str, String), (String, u64)>,
    /// Whole replies asked for, by brother and session there.
    replies: HashMap<(String, String), Shown>,
    /// The board as last written, so it is written only when it changes.
    board: String,
    /// Tasks that wait for their project to be registered on a bot, by
    /// the bot and the project's name there.
    waiting: HashMap<(String, String), Vec<Waiting>>,
    /// Schedule wishes of `horadric bot` waiting for the bot's answer.
    scheduled: Vec<SchedWish>,
    /// Failed tasks' tiles an earlier run told of. A failure stays until
    /// it is closed, and would otherwise be news again at every start.
    failures_told: HashSet<String>,
}

impl Bots {
    /// Nothing asked yet, and what the last run's board says was told.
    pub(super) fn load() -> Bots {
        let board: Vec<afar::BoardBot> = horadric_hooks::state_dir()
            .and_then(|dir| std::fs::read_to_string(dir.join(afar::BOARD)).ok())
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default();
        Bots {
            failures_told: afar::failures_told(&board),
            ..Bots::default()
        }
    }
}

/// A task held back until the bot has a copy of its project.
struct Waiting {
    prompt: String,
    base: Option<String>,
    context: Option<String>,
    at: u64,
    /// A schedule to make there instead of a task.
    schedule: Option<afar::ScheduleDraft>,
}

/// A schedule wish of `horadric bot` sent on to the bot. The bot answers
/// one with its next `tasks` alone, so what it should show is kept.
struct SchedWish {
    bot: String,
    /// The message sent, as the bot's `error` names it.
    what: &'static str,
    /// The schedule's id, empty for a new one.
    id: String,
    want: SchedWant,
    wish: String,
    at: u64,
}

/// What a bot's `tasks` shows once a schedule wish is carried out.
enum SchedWant {
    Named(String),
    Gone(String),
    Switched(String, bool),
    Ran,
}

impl SchedWant {
    fn shown(&self, list: &[afar::Schedule]) -> bool {
        match self {
            SchedWant::Named(name) => list.iter().any(|s| &s.name == name),
            SchedWant::Gone(id) => !list.iter().any(|s| &s.id == id),
            SchedWant::Switched(id, on) => list.iter().any(|s| &s.id == id && s.on == *on),
            SchedWant::Ran => true,
        }
    }

    fn said(&self, bot: &str) -> String {
        match self {
            SchedWant::Named(name) => format!("{bot} keeps the schedule \"{name}\"."),
            SchedWant::Gone(_) => format!("Removed on {bot}."),
            SchedWant::Switched(_, true) => format!("Switched on, on {bot}."),
            SchedWant::Switched(_, false) => format!("Switched off on {bot}."),
            SchedWant::Ran => format!("{bot} runs it now."),
        }
    }
}

/// A bot among the brothers, as far as sending it work goes.
#[derive(Debug, Clone)]
pub(super) struct Seen {
    pub key: String,
    pub name: String,
    pub up: bool,
    pub control: bool,
    /// Its hello said it takes projects (bot contract v2).
    pub cowork: bool,
}

/// The bot a project or session of this PC is sent to: one that answers,
/// that this PC controls and that takes projects. The first by name when
/// there are several, so the same one is picked each time.
pub(super) fn sending_bot(bots: &[Seen]) -> Option<String> {
    let mut able: Vec<&Seen> = bots
        .iter()
        .filter(|b| b.up && b.control && b.cowork)
        .collect();
    able.sort_by(|a, b| (&a.name, &a.key).cmp(&(&b.name, &b.key)));
    able.first().map(|b| b.key.clone())
}

/// Whether a session can be handed to the bot: a Claude session of this
/// PC, running here, with a conversation behind it to hand over.
pub(super) fn hands(of_brother: bool, plain: bool, prompted: bool, runs_here: bool) -> bool {
    !of_brother && !plain && prompted && runs_here
}

/// The lines a bot task's tile adds for its branch: pulling it here, and
/// why a follow up is due when its human pushed to it meanwhile.
pub(super) fn branch_lines(task: Option<&afar::Task>) -> Vec<Item> {
    let Some(t) = task.filter(|t| afar::pullable(t)) else {
        return Vec::new();
    };
    let mut items = vec![Item::action(PULL_BOT, "Pull the bot's work")];
    if t.behind {
        items.push(Item::Disabled(
            "The branch moved on GitHub: Say more and the bot rebases onto it".into(),
        ));
    }
    items
}

/// Which of this PC's projects a bot's project is, among `locals` as
/// (GitHub URL, folder name): the one on the same repository when the
/// bot says which, else the one whose folder has its name.
pub(super) fn local_of(
    locals: &[(Option<String>, String)],
    url: Option<&str>,
    name: &str,
) -> Option<usize> {
    match url.filter(|u| !u.is_empty()) {
        Some(url) => locals
            .iter()
            .position(|(u, _)| u.as_deref().is_some_and(|u| afar::same_repo(u, url))),
        None => locals
            .iter()
            .position(|(_, n)| n.eq_ignore_ascii_case(name)),
    }
}

/// What a pull of a bot's branch came to, from its thread.
enum Pulled {
    Ready {
        folder: PathBuf,
        branch: String,
        /// Why the worktree there was left as it was, when it was.
        note: Option<String>,
    },
    Failed {
        branch: String,
        why: String,
    },
}

/// Pulls done on their threads, for the next check to show.
static PULLED: Mutex<Vec<Pulled>> = Mutex::new(Vec::new());

/// A reply on the stage whose whole text is on its way.
struct Shown {
    cluster: String,
    dir: PathBuf,
    rel: String,
    intent: String,
}

/// What a bot's tile can offer of the bot now.
#[derive(Debug, Clone, Copy)]
pub(super) struct Offer<'a> {
    /// The bot answers.
    pub up: bool,
    /// This PC may act on it, not only watch.
    pub control: bool,
    pub hold: bool,
    pub usage: bool,
    /// Its hello said it takes projects (bot contract v2), and with them
    /// `task_close`.
    pub cowork: bool,
    /// The task the tile stands for, if it does.
    pub task: Option<&'a afar::Task>,
}

/// Whether more can be said to a task: its turn ended, and its session
/// is still there to hear. A waiting one is answered in its session.
pub(super) fn says(t: &afar::Task) -> bool {
    matches!(t.state, State::Done | State::Failed) && !t.ended
}

/// Whether there is anything of a task left to stop: one queued never
/// starts, one at work ends, one done has its session closed.
pub(super) fn stops(t: &afar::Task) -> bool {
    t.state != State::Stopped && !t.ended
}

/// The bot's lines on one of its tiles: what can be done with the tile's
/// task, then with the bot. Only a PC that controls the bot gets the
/// composer and the switch; one that may only watch is told why the bot
/// takes nothing, and a bot out of reach offers nothing.
pub(super) fn lines(o: &Offer) -> Vec<Item> {
    let mut items = Vec::new();
    if !o.up {
        return items;
    }
    let held = match (o.usage, o.hold) {
        (true, _) => Some("The bot is on hold: a session stopped on a usage limit"),
        (_, true) => Some("The bot is on hold"),
        _ => None,
    };
    if !o.control {
        items.extend(held.map(|h| Item::Disabled(h.into())));
        return items;
    }
    if let Some(t) = o.task {
        if says(t) {
            items.push(Item::action(TASK_SAY, "Say more\u{2026}"));
        }
        if stops(t) {
            items.push(Item::action(TASK_STOP, "Stop task"));
        }
        if o.cowork {
            items.push(Item::action(TASK_CLOSE, "Close task"));
        }
    }
    // A held bot refuses a task, so the line says why instead of asking
    // for words that go nowhere.
    items.push(match held {
        Some(_) => Item::Disabled("Give the bot a task (free it first)".into()),
        None => Item::action(BOT_TASK, "Give the bot a task\u{2026}"),
    });
    items.push(Item::Action {
        id: BOT_HOLD,
        label: if o.usage {
            "Hold the bot (it stopped on a usage limit)".into()
        } else {
            "Hold the bot".into()
        },
        checked: o.hold || o.usage,
        bold: false,
    });
    items
}

/// "Close finished tasks" on the bot's cluster menu, while there is one
/// to close and this PC may act on a bot that takes it.
pub(super) fn close_done_line(o: &Offer, list: &[afar::Task]) -> Option<Item> {
    let able = o.up && o.control && o.cowork && list.iter().any(afar::finished);
    able.then(|| Item::action(CLOSE_DONE, "Close finished tasks"))
}

/// The question before a close: one task still at work by its title,
/// else every finished one, how many. A whole list at once is asked about
/// even though each alone would go at once, as one stray click clears it.
pub(super) fn close_dialog_text(title: Option<&str>, count: usize, bot: &str) -> String {
    match title {
        Some(title) => format!(
            "\"{title}\" is still at work on {bot}. Closing it stops it and ends its session."
        ),
        None if count == 1 => format!(
            "1 finished task on {bot} leaves view and its session ends. What it delivered stays."
        ),
        None => format!(
            "{count} finished tasks on {bot} leave view and their sessions end. What they \
             delivered stays."
        ),
    }
}

/// What can be done with a schedule from its row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SchedAct {
    Switch,
    Run,
    Edit,
    Remove,
}

const SCHED_ACTS: [SchedAct; SCHEDULE_ACTS] = [
    SchedAct::Switch,
    SchedAct::Run,
    SchedAct::Edit,
    SchedAct::Remove,
];

/// The menu id of `act` on the schedule in row `row`.
pub(super) fn schedule_id(row: usize, act: SchedAct) -> usize {
    SCHEDULE_ROWS + row * SCHEDULE_ACTS + SCHED_ACTS.iter().position(|a| *a == act).unwrap_or(0)
}

/// The row and the act a menu id is, None for any other id.
pub(super) fn schedule_pick(picked: usize) -> Option<(usize, SchedAct)> {
    let i = picked.checked_sub(SCHEDULE_ROWS)?;
    (i < SCHEDULES_SHOWN * SCHEDULE_ACTS)
        .then(|| (i / SCHEDULE_ACTS, SCHED_ACTS[i % SCHEDULE_ACTS]))
}

/// Whether this PC may change a bot's schedules now: one that answers,
/// that it controls, and that said it keeps them.
pub(super) fn schedules_change(o: &Offer, keeps: bool) -> bool {
    keeps && o.up && o.control
}

/// One schedule's row: its name and rhythm, and beside it how it stands
/// and, when this PC may change it, what can be done. `offset` is the
/// PC's seconds ahead of UTC, as the next run is shown in its time.
pub(super) fn schedule_row(
    row: usize,
    s: &afar::Schedule,
    change: bool,
    now: u64,
    offset: i64,
) -> Item {
    let rhythm = afar::rhythm_words(&s.when);
    let mut lines = vec![Item::Disabled(rhythm.clone())];
    let next = afar::local_when(s.next, now, offset);
    lines.push(Item::Disabled(match (s.on, next.is_empty()) {
        (false, _) => "Off: it runs only when told to".into(),
        (true, true) => "Next run not set yet".into(),
        (true, false) => format!("Next run {next}"),
    }));
    if s.last != 0 {
        lines.push(Item::Disabled(format!(
            "Last ran {}",
            afar::local_when(s.last, now, offset)
        )));
    }
    if s.by_bot() {
        lines.push(Item::Disabled("Made by the bot".into()));
    }
    if change {
        lines.push(Item::Separator);
        lines.push(Item::Action {
            id: schedule_id(row, SchedAct::Switch),
            label: "On".into(),
            checked: s.on,
            bold: false,
        });
        lines.push(Item::action(schedule_id(row, SchedAct::Run), "Run now"));
        lines.push(Item::action(
            schedule_id(row, SchedAct::Edit),
            "Edit\u{2026}",
        ));
        lines.push(Item::action(
            schedule_id(row, SchedAct::Remove),
            "Remove\u{2026}",
        ));
    }
    // The bot's own mark and the switch stand on the row itself, so the
    // list reads at a glance without opening each.
    let mut name = s.name.clone();
    if s.by_bot() {
        name.push_str(" \u{2022} bot");
    }
    if !s.on {
        name.push_str(" (off)");
    }
    let when = match (s.on, next.is_empty()) {
        (true, false) => format!("{rhythm}, next {next}"),
        _ => rhythm,
    };
    Item::Submenu(format!("{name}\t{when}"), lines)
}

/// "Schedules" on a bot's cluster menu: its schedules, each a row with
/// what can be done with it. None for a bot that keeps none.
pub(super) fn schedules_line(
    list: &[afar::Schedule],
    change: bool,
    keeps: bool,
    now: u64,
    offset: i64,
) -> Option<Item> {
    if !keeps {
        return None;
    }
    let mut rows: Vec<Item> = (list.iter().take(SCHEDULES_SHOWN).enumerate())
        .map(|(i, s)| schedule_row(i, s, change, now, offset))
        .collect();
    if rows.is_empty() {
        rows.push(Item::Disabled("No schedules yet".into()));
    }
    if list.len() > SCHEDULES_SHOWN {
        rows.push(Item::Disabled(format!(
            "{} more: horadric bot schedule list",
            list.len() - SCHEDULES_SHOWN
        )));
    }
    if !change {
        rows.push(Item::Disabled("View only".into()));
    }
    Some(Item::Submenu("Schedules".into(), rows))
}

/// What can be done with a sensor from its row. There is no edit: the bot
/// writes its sensors, and the human switches off or removes what they
/// do not want.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SensorAct {
    Switch,
    Run,
    Remove,
}

const SENSOR_ACTS_ALL: [SensorAct; SENSOR_ACTS] =
    [SensorAct::Switch, SensorAct::Run, SensorAct::Remove];

/// The menu id of `act` on the sensor in row `row`.
pub(super) fn sensor_id(row: usize, act: SensorAct) -> usize {
    SENSOR_ROWS + row * SENSOR_ACTS + SENSOR_ACTS_ALL.iter().position(|a| *a == act).unwrap_or(0)
}

/// The row and the act a menu id is, None for any other id.
pub(super) fn sensor_pick(picked: usize) -> Option<(usize, SensorAct)> {
    let i = picked.checked_sub(SENSOR_ROWS)?;
    (i < SENSORS_SHOWN * SENSOR_ACTS).then(|| (i / SENSOR_ACTS, SENSOR_ACTS_ALL[i % SENSOR_ACTS]))
}

/// What a sensor's last run said, short for its row: "ok today 10:42",
/// "fired today 10:40", "error yesterday 23:10", "not run yet".
pub(super) fn sensor_last(s: &afar::Sensor, now: u64, offset: i64) -> String {
    let at = |t: u64| match afar::local_when(t, now, offset) {
        w if w.is_empty() => String::new(),
        w => format!(" {w}"),
    };
    match s.last_result {
        None => "not run yet".into(),
        Some(afar::SensorResult::Ok) => format!("ok{}", at(s.last)),
        Some(afar::SensorResult::Error) => format!("error{}", at(s.last)),
        Some(afar::SensorResult::Fired) => format!(
            "fired{}",
            at(if s.fired_at != 0 { s.fired_at } else { s.last })
        ),
    }
}

/// A sensor's reason as one menu line: its first line, cut to fit.
fn reason_line(reason: &str) -> String {
    let first = reason
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("");
    let mut line: String = first.chars().take(80).collect();
    if first.chars().count() > 80 || reason.trim().lines().count() > 1 {
        line.push_str("...");
    }
    line
}

/// One sensor's row: its name, rhythm and last result, and inside how it
/// stands and, when this PC may change it, what can be done.
pub(super) fn sensor_row(
    row: usize,
    s: &afar::Sensor,
    change: bool,
    now: u64,
    offset: i64,
) -> Item {
    let every = afar::every_words(s.every);
    let last = sensor_last(s, now, offset);
    let mut lines = vec![Item::Disabled(every.clone())];
    lines.push(Item::Disabled(format!("Last: {last}")));
    if !s.last_reason.trim().is_empty() && s.last_result != Some(afar::SensorResult::Ok) {
        lines.push(Item::Disabled(reason_line(&s.last_reason)));
    }
    if s.by_bot() {
        lines.push(Item::Disabled("Made by the bot".into()));
    }
    if change {
        lines.push(Item::Separator);
        lines.push(Item::Action {
            id: sensor_id(row, SensorAct::Switch),
            label: "On".into(),
            checked: s.on,
            bold: false,
        });
        lines.push(Item::action(sensor_id(row, SensorAct::Run), "Run now"));
        lines.push(Item::action(
            sensor_id(row, SensorAct::Remove),
            "Remove\u{2026}",
        ));
    }
    let mut name = s.name.clone();
    if s.by_bot() {
        name.push_str(" \u{2022} bot");
    }
    if !s.on {
        name.push_str(" (off)");
    }
    Item::Submenu(format!("{name}\t{every}, {last}"), lines)
}

/// "Sensors" on a bot's cluster menu: its sensors, each a row with what
/// can be done with it. None for a bot that runs none. `change` is as
/// [`schedules_change`] decides it.
pub(super) fn sensors_line(
    list: &[afar::Sensor],
    change: bool,
    runs: bool,
    now: u64,
    offset: i64,
) -> Option<Item> {
    if !runs {
        return None;
    }
    let mut rows: Vec<Item> = (list.iter().take(SENSORS_SHOWN).enumerate())
        .map(|(i, s)| sensor_row(i, s, change, now, offset))
        .collect();
    if rows.is_empty() {
        rows.push(Item::Disabled("No sensors yet".into()));
    }
    if !change {
        rows.push(Item::Disabled("View only".into()));
    }
    Some(Item::Submenu("Sensors".into(), rows))
}

/// The question before a sensor is removed.
pub(super) fn unsensor_text(name: &str, bot: &str) -> String {
    format!("\"{name}\" stops running on {bot}. The tasks it started stay.")
}

/// A schedule's name and prompt from the form's line and notes: the
/// line names it and the notes say what to do. Either alone is both, the
/// name cut to a line that fits a menu. None when nothing was written.
pub(super) fn schedule_words(line: &str, notes: &str) -> Option<(String, String)> {
    let cut = |text: &str| -> String {
        let first = text
            .lines()
            .map(str::trim)
            .find(|l| !l.is_empty())
            .unwrap_or("");
        let mut name: String = first.chars().take(60).collect();
        if first.chars().count() > 60 {
            name.push_str("...");
        }
        name
    };
    match (line.trim(), notes.trim()) {
        ("", "") => None,
        (l, "") => Some((cut(l), l.to_string())),
        ("", n) => Some((cut(n), n.to_string())),
        (l, n) => Some((cut(l), n.to_string())),
    }
}

/// The question before a schedule is removed.
pub(super) fn unschedule_text(name: &str, bot: &str) -> String {
    format!("\"{name}\" stops running on {bot}. The tasks it started stay.")
}

/// What the rhythm field offers as it is typed: what was typed in its
/// plain form once it reads, the examples while nothing is typed, else
/// nothing, so Enter never swaps a time typed for an example's.
pub(super) fn rhythm_suggestions(typed: &str) -> Vec<(String, String)> {
    if typed.trim().is_empty() {
        return [
            "every day 07:30",
            "weekdays 07:30",
            "monday 09:00",
            "every 4 hours",
        ]
        .iter()
        .filter_map(|t| afar::parse_rhythm(t).ok())
        .map(|w| (afar::rhythm_words(&w), afar::rhythm_input(&w)))
        .collect();
    }
    afar::parse_rhythm(typed)
        .map(|w| vec![(afar::rhythm_words(&w), afar::rhythm_input(&w))])
        .unwrap_or_default()
}

/// The menu of a task's own tile, one with no session behind it: its
/// reply, the bot's lines, and hiding, which is this PC's own.
pub(super) fn own_tile(name: &str, o: &Offer, open: usize, hide: Item) -> Vec<Item> {
    let mut items = Vec::new();
    if o.task
        .is_some_and(|t| !t.reply.is_empty() || !t.files.is_empty())
    {
        items.push(Item::action(open, "Show reply").default());
    }
    // The branch is on GitHub, so it is pulled with the bot out of reach too.
    items.extend(branch_lines(o.task));
    if !o.up {
        items.push(Item::Disabled(format!("{name} out of reach")));
    } else if !o.control {
        items.push(Item::Disabled(format!(
            "View only: {name} lets this PC watch"
        )));
    }
    items.extend(lines(o));
    items.extend([Item::Separator, hide]);
    items
}

/// The menu of the bot's own tile: its tasks first, a word when the bot
/// is out of reach or only watched, then `more`, the bot lines its
/// cluster menu holds (a task, the hold, closing, schedules, sensors).
pub(super) fn bot_tile_menu(
    name: &str,
    o: &Offer,
    open: usize,
    more: Vec<Item>,
    hide: Item,
) -> Vec<Item> {
    let mut items = vec![Item::action(open, "Show tasks").default()];
    if !o.up {
        items.push(Item::Disabled(format!("{name} out of reach")));
    } else if !o.control {
        items.push(Item::Disabled(format!(
            "View only: {name} lets this PC watch"
        )));
    }
    if !more.is_empty() {
        items.push(Item::Separator);
        items.extend(more);
    }
    items.extend([Item::Separator, hide]);
    items
}

/// The file the bot's own tile shows its tasks in, beside its tasks'
/// pages, which are named `<title>-<mark>.md` and so never this.
const TASKS_PAGE: &str = "tasks.md";

/// What the stage shows of a bot's tasks, newest first, from its own
/// tile: each one's title, how it stands, where and since when.
pub(super) fn tasks_page(
    bot: &str,
    tasks: &afar::Tasks,
    name_of: &dyn Fn(&str) -> Option<String>,
    now: u64,
) -> String {
    let mut page = format!("# {bot}\n\n{}.\n\n", afar::bot_line(tasks));
    if tasks.list.is_empty() {
        page.push_str("No tasks. ");
    }
    page.push_str("Right-click the tile and pick \"Give the bot a task\u{2026}\" for a new one.\n");
    for t in tasks.list.iter().rev() {
        let ago = crate::contextpanel::ago(now.saturating_sub(t.at));
        let project = afar::task_project(&t.project, name_of);
        page.push_str(&format!(
            "\n## {}\n\n{} in {project}, {ago}.\n",
            t.title,
            afar::task_line(t, "")
        ));
    }
    page
}

/// A session's tile's menu with the bot's lines under it.
pub(super) fn with_lines(mut items: Vec<Item>, o: &Offer) -> Vec<Item> {
    let mut more = branch_lines(o.task);
    more.extend(lines(o));
    if !more.is_empty() {
        items.push(Item::Separator);
        items.extend(more);
    }
    items
}

/// What a pick of the hold switch asks for: on while the bot is free,
/// off while anything holds it, a usage limit too.
pub(super) fn hold_pick(hold: bool, usage: bool) -> bool {
    !(hold || usage)
}

/// The prompt of a task typed as a line and notes under it: the line is
/// the task's title there, so it stands first and alone.
pub(super) fn prompt_of(text: &str, notes: &str) -> String {
    match (text.trim(), notes.trim()) {
        (t, "") => t.to_string(),
        ("", n) => n.to_string(),
        (t, n) => format!("{t}\n\n{n}"),
    }
}

/// What the stage shows of a task: how it stands, where its work is, and
/// what it said.
pub(super) fn reply_page(t: &afar::Task, bot: &str) -> String {
    let stands = match t.state {
        State::Queued => "Queued",
        State::Starting => "Starting",
        State::Working => "Working",
        State::Waiting => "Waits for you",
        State::Done => "Done",
        State::Failed => "Failed",
        State::Stopped => "Stopped",
    };
    let mut page = format!("# {}\n\n{stands} on {bot}", t.title);
    if !t.by.is_empty() {
        page.push_str(&format!(", sent by {}", t.by));
    }
    page.push_str(".\n");
    match t.kind {
        Delivery::Branch if !t.branch.is_empty() => {
            page.push_str(&format!("\nIts work is on the branch `{}`.\n", t.branch));
        }
        Delivery::Files if !t.files.is_empty() => {
            page.push_str(&format!("\nIts files, on {bot}:\n\n"));
            for f in &t.files {
                page.push_str(&format!("- {} ({} bytes)\n", f.name, f.size));
            }
        }
        _ => {}
    }
    page.push_str("\n---\n\n");
    page.push_str(t.reply.trim_end());
    page.push('\n');
    if t.reply_cut {
        page.push_str("\n[The reply is longer than this.]\n");
    }
    page
}

/// The file a task's page is kept in, below its bot's folder: its title,
/// and a mark of its intent so two tasks told the same keep apart.
pub(super) fn page_name(t: &afar::Task) -> String {
    let mark = horadric_core::lore::hash(t.intent.as_bytes()) & 0xffff;
    format!("{}-{mark:04x}.md", horadric_core::tasks::slug(&t.title))
}

/// What `horadric bot` is told when the bot took a task.
pub(super) fn taken_line(bot: &str, kind: Delivery, branch: &str) -> String {
    match kind {
        Delivery::Branch if !branch.is_empty() => {
            format!("{bot} took it. Its work goes to the branch {branch}.")
        }
        Delivery::Files => format!("{bot} took it. Its files come back with its reply."),
        _ => format!("{bot} took it."),
    }
}

/// A question to ask once the app is free: a menu is picked from inside
/// the app's borrow, and a question runs a loop that needs the app.
enum Composer {
    Task {
        cluster: String,
        bot: String,
        /// The project's path there, None for a home task.
        project: Option<String>,
        /// What the project is called, for the question.
        named: String,
        /// The project's (name, GitHub URL) to register on the bot first,
        /// when it has no copy yet.
        register: Option<(String, String)>,
        /// The branch a handed over session's work is on.
        base: Option<String>,
        /// What a handed over session's background is.
        context: Option<String>,
        /// What the question starts with.
        initial: String,
    },
    Say {
        cluster: String,
        bot: String,
        intent: String,
        title: String,
    },
    /// The schedule form: a new one, or `editing` changed.
    Schedule {
        cluster: Option<String>,
        bot: String,
        /// The project's path there, None for the bot's home.
        project: Option<String>,
        named: String,
        /// The project's (name, GitHub URL) to register on the bot first.
        register: Option<(String, String)>,
        editing: Option<afar::Schedule>,
    },
    /// Asks before a schedule is removed.
    Unschedule {
        bot: String,
        id: String,
        name: String,
    },
    /// Asks before a sensor is removed.
    Unsensor {
        bot: String,
        id: String,
        name: String,
    },
    /// Asks before closing a task still at work, or every finished one
    /// when `intent` is None.
    Close {
        bot: String,
        intent: Option<String>,
        title: String,
        count: usize,
    },
}

thread_local! {
    static ASKING: RefCell<Vec<Composer>> = const { RefCell::new(Vec::new()) };
}

/// Asks `c` from the message loop, after the pick that led here returned.
fn ask_later(c: Composer) {
    if crate::acting::armed() {
        return crate::acting::later(move || compose(c));
    }
    ASKING.with(|a| a.borrow_mut().push(c));
    // A thread timer: its callback runs from the loop itself, outside
    // every window procedure and so outside the app's borrow.
    unsafe {
        SetTimer(None, 0, 10, Some(asking));
    }
}

unsafe extern "system" fn asking(_: HWND, _: u32, id: usize, _: u32) {
    let _ = KillTimer(None, id);
    let due = ASKING.with(|a| std::mem::take(&mut *a.borrow_mut()));
    crate::acting::aside(|| due.into_iter().for_each(compose));
}

fn compose(c: Composer) {
    match c {
        Composer::Task {
            cluster,
            bot,
            project,
            named,
            register,
            base,
            context,
            initial,
        } => {
            let name = crate::project::brother_name(&bot);
            let repo = project.is_some() || register.is_some();
            let prompt = match (&base, repo) {
                (Some(base), _) => format!(
                    "{name} takes it over in {named} from the branch {base}, on a branch \
                     of its own, and pushes that branch when its turn ends. The session \
                     here is left as it is."
                ),
                (None, true) => format!(
                    "{name} works on it in {named}, on a branch of its own, and \
                     pushes that branch when its turn ends."
                ),
                (None, false) => format!(
                    "{name} works on it in its own home and sends back its reply \
                     and the files it wrote."
                ),
            };
            let question = ask::Ask {
                title: if base.is_some() {
                    "Hand to the bot"
                } else {
                    "Give the bot a task"
                },
                prompt: &prompt,
                initial: &initial,
                placeholder: "What should be done?",
                verb: "send it",
                notes: true,
                secret: false,
                pick: None,
            };
            let Some(a) = ask_beside(Some(&cluster), &question) else {
                return;
            };
            let text = prompt_of(&a.text, &a.notes);
            if text.is_empty() {
                return;
            }
            with_app(|app| {
                let given = match &register {
                    Some((named, url)) => {
                        let w = Waiting {
                            prompt: text.clone(),
                            base: base.clone(),
                            context: context.clone(),
                            at: unix_now(),
                            schedule: None,
                        };
                        app.bot_register(&bot, named, url, w).map(|()| true)
                    }
                    None => app.bot_give_handed(
                        &bot,
                        project.as_deref(),
                        &text,
                        base.as_deref(),
                        context.as_deref(),
                    ),
                };
                match given {
                    Ok(true) => {}
                    Ok(false) => app.toasts.show(
                        Kind::Info,
                        &name,
                        "Out of reach now. The task is sent when it links again.",
                    ),
                    Err(why) => app.toasts.show(Kind::Failed, &name, &why),
                }
            });
        }
        Composer::Say {
            cluster,
            bot,
            intent,
            title,
        } => {
            let question = ask::Ask {
                title: "Say more",
                prompt: &format!("More words for \"{title}\". It works on from where it ended."),
                initial: "",
                placeholder: "What else?",
                verb: "send it",
                notes: true,
                secret: false,
                pick: None,
            };
            let Some(a) = ask_beside(Some(&cluster), &question) else {
                return;
            };
            let text = prompt_of(&a.text, &a.notes);
            if text.is_empty() {
                return;
            }
            with_app(|app| {
                if let Err(why) = app.bot_tell(&bot, afar::say_message(&intent, &text)) {
                    let name = crate::project::brother_name(&bot);
                    app.toasts.show(Kind::Failed, &name, &why);
                }
            });
        }
        Composer::Schedule {
            cluster,
            bot,
            project,
            named,
            register,
            editing,
        } => compose_schedule(cluster, bot, project, named, register, editing),
        Composer::Unschedule { bot, id, name } => {
            let shown = with_app(|app| app.bot_name(&bot)).unwrap_or_default();
            let pressed = super::super::ask(&Dialog {
                tone: Tone::Warning,
                title: "Remove this schedule?",
                text: &unschedule_text(&name, &shown),
                buttons: &["Remove", "Keep"],
                default: 1,
                check: None,
            });
            if pressed != Some(0) {
                return;
            }
            with_app(|app| {
                if let Err(why) = app.bot_schedule_tell(&bot, afar::schedule_remove_message(&id)) {
                    app.toasts.show(Kind::Failed, &shown, &why);
                }
            });
        }
        Composer::Unsensor { bot, id, name } => {
            let shown = with_app(|app| app.bot_name(&bot)).unwrap_or_default();
            let pressed = super::super::ask(&Dialog {
                tone: Tone::Warning,
                title: "Remove this sensor?",
                text: &unsensor_text(&name, &shown),
                buttons: &["Remove", "Keep"],
                default: 1,
                check: None,
            });
            if pressed != Some(0) {
                return;
            }
            with_app(|app| {
                if let Err(why) = app.bot_sensor_tell(&bot, afar::sensor_remove_message(&id)) {
                    app.toasts.show(Kind::Failed, &shown, &why);
                }
            });
        }
        Composer::Close {
            bot,
            intent,
            title,
            count,
        } => {
            let name = with_app(|app| app.bot_name(&bot)).unwrap_or_default();
            let text = close_dialog_text(intent.as_ref().map(|_| title.as_str()), count, &name);
            let pressed = super::super::ask(&Dialog {
                tone: Tone::Warning,
                title: if intent.is_some() {
                    "Stop and close this task?"
                } else {
                    "Close finished tasks?"
                },
                text: &text,
                buttons: &["Close", "Keep"],
                default: 1,
                check: None,
            });
            if pressed != Some(0) {
                return;
            }
            let msg = match &intent {
                Some(intent) => afar::close_message(intent),
                None => afar::close_finished_message(),
            };
            with_app(|app| {
                if let Err(why) = app.bot_close(&bot, msg) {
                    app.toasts.show(Kind::Failed, &name, &why);
                }
            });
        }
    }
}

/// Asks beside cluster `key` as the app's own questions do, with the
/// notes filled in.
fn ask_noted(key: Option<&str>, question: &ask::Ask, notes: &str) -> Option<ask::Answer> {
    let (shared, beside) = with_app(|app| {
        let beside = (key.and_then(|k| app.clusters.iter().find(|c| c.key == k))).map(|c| c.hwnd);
        (std::rc::Rc::clone(&app.shared), beside)
    })?;
    ask::ask_with_notes(shared, beside, question, notes)
}

/// The schedule form, in two questions as the task composer asks: its
/// name and what to do, then when.
fn compose_schedule(
    cluster: Option<String>,
    bot: String,
    project: Option<String>,
    named: String,
    register: Option<(String, String)>,
    editing: Option<afar::Schedule>,
) {
    let name = crate::project::brother_name(&bot);
    let place = if project.is_some() || register.is_some() {
        format!("in {named}")
    } else {
        "in its own home".to_string()
    };
    let what = ask::Ask {
        title: if editing.is_some() {
            "Edit schedule"
        } else {
            "New schedule"
        },
        prompt: &format!(
            "{name} starts this as a task by itself, {place}, on the rhythm you give next. \
             Name it, and say in the notes what to do."
        ),
        initial: editing.as_ref().map_or("", |s| s.name.as_str()),
        placeholder: "Name it",
        verb: "next",
        notes: true,
        secret: false,
        pick: None,
    };
    let notes = editing.as_ref().map_or("", |s| s.prompt.as_str());
    let Some(a) = ask_noted(cluster.as_deref(), &what, notes) else {
        return;
    };
    let Some((title, prompt)) = schedule_words(&a.text, &a.notes) else {
        return;
    };
    let tz = match &editing {
        Some(s) if !s.tz.is_empty() => s.tz.clone(),
        _ => pc_zone(),
    };
    let suggest = |typed: &str| {
        (rhythm_suggestions(typed).into_iter())
            .map(|(label, value)| ask::Suggestion {
                label,
                detail: String::new(),
                value,
            })
            .collect()
    };
    let check = |typed: &str| afar::parse_rhythm(typed).err();
    let pick = ask::Pick {
        suggest: &suggest,
        check: &check,
        browse: false,
        glyph: '\u{E823}',
        paths: false,
    };
    let initial = editing.as_ref().map(|s| afar::rhythm_input(&s.when));
    let when = ask::Ask {
        title: "When",
        prompt: &format!("When {name} starts \"{title}\", in the time of {tz}."),
        initial: initial.as_deref().unwrap_or(""),
        placeholder: "weekdays 07:30",
        verb: "save it",
        notes: false,
        secret: false,
        pick: Some(&pick),
    };
    let Some(a) = ask_noted(cluster.as_deref(), &when, "") else {
        return;
    };
    let draft = afar::ScheduleDraft {
        id: editing.as_ref().map(|s| s.id.clone()),
        name: title,
        when: match afar::parse_rhythm(&a.text) {
            Ok(w) => w,
            Err(why) => {
                with_app(|app| app.toasts.show(Kind::Failed, &name, &why));
                return;
            }
        },
        tz,
        prompt,
        project: project.clone(),
        on: editing.as_ref().map(|s| s.on),
    };
    with_app(|app| {
        let sent = match &register {
            Some((named, url)) => {
                let w = Waiting {
                    prompt: String::new(),
                    base: None,
                    context: None,
                    at: unix_now(),
                    schedule: Some(draft),
                };
                app.bot_register(&bot, named, url, w)
            }
            None => app.bot_schedule_tell(&bot, afar::schedule_message(&draft)),
        };
        if let Err(why) = sent {
            app.toasts.show(Kind::Failed, &name, &why);
        }
    });
}

/// This PC's time zone as a bot on Linux names it.
fn pc_zone() -> String {
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ};
    let mut buf = [0u16; 128];
    let mut size = std::mem::size_of_val(&buf) as u32;
    let read = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            &HSTRING::from("SYSTEM\\CurrentControlSet\\Control\\TimeZoneInformation"),
            &HSTRING::from("TimeZoneKeyName"),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    let windows = (read.is_ok()).then(|| {
        let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        String::from_utf16_lossy(&buf[..len])
    });
    afar::pc_zone(windows.as_deref(), crate::questlog::utc_offset(unix_now()))
}

/// What a session handed to the bot brings to its task.
struct Handed {
    /// The branch its work is on, which the bot's starts from.
    base: String,
    context: String,
    /// What the composer starts with, for the human to edit.
    initial: String,
}

/// The first line git printed in `dir`, None when it failed or printed
/// nothing. Only for questions git answers from the disk at once.
fn git_line(dir: &Path, args: &[&str]) -> Option<String> {
    // See `horadric_memory::reach::standing` for why this comes first.
    crate::folders::reachable(dir).ok()?;
    let mut cmd = Command::new("git");
    cmd.args(args)
        .current_dir(dir)
        .creation_flags(CREATE_NO_WINDOW);
    let out = crate::quick::output(&mut cmd, crate::worktree::ASK_LIMIT).ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    let line = text.lines().next()?.trim();
    (out.status.success() && !line.is_empty()).then(|| line.to_string())
}

/// Runs git in `dir` for at most `limit`, never asking for a password:
/// what it printed, or what it said when it failed.
fn git_for(dir: &Path, args: &[&str], limit: Duration) -> Result<String, String> {
    // See `horadric_memory::reach::standing` for why this comes first.
    crate::folders::reachable(dir)?;
    let mut child = Command::new("git")
        .args(args)
        .current_dir(dir)
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(|e| format!("cannot run git: {e}"))?;
    let read = |pipe: Option<Box<dyn std::io::Read + Send>>| {
        std::thread::spawn(move || {
            let mut out = Vec::new();
            if let Some(mut pipe) = pipe {
                let _ = pipe.read_to_end(&mut out);
            }
            String::from_utf8_lossy(&out).trim().to_string()
        })
    };
    let out = read(child.stdout.take().map(|p| Box::new(p) as _));
    let err = read(child.stderr.take().map(|p| Box::new(p) as _));
    let start = std::time::Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if start.elapsed() < limit => std::thread::sleep(Duration::from_millis(200)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!(
                    "git {} took longer than {} seconds",
                    args[0],
                    limit.as_secs()
                ));
            }
        }
    };
    let (out, err) = (
        out.join().unwrap_or_default(),
        err.join().unwrap_or_default(),
    );
    if status.success() {
        Ok(out)
    } else {
        Err(if err.is_empty() { out } else { err })
    }
}

/// Fetches `branch` from `origin` into the repository at `dir` and puts
/// it in a worktree beside the project: added when there is none, moved
/// on when its work is all on the remote. Never forced, and the human's
/// own checkout is never touched. The worktree's folder, and why it was
/// left as it was when it was.
fn pull_branch(dir: &Path, branch: &str) -> Result<(PathBuf, Option<String>), String> {
    let place =
        crate::worktree::main_tree(dir).ok_or("The project is not a git repository here.")?;
    let top = Path::new(&place.top);
    git_for(top, &["fetch", "origin", branch], FETCH_FOR)?;
    let remote = format!("refs/remotes/origin/{branch}");
    let folder = PathBuf::from(afar::pull_folder(&place.top, branch));
    if !folder.exists() {
        let local = format!("refs/heads/{branch}");
        let has = git_for(top, &["show-ref", "--verify", "--quiet", &local], FETCH_FOR).is_ok();
        let path = folder.to_string_lossy();
        let args: Vec<&str> = if has {
            vec!["worktree", "add", &path, branch]
        } else {
            vec!["worktree", "add", "--track", "-b", branch, &path, &remote]
        };
        git_for(top, &args, FETCH_FOR)?;
    }
    // A folder of that name the human switched to another branch is
    // theirs: moving it on would move that branch instead.
    let held = git_line(&folder, &["rev-parse", "--abbrev-ref", "HEAD"]);
    if held.as_deref() != Some(branch) {
        let on = held.unwrap_or_else(|| "no branch".into());
        return Ok((
            folder,
            Some(format!("It has {on} checked out, so it was left as it is.")),
        ));
    }
    // The branch here may hold commits of the human's not pushed yet, or
    // changes not committed: then it is left for them to pull themselves.
    let note = git_for(&folder, &["merge", "--ff-only", &remote], FETCH_FOR)
        .err()
        .map(|why| {
            let why = why.lines().next().unwrap_or("").trim().to_string();
            format!("It was not moved on to the bot's newest commit: {why}")
        });
    Ok((folder, note))
}

fn millis_now() -> u64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

/// The folder the pages of bot `key`'s tasks are kept in, for the
/// stage's view, which reads from disk.
fn pages(key: &str) -> Option<PathBuf> {
    let mark = horadric_core::lore::hash(key.as_bytes());
    Some(
        horadric_hooks::state_dir()?
            .join("bot-replies")
            .join(format!("{mark:016x}")),
    )
}

fn keep_page(dir: &Path, rel: &str, text: &str) -> bool {
    std::fs::create_dir_all(dir).is_ok() && std::fs::write(dir.join(rel), text).is_ok()
}

/// Writes the answer to wish `id` where `horadric bot` waits for it.
fn answer(id: &str, ok: bool, text: &str) {
    let Some(dir) = horadric_hooks::state_dir() else {
        return;
    };
    let granted = Granted {
        ok,
        text: text.to_string(),
    };
    let Ok(body) = serde_json::to_string(&granted) else {
        return;
    };
    let path = dir.join(afar::INBOX).join(format!("{id}{}", afar::ANSWER));
    if let Err(e) = std::fs::write(&path, body) {
        eprintln!("horadric: cannot answer `horadric bot`: {e}");
    }
}

/// A wish of `horadric bot` put to the human and not yet answered.
pub(super) struct Asked {
    id: String,
    wish: Wish,
    at: u64,
    /// The thread whose box asks, 0 until it shows, so a lapsed box can
    /// be taken off the screen.
    thread: Arc<AtomicU32>,
}

/// Whether a wish from the inbox waits for the human's yes: the rule is
/// [`Wish::asks_first`], shared with `bot_cli.rs` so the typer is told.
pub(super) fn asks_first(wish: &Wish) -> bool {
    wish.asks_first()
}

/// What the box says of `wish`, its text cut to what can be read at once.
pub(super) fn asked_text(wish: &Wish) -> String {
    let cut = |text: &str| {
        let mut shown: String = text.chars().take(ASK_SHOWS).collect();
        if text.chars().count() > ASK_SHOWS {
            shown.push_str("...");
        }
        shown
    };
    let wants = match wish {
        Wish::Task { prompt, .. } => format!("give the bot a task: {}", cut(prompt)),
        Wish::Say { task, text, .. } => {
            format!("say to the bot's task \"{}\": {}", cut(task), cut(text))
        }
        Wish::Stop { task, .. } => format!("stop the bot's task \"{}\"", cut(task)),
        Wish::Hold { hold: true, .. } => "hold the bot".into(),
        Wish::Hold { hold: false, .. } => "let the held bot work again".into(),
        Wish::Close { task, .. } => {
            format!(
                "close the bot's task \"{}\", stopping it if it works",
                cut(task)
            )
        }
        Wish::CloseFinished { .. } => "close the bot's finished tasks".into(),
        Wish::ScheduleAdd {
            name,
            rhythm,
            prompt,
            ..
        } => format!(
            "make the bot a schedule \"{}\" ({}): {}",
            cut(name),
            cut(rhythm),
            cut(prompt)
        ),
        Wish::ScheduleRemove { schedule, .. } => {
            format!("remove the bot's schedule \"{}\"", cut(schedule))
        }
        Wish::ScheduleRun { schedule, .. } => {
            format!("run the bot's schedule \"{}\" now", cut(schedule))
        }
        Wish::ScheduleSwitch {
            schedule, enable, ..
        } => format!(
            "switch the bot's schedule \"{}\" {}",
            cut(schedule),
            if *enable { "on" } else { "off" }
        ),
    };
    format!("A program on this PC wants to {wants}.\n\nSend it?")
}

/// What asking for a new session in a cluster comes to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Fresh {
    /// Not a bot's cluster: a session starts as anywhere else.
    Plain,
    /// A bot this PC controls: the task composer, as a bot refuses a
    /// plain session and takes work only as tasks.
    Task,
    /// A bot this PC only watches: nothing it could be given.
    Watched,
}

/// What a new session asked for in cluster `key` comes to. `bot` gives,
/// for the brother a key names, whether this PC controls it when it is a
/// bot, and None when it is no bot or not joined.
pub(crate) fn fresh(key: &str, bot: impl Fn(&str) -> Option<bool>) -> Fresh {
    match afar::split_key(key).and_then(|(brother, _)| bot(brother)) {
        None => Fresh::Plain,
        Some(true) => Fresh::Task,
        Some(false) => Fresh::Watched,
    }
}

/// Answers to the boxes, by token: yes or no.
static SAID: Mutex<Vec<(u64, bool)>> = Mutex::new(Vec::new());

fn said(token: u64, yes: bool) {
    SAID.lock()
        .unwrap_or_else(|e| e.into_inner())
        .push((token, yes));
}

/// Puts `text` to the human on a thread of its own, so nothing waits on
/// the click; the answer is taken at the next check. OK and Cancel with
/// Cancel the default, as the Town Portal's box: stray typing in a
/// session can then only refuse.
fn show_ask(token: u64, text: String, thread: Arc<AtomicU32>) {
    let spawned = std::thread::Builder::new()
        .name("bot-ask".into())
        .spawn(move || {
            thread.store(unsafe { GetCurrentThreadId() }, Ordering::SeqCst);
            let yes = unsafe {
                MessageBoxW(
                    None,
                    &HSTRING::from(text),
                    &HSTRING::from("Horadric bot"),
                    MB_OKCANCEL | MB_ICONQUESTION | MB_DEFBUTTON2 | MB_TOPMOST,
                )
            } == IDOK;
            said(token, yes);
        });
    if spawned.is_err() {
        said(token, false);
    }
}

/// Presses Cancel on the box of `thread`.
fn cancel_box(thread: u32) {
    unsafe extern "system" fn press(hwnd: HWND, _: LPARAM) -> BOOL {
        let _ = PostMessageW(
            Some(hwnd),
            WM_COMMAND,
            WPARAM(IDCANCEL.0 as usize),
            LPARAM(0),
        );
        true.into()
    }
    if thread != 0 {
        unsafe {
            let _ = EnumThreadWindows(thread, Some(press), LPARAM(0));
        }
    }
}

impl App {
    /// The name of bot `key`, as shown.
    fn bot_name(&self, key: &str) -> String {
        self.far
            .peers
            .get(key)
            .map_or_else(|| crate::project::brother_name(key), |p| p.name.clone())
    }

    /// Whether brother `key` answers now.
    fn bot_up(&self, key: &str) -> bool {
        self.far
            .peers
            .get(key)
            .is_some_and(|p| p.via.is_some() && p.client.ready())
    }

    /// Why this PC cannot act on bot `key`, None when it can: only a
    /// brother that said it is a bot, and lets this PC control it.
    fn bot_refusal(&self, key: &str) -> Option<String> {
        let name = self.bot_name(key);
        match self.far.peers.get(key) {
            None => Some(format!("{name} is not joined to this PC.")),
            Some(p) if !p.bot => Some(format!("{name} takes no tasks.")),
            Some(p) if !p.control => Some(format!("{name} lets this PC watch, not act.")),
            Some(_) => None,
        }
    }

    /// Whether tile `id` is a failed task's that an earlier run told of.
    pub(in crate::app) fn bot_failure_told(&self, id: &str) -> bool {
        self.far.bot.failures_told.contains(id)
    }

    /// A bot's own tile, then its sessions with its tasks worked in, as
    /// its tiles show them: see [`afar::bot_tiles`]. Any other brother's
    /// list as it is.
    pub(super) fn bot_tiles(&self, key: &str, list: &[afar::Entry]) -> Vec<afar::Entry> {
        let Some(p) = self.far.peers.get(key).filter(|p| p.bot) else {
            return list.to_vec();
        };
        let name_of = |path: &str| {
            p.projects
                .iter()
                .find(|(at, _)| at == path)
                .map(|(_, name)| name.clone())
        };
        afar::bot_tiles(&p.name, list, &p.tasks, &name_of, unix_now())
    }

    /// Whether tile `id` is a bot's own tile, and the bot's key if so.
    fn bot_own_tile(&self, id: &str) -> Option<String> {
        let key = self.far_brother_key(id)?;
        let own = afar::remote_id(id, &key).is_some_and(afar::is_bot_tile);
        (own && self.far.peers.get(&key).is_some_and(|p| p.bot)).then_some(key)
    }

    /// The bot and the task a brother's tile `id` stands for.
    fn bot_task_of(&self, id: &str) -> Option<(String, Option<afar::Task>)> {
        let key = self.far_brother_key(id)?;
        let p = self.far.peers.get(&key).filter(|p| p.bot)?;
        let task = afar::remote_id(id, &key)
            .and_then(|remote| afar::tile_task(&p.tasks.list, remote))
            .cloned();
        Some((key, task))
    }

    /// The menu of bot's tile `id`: `items` with the bot's lines for a
    /// session's tile, and a menu of its own for a task's own tile. None
    /// for a tile of a brother that is no bot.
    pub(super) fn bot_menu(
        &self,
        id: &str,
        items: Vec<Item>,
        open: usize,
        hide: Item,
    ) -> Option<Vec<Item>> {
        let (key, task) = self.bot_task_of(id)?;
        let p = self.far.peers.get(&key)?;
        let offer = Offer {
            up: self.bot_up(&key),
            control: p.control,
            hold: p.tasks.hold,
            usage: p.tasks.usage,
            cowork: p.cowork,
            task: task.as_ref(),
        };
        if afar::remote_id(id, &key).is_some_and(afar::is_bot_tile) {
            let cluster = self.project_of(id).unwrap_or_default();
            let more = self.bot_cluster_lines(&cluster);
            return Some(bot_tile_menu(&p.name, &offer, open, more, hide));
        }
        let own = afar::remote_id(id, &key).is_some_and(afar::is_task_tile);
        Some(if own {
            own_tile(&p.name, &offer, open, hide)
        } else {
            with_lines(items, &offer)
        })
    }

    /// Acts on a pick of the bot's lines on tile `id`; false for any
    /// other pick.
    pub(super) fn bot_picked(&mut self, id: &str, picked: usize) -> bool {
        // The bot's own tile holds the cluster menu's bot lines.
        if self.bot_own_tile(id).is_some() {
            let cluster = self.project_of(id).unwrap_or_default();
            return self.bot_cluster_picked(&cluster, picked);
        }
        if !matches!(
            picked,
            BOT_TASK | BOT_HOLD | TASK_SAY | TASK_STOP | PULL_BOT | TASK_CLOSE
        ) {
            return false;
        }
        let Some((key, task)) = self.bot_task_of(id) else {
            return true;
        };
        let cluster = self.project_of(id).unwrap_or_default();
        let told = match (picked, task) {
            (BOT_TASK, _) => {
                self.bot_compose(&cluster);
                Ok(())
            }
            (BOT_HOLD, _) => self.bot_flip_hold(&key),
            (TASK_SAY, Some(t)) => {
                ask_later(Composer::Say {
                    cluster,
                    bot: key.clone(),
                    intent: t.intent,
                    title: t.title,
                });
                Ok(())
            }
            (TASK_STOP, Some(t)) => self.bot_tell(&key, afar::stop_message(&t.intent)),
            (TASK_CLOSE, Some(t)) if afar::close_asks(&t) => {
                ask_later(Composer::Close {
                    bot: key.clone(),
                    intent: Some(t.intent),
                    title: t.title,
                    count: 1,
                });
                Ok(())
            }
            (TASK_CLOSE, Some(t)) => self.bot_close(&key, afar::close_message(&t.intent)),
            (PULL_BOT, Some(t)) => {
                self.bot_pull(&key, &t);
                Ok(())
            }
            _ => Ok(()),
        };
        if let Err(why) = told {
            let name = self.bot_name(&key);
            self.toasts.show(Kind::Failed, &name, &why);
        }
        true
    }

    /// Asks bot `key` to hold while it is free, and to go on while
    /// anything holds it.
    fn bot_flip_hold(&mut self, key: &str) -> Result<(), String> {
        let on = (self.far.peers.get(key)).is_some_and(|p| hold_pick(p.tasks.hold, p.tasks.usage));
        self.bot_tell(key, afar::hold_message(on))
    }

    /// The bot's lines on the menu of cluster `cluster`, since a bot with
    /// no tile yet has no other way to be given work. Empty for a cluster
    /// of a brother that is no bot.
    pub(in crate::app) fn bot_cluster_lines(&self, cluster: &str) -> Vec<Item> {
        let Some((key, _)) = afar::split_key(cluster) else {
            return Vec::new();
        };
        let Some(p) = self.far.peers.get(key).filter(|p| p.bot) else {
            return Vec::new();
        };
        let offer = Offer {
            up: self.bot_up(key),
            control: p.control,
            hold: p.tasks.hold,
            usage: p.tasks.usage,
            cowork: p.cowork,
            task: None,
        };
        let mut items = lines(&offer);
        items.extend(close_done_line(&offer, &p.tasks.list));
        let change = schedules_change(&offer, p.schedules);
        let now = unix_now();
        let offset = crate::questlog::utc_offset(now);
        items.extend(schedules_line(
            &p.tasks.schedules,
            change,
            p.schedules,
            now,
            offset,
        ));
        if change {
            items.push(Item::action(NEW_SCHEDULE, "New schedule\u{2026}"));
        }
        let sensing = schedules_change(&offer, p.sensors);
        items.extend(sensors_line(
            &p.tasks.sensors,
            sensing,
            p.sensors,
            now,
            offset,
        ));
        items
    }

    /// Acts on a pick of [`App::bot_cluster_lines`]; false for any other.
    pub(in crate::app) fn bot_cluster_picked(&mut self, cluster: &str, picked: usize) -> bool {
        let Some((key, _)) = afar::split_key(cluster) else {
            return false;
        };
        let key = key.to_string();
        let told = match picked {
            BOT_TASK => {
                self.bot_compose(cluster);
                Ok(())
            }
            BOT_HOLD => self.bot_flip_hold(&key),
            NEW_SCHEDULE => {
                let project = afar::split_key(cluster).map_or("", |(_, project)| project);
                let path = (self.far.peers.get(&key))
                    .and_then(|p| afar::project_path(&p.projects, project))
                    .map(str::to_string);
                ask_later(Composer::Schedule {
                    cluster: Some(cluster.to_string()),
                    bot: key.clone(),
                    project: path,
                    named: project.to_string(),
                    register: None,
                    editing: None,
                });
                Ok(())
            }
            picked if schedule_pick(picked).is_some() => {
                let (row, act) = schedule_pick(picked).unwrap_or((0, SchedAct::Run));
                self.bot_schedule_act(cluster, &key, row, act)
            }
            picked if sensor_pick(picked).is_some() => {
                let (row, act) = sensor_pick(picked).unwrap_or((0, SensorAct::Run));
                self.bot_sensor_act(&key, row, act)
            }
            CLOSE_DONE => {
                let count = (self.far.peers.get(&key)).map_or(0, |p| {
                    p.tasks.list.iter().filter(|t| afar::finished(t)).count()
                });
                ask_later(Composer::Close {
                    bot: key.clone(),
                    intent: None,
                    title: String::new(),
                    count,
                });
                Ok(())
            }
            _ => return false,
        };
        if let Err(why) = told {
            let name = self.bot_name(&key);
            self.toasts.show(Kind::Failed, &name, &why);
        }
        true
    }

    /// Does `act` to the schedule in row `row` of bot `key`'s list.
    fn bot_schedule_act(
        &mut self,
        cluster: &str,
        key: &str,
        row: usize,
        act: SchedAct,
    ) -> Result<(), String> {
        let p = self.far.peers.get(key).ok_or("The bot is gone.")?;
        let s = p
            .tasks
            .schedules
            .get(row)
            .cloned()
            .ok_or("The schedule is gone.")?;
        match act {
            SchedAct::Switch => {
                let mut d = s.draft();
                d.on = Some(!s.on);
                self.bot_schedule_tell(key, afar::schedule_message(&d))
            }
            SchedAct::Run => self.bot_schedule_tell(key, afar::schedule_run_message(&s.id)),
            SchedAct::Edit => {
                let project = s.project.clone().filter(|p| !p.is_empty());
                let name_of = |path: &str| {
                    (p.projects.iter().find(|(at, _)| at == path)).map(|(_, name)| name.clone())
                };
                let named = afar::task_project(project.as_deref().unwrap_or(""), &name_of);
                ask_later(Composer::Schedule {
                    cluster: Some(cluster.to_string()),
                    bot: key.to_string(),
                    project,
                    named,
                    register: None,
                    editing: Some(s),
                });
                Ok(())
            }
            SchedAct::Remove => {
                ask_later(Composer::Unschedule {
                    bot: key.to_string(),
                    id: s.id,
                    name: s.name,
                });
                Ok(())
            }
        }
    }

    /// Does `act` to the sensor in row `row` of bot `key`'s list.
    fn bot_sensor_act(&mut self, key: &str, row: usize, act: SensorAct) -> Result<(), String> {
        let p = self.far.peers.get(key).ok_or("The bot is gone.")?;
        let s = p
            .tasks
            .sensors
            .get(row)
            .cloned()
            .ok_or("The sensor is gone.")?;
        match act {
            SensorAct::Switch => {
                self.bot_sensor_tell(key, afar::sensor_switch_message(&s.id, !s.on))
            }
            SensorAct::Run => self.bot_sensor_tell(key, afar::sensor_run_message(&s.id)),
            SensorAct::Remove => {
                ask_later(Composer::Unsensor {
                    bot: key.to_string(),
                    id: s.id,
                    name: s.name,
                });
                Ok(())
            }
        }
    }

    /// Sends bot `key` one of the sensor messages, only when its hello
    /// said it runs them.
    fn bot_sensor_tell(&mut self, key: &str, msg: serde_json::Value) -> Result<(), String> {
        if !self.far.peers.get(key).is_some_and(|p| p.sensors) {
            return Err(format!(
                "{} runs no sensors: it needs a newer Horadric.",
                self.bot_name(key)
            ));
        }
        self.bot_tell(key, msg)
    }

    /// Sends bot `key` one of the schedule messages, only when its hello
    /// said it keeps them: an older bot would ignore it without a word.
    fn bot_schedule_tell(&mut self, key: &str, msg: serde_json::Value) -> Result<(), String> {
        if !self.far.peers.get(key).is_some_and(|p| p.schedules) {
            return Err(format!(
                "{} keeps no schedules: it needs a newer Horadric.",
                self.bot_name(key)
            ));
        }
        self.bot_tell(key, msg)
    }

    /// Asks for a task for the bot whose cluster `cluster` is: in that
    /// project when the bot lists a folder for it, else a home task.
    /// False when the cluster is no bot's.
    pub(super) fn bot_compose(&mut self, cluster: &str) -> bool {
        let Some((key, project)) = afar::split_key(cluster) else {
            return false;
        };
        let Some(p) = self.far.peers.get(key).filter(|p| p.bot) else {
            return false;
        };
        let path = afar::project_path(&p.projects, project).map(str::to_string);
        ask_later(Composer::Task {
            cluster: cluster.to_string(),
            bot: key.to_string(),
            project: path,
            named: project.to_string(),
            register: None,
            base: None,
            context: None,
            initial: String::new(),
        });
        true
    }

    /// Takes a new session asked for in cluster `cluster` when it is a
    /// bot's, which would refuse a plain one without a word: the task
    /// composer when this PC controls it, else a toast saying why. False
    /// when the cluster is no bot's, for the caller to start one.
    pub(in crate::app) fn bot_new(&mut self, cluster: &str) -> bool {
        let bot = |key: &str| self.far.peers.get(key).filter(|p| p.bot).map(|p| p.control);
        match fresh(cluster, bot) {
            Fresh::Plain => false,
            Fresh::Task => self.bot_compose(cluster),
            Fresh::Watched => {
                let key = afar::split_key(cluster).map_or("", |(key, _)| key);
                let name = self.bot_name(key);
                self.toasts.show(
                    Kind::Failed,
                    &name,
                    "It takes only tasks, and only from a machine that controls it.",
                );
                true
            }
        }
    }

    /// Gives bot `key` a task, under a fresh intent it is sent again
    /// with until the bot answers. `wish` is the `horadric bot` wish that
    /// asked, which is not kept for a bot out of reach. True when it
    /// went now, false when it waits for the link.
    pub(super) fn bot_give(
        &mut self,
        key: &str,
        project: Option<&str>,
        prompt: &str,
        model: Option<&str>,
        wish: Option<&str>,
    ) -> Result<bool, String> {
        self.bot_send(key, wish, &|intent| {
            afar::task_message(intent, project, prompt, model)
        })
    }

    /// Gives bot `key` a task as [`App::bot_give`] does, with what a
    /// handed over session adds: the branch to start from and its
    /// background.
    fn bot_give_handed(
        &mut self,
        key: &str,
        project: Option<&str>,
        prompt: &str,
        base: Option<&str>,
        context: Option<&str>,
    ) -> Result<bool, String> {
        self.bot_send(key, None, &|intent| {
            afar::handed_message(
                afar::task_message(intent, project, prompt, None),
                base,
                context,
            )
        })
    }

    /// Sends bot `key` the task `message` makes of a fresh intent, kept
    /// to be sent again until the bot answers.
    fn bot_send(
        &mut self,
        key: &str,
        wish: Option<&str>,
        message: &dyn Fn(&str) -> serde_json::Value,
    ) -> Result<bool, String> {
        if let Some(why) = self.bot_refusal(key) {
            return Err(why);
        }
        let up = self.bot_up(key);
        if wish.is_some() && !up {
            return Err(format!("{} is out of reach.", self.bot_name(key)));
        }
        let now = unix_now();
        self.far.bot.count += 1;
        let intent = afar::intent(millis_now(), self.far.bot.count);
        let msg = message(&intent);
        if let Some(p) = self.far.peers.get_mut(key) {
            p.asks.ask(&msg, now);
        }
        if let Some(wish) = wish {
            self.far
                .bot
                .wishes
                .insert(("task", intent), (wish.to_string(), now));
        }
        if up {
            self.far_send(key, msg);
        }
        Ok(up)
    }

    /// Sends bot `key` a message of the bot's that is not kept for a
    /// resend: a follow up, a stop, the hold.
    fn bot_tell(&mut self, key: &str, msg: serde_json::Value) -> Result<(), String> {
        if let Some(why) = self.bot_refusal(key) {
            return Err(why);
        }
        if !self.bot_up(key) {
            return Err(format!("{} is out of reach.", self.bot_name(key)));
        }
        self.far_send(key, msg);
        Ok(())
    }

    /// Sends bot `key` a `task_close`, only when its hello said it takes
    /// one: an older bot would ignore it without a word.
    fn bot_close(&mut self, key: &str, msg: serde_json::Value) -> Result<(), String> {
        if !self.far.peers.get(key).is_some_and(|p| p.cowork) {
            return Err(format!(
                "{} cannot close tasks: it needs a newer Horadric.",
                self.bot_name(key)
            ));
        }
        self.bot_tell(key, msg)
    }

    /// The link to bot `key` came up: every task it has not answered
    /// goes again, under the intent it went with.
    pub(super) fn bot_linked(&mut self, key: &str) {
        let send = match self.far.peers.get_mut(key) {
            Some(p) if p.bot => p.asks.again(unix_now(), true).0,
            _ => return,
        };
        for msg in send {
            self.far_send(key, msg);
        }
    }

    /// Takes what bot `key` said of its own. None for any other message;
    /// else whether tiles changed.
    pub(super) fn bot_heard(&mut self, key: &str, msg: &serde_json::Value) -> Option<bool> {
        if !self.far.peers.get(key).is_some_and(|p| p.bot) {
            return None;
        }
        match afar::hear_bot(msg)? {
            BotHeard::Tasks(tasks) => {
                let (list, taken) = {
                    let p = self.far.peers.get_mut(key)?;
                    let taken = p.asks.listed(&tasks);
                    p.tasks = tasks;
                    (p.list.clone(), taken)
                };
                let name = self.bot_name(key);
                for intent in taken {
                    self.bot_answer("task", &intent, true, &format!("{name} took it."));
                }
                // A close has no answer of its own: the task gone from the
                // list is the answer. A wish does not say its bot, so it is
                // answered once no bot lists the task.
                let listed = |intent: &str| {
                    (self.far.peers.values())
                        .any(|p| p.tasks.list.iter().any(|t| t.intent == intent))
                };
                let closed: Vec<String> = (self.far.bot.wishes.keys())
                    .filter(|(what, intent)| *what == "task_close" && !listed(intent))
                    .map(|(_, intent)| intent.clone())
                    .collect();
                for intent in closed {
                    self.bot_answer("task_close", &intent, true, &format!("Closed on {name}."));
                }
                let schedules = (self.far.peers.get(key))
                    .map(|p| p.tasks.schedules.clone())
                    .unwrap_or_default();
                let (done, left): (Vec<SchedWish>, Vec<SchedWish>) =
                    std::mem::take(&mut self.far.bot.scheduled)
                        .into_iter()
                        .partition(|w| w.bot == key && w.want.shown(&schedules));
                self.far.bot.scheduled = left;
                for w in done {
                    answer(&w.wish, true, &w.want.said(&name));
                }
                Some(self.far_sessions(key, &list))
            }
            BotHeard::Tasked {
                intent,
                kind,
                branch,
                ..
            } => {
                if let Some(p) = self.far.peers.get_mut(key) {
                    p.asks.settle(&intent);
                }
                let name = self.bot_name(key);
                self.bot_answer("task", &intent, true, &taken_line(&name, kind, &branch));
                self.bot_answer("task_say", &intent, true, &format!("Said to it on {name}."));
                self.bot_answer("task_stop", &intent, true, &format!("Stopped on {name}."));
                Some(false)
            }
            BotHeard::Projected { name, project, .. } => {
                let due = self
                    .far
                    .bot
                    .waiting
                    .remove(&(key.to_string(), name))
                    .unwrap_or_default();
                for w in due {
                    if let Some(mut d) = w.schedule {
                        d.project = Some(project.clone());
                        if let Err(why) = self.bot_schedule_tell(key, afar::schedule_message(&d)) {
                            let name = self.bot_name(key);
                            self.toasts.show(Kind::Failed, &name, &why);
                        }
                        continue;
                    }
                    let given = self.bot_give_handed(
                        key,
                        Some(&project),
                        &w.prompt,
                        w.base.as_deref(),
                        w.context.as_deref(),
                    );
                    if let Err(why) = given {
                        let name = self.bot_name(key);
                        self.toasts.show(Kind::Failed, &name, &why);
                    }
                }
                Some(false)
            }
            BotHeard::Refused { what, intent, text } => {
                let intent = intent.unwrap_or_default();
                if what == "task" {
                    if let Some(p) = self.far.peers.get_mut(key) {
                        p.asks.settle(&intent);
                    }
                }
                // The tasks held for the project go nowhere now.
                if what == "bot_project" {
                    self.far
                        .bot
                        .waiting
                        .remove(&(key.to_string(), intent.clone()));
                }
                let name = self.bot_name(key);
                let why = if text == "view only" {
                    format!("{name} lets this PC watch, not act.")
                } else {
                    text
                };
                // A wish is answered where it was made; the human's own
                // press is answered where they look.
                let mut wished = ["task", "task_say", "task_stop", "task_close"]
                    .into_iter()
                    .find(|w| *w == what)
                    .is_some_and(|w| self.bot_answer(w, &intent, false, &why));
                let scheduled = (self.far.bot.scheduled.iter())
                    .position(|w| w.bot == key && w.what == what && w.id == intent);
                if let Some(i) = scheduled {
                    let w = self.far.bot.scheduled.remove(i);
                    answer(&w.wish, false, &why);
                    wished = true;
                }
                if !wished {
                    self.toasts.show(Kind::Failed, &name, &why);
                }
                Some(false)
            }
            BotHeard::Reply { id, text } => {
                let shown = self.far.bot.replies.remove(&(key.to_string(), id))?;
                let task = self
                    .far
                    .peers
                    .get(key)?
                    .tasks
                    .list
                    .iter()
                    .find(|t| t.intent == shown.intent)
                    .cloned()?;
                let whole = afar::Task {
                    reply: text,
                    reply_cut: false,
                    ..task
                };
                let name = self.bot_name(key);
                if keep_page(&shown.dir, &shown.rel, &reply_page(&whole, &name)) {
                    // The same file again only reads the view anew.
                    self.open_view(&shown.cluster, &shown.dir, &shown.rel);
                }
                Some(false)
            }
        }
    }

    /// A click on a task's own tile: its reply on the stage, as a file of
    /// a brother is shown. False for any other tile.
    pub(super) fn bot_reveal(&mut self, id: &str) -> bool {
        if let Some(key) = self.bot_own_tile(id) {
            self.bot_show_tasks(id, &key);
            return true;
        }
        let Some(key) = self.far_brother_key(id) else {
            return false;
        };
        if !afar::remote_id(id, &key).is_some_and(afar::is_task_tile) {
            return false;
        }
        let Some((_, Some(task))) = self.bot_task_of(id) else {
            return true;
        };
        let (Some(cluster), Some(dir)) = (self.project_of(id), pages(&key)) else {
            return true;
        };
        let rel = page_name(&task);
        let name = self.bot_name(&key);
        if !keep_page(&dir, &rel, &reply_page(&task, &name)) {
            return true;
        }
        self.open_view(&cluster, &dir, &rel);
        // The list carries a long reply cut; the whole is asked for by
        // its session, while there is one to ask about.
        if task.reply_cut && !task.id.is_empty() && self.bot_up(&key) {
            self.far.bot.replies.insert(
                (key.clone(), task.id.clone()),
                Shown {
                    cluster,
                    dir,
                    rel,
                    intent: task.intent.clone(),
                },
            );
            self.far_send(&key, json!({"t": "reply", "id": task.id}));
        }
        true
    }

    /// A click on the bot's own tile `id`: its tasks as they stand, on the
    /// stage as a task's reply is shown.
    fn bot_show_tasks(&mut self, id: &str, key: &str) {
        let Some(p) = self.far.peers.get(key) else {
            return;
        };
        let name_of = |path: &str| {
            (p.projects.iter().find(|(at, _)| at == path)).map(|(_, name)| name.clone())
        };
        let text = tasks_page(&p.name, &p.tasks, &name_of, unix_now());
        let (Some(cluster), Some(dir)) = (self.project_of(id), pages(key)) else {
            return;
        };
        if keep_page(&dir, TASKS_PAGE, &text) {
            self.open_view(&cluster, &dir, TASKS_PAGE);
        }
    }

    /// At every check: tasks not answered go again or are given up, the
    /// wishes of `horadric bot` are taken, and the board is kept.
    pub(super) fn bot_tick(&mut self) {
        let now = unix_now();
        let keys: Vec<String> = self
            .far
            .peers
            .iter()
            .filter(|(_, p)| p.bot && !p.asks.is_empty())
            .map(|(k, _)| k.clone())
            .collect();
        for key in keys {
            let up = self.bot_up(&key);
            let Some(p) = self.far.peers.get_mut(&key) else {
                continue;
            };
            let (send, lapsed) = p.asks.again(now, false);
            // Down, nothing goes: the hello of the next link sends all.
            for msg in send.into_iter().filter(|_| up) {
                self.far_send(&key, msg);
            }
            let name = self.bot_name(&key);
            for a in lapsed {
                let why = format!("{name} never answered, so the task was not given.");
                if !self.bot_answer("task", &a.intent, false, &why) {
                    self.toasts.show(Kind::Failed, &name, &why);
                }
            }
        }
        self.far
            .bot
            .wishes
            .retain(|_, (_, at)| now.saturating_sub(*at) < ANSWER_FOR.as_secs());
        (self.far.bot.scheduled).retain(|w| now.saturating_sub(w.at) < ANSWER_FOR.as_secs());
        self.bot_projects_lapse(now);
        self.bot_pulled();
        self.bot_asked(now);
        self.bot_inbox();
        self.bot_board();
    }

    /// Answers the wish that waits on `what` of the task of `intent`.
    /// False when none does.
    fn bot_answer(&mut self, what: &'static str, intent: &str, ok: bool, text: &str) -> bool {
        match self.far.bot.wishes.remove(&(what, intent.to_string())) {
            Some((id, _)) => {
                answer(&id, ok, text);
                true
            }
            None => false,
        }
    }

    /// Takes the wishes `horadric bot` left since the last check.
    fn bot_inbox(&mut self) {
        let Some(dir) = horadric_hooks::state_dir().map(|d| d.join(afar::INBOX)) else {
            return;
        };
        let Ok(files) = std::fs::read_dir(&dir) else {
            return;
        };
        for f in files.flatten() {
            let path = f.path();
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            let age = f
                .metadata()
                .and_then(|m| m.modified())
                .ok()
                .and_then(|at| at.elapsed().ok())
                .unwrap_or_default();
            if name.ends_with(afar::ANSWER) {
                // One nobody came back for.
                if age > ANSWER_FOR {
                    let _ = std::fs::remove_file(&path);
                }
                continue;
            }
            let Some(id) = name.strip_suffix(".json") else {
                continue;
            };
            let text = std::fs::read_to_string(&path).unwrap_or_default();
            let _ = std::fs::remove_file(&path);
            if age.as_secs() > afar::WISH_FOR {
                continue;
            }
            match serde_json::from_str::<Wish>(&text) {
                Ok(wish) if asks_first(&wish) => self.bot_ask(id, wish),
                Ok(wish) => {
                    if let Err(why) = self.bot_wish(id, wish) {
                        answer(id, false, &why);
                    }
                }
                Err(e) => answer(id, false, &format!("The wish does not read: {e}")),
            }
        }
    }

    /// Puts wish `id` to the human. One box at a time, so a program that
    /// floods the inbox cannot bury the screen in them.
    fn bot_ask(&mut self, id: &str, wish: Wish) {
        if !self.far.bot.asked.is_empty() {
            eprintln!("horadric: bot wish {id} deleted, another waits for a yes");
            answer(
                id,
                false,
                "Another wish waits for a yes on the PC. Ask again once it is answered.",
            );
            return;
        }
        self.far.bot.asks += 1;
        let token = self.far.bot.asks;
        let thread = Arc::new(AtomicU32::new(0));
        show_ask(token, asked_text(&wish), thread.clone());
        self.far.bot.asked.insert(
            token,
            Asked {
                id: id.to_string(),
                wish,
                at: unix_now(),
                thread,
            },
        );
    }

    /// Carries out the wishes the human said yes to, and throws away the
    /// ones refused or left unanswered too long.
    fn bot_asked(&mut self, now: u64) {
        let answers = std::mem::take(&mut *SAID.lock().unwrap_or_else(|e| e.into_inner()));
        for (token, yes) in answers {
            // A box already given up on: its wish is gone.
            let Some(a) = self.far.bot.asked.remove(&token) else {
                continue;
            };
            if yes {
                if let Err(why) = self.bot_wish(&a.id, a.wish) {
                    answer(&a.id, false, &why);
                }
            } else {
                eprintln!("horadric: bot wish {} refused on the PC and deleted", a.id);
                answer(&a.id, false, "Refused on the PC, so the bot was not told.");
            }
        }
        let lapsed: Vec<u64> = self
            .far
            .bot
            .asked
            .iter()
            .filter(|(_, a)| now.saturating_sub(a.at) >= ASK_FOR.as_secs())
            .map(|(t, _)| *t)
            .collect();
        for token in lapsed {
            let Some(a) = self.far.bot.asked.remove(&token) else {
                continue;
            };
            cancel_box(a.thread.load(Ordering::SeqCst));
            eprintln!(
                "horadric: bot wish {} had no answer on the PC and was deleted",
                a.id
            );
            answer(
                &a.id,
                false,
                "No answer on the PC in 10 minutes, so the bot was not told.",
            );
        }
    }

    /// Does what `horadric bot` asked. Err is its answer; Ok means the
    /// bot's own answer will be, or one was written already.
    fn bot_wish(&mut self, id: &str, wish: Wish) -> Result<(), String> {
        let bots: Vec<(String, String)> = self
            .far
            .peers
            .iter()
            .filter(|(_, p)| p.bot)
            .map(|(k, p)| (k.clone(), p.name.clone()))
            .collect();
        let key = afar::wished_bot(&bots, wish.on())?;
        let name = self.bot_name(&key);
        let find = |app: &App, word: &str| -> Result<String, String> {
            let p = app.far.peers.get(&key).ok_or("The bot is gone.")?;
            afar::find_task(&p.tasks.list, word).map(|t| t.intent.clone())
        };
        let now = unix_now();
        match wish {
            Wish::Task {
                project,
                prompt,
                model,
                ..
            } => {
                let path = self.bot_project_path(&key, project.as_deref())?;
                self.bot_give(&key, path.as_deref(), &prompt, model.as_deref(), Some(id))?;
            }
            Wish::ScheduleAdd {
                name: title,
                rhythm,
                prompt,
                project,
                ..
            } => {
                let when = afar::parse_rhythm(&rhythm)?;
                let project = self.bot_project_path(&key, project.as_deref())?;
                let (title, prompt) =
                    schedule_words(&title, &prompt).ok_or("The schedule says nothing.")?;
                let draft = afar::ScheduleDraft {
                    id: None,
                    name: title.clone(),
                    when,
                    tz: pc_zone(),
                    prompt,
                    project,
                    on: None,
                };
                self.bot_schedule_tell(&key, afar::schedule_message(&draft))?;
                self.bot_scheduled(&key, "bot_schedule", "", SchedWant::Named(title), id);
            }
            Wish::ScheduleRemove { schedule, .. } => {
                let s = self.bot_schedule_of(&key, &schedule)?;
                self.bot_schedule_tell(&key, afar::schedule_remove_message(&s.id))?;
                let want = SchedWant::Gone(s.id.clone());
                self.bot_scheduled(&key, "bot_schedule_remove", &s.id, want, id);
            }
            Wish::ScheduleRun { schedule, .. } => {
                let s = self.bot_schedule_of(&key, &schedule)?;
                self.bot_schedule_tell(&key, afar::schedule_run_message(&s.id))?;
                self.bot_scheduled(&key, "bot_schedule_run", &s.id, SchedWant::Ran, id);
            }
            Wish::ScheduleSwitch {
                schedule, enable, ..
            } => {
                let s = self.bot_schedule_of(&key, &schedule)?;
                let mut d = s.draft();
                d.on = Some(enable);
                self.bot_schedule_tell(&key, afar::schedule_message(&d))?;
                let want = SchedWant::Switched(s.id.clone(), enable);
                self.bot_scheduled(&key, "bot_schedule", &s.id, want, id);
            }
            Wish::Say { task, text, .. } => {
                let intent = find(self, &task)?;
                self.bot_tell(&key, afar::say_message(&intent, &text))?;
                self.far
                    .bot
                    .wishes
                    .insert(("task_say", intent), (id.to_string(), now));
            }
            Wish::Stop { task, .. } => {
                let intent = find(self, &task)?;
                self.bot_tell(&key, afar::stop_message(&intent))?;
                self.far
                    .bot
                    .wishes
                    .insert(("task_stop", intent), (id.to_string(), now));
            }
            Wish::Close { task, .. } => {
                let intent = find(self, &task)?;
                self.bot_close(&key, afar::close_message(&intent))?;
                self.far
                    .bot
                    .wishes
                    .insert(("task_close", intent), (id.to_string(), now));
            }
            Wish::CloseFinished { .. } => {
                self.bot_close(&key, afar::close_finished_message())?;
                // The bot answers with its tasks alone, which a wish that
                // names no task cannot be matched to.
                answer(
                    id,
                    true,
                    &format!("Asked {name} to close its finished tasks."),
                );
            }
            Wish::Hold { hold, .. } => {
                self.bot_tell(&key, afar::hold_message(hold))?;
                // The bot answers a hold with its tasks alone.
                let word = if hold { "is held" } else { "is free" };
                answer(id, true, &format!("{name} {word}."));
            }
        }
        Ok(())
    }

    /// The path on bot `key` of the project `named`, by its path or its
    /// name, the ones registered with `bot_project` too. None for none
    /// named, the bot's home.
    fn bot_project_path(&self, key: &str, named: Option<&str>) -> Result<Option<String>, String> {
        let Some(named) = named.map(str::trim).filter(|p| !p.is_empty()) else {
            return Ok(None);
        };
        // The projects registered with `bot_project` are the bot's too, by
        // the name they were given.
        let projects: Vec<(String, String)> = (self.far.peers.get(key))
            .map(|p| {
                let registered = (p.tasks.projects.iter())
                    .filter(|r| !r.project.is_empty())
                    .map(|r| (r.project.clone(), r.name.clone()));
                p.projects.iter().cloned().chain(registered).collect()
            })
            .unwrap_or_default();
        let path = (projects.iter())
            .find(|(at, _)| at == named)
            .map(|(at, _)| at.as_str())
            .or_else(|| afar::project_path(&projects, named))
            .map(str::to_string);
        path.map(Some).ok_or_else(|| {
            let has: Vec<&str> = projects.iter().map(|(_, n)| n.as_str()).collect();
            format!(
                "{} lists no one project `{named}`. It has: {}.",
                self.bot_name(key),
                has.join(", ")
            )
        })
    }

    /// The schedule of bot `key` that `word` names.
    fn bot_schedule_of(&self, key: &str, word: &str) -> Result<afar::Schedule, String> {
        let p = self.far.peers.get(key).ok_or("The bot is gone.")?;
        afar::find_schedule(&p.tasks.schedules, word).cloned()
    }

    /// Keeps wish `wish` until bot `key` shows `want` or refuses `what`.
    fn bot_scheduled(
        &mut self,
        key: &str,
        what: &'static str,
        id: &str,
        want: SchedWant,
        wish: &str,
    ) {
        self.far.bot.scheduled.push(SchedWish {
            bot: key.to_string(),
            what,
            id: id.to_string(),
            want,
            wish: wish.to_string(),
            at: unix_now(),
        });
    }

    /// The bots among the brothers, as [`sending_bot`] takes them.
    fn bots_seen(&self) -> Vec<Seen> {
        (self.far.peers.iter())
            .filter(|(_, p)| p.bot)
            .map(|(key, p)| Seen {
                key: key.clone(),
                name: p.name.clone(),
                up: p.via.is_some() && p.client.ready(),
                control: p.control,
                cowork: p.cowork,
            })
            .collect()
    }

    /// "Send to the bot" on the menu of project `key`, and "New
    /// schedule" beside it when that bot keeps schedules: only a project
    /// of this PC's, and only while a bot that takes projects answers.
    pub(in crate::app) fn bot_project_lines(&self, key: &str) -> Vec<Item> {
        if afar::split_key(key).is_some() {
            return Vec::new();
        }
        let Some(bot) = sending_bot(&self.bots_seen()) else {
            return Vec::new();
        };
        let mut items = vec![Item::action(SEND_BOT, "Send to the bot\u{2026}")];
        if self.far.peers.get(&bot).is_some_and(|p| p.schedules) {
            items.push(Item::action(SCHEDULE_HERE, "New schedule\u{2026}"));
        }
        items
    }

    /// Acts on a pick of [`App::bot_project_lines`]; false for any other.
    pub(in crate::app) fn bot_project_picked(&mut self, key: &str, picked: usize) -> bool {
        if !matches!(picked, SEND_BOT | SCHEDULE_HERE) {
            return false;
        }
        let Some(dir) = self.project_dir(key) else {
            return true;
        };
        if picked == SEND_BOT {
            self.bot_offer(key, &dir, None);
        } else {
            self.bot_schedule_offer(key, &dir);
        }
        true
    }

    /// Asks for a schedule of the bot's in the project of this PC at
    /// `dir`, registered on the bot first when it has no copy of it.
    fn bot_schedule_offer(&mut self, cluster: &str, dir: &Path) {
        let title = "New schedule";
        let Some(bot) = sending_bot(&self.bots_seen()) else {
            self.toasts.show(
                Kind::Failed,
                title,
                "No bot that takes projects answers now.",
            );
            return;
        };
        let remotes = horadric_core::handoff::remote_urls(dir);
        let Some((name, url)) = afar::bot_repo(&remotes) else {
            self.toasts.show(
                Kind::Failed,
                title,
                "The bot can only work on projects on GitHub, and this one has no GitHub remote.",
            );
            return;
        };
        let known = (self.far.peers.get(&bot))
            .and_then(|p| afar::registered(&p.tasks.projects, &url))
            .map(|r| r.project.clone());
        let register = known.is_none().then(|| (name.clone(), url));
        ask_later(Composer::Schedule {
            cluster: Some(cluster.to_string()),
            bot,
            project: known,
            named: name,
            register,
            editing: None,
        });
    }

    /// "Hand to the bot" on the tile menu of session `id`: a Claude
    /// session running here, while a bot that takes projects answers.
    pub(in crate::app) fn bot_hand_line(&self, id: &str) -> Option<Item> {
        sending_bot(&self.bots_seen())?;
        let able = {
            let r = self.shared.registry.lock().ok()?;
            let s = r.get(id)?;
            let plain = s.shell || s.ssh.is_some() || s.background.is_some();
            hands(s.brother.is_some(), plain, s.prompted, self.runs_here(id))
        };
        able.then(|| Item::action(HAND_BOT, "Hand to the bot\u{2026}"))
    }

    /// Acts on a pick of [`App::bot_hand_line`]; false for any other.
    pub(in crate::app) fn bot_hand_picked(&mut self, id: &str, picked: usize) -> bool {
        if picked != HAND_BOT {
            return false;
        }
        if let Err(why) = self.bot_hand(id) {
            self.toasts.show(Kind::Failed, "Hand to the bot", &why);
        }
        true
    }

    /// Hands session `id` to the bot: its branch, which must be on GitHub
    /// as it is here, and what Horadric knows of it as background. The
    /// session here is left as it is.
    fn bot_hand(&mut self, id: &str) -> Result<(), String> {
        let (dir, cwd, goal, said, claude) = {
            let r = self.shared.registry.lock().map_err(|_| "busy")?;
            let s = r.get(id).ok_or("The session is gone.")?;
            let dir = s.worktree.as_ref().map_or(&s.cwd, |w| &w.path).clone();
            (
                PathBuf::from(dir),
                s.cwd.clone(),
                s.label().to_string(),
                s.last_turn.clone(),
                s.claude_session_id.clone(),
            )
        };
        let cluster = self.project_of(id).ok_or("The session has no project.")?;
        let branch = git_line(&dir, &["rev-parse", "--abbrev-ref", "HEAD"])
            .filter(|b| b != "HEAD")
            .ok_or("It is on no branch, so GitHub has nothing for the bot to start from.")?;
        let tracked = format!("refs/remotes/origin/{branch}");
        let ahead =
            git_line(&dir, &["rev-parse", "--verify", "--quiet", &tracked]).and_then(|_| {
                git_line(&dir, &["rev-list", "--count", &format!("{tracked}..HEAD")])?
                    .parse()
                    .ok()
            });
        if let Some(why) = afar::push_first(&branch, ahead) {
            return Err(why);
        }
        let reply = said
            .or_else(|| horadric_hooks::transcript::last_reply(&cwd, claude.as_deref()?))
            .unwrap_or_default();
        let handed = Handed {
            initial: format!("Take over: {goal}"),
            context: afar::handover(&goal, &branch, &reply),
            base: branch,
        };
        self.bot_offer(&cluster, &dir, Some(handed));
        Ok(())
    }

    /// Asks for a task for the bot in the project of this PC at `dir`,
    /// shown beside cluster `cluster`: registered on the bot first when it
    /// has no copy of it. `handed` is what a session handed over brings.
    fn bot_offer(&mut self, cluster: &str, dir: &Path, handed: Option<Handed>) {
        let title = if handed.is_some() {
            "Hand to the bot"
        } else {
            "Send to the bot"
        };
        let Some(bot) = sending_bot(&self.bots_seen()) else {
            self.toasts.show(
                Kind::Failed,
                title,
                "No bot that takes projects answers now.",
            );
            return;
        };
        let remotes = horadric_core::handoff::remote_urls(dir);
        let Some((name, url)) = afar::bot_repo(&remotes) else {
            self.toasts.show(
                Kind::Failed,
                title,
                "The bot can only work on projects on GitHub, and this one has no GitHub remote.",
            );
            return;
        };
        let known = (self.far.peers.get(&bot))
            .and_then(|p| afar::registered(&p.tasks.projects, &url))
            .map(|r| r.project.clone());
        let register = known.is_none().then(|| (name.clone(), url));
        let (base, context, initial) = match handed {
            Some(h) => (Some(h.base), Some(h.context), h.initial),
            None => (None, None, String::new()),
        };
        ask_later(Composer::Task {
            cluster: cluster.to_string(),
            bot,
            project: known,
            named: name,
            register,
            base,
            context,
            initial,
        });
    }

    /// Registers the repository at `url` on bot `key` as `name`, and holds
    /// task `w` until the bot has its copy. A registration already asked
    /// for is not asked again.
    fn bot_register(&mut self, key: &str, name: &str, url: &str, w: Waiting) -> Result<(), String> {
        let slot = (key.to_string(), name.to_string());
        if !self.far.bot.waiting.contains_key(&slot) {
            self.bot_tell(key, afar::project_message(name, url))?;
        }
        let what = if w.schedule.is_some() {
            "The schedule"
        } else {
            "The task"
        };
        self.far.bot.waiting.entry(slot).or_default().push(w);
        let bot = self.bot_name(key);
        self.toasts.show(
            Kind::Info,
            &bot,
            &format!("{bot} gets a copy of {name} first. {what} goes once it has it."),
        );
        Ok(())
    }

    /// Gives up on the tasks whose project the bot never said it has.
    fn bot_projects_lapse(&mut self, now: u64) {
        let lapsed: Vec<(String, String)> = (self.far.bot.waiting.iter())
            .filter(|(_, ws)| ws.iter().all(|w| now.saturating_sub(w.at) >= PROJECT_FOR))
            .map(|(slot, _)| slot.clone())
            .collect();
        for (key, name) in lapsed {
            self.far.bot.waiting.remove(&(key.clone(), name.clone()));
            let bot = self.bot_name(&key);
            self.toasts.show(
                Kind::Failed,
                &bot,
                &format!("{bot} never said it had a copy of {name}, so the task was not given."),
            );
        }
    }

    /// Pulls the branch of bot `key`'s task `t` into a worktree beside
    /// the project of this PC it is on, on a thread: a fetch may take a
    /// while. The check after it opens a terminal there.
    fn bot_pull(&mut self, key: &str, t: &afar::Task) {
        let Some(p) = self.far.peers.get(key) else {
            return;
        };
        let url = (p.tasks.projects.iter())
            .find(|r| r.project == t.project)
            .map(|r| r.url.clone());
        let name_of = |path: &str| {
            (p.projects.iter())
                .find(|(at, _)| at == path)
                .map(|(_, name)| name.clone())
        };
        let name = afar::task_project(&t.project, &name_of);
        let dirs: Vec<PathBuf> = (self.project_keys().into_iter())
            .filter(|k| afar::split_key(k).is_none())
            .filter_map(|k| self.project_dir(&k))
            .collect();
        let branch = t.branch.clone();
        std::thread::spawn(move || {
            let locals: Vec<(Option<String>, String)> = (dirs.iter())
                .map(|d| {
                    let url =
                        horadric_core::cloud::repo_url(&horadric_core::handoff::remote_urls(d));
                    let folder = d.file_name().map(|n| n.to_string_lossy().into_owned());
                    (url, folder.unwrap_or_default())
                })
                .collect();
            let pulled = match local_of(&locals, url.as_deref(), &name) {
                None => Pulled::Failed {
                    why: format!("No project open here is {name}, so there is nowhere to pull it."),
                    branch,
                },
                Some(i) => match pull_branch(&dirs[i], &branch) {
                    Ok((folder, note)) => Pulled::Ready {
                        folder,
                        branch,
                        note,
                    },
                    Err(why) => Pulled::Failed { branch, why },
                },
            };
            PULLED
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push(pulled);
        });
    }

    /// Shows the pulls done since the last check: a terminal in each
    /// worktree, or why there is none.
    fn bot_pulled(&mut self) {
        let done = std::mem::take(&mut *PULLED.lock().unwrap_or_else(|e| e.into_inner()));
        for pulled in done {
            match pulled {
                Pulled::Ready {
                    folder,
                    branch,
                    note,
                } => {
                    let said = match note {
                        Some(note) => format!("In {}. {note}", folder.display()),
                        None => format!(
                            "In {}. Commit and push there; the bot rebases onto your commits.",
                            folder.display()
                        ),
                    };
                    self.toasts
                        .show(Kind::Done, &format!("Pulled {branch}"), &said);
                    self.bot_terminal(&folder, &branch);
                }
                Pulled::Failed { branch, why } => {
                    self.toasts
                        .show(Kind::Failed, &format!("Cannot pull {branch}"), &why);
                }
            }
        }
    }

    /// Opens a terminal in `folder` on the stage, in the project it is a
    /// worktree of, named after the branch it has checked out.
    fn bot_terminal(&mut self, folder: &Path, branch: &str) {
        let id = self.unique_id("terminal");
        let launched = self.launch(
            &id,
            branch,
            folder.to_path_buf(),
            Vec::new(),
            Run::Shell,
            false,
        );
        if let Err(e) = launched {
            eprintln!(
                "horadric: cannot open a terminal in {}: {e}",
                folder.display()
            );
            return;
        }
        let key = crate::project::folder_key(&folder.to_string_lossy());
        if self.fill_stage(&key) {
            if let Some(stage) = &self.stage {
                stage.focus_session(&id);
            }
        }
    }

    /// Keeps every bot and its tasks in the state folder, for `horadric
    /// bot list`.
    fn bot_board(&mut self) {
        let mut bots: Vec<afar::BoardBot> = self
            .far
            .peers
            .iter()
            .filter(|(_, p)| p.bot)
            .map(|(key, p)| afar::BoardBot {
                key: key.clone(),
                name: p.name.clone(),
                linked: p.via.is_some() && p.client.ready(),
                control: p.control,
                tasks: p.tasks.clone(),
            })
            .collect();
        if bots.is_empty() && self.far.bot.board.is_empty() {
            return;
        }
        bots.sort_by(|a, b| (&a.name, &a.key).cmp(&(&b.name, &b.key)));
        let Ok(text) = serde_json::to_string_pretty(&bots) else {
            return;
        };
        if text == self.far.bot.board {
            return;
        }
        if let Some(dir) = horadric_hooks::state_dir() {
            if std::fs::write(dir.join(afar::BOARD), &text).is_ok() {
                self.far.bot.board = text;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn labels(items: &[Item]) -> Vec<String> {
        items
            .iter()
            .map(|i| match i {
                Item::Action {
                    id, label, checked, ..
                } => format!("{id} {label}{}", if *checked { " [x]" } else { "" }),
                Item::Disabled(t) => format!("- {t}"),
                Item::Separator => "|".into(),
                Item::Submenu(t, _) => format!("> {t}"),
            })
            .collect()
    }

    #[test]
    fn a_new_session_on_a_bot_is_a_task() {
        // "bot" is a bot this PC controls, "seen" one it only watches,
        // "pc" a brother that is no bot.
        let bot = |key: &str| match key {
            "bot" => Some(true),
            "seen" => Some(false),
            _ => None,
        };
        assert_eq!(fresh(&afar::key("bot", "widgets"), bot), Fresh::Task);
        assert_eq!(fresh(&afar::key("bot", afar::HOME), bot), Fresh::Task);
        assert_eq!(fresh(&afar::key("seen", "widgets"), bot), Fresh::Watched);
        assert_eq!(fresh(&afar::key("pc", "widgets"), bot), Fresh::Plain);
        // A folder of this PC's is never a bot's, even one named so.
        assert_eq!(fresh("bot", bot), Fresh::Plain);
        assert_eq!(fresh("c:/code/widgets", bot), Fresh::Plain);
    }

    #[test]
    fn work_goes_to_a_bot_that_answers_controls_and_takes_projects() {
        let seen = |key: &str, up, control, cowork| Seen {
            key: key.into(),
            name: key.to_uppercase(),
            up,
            control,
            cowork,
        };
        assert_eq!(sending_bot(&[]), None);
        assert_eq!(sending_bot(&[seen("a", false, true, true)]), None);
        assert_eq!(sending_bot(&[seen("a", true, false, true)]), None);
        // A bot from before contract v2 takes no project.
        assert_eq!(sending_bot(&[seen("a", true, true, false)]), None);
        let bots = [seen("zed", true, true, true), seen("amy", true, true, true)];
        assert_eq!(sending_bot(&bots).as_deref(), Some("amy"));
    }

    #[test]
    fn only_a_claude_session_running_here_is_handed_over() {
        assert!(hands(false, false, true, true));
        assert!(!hands(true, false, true, true), "a brother's runs there");
        assert!(
            !hands(false, true, true, true),
            "a terminal has no conversation"
        );
        assert!(!hands(false, false, false, true), "nothing said yet");
        assert!(!hands(false, false, true, false), "not running here");
    }

    #[test]
    fn a_task_on_a_branch_can_be_pulled_and_says_when_it_moved() {
        let mut t = task(State::Done, false);
        t.kind = Delivery::Branch;
        t.branch = "bot/fix-the-login-redirect".into();
        t.project = "/home/bot/work/widgets".into();
        t.turn = 1;
        assert_eq!(
            labels(&branch_lines(Some(&t))),
            ["2466 Pull the bot's work"]
        );
        t.behind = true;
        assert_eq!(branch_lines(Some(&t)).len(), 2);
        assert!(branch_lines(None).is_empty());
        t.kind = Delivery::Files;
        assert!(branch_lines(Some(&t)).is_empty());
    }

    #[test]
    fn the_bots_project_is_found_here_by_its_repository() {
        let locals = [
            (
                Some("https://github.com/acme/widgets".to_string()),
                "widgets-pc".to_string(),
            ),
            (None, "gadgets".to_string()),
        ];
        assert_eq!(
            local_of(&locals, Some("https://github.com/Acme/widgets.git"), "x"),
            Some(0)
        );
        assert_eq!(
            local_of(&locals, Some("https://github.com/acme/other"), "widgets-pc"),
            None
        );
        // A project the bot was not told the repository of goes by name.
        assert_eq!(local_of(&locals, None, "Gadgets"), Some(1));
        assert_eq!(local_of(&locals, Some(""), "gadgets"), Some(1));
    }

    fn task(state: State, ended: bool) -> afar::Task {
        afar::Task {
            intent: "7f3a9c".into(),
            id: "0b6e".into(),
            state,
            project: "/home/me/widgets".into(),
            title: "Fix the login redirect".into(),
            branch: "bot/fix-the-login-redirect".into(),
            kind: Delivery::Branch,
            files: Vec::new(),
            reply: "I fixed it.".into(),
            reply_cut: false,
            turn: 1,
            by: "phone-1".into(),
            at: 1_800_000_000,
            ended,
            base: String::new(),
            behind: false,
            branch_url: String::new(),
        }
    }

    fn offer(task: Option<&afar::Task>) -> Offer<'_> {
        Offer {
            up: true,
            control: true,
            hold: false,
            usage: false,
            cowork: false,
            task,
        }
    }

    #[test]
    fn a_cowork_bot_closes_any_task_and_the_cluster_its_finished_ones() {
        fn cowork(t: Option<&afar::Task>) -> Offer<'_> {
            Offer {
                cowork: true,
                ..offer(t)
            }
        }
        for state in [
            State::Queued,
            State::Working,
            State::Waiting,
            State::Done,
            State::Stopped,
        ] {
            let t = task(state, state == State::Stopped);
            assert!(
                labels(&lines(&cowork(Some(&t)))).contains(&"2467 Close task".to_string()),
                "{state:?}"
            );
            // A bot from before it knows nothing of closing.
            assert!(!labels(&lines(&offer(Some(&t))))
                .iter()
                .any(|l| l.starts_with("2467")));
        }
        assert!(!labels(&lines(&cowork(None)))
            .iter()
            .any(|l| l.starts_with("2467")));
        let working = task(State::Working, false);
        let done = task(State::Done, false);
        let line = |o: &Offer, list: &[afar::Task]| close_done_line(o, list).map(|i| labels(&[i]));
        assert_eq!(line(&cowork(None), &[]), None);
        assert_eq!(line(&cowork(None), std::slice::from_ref(&working)), None);
        assert_eq!(
            line(&cowork(None), &[working.clone(), done.clone()]),
            Some(vec!["2468 Close finished tasks".to_string()])
        );
        let both = [working, done];
        assert_eq!(line(&offer(None), &both), None);
        let watching = Offer {
            control: false,
            ..cowork(None)
        };
        assert_eq!(line(&watching, &both), None);
        let away = Offer {
            up: false,
            ..cowork(None)
        };
        assert_eq!(line(&away, &both), None);
        let watching_task = Offer {
            control: false,
            ..cowork(Some(&both[1]))
        };
        assert!(lines(&watching_task).is_empty());
    }

    #[test]
    fn closing_says_what_goes() {
        let one = close_dialog_text(Some("Fix it"), 1, "vps");
        assert!(one.starts_with("\"Fix it\" is still at work on vps."));
        assert!(close_dialog_text(None, 1, "vps").starts_with("1 finished task on vps leaves"));
        assert!(close_dialog_text(None, 3, "vps").starts_with("3 finished tasks on vps leave"));
        let all = Wish::CloseFinished { on: None };
        assert!(!asks_first(&all));
        assert!(asked_text(&all).contains("close the bot's finished tasks"));
        let close = Wish::Close {
            on: None,
            task: "Fix it".into(),
        };
        assert!(asks_first(&close));
        assert!(asked_text(&close).contains("\"Fix it\""));
    }

    #[test]
    fn a_controller_gets_the_composer_and_the_hold_switch() {
        assert_eq!(
            labels(&lines(&offer(None))),
            ["2460 Give the bot a task\u{2026}", "2461 Hold the bot"]
        );
        let held = Offer {
            hold: true,
            ..offer(None)
        };
        assert_eq!(
            labels(&lines(&held)),
            [
                "- Give the bot a task (free it first)",
                "2461 Hold the bot [x]"
            ]
        );
        let limited = Offer {
            usage: true,
            ..offer(None)
        };
        assert_eq!(
            labels(&lines(&limited))[1],
            "2461 Hold the bot (it stopped on a usage limit) [x]"
        );
        // A pick of the switch frees a bot anything holds, a usage limit
        // too, and holds a free one.
        assert!(hold_pick(false, false));
        assert!(!hold_pick(true, false));
        assert!(!hold_pick(false, true));
    }

    #[test]
    fn a_link_that_only_watches_gets_neither() {
        let watching = Offer {
            control: false,
            ..offer(None)
        };
        assert!(lines(&watching).is_empty());
        let done = task(State::Done, false);
        let held = Offer {
            control: false,
            hold: true,
            task: Some(&done),
            ..offer(None)
        };
        assert_eq!(labels(&lines(&held)), ["- The bot is on hold"]);
        // Out of reach, nothing would arrive.
        let away = Offer {
            up: false,
            ..offer(Some(&done))
        };
        assert!(lines(&away).is_empty());
    }

    #[test]
    fn a_task_offers_what_its_state_allows() {
        let of = |state, ended| {
            let t = task(state, ended);
            let all = labels(&lines(&offer(Some(&t))));
            all.into_iter()
                .filter(|l| l.starts_with("2462") || l.starts_with("2463"))
                .collect::<Vec<_>>()
        };
        let both = ["2462 Say more\u{2026}", "2463 Stop task"];
        assert_eq!(of(State::Done, false), both);
        assert_eq!(of(State::Failed, false), both);
        // A turn at work, or one that waits on an answer in its session,
        // takes no follow up, only a stop.
        for state in [
            State::Queued,
            State::Starting,
            State::Working,
            State::Waiting,
        ] {
            assert_eq!(of(state, false), ["2463 Stop task"], "{state:?}");
        }
        // Its session is gone: nothing to say to, nothing to stop.
        assert!(of(State::Done, true).is_empty());
        assert!(of(State::Failed, true).is_empty());
        assert!(of(State::Stopped, false).is_empty());
    }

    #[test]
    fn a_tasks_own_tile_shows_its_reply_and_can_be_hidden() {
        let hide = || Item::action(2401, "Hide here");
        let done = task(State::Done, true);
        assert_eq!(
            labels(&own_tile("vps", &offer(Some(&done)), 1, hide())),
            [
                "1 Show reply",
                "2466 Pull the bot's work",
                "2460 Give the bot a task\u{2026}",
                "2461 Hold the bot",
                "|",
                "2401 Hide here"
            ]
        );
        let watching = Offer {
            control: false,
            ..offer(Some(&done))
        };
        assert_eq!(
            labels(&own_tile("vps", &watching, 1, hide())),
            [
                "1 Show reply",
                // The branch is GitHub's, so watching is enough to pull it.
                "2466 Pull the bot's work",
                "- View only: vps lets this PC watch",
                "|",
                "2401 Hide here"
            ]
        );
        // Nothing is on its branch before a turn ends.
        let queued = afar::Task {
            reply: String::new(),
            turn: 0,
            ..task(State::Queued, false)
        };
        let away = Offer {
            up: false,
            ..offer(Some(&queued))
        };
        assert_eq!(
            labels(&own_tile("vps", &away, 1, hide())),
            ["- vps out of reach", "|", "2401 Hide here"]
        );
        // A session's tile keeps its own menu, the bot's lines under it.
        let base = vec![Item::action(1, "Show terminal")];
        assert_eq!(
            labels(&with_lines(base.clone(), &offer(None))),
            [
                "1 Show terminal",
                "|",
                "2460 Give the bot a task\u{2026}",
                "2461 Hold the bot"
            ]
        );
        assert_eq!(labels(&with_lines(base, &away)), ["1 Show terminal"]);
    }

    #[test]
    fn a_task_typed_as_a_line_and_notes_is_one_prompt() {
        assert_eq!(prompt_of(" Fix the login ", ""), "Fix the login");
        assert_eq!(
            prompt_of("Fix the login", "It loops.\nSee #12.\n"),
            "Fix the login\n\nIt loops.\nSee #12."
        );
        assert_eq!(prompt_of("", " only notes "), "only notes");
        assert_eq!(prompt_of(" ", "\n"), "");
    }

    #[test]
    fn a_tasks_page_says_how_it_stands_and_where_its_work_is() {
        let page = reply_page(&task(State::Done, false), "vps");
        assert!(page.starts_with("# Fix the login redirect\n\nDone on vps, sent by phone-1.\n"));
        assert!(page.contains("the branch `bot/fix-the-login-redirect`"));
        assert!(page.ends_with("---\n\nI fixed it.\n"));
        let home = afar::Task {
            kind: Delivery::Files,
            branch: String::new(),
            files: vec![horadric_core::bot::File {
                name: "dentists.md".into(),
                size: 2140,
            }],
            reply_cut: true,
            ..task(State::Failed, true)
        };
        let page = reply_page(&home, "vps");
        assert!(page.contains("Failed on vps"));
        assert!(page.contains("- dentists.md (2140 bytes)\n"));
        assert!(!page.contains("branch"));
        assert!(page.ends_with("[The reply is longer than this.]\n"));
        // Two tasks told the same keep pages of their own.
        let other = afar::Task {
            intent: "7f3a9d".into(),
            ..task(State::Done, false)
        };
        assert_ne!(page_name(&other), page_name(&task(State::Done, false)));
        assert!(page_name(&other).starts_with("fix-the-login-redirect-"));
        assert!(page_name(&other).ends_with(".md"));
    }

    #[test]
    fn the_command_line_is_told_where_the_work_goes() {
        assert_eq!(
            taken_line("vps", Delivery::Branch, "bot/fix-it"),
            "vps took it. Its work goes to the branch bot/fix-it."
        );
        assert!(taken_line("vps", Delivery::Files, "").contains("files"));
        assert_eq!(taken_line("vps", Delivery::None, ""), "vps took it.");
    }

    #[test]
    fn a_wish_from_the_inbox_waits_for_a_yes_unless_it_only_holds() {
        let task = Wish::Task {
            on: None,
            project: None,
            prompt: "x".repeat(300),
            model: None,
        };
        let say = Wish::Say {
            on: None,
            task: "7f3a9c".into(),
            text: "Also mail Acme".into(),
        };
        let stop = Wish::Stop {
            on: None,
            task: "7f3a9c".into(),
        };
        let free = Wish::Hold {
            on: None,
            hold: false,
        };
        let hold = Wish::Hold {
            on: None,
            hold: true,
        };
        for w in [&task, &say, &stop, &free] {
            assert!(asks_first(w), "{w:?}");
        }
        assert!(!asks_first(&hold));
        let text = asked_text(&task);
        assert!(text.starts_with("A program on this PC wants to give the bot a task: xxx"));
        assert!(text.contains(&format!("{}...", "x".repeat(200))));
        assert!(!text.contains(&"x".repeat(201)));
        assert!(text.ends_with("Send it?"));
        assert!(asked_text(&say).contains("Also mail Acme"));
    }

    fn schedule(id: &str, on: bool, by: &str) -> afar::Schedule {
        afar::Schedule {
            id: id.into(),
            name: "Morning brief".into(),
            when: afar::When::Weekdays { at: "07:30".into() },
            tz: "Europe/Copenhagen".into(),
            prompt: "Brief me".into(),
            project: None,
            on,
            // Monday 14 December 2026, 07:30 in Copenhagen.
            next: if on { 1_797_229_800 } else { 0 },
            last: 0,
            last_intent: String::new(),
            by: by.into(),
        }
    }

    #[test]
    fn a_schedules_row_says_when_it_runs_and_offers_what_this_pc_may_do() {
        // Sunday 13 December 2026, 12:00 UTC, an hour ahead in Copenhagen.
        let (now, cph) = (1_797_163_200, 3600);
        let Item::Submenu(label, lines) =
            schedule_row(0, &schedule("s1", true, "pc"), true, now, cph)
        else {
            panic!("not a row");
        };
        assert_eq!(
            label,
            "Morning brief\tWeekdays at 07:30, next tomorrow 07:30"
        );
        assert_eq!(
            labels(&lines),
            [
                "- Weekdays at 07:30",
                "- Next run tomorrow 07:30",
                "|",
                "2500 On [x]",
                "2501 Run now",
                "2502 Edit\u{2026}",
                "2503 Remove\u{2026}",
            ]
        );
        // One the bot made and switched off, seen from a link that watches.
        let off = schedule("s2", false, "bot:7f3a9c");
        let Item::Submenu(label, lines) = schedule_row(2, &off, false, now, cph) else {
            panic!("not a row");
        };
        assert_eq!(label, "Morning brief \u{2022} bot (off)\tWeekdays at 07:30");
        assert_eq!(
            labels(&lines),
            [
                "- Weekdays at 07:30",
                "- Off: it runs only when told to",
                "- Made by the bot"
            ]
        );
        assert_eq!(schedule_id(2, SchedAct::Remove), 2511);
        assert_eq!(schedule_pick(2511), Some((2, SchedAct::Remove)));
        assert_eq!(schedule_pick(2500), Some((0, SchedAct::Switch)));
        assert_eq!(schedule_pick(CLOSE_DONE), None);
        assert_eq!(
            schedule_pick(SCHEDULE_ROWS + SCHEDULES_SHOWN * SCHEDULE_ACTS),
            None
        );
    }

    fn sensor(id: &str, on: bool, by: &str) -> afar::Sensor {
        afar::Sensor {
            id: id.into(),
            name: "exit1 errors".into(),
            every: 5,
            cooldown: 120,
            path: "/home/bot/me/sensors/errors.sh".into(),
            project: None,
            on,
            // Sunday 13 December 2026, 11:40 in Copenhagen.
            last: 1_797_162_000,
            last_result: Some(afar::SensorResult::Ok),
            last_reason: String::new(),
            fired_at: 0,
            by: by.into(),
            made: 1,
        }
    }

    #[test]
    fn a_sensors_row_says_what_it_last_saw_and_offers_what_this_pc_may_do() {
        let (now, cph) = (1_797_163_200, 3600);
        let Item::Submenu(label, lines) =
            sensor_row(0, &sensor("n1", true, "phone"), true, now, cph)
        else {
            panic!("not a row");
        };
        assert_eq!(label, "exit1 errors\tEvery 5 minutes, ok today 12:40");
        assert_eq!(
            labels(&lines),
            [
                "- Every 5 minutes",
                "- Last: ok today 12:40",
                "|",
                "2700 On [x]",
                "2701 Run now",
                "2702 Remove\u{2026}",
            ]
        );
        // One the bot made, which fired and was switched off, from a link
        // that watches: its reason in one line, no actions.
        let fired = afar::Sensor {
            last_result: Some(afar::SensorResult::Fired),
            last_reason: "5xx at 4.1% & rising\nmore".into(),
            fired_at: 1_797_162_600,
            every: 60,
            ..sensor("n2", false, "bot:t1")
        };
        let Item::Submenu(label, lines) = sensor_row(1, &fired, false, now, cph) else {
            panic!("not a row");
        };
        assert_eq!(
            label,
            "exit1 errors \u{2022} bot (off)\tEvery hour, fired today 12:50"
        );
        assert_eq!(
            labels(&lines),
            [
                "- Every hour",
                "- Last: fired today 12:50",
                "- 5xx at 4.1% & rising...",
                "- Made by the bot",
            ]
        );
        let never = afar::Sensor {
            last: 0,
            last_result: None,
            ..sensor("n3", true, "pc")
        };
        assert_eq!(sensor_last(&never, now, cph), "not run yet");
        let error = afar::Sensor {
            last_result: Some(afar::SensorResult::Error),
            ..sensor("n3", true, "pc")
        };
        assert_eq!(sensor_last(&error, now, cph), "error today 12:40");
        assert_eq!(sensor_id(2, SensorAct::Remove), 2708);
        assert_eq!(sensor_pick(2708), Some((2, SensorAct::Remove)));
        assert_eq!(sensor_pick(2700), Some((0, SensorAct::Switch)));
        assert_eq!(sensor_pick(schedule_id(0, SchedAct::Switch)), None);
        assert_eq!(
            schedule_pick(SENSOR_ROWS),
            None,
            "the two ranges never meet"
        );
        assert_eq!(sensor_pick(SENSOR_ROWS + SENSORS_SHOWN * SENSOR_ACTS), None);
    }

    #[test]
    fn the_sensors_show_only_for_a_bot_that_runs_them() {
        let (now, cph) = (1_797_163_200, 3600);
        assert!(sensors_line(&[], true, false, now, cph).is_none());
        let Some(Item::Submenu(title, rows)) = sensors_line(&[], true, true, now, cph) else {
            panic!("no list");
        };
        assert_eq!(title, "Sensors");
        assert_eq!(labels(&rows), ["- No sensors yet"]);
        let list = [sensor("n1", true, "pc")];
        let Some(Item::Submenu(_, rows)) = sensors_line(&list, false, true, now, cph) else {
            panic!("no list");
        };
        assert_eq!(rows.len(), 2);
        assert_eq!(labels(&rows[1..]), ["- View only"]);
        assert_eq!(
            unsensor_text("ci", "vps"),
            "\"ci\" stops running on vps. The tasks it started stay."
        );
    }

    #[test]
    fn the_list_shows_only_for_a_bot_that_keeps_schedules() {
        let (now, cph) = (1_797_163_200, 3600);
        assert!(schedules_line(&[], true, false, now, cph).is_none());
        let Some(Item::Submenu(title, rows)) = schedules_line(&[], true, true, now, cph) else {
            panic!("no list");
        };
        assert_eq!(title, "Schedules");
        assert_eq!(labels(&rows), ["- No schedules yet"]);
        let list = [schedule("s1", true, "pc")];
        let Some(Item::Submenu(_, rows)) = schedules_line(&list, false, true, now, cph) else {
            panic!("no list");
        };
        assert_eq!(rows.len(), 2);
        assert_eq!(labels(&rows[1..]), ["- View only"]);
        let o = offer(None);
        assert!(schedules_change(&o, true));
        assert!(!schedules_change(&o, false));
        assert!(!schedules_change(
            &Offer {
                control: false,
                ..o
            },
            true
        ));
        assert!(!schedules_change(&Offer { up: false, ..o }, true));
    }

    #[test]
    fn a_schedules_form_reads_its_name_and_prompt() {
        assert_eq!(schedule_words("", "  "), None);
        assert_eq!(
            schedule_words("Morning brief", "Read my mail and brief me"),
            Some(("Morning brief".into(), "Read my mail and brief me".into()))
        );
        assert_eq!(
            schedule_words("Tidy the downloads", ""),
            Some(("Tidy the downloads".into(), "Tidy the downloads".into()))
        );
        let long = "x".repeat(70);
        let (name, prompt) = schedule_words("", &format!("\n{long}\nmore")).unwrap();
        assert_eq!(name, format!("{}...", "x".repeat(60)));
        assert_eq!(prompt, format!("{long}\nmore"));
    }

    #[test]
    fn the_rhythm_field_offers_examples_then_what_was_typed() {
        let empty = rhythm_suggestions("");
        assert_eq!(empty.len(), 4);
        assert_eq!(
            empty[1],
            ("Weekdays at 07:30".into(), "weekdays 07:30".into())
        );
        assert_eq!(
            rhythm_suggestions("mon 9"),
            [("Mondays at 09:00".to_string(), "monday 09:00".to_string())]
        );
        assert!(rhythm_suggestions("mon").is_empty());
        assert_eq!(
            unschedule_text("Morning brief", "vps"),
            "\"Morning brief\" stops running on vps. The tasks it started stay."
        );
    }

    #[test]
    fn a_schedule_wish_is_told_plainly_and_settles_when_the_list_shows_it() {
        let wish = Wish::ScheduleSwitch {
            on: None,
            schedule: "Morning brief".into(),
            enable: true,
        };
        assert!(asked_text(&wish).contains("switch the bot's schedule \"Morning brief\" on"));
        let list = [schedule("s1", false, "pc")];
        assert!(!SchedWant::Switched("s1".into(), true).shown(&list));
        assert!(SchedWant::Switched("s1".into(), false).shown(&list));
        assert!(SchedWant::Named("Morning brief".into()).shown(&list));
        assert!(!SchedWant::Gone("s1".into()).shown(&list));
        assert!(SchedWant::Gone("s9".into()).shown(&list));
    }
}
