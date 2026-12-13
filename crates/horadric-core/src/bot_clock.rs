//! The bot's clock: recurring tasks the node starts by itself, on its
//! own time, whether the PC is on or not (docs/plan/bot.md, stage 4).
//! A schedule is managed from the phone, the desktop and the node's own
//! terminal, and a task's session may ask for one too, within limits.
//! The messages are in `docs/PORTAL.md`, "The clock".
//!
//! Each firing is an ordinary task through the ledger (`crate::bot`), by
//! `schedule:<id>`, held to the same caps and holds, so nothing a
//! schedule does is more than a controller's `task` could.
//!
//! Times are in a schedule's own time zone. Zones come from the TZif
//! files every Linux has (`/usr/share/zoneinfo`), read by [`Zone::parse`]
//! with no dependency: the 64 bit transitions, and past the last of them
//! the rule in the file's footer. Nothing here reads a file or a clock:
//! the glue hands in the zone and the time.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::bot::{self, Ask, Audit, Ledger, State};
use crate::lore;

/// The file in the node's state folder the schedules are kept in.
pub const FILE: &str = "bot-schedules.json";

/// What a bot that keeps schedules says in its hello. A controller sends
/// `bot_schedule` and shows schedules only to a machine that said it.
pub const HELLO: &str = "schedules";

/// At most this many schedules in all.
pub const MOST: usize = 20;

/// At most this many schedules made by the bot's own sessions in a day.
pub const BOT_A_DAY: usize = 3;

/// A schedule the bot made fires at most every this many hours: a
/// session that asks for work every hour would spend its human's usage
/// on its own say.
pub const BOT_HOURS_LEAST: u32 = 2;

/// A fire missed by more than this, the node being down, is skipped
/// rather than run late: a morning brief at night helps nobody.
pub const LATE_MOST: u64 = 6 * 3600;

/// A schedule's name, in characters.
pub const NAME_MOST: usize = 100;

/// The zone of a schedule that names none, on a node told none.
pub const UTC: &str = "UTC";

const DAY: i64 = 24 * 3600;

/// The days of the week as `when` names them, Sunday first, as
/// [`weekday`] counts them.
pub const DAYS: [&str; 7] = ["sun", "mon", "tue", "wed", "thu", "fri", "sat"];

const DAY_NAMES: [&str; 7] = [
    "Sunday",
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
];

// Time zones.

/// A time zone: what UTC offset holds at any moment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Zone {
    /// The moments the offset changes, ascending, Unix seconds.
    times: Vec<i64>,
    /// For each of [`Zone::times`], the index into [`Zone::offsets`].
    kinds: Vec<usize>,
    /// Seconds east of UTC, per local time type. Never empty.
    offsets: Vec<i32>,
    /// What holds after the last transition, from the footer.
    rule: Option<Rule>,
}

/// A POSIX TZ string's rule: a standard offset, and maybe a daylight
/// saving one with the moments it starts and ends each year.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Rule {
    std: i32,
    dst: Option<Dst>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Dst {
    offset: i32,
    start: (Date, i64),
    end: (Date, i64),
}

/// A day of a year in a TZ string.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Date {
    /// `Mm.w.d`: day `d` (0 Sunday) of week `w` (5 the last) of month `m`.
    Month(u32, u32, u32),
    /// `Jn`: day 1 to 365, February 29 never counted.
    Julian(u32),
    /// `n`: day 0 to 365, February 29 counted.
    Day(u32),
}

impl Zone {
    /// UTC, which needs no file.
    pub fn utc() -> Zone {
        Zone {
            times: Vec::new(),
            kinds: Vec::new(),
            offsets: vec![0],
            rule: None,
        }
    }

    /// A zone with no daylight saving, `offset` seconds east of UTC.
    pub fn fixed(offset: i32) -> Zone {
        Zone {
            offsets: vec![offset],
            ..Zone::utc()
        }
    }

    /// The zone in a TZif file of version 2 or later (RFC 8536). Version
    /// 1 files have only 32 bit times and are refused: every system the
    /// node runs on ships later ones.
    pub fn parse(bytes: &[u8]) -> Result<Zone, String> {
        let bad = || "not a time zone file".to_string();
        let first = header(bytes, 0).ok_or_else(bad)?;
        if bytes[4] < b'2' {
            return Err("a time zone file of version 1, which has no 64 bit times".into());
        }
        let at = 44 + first.block(4, 8)?;
        let counts = header(bytes, at).ok_or_else(bad)?;
        let mut p = at + 44;
        let take = |p: usize, n: usize| bytes.get(p..p + n).ok_or_else(bad);
        let mut times = Vec::with_capacity(counts.time);
        for i in 0..counts.time {
            let b = take(p + 8 * i, 8)?;
            times.push(i64::from_be_bytes(b.try_into().map_err(|_| bad())?));
        }
        p += 8 * counts.time;
        let kinds: Vec<usize> = take(p, counts.time)?.iter().map(|&k| k as usize).collect();
        p += counts.time;
        let mut offsets = Vec::with_capacity(counts.kind);
        for i in 0..counts.kind {
            let b = take(p + 6 * i, 4)?;
            offsets.push(i32::from_be_bytes(b.try_into().map_err(|_| bad())?));
        }
        p += counts.block(8, 12)? - 9 * counts.time;
        if offsets.is_empty() || kinds.iter().any(|&k| k >= offsets.len()) {
            return Err(bad());
        }
        if times.windows(2).any(|w| w[0] >= w[1]) {
            return Err(bad());
        }
        let rule = match bytes.get(p) {
            Some(b'\n') => {
                let rest = &bytes[p + 1..];
                let end = rest.iter().position(|&b| b == b'\n').ok_or_else(bad)?;
                let text = std::str::from_utf8(&rest[..end]).map_err(|_| bad())?;
                if text.is_empty() {
                    None
                } else {
                    Some(
                        parse_rule(text)
                            .ok_or_else(|| format!("a TZ rule it cannot read: {text}"))?,
                    )
                }
            }
            _ => None,
        };
        Ok(Zone {
            times,
            kinds,
            offsets,
            rule,
        })
    }

    /// The zone a POSIX TZ string such as `CET-1CEST,M3.5.0,M10.5.0/3`
    /// says, for tests and for a zone given as one.
    pub fn of_rule(text: &str) -> Option<Zone> {
        let rule = parse_rule(text)?;
        Some(Zone {
            offsets: vec![rule.std],
            rule: Some(rule),
            ..Zone::utc()
        })
    }

    /// Seconds east of UTC at moment `t`.
    pub fn offset(&self, t: i64) -> i32 {
        let i = self.times.partition_point(|&x| x <= t);
        if i == self.times.len() {
            if let Some(rule) = &self.rule {
                return rule.offset(t);
            }
        }
        if i == 0 {
            // Before the first transition the first type holds (RFC 8536).
            return self.offsets[0];
        }
        self.offsets[self.kinds[i - 1]]
    }

    /// The moment the wall clock reads `local` (seconds since 1970 as if
    /// the zone were UTC). A time read twice, as clocks go back, is the
    /// first; one skipped, as clocks go forward, is read as the old
    /// offset would and so falls just after the jump.
    pub fn moment(&self, local: i64) -> i64 {
        let before = self.offset(local - DAY);
        let after = self.offset(local + DAY);
        let mut fits: Vec<i64> = [before, after]
            .into_iter()
            .map(|off| local - i64::from(off))
            .filter(|&t| i64::from(self.offset(t)) == local - t)
            .collect();
        fits.sort_unstable();
        fits.first().copied().unwrap_or(local - i64::from(before))
    }

    /// The wall clock at moment `t`, as [`Zone::moment`] takes it.
    pub fn local(&self, t: i64) -> i64 {
        t + i64::from(self.offset(t))
    }
}

/// The counts of a TZif header.
struct Counts {
    utc: usize,
    std: usize,
    leap: usize,
    time: usize,
    kind: usize,
    chars: usize,
}

impl Counts {
    /// The length of the data block after this header, with times of
    /// `time` bytes and leap records of `leap` bytes.
    fn block(&self, time: usize, leap: usize) -> Result<usize, String> {
        Ok(self.time * (time + 1)
            + self.kind * 6
            + self.chars
            + self.leap * leap
            + self.std
            + self.utc)
    }
}

fn header(bytes: &[u8], at: usize) -> Option<Counts> {
    let h = bytes.get(at..at + 44)?;
    if &h[..4] != b"TZif" {
        return None;
    }
    let n = |i: usize| -> usize {
        let b = &h[20 + 4 * i..24 + 4 * i];
        u32::from_be_bytes([b[0], b[1], b[2], b[3]]) as usize
    };
    let counts = Counts {
        utc: n(0),
        std: n(1),
        leap: n(2),
        time: n(3),
        kind: n(4),
        chars: n(5),
    };
    // A file far larger than any zone is not one; this also keeps the
    // sums above from overflowing.
    let most = 1 << 20;
    [
        counts.utc,
        counts.std,
        counts.leap,
        counts.time,
        counts.kind,
        counts.chars,
    ]
    .iter()
    .all(|&c| c < most)
    .then_some(counts)
}

impl Rule {
    fn offset(&self, t: i64) -> i32 {
        let Some(dst) = &self.dst else {
            return self.std;
        };
        let (year, _, _) = civil(div(t + i64::from(self.std), DAY));
        let at = |(date, time): (Date, i64), offset: i32| {
            days_of(date, year) * DAY + time - i64::from(offset)
        };
        // The start is said in standard time, the end in daylight time.
        let start = at(dst.start, self.std);
        let end = at(dst.end, dst.offset);
        let on = if start < end {
            t >= start && t < end
        } else {
            t >= start || t < end
        };
        if on {
            dst.offset
        } else {
            self.std
        }
    }
}

/// Reads a POSIX TZ string. None for one it cannot.
fn parse_rule(text: &str) -> Option<Rule> {
    let mut s = Scan(text.as_bytes());
    s.name()?;
    let std = -s.hms()?;
    if s.done() {
        return Some(Rule { std, dst: None });
    }
    s.name()?;
    let offset = if s.peek() == Some(b',') {
        std + 3600
    } else {
        -s.hms()?
    };
    let start = s.change()?;
    let end = s.change()?;
    s.done().then_some(Rule {
        std,
        dst: Some(Dst { offset, start, end }),
    })
}

struct Scan<'a>(&'a [u8]);

impl Scan<'_> {
    fn peek(&self) -> Option<u8> {
        self.0.first().copied()
    }

    fn done(&self) -> bool {
        self.0.is_empty()
    }

    fn eat(&mut self, c: u8) -> Option<()> {
        (self.peek()? == c).then(|| self.0 = &self.0[1..])
    }

    /// A zone's abbreviation: letters, or anything in `<>`.
    fn name(&mut self) -> Option<()> {
        if self.peek() == Some(b'<') {
            let end = self.0.iter().position(|&c| c == b'>')?;
            self.0 = &self.0[end + 1..];
            return Some(());
        }
        let n = self
            .0
            .iter()
            .take_while(|c| c.is_ascii_alphabetic())
            .count();
        (n >= 3).then(|| self.0 = &self.0[n..])
    }

    fn number(&mut self) -> Option<i32> {
        let n = self.0.iter().take_while(|c| c.is_ascii_digit()).count();
        if n == 0 || n > 3 {
            return None;
        }
        let v = std::str::from_utf8(&self.0[..n]).ok()?.parse().ok()?;
        self.0 = &self.0[n..];
        Some(v)
    }

    /// `[+-]hh[:mm[:ss]]`, in seconds.
    fn hms(&mut self) -> Option<i32> {
        let sign = match self.peek() {
            Some(b'-') => {
                self.eat(b'-');
                -1
            }
            Some(b'+') => {
                self.eat(b'+');
                1
            }
            _ => 1,
        };
        let mut secs = self.number()? * 3600;
        if self.peek() == Some(b':') {
            self.eat(b':');
            secs += self.number()? * 60;
            if self.peek() == Some(b':') {
                self.eat(b':');
                secs += self.number()?;
            }
        }
        Some(sign * secs)
    }

    /// `,date[/time]`, the time 02:00 when it is left out.
    fn change(&mut self) -> Option<(Date, i64)> {
        self.eat(b',')?;
        let d = self.date()?;
        let time = if self.peek() == Some(b'/') {
            self.eat(b'/')?;
            self.hms()?
        } else {
            2 * 3600
        };
        Some((d, i64::from(time)))
    }

    fn date(&mut self) -> Option<Date> {
        match self.peek()? {
            b'M' => {
                self.eat(b'M');
                let m = self.number()?;
                self.eat(b'.')?;
                let w = self.number()?;
                self.eat(b'.')?;
                let d = self.number()?;
                let ok = (1..=12).contains(&m) && (1..=5).contains(&w) && (0..=6).contains(&d);
                ok.then_some(Date::Month(m as u32, w as u32, d as u32))
            }
            b'J' => {
                self.eat(b'J');
                let n = self.number()?;
                (1..=365).contains(&n).then_some(Date::Julian(n as u32))
            }
            _ => {
                let n = self.number()?;
                (0..=365).contains(&n).then_some(Date::Day(n as u32))
            }
        }
    }
}

/// The day (since 1970) `date` falls on in `year`.
fn days_of(date: Date, year: i64) -> i64 {
    let jan1 = days_from_civil(year, 1, 1);
    match date {
        Date::Julian(n) => {
            let late = leap(year) && n >= 60;
            jan1 + i64::from(n) - 1 + i64::from(late)
        }
        Date::Day(n) => jan1 + i64::from(n),
        Date::Month(m, w, d) => {
            let first = days_from_civil(year, m, 1);
            let mut day = first + i64::from((d + 7 - weekday(first)) % 7) + 7 * i64::from(w - 1);
            let (ny, nm) = if m == 12 {
                (year + 1, 1)
            } else {
                (year, m + 1)
            };
            let next = days_from_civil(ny, nm, 1);
            while day >= next {
                day -= 7;
            }
            day
        }
    }
}

fn leap(y: i64) -> bool {
    (y % 4 == 0 && y % 100 != 0) || y % 400 == 0
}

fn div(a: i64, b: i64) -> i64 {
    a.div_euclid(b)
}

/// Days since 1970-01-01 of a civil date (H. Hinnant's algorithm).
pub fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (i64::from(m) + 9) % 12;
    let doy = (153 * mp + 2) / 5 + i64::from(d) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// The civil date of a day since 1970-01-01.
pub fn civil(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let y = yoe + era * 400 + i64::from(m <= 2);
    (y, m, d)
}

/// The day of the week of a day since 1970, 0 for Sunday: 1970-01-01
/// was a Thursday.
pub fn weekday(days: i64) -> u32 {
    (days + 4).rem_euclid(7) as u32
}

/// Whether `name` may be looked up as a zone file: an IANA name, nothing
/// that climbs out of the zone folder.
pub fn plain_zone(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && !name.starts_with('/')
        && !name
            .split('/')
            .any(|p| p.is_empty() || p == "." || p == "..")
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '_' | '-' | '+'))
}

/// `t` on the wall clock of `zone`, as `2026-12-14 08:00`.
pub fn shown(zone: &Zone, t: u64) -> String {
    let local = zone.local(t as i64);
    let (y, m, d) = civil(div(local, DAY));
    let secs = local.rem_euclid(DAY);
    format!(
        "{y:04}-{m:02}-{d:02} {:02}:{:02}",
        secs / 3600,
        secs % 3600 / 60
    )
}

// When a schedule fires.

/// When a schedule fires, as its message says it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "every", rename_all = "lowercase")]
pub enum When {
    /// Every day at `at`, `HH:MM` on the schedule's wall clock.
    Day { at: String },
    /// Monday to Friday at `at`.
    Weekdays { at: String },
    /// One day a week, `day` one of [`DAYS`], at `at`.
    Week { day: String, at: String },
    /// Every `hours` hours, 1 to 24, counted from when it was made.
    Hours { hours: u32 },
}

/// `HH:MM` as hours and minutes.
pub fn read_at(at: &str) -> Option<(u32, u32)> {
    let (h, m) = at.trim().split_once(':')?;
    let digits = |s: &str, most: usize| {
        (!s.is_empty() && s.len() <= most && s.bytes().all(|b| b.is_ascii_digit()))
            .then(|| s.parse::<u32>().ok())
            .flatten()
    };
    let (h, m) = (digits(h, 2)?, digits(m, 2).filter(|_| m.len() == 2)?);
    (h < 24 && m < 60).then_some((h, m))
}

fn day_index(day: &str) -> Option<u32> {
    let day = day.trim().to_ascii_lowercase();
    DAYS.iter().position(|d| *d == day).map(|i| i as u32)
}

impl When {
    /// The `when` of a message, or why it is none.
    pub fn read(v: &Value) -> Result<When, String> {
        let when: When = serde_json::from_value(v.clone()).map_err(|_| {
            "`when` must say every day, weekdays, week or hours, with the time or the hours."
                .to_string()
        })?;
        when.check()?;
        Ok(match when {
            When::Week { day, at } => When::Week {
                day: day.trim().to_ascii_lowercase(),
                at,
            },
            other => other,
        })
    }

    /// Why it cannot fire, if it cannot.
    pub fn check(&self) -> Result<(), String> {
        let at = |at: &str| {
            read_at(at)
                .map(|_| ())
                .ok_or_else(|| format!("`{at}` is not a time: give it as HH:MM, such as 07:30."))
        };
        match self {
            When::Day { at: a } | When::Weekdays { at: a } => at(a),
            When::Week { day, at: a } => {
                day_index(day).ok_or_else(|| {
                    format!("`{day}` is not a day: give it as mon, tue, wed, thu, fri, sat or sun.")
                })?;
                at(a)
            }
            When::Hours { hours } => (1..=24)
                .contains(hours)
                .then_some(())
                .ok_or_else(|| "Every so many hours is from 1 to 24.".to_string()),
        }
    }

    /// How often, in words.
    pub fn text(&self) -> String {
        match self {
            When::Day { at } => format!("every day at {}", at.trim()),
            When::Weekdays { at } => format!("on weekdays at {}", at.trim()),
            When::Week { day, at } => {
                let name = day_index(day).map_or(day.as_str(), |i| DAY_NAMES[i as usize]);
                format!("every {name} at {}", at.trim())
            }
            When::Hours { hours: 1 } => "every hour".to_string(),
            When::Hours { hours } => format!("every {hours} hours"),
        }
    }

    fn fits(&self, day: u32) -> bool {
        match self {
            When::Day { .. } | When::Hours { .. } => true,
            When::Weekdays { .. } => (1..=5).contains(&day),
            When::Week { day: d, .. } => day_index(d) == Some(day),
        }
    }
}

/// The `when` a command line says: `every` one of day, weekdays, week
/// or hours, with `at`, `day` and `hours` as it needs. Shared by the
/// node's own terminal and a session's request.
pub fn when_of(
    every: &str,
    at: Option<&str>,
    day: Option<&str>,
    hours: Option<&str>,
) -> Result<Value, String> {
    let need = |v: Option<&str>, what: &str| {
        v.map(str::to_string)
            .ok_or_else(|| format!("every {every} needs {what}"))
    };
    let when = match every {
        "day" => json!({"every": "day", "at": need(at, "--at HH:MM")?}),
        "weekdays" => json!({"every": "weekdays", "at": need(at, "--at HH:MM")?}),
        "week" => json!({"every": "week", "day": need(day, "--day mon")?,
            "at": need(at, "--at HH:MM")?}),
        "hours" => {
            let n = need(hours, "--hours N")?;
            let n: u32 = n
                .trim()
                .parse()
                .map_err(|_| format!("--hours takes a number, not `{n}`"))?;
            json!({"every": "hours", "hours": n})
        }
        _ => return Err(format!("`{every}` is not day, weekdays, week or hours")),
    };
    When::read(&when).map(|_| when)
}

/// The first moment after `after` that `when` fires, on `zone`'s wall
/// clock. `made` is when its schedule was made, which every so many
/// hours count from.
pub fn next_fire(when: &When, zone: &Zone, made: u64, after: u64) -> u64 {
    let at = match when {
        When::Hours { hours } => {
            let step = u64::from((*hours).max(1)) * 3600;
            let k = if after < made {
                1
            } else {
                (after - made) / step + 1
            };
            return made + k * step;
        }
        When::Day { at } | When::Weekdays { at } | When::Week { at, .. } => at,
    };
    let (h, m) = read_at(at).unwrap_or((0, 0));
    let today = div(zone.local(after as i64), DAY);
    for d in today - 1..=today + 8 {
        if !when.fits(weekday(d)) {
            continue;
        }
        let t = zone.moment(d * DAY + i64::from(h) * 3600 + i64::from(m) * 60);
        if t > after as i64 {
            return t as u64;
        }
    }
    // Not reached for a `when` that checked, since a week holds every day.
    after + DAY as u64
}

// Schedules.

/// One recurring task.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Schedule {
    pub id: String,
    pub name: String,
    pub when: When,
    /// The IANA zone its times are on.
    pub tz: String,
    /// The human's words each run is given.
    pub prompt: String,
    /// The project its runs work in, as a `task` names it; empty for the
    /// bot's home.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub project: String,
    pub on: bool,
    /// When it fires next, Unix seconds; 0 while it is off.
    pub next: u64,
    /// When it last started a run, 0 for never.
    pub last: u64,
    /// The intent of its last run's task, empty for none.
    pub last_intent: String,
    /// Who made it, or last changed it: as a transport names them, or
    /// `bot:<intent>` for a task's session.
    pub by: String,
    /// When it was made or its `when` last changed: what every so many
    /// hours count from.
    #[serde(default)]
    pub made: u64,
}

impl Schedule {
    /// Whether the bot's own session made it.
    pub fn by_bot(&self) -> bool {
        self.by.starts_with("bot:")
    }

    /// Who its runs are by, as the ledger and the audit name them.
    pub fn runs_by(&self) -> String {
        format!("schedule:{}", self.id)
    }

    /// A run's task, by `intent`.
    pub fn ask(&self, intent: &str) -> Ask {
        Ask {
            intent: intent.to_string(),
            project: self.project.clone(),
            prompt: self.prompt.clone(),
            ..Ask::default()
        }
    }
}

/// The schedules a node keeps in [`FILE`].
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Schedules {
    #[serde(default)]
    pub list: Vec<Schedule>,
    /// When each schedule the bot's sessions made in the last day was
    /// made, for [`BOT_A_DAY`]. Kept apart from the list, so one made and
    /// removed still counts.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bot_made: Vec<u64>,
}

impl Schedules {
    /// The schedules in the text of [`FILE`], none for an empty text.
    /// Err when it does not read: the glue then changes and fires none,
    /// since writing a new file would lose the human's.
    pub fn read(text: &str) -> Result<Schedules, String> {
        if text.trim().is_empty() {
            return Ok(Schedules::default());
        }
        serde_json::from_str(text).map_err(|e| format!("{FILE} does not read: {e}"))
    }

    pub fn write(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_default()
    }

    pub fn get(&self, id: &str) -> Option<&Schedule> {
        self.list.iter().find(|s| s.id == id.trim())
    }

    fn at(&self, id: &str) -> Result<usize, String> {
        self.list
            .iter()
            .position(|s| s.id == id.trim())
            .ok_or_else(|| NO_SUCH.to_string())
    }
}

const NO_SUCH: &str = "The bot has no such schedule.";

/// `bot_schedule`, from a controller: a new schedule with no `id`, or one
/// in place of the schedule `id`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ScheduleAsk {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub id: String,
    pub name: String,
    /// Read with [`When::read`], so a `when` that is wrong is answered
    /// with why rather than dropped as a message that does not read.
    pub when: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tz: Option<String>,
    pub prompt: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub project: String,
    /// Left out: on for a new one, as it was for one replaced.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on: Option<bool>,
}

/// `bot_schedule_remove` and `bot_schedule_run`, from a controller.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IdAsk {
    pub id: String,
}

/// The `error` that answers a schedule's message not taken.
pub fn refused(what: &str, id: &str, why: &str) -> Value {
    let mut msg = json!({"t": "error", "for": what, "text": why});
    if !id.trim().is_empty() {
        msg["id"] = json!(id.trim());
    }
    msg
}

/// A new schedule's id: short, and never one the list has.
fn new_id(list: &[Schedule], name: &str, now: u64) -> String {
    let mut n = 0u64;
    loop {
        let made = format!("{name}\n{now}\n{n}");
        let id = format!("{:08x}", lore::hash(made.as_bytes()) as u32);
        if !list.iter().any(|s| s.id == id) {
            return id;
        }
        n += 1;
    }
}

/// `ask` taken: a new schedule, or one in place of its `id`. `tz` is the
/// zone it is on (the ask's, or the node's when it names none) and
/// `zone` that zone, which the glue has read. Answers the schedules and
/// the schedule's id, or why not. A replaced one keeps when it last ran,
/// and keeps its next fire when its time did not change.
pub fn put(
    mut s: Schedules,
    ask: &ScheduleAsk,
    tz: &str,
    zone: &Zone,
    by: &str,
    now: u64,
) -> Result<(Schedules, String), String> {
    let when = When::read(&ask.when)?;
    let name = ask.name.trim();
    if name.is_empty() {
        return Err("The schedule has no name.".into());
    }
    if name.chars().count() > NAME_MOST {
        return Err(format!(
            "The schedule's name is longer than {NAME_MOST} characters."
        ));
    }
    if ask.prompt.trim().is_empty() {
        return Err("The schedule says nothing to do.".into());
    }
    if ask.prompt.chars().count() > bot::PROMPT_MOST {
        return Err(format!(
            "The schedule's prompt is longer than {} characters.",
            bot::PROMPT_MOST
        ));
    }
    let id = ask.id.trim();
    if id.is_empty() {
        if s.list.len() >= MOST {
            return Err(format!(
                "The bot has {MOST} schedules, its most. Remove one first."
            ));
        }
        let on = ask.on.unwrap_or(true);
        let id = new_id(&s.list, name, now);
        s.list.push(Schedule {
            id: id.clone(),
            name: name.to_string(),
            next: if on {
                next_fire(&when, zone, now, now)
            } else {
                0
            },
            when,
            tz: tz.to_string(),
            prompt: ask.prompt.clone(),
            project: ask.project.trim().to_string(),
            on,
            last: 0,
            last_intent: String::new(),
            by: by.to_string(),
            made: now,
        });
        return Ok((s, id));
    }
    let i = s.at(id)?;
    let old = &s.list[i];
    let on = ask.on.unwrap_or(old.on);
    let same_time = old.when == when && old.tz == tz;
    let made = if same_time { old.made } else { now };
    let next = match (on, same_time && old.on && old.next != 0) {
        (false, _) => 0,
        (true, true) => old.next,
        (true, false) => next_fire(&when, zone, made, now),
    };
    let id = old.id.clone();
    s.list[i] = Schedule {
        id: id.clone(),
        name: name.to_string(),
        when,
        tz: tz.to_string(),
        prompt: ask.prompt.clone(),
        project: ask.project.trim().to_string(),
        on,
        next,
        last: old.last,
        last_intent: old.last_intent.clone(),
        by: by.to_string(),
        made,
    };
    Ok((s, id))
}

/// A schedule a task's session asks for, by `by` (`bot:<intent>`): as
/// [`put`] makes a new one, held to the bot's limits besides: at most
/// [`BOT_A_DAY`] in a day, and never more often than every
/// [`BOT_HOURS_LEAST`] hours.
pub fn bot_put(
    mut s: Schedules,
    ask: &ScheduleAsk,
    tz: &str,
    zone: &Zone,
    by: &str,
    now: u64,
) -> Result<(Schedules, String), String> {
    let when = When::read(&ask.when)?;
    if let When::Hours { hours } = when {
        if hours < BOT_HOURS_LEAST {
            return Err(format!(
                "The bot may schedule work at most every {BOT_HOURS_LEAST} hours. Ask the \
                 human if it must run more often."
            ));
        }
    }
    s.bot_made.retain(|&at| at + DAY as u64 > now);
    if s.bot_made.len() >= BOT_A_DAY {
        return Err(format!(
            "The bot's sessions made {BOT_A_DAY} schedules in the last day, its most. Say in \
             your reply what should be scheduled, and the human can add it."
        ));
    }
    let ask = ScheduleAsk {
        id: String::new(),
        on: Some(true),
        ..ask.clone()
    };
    let (mut s, id) = put(s, &ask, tz, zone, by, now)?;
    s.bot_made.push(now);
    Ok((s, id))
}

/// Schedule `id` turned on or off. Turned on, it fires next as its time
/// next comes from `now`, never for the fires it missed while off.
pub fn set_on(
    mut s: Schedules,
    id: &str,
    on: bool,
    zone: &Zone,
    now: u64,
) -> Result<Schedules, String> {
    let i = s.at(id)?;
    let t = &mut s.list[i];
    if t.on == on {
        return Ok(s);
    }
    t.on = on;
    t.next = if on {
        next_fire(&t.when, zone, t.made, now)
    } else {
        0
    };
    Ok(s)
}

pub fn remove(mut s: Schedules, id: &str) -> Result<Schedules, String> {
    let i = s.at(id)?;
    s.list.remove(i);
    Ok(s)
}

/// What the clock does about a schedule whose time came.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Due {
    /// Start a run: the task by `intent`, which is made of the fire's
    /// time, so a node that dies between taking the task and keeping the
    /// schedule meets the same intent again and starts nothing twice.
    Fire { id: String, intent: String },
    /// Let this fire go: the audit says `why`, `last` stays.
    Skip { id: String, why: String },
}

/// Whether the task of `intent` is still at work or waits to.
pub fn running(ledger: &Ledger, intent: &str) -> bool {
    !intent.is_empty()
        && ledger.task(intent).is_some_and(|t| {
            matches!(
                t.state,
                State::Queued | State::Starting | State::Working | State::Waiting
            )
        })
}

const STILL_RUNNING: &str = "its last run is still at work";

/// What is due at `now`, by the clock's tick.
pub fn due(s: &Schedules, ledger: &Ledger, now: u64) -> Vec<Due> {
    s.list
        .iter()
        .filter(|t| t.on && t.next != 0 && t.next <= now)
        .map(|t| {
            let id = t.id.clone();
            if now - t.next > LATE_MOST {
                Due::Skip {
                    id,
                    why: format!(
                        "it was missed by more than {} hours, the node being down",
                        LATE_MOST / 3600
                    ),
                }
            } else if running(ledger, &t.last_intent) {
                Due::Skip {
                    id,
                    why: STILL_RUNNING.to_string(),
                }
            } else {
                Due::Fire {
                    intent: format!("sched-{}-{}", t.id, t.next),
                    id,
                }
            }
        })
        .collect()
}

/// The intent of a run asked for now, by `bot_schedule_run`, or why not.
pub fn run_now(s: &Schedules, ledger: &Ledger, id: &str, now: u64) -> Result<String, String> {
    let t = s.get(id).ok_or(NO_SUCH)?;
    if running(ledger, &t.last_intent) {
        return Err(format!("{} is not run again: {STILL_RUNNING}.", t.name));
    }
    Ok(format!("sched-{}-run{now}", t.id))
}

/// Schedule `id` started the run `intent` at `now`. A run of its own
/// time moves it on to the next; a run asked for leaves `next` as it is.
pub fn ran(
    mut s: Schedules,
    id: &str,
    intent: &str,
    zone: &Zone,
    now: u64,
    timed: bool,
) -> Schedules {
    if let Some(t) = s.list.iter_mut().find(|t| t.id == id) {
        t.last = now;
        t.last_intent = intent.to_string();
        if timed {
            t.next = next_fire(&t.when, zone, t.made, now);
        }
    }
    s
}

/// Schedule `id` let its fire go: it moves on to the next, `last` stays.
pub fn skipped(mut s: Schedules, id: &str, zone: &Zone, now: u64) -> Schedules {
    if let Some(t) = s.list.iter_mut().find(|t| t.id == id) {
        t.next = next_fire(&t.when, zone, t.made, now);
    }
    s
}

/// The audit line of what happened to schedule `id`: `outcome` is
/// `schedule set`, `schedule removed`, `schedule on`, `schedule off`,
/// `schedule run` or `schedule skipped`, by `by`; `about` its name, and
/// `why` a skip's or a refusal's reason.
pub fn line(now: u64, by: &str, outcome: &str, id: &str, about: &str, why: &str) -> String {
    serde_json::to_string(&Audit {
        at: now,
        outcome: outcome.to_string(),
        by: by.to_string(),
        intent: id.to_string(),
        prompt: about.to_string(),
        session: String::new(),
        branch: String::new(),
        head: None,
        count: None,
        why: (!why.is_empty()).then(|| why.to_string()),
    })
    .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A TZif version 2 file with `transitions` (moment, index into
    /// `types`) and `types` (offset, dst), and `footer`. Built here so the
    /// tests run where no zone files are, Windows among them.
    fn tzif(transitions: &[(i64, u8)], types: &[(i32, bool)], footer: &str) -> Vec<u8> {
        let chars = b"LMT\0";
        let head = || {
            let mut h = b"TZif2".to_vec();
            h.extend([0u8; 15]);
            for n in [0, 0, 0, transitions.len(), types.len(), chars.len()] {
                h.extend((n as u32).to_be_bytes());
            }
            h
        };
        let mut out = head();
        for (t, _) in transitions {
            out.extend((*t as i32).to_be_bytes());
        }
        out.extend(transitions.iter().map(|(_, k)| *k));
        for (off, dst) in types {
            out.extend(off.to_be_bytes());
            out.push(u8::from(*dst));
            out.push(0);
        }
        out.extend(chars);
        out.extend(head());
        for (t, _) in transitions {
            out.extend(t.to_be_bytes());
        }
        out.extend(transitions.iter().map(|(_, k)| *k));
        for (off, dst) in types {
            out.extend(off.to_be_bytes());
            out.push(u8::from(*dst));
            out.push(0);
        }
        out.extend(chars);
        out.push(b'\n');
        out.extend(footer.as_bytes());
        out.push(b'\n');
        out
    }

    fn at(y: i64, m: u32, d: u32, h: i64, min: i64) -> i64 {
        days_from_civil(y, m, d) * DAY + h * 3600 + min * 60
    }

    /// Copenhagen with the 2026 changes as transitions and its rule after.
    fn copenhagen() -> Zone {
        let bytes = tzif(
            &[(at(2026, 3, 29, 1, 0), 1), (at(2026, 10, 25, 1, 0), 0)],
            &[(3600, false), (7200, true)],
            "CET-1CEST,M3.5.0,M10.5.0/3",
        );
        Zone::parse(&bytes).expect("reads")
    }

    #[test]
    fn dates_are_counted_as_the_calendar_does() {
        assert_eq!(days_from_civil(1970, 1, 1), 0);
        assert_eq!(civil(0), (1970, 1, 1));
        for d in [-800_000, -1, 59, 365, 11_000, 20_800, 2_000_000] {
            let (y, m, dd) = civil(d);
            assert_eq!(days_from_civil(y, m, dd), d);
        }
        assert_eq!(civil(days_from_civil(2024, 2, 29)), (2024, 2, 29));
        // 2026-12-14 is a Monday.
        assert_eq!(weekday(days_from_civil(2026, 12, 14)), 1);
    }

    #[test]
    fn a_zone_file_says_the_offset_through_daylight_saving_and_past_its_last_change() {
        let z = copenhagen();
        assert_eq!(z.offset(at(2026, 1, 10, 12, 0)), 3600);
        assert_eq!(z.offset(at(2026, 3, 29, 0, 59)), 3600);
        assert_eq!(z.offset(at(2026, 3, 29, 1, 0)), 7200);
        assert_eq!(z.offset(at(2026, 10, 25, 0, 59)), 7200);
        assert_eq!(z.offset(at(2026, 10, 25, 1, 0)), 3600);
        // Past the file's last transition, its footer rule: in 2030 the
        // last Sundays are March 31 and October 27.
        assert_eq!(z.offset(at(2030, 3, 31, 0, 59)), 3600);
        assert_eq!(z.offset(at(2030, 3, 31, 1, 0)), 7200);
        assert_eq!(z.offset(at(2030, 10, 27, 0, 59)), 7200);
        assert_eq!(z.offset(at(2030, 10, 27, 1, 0)), 3600);
        // Before the first transition the first type holds.
        assert_eq!(z.offset(at(1990, 7, 1, 0, 0)), 3600);
        // The same from the rule alone.
        let r = Zone::of_rule("CET-1CEST,M3.5.0,M10.5.0/3").unwrap();
        assert_eq!(r.offset(at(2026, 7, 1, 0, 0)), 7200);
        assert_eq!(r.offset(at(2026, 12, 1, 0, 0)), 3600);
    }

    #[test]
    fn other_rules_read_too() {
        let ny = Zone::of_rule("EST5EDT,M3.2.0,M11.1.0").unwrap();
        // 2026: second Sunday of March is the 8th, 2:00 EST is 7:00 UTC.
        assert_eq!(ny.offset(at(2026, 3, 8, 6, 59)), -5 * 3600);
        assert_eq!(ny.offset(at(2026, 3, 8, 7, 0)), -4 * 3600);
        assert_eq!(ny.offset(at(2026, 11, 1, 5, 59)), -4 * 3600);
        assert_eq!(ny.offset(at(2026, 11, 1, 6, 0)), -5 * 3600);
        // The southern half: daylight saving across the new year.
        let syd = Zone::of_rule("AEST-10AEDT,M10.1.0,M4.1.0/3").unwrap();
        assert_eq!(syd.offset(at(2026, 1, 15, 0, 0)), 11 * 3600);
        assert_eq!(syd.offset(at(2026, 6, 15, 0, 0)), 10 * 3600);
        let fixed = Zone::of_rule("<+0530>-5:30").unwrap();
        assert_eq!(fixed.offset(0), 5 * 3600 + 1800);
        assert!(Zone::of_rule("nonsense").is_none());
        assert!(Zone::parse(b"not a zone").is_err());
    }

    fn daily(at: &str) -> When {
        When::Day { at: at.into() }
    }

    #[test]
    fn a_daily_fire_keeps_its_wall_clock_time_across_daylight_saving() {
        let z = copenhagen();
        let w = daily("08:00");
        // On March 28 (CET) 08:00 is 07:00 UTC, on March 29 (CEST) 06:00.
        let n = next_fire(&w, &z, 0, at(2026, 3, 28, 7, 0) as u64);
        assert_eq!(n, at(2026, 3, 29, 6, 0) as u64);
        let n = next_fire(&w, &z, 0, at(2026, 3, 28, 6, 59) as u64);
        assert_eq!(n, at(2026, 3, 28, 7, 0) as u64);
        // And back in October.
        let n = next_fire(&w, &z, 0, at(2026, 10, 24, 6, 0) as u64);
        assert_eq!(n, at(2026, 10, 25, 7, 0) as u64);
        // In 2030, from the footer rule.
        let n = next_fire(&w, &z, 0, at(2030, 3, 30, 7, 0) as u64);
        assert_eq!(n, at(2030, 3, 31, 6, 0) as u64);
        assert_eq!(shown(&z, n), "2030-03-31 08:00");
    }

    #[test]
    fn a_time_the_clock_skips_fires_after_the_jump_and_one_it_repeats_fires_once() {
        let z = copenhagen();
        // 02:30 does not happen on March 29: it fires at 03:30 CEST.
        let n = next_fire(&daily("02:30"), &z, 0, at(2026, 3, 28, 12, 0) as u64);
        assert_eq!(n, at(2026, 3, 29, 1, 30) as u64);
        // 02:30 happens twice on October 25: the first one.
        let n = next_fire(&daily("02:30"), &z, 0, at(2026, 10, 24, 12, 0) as u64);
        assert_eq!(n, at(2026, 10, 25, 0, 30) as u64);
        let then = next_fire(&daily("02:30"), &z, 0, n);
        assert_eq!(then, at(2026, 10, 26, 1, 30) as u64);
    }

    #[test]
    fn weekdays_and_a_weekly_day_fire_on_their_days() {
        let z = Zone::utc();
        // 2026-12-11 is a Friday.
        let fri = at(2026, 12, 11, 9, 0) as u64;
        let w = When::Weekdays { at: "08:00".into() };
        assert_eq!(next_fire(&w, &z, 0, fri), at(2026, 12, 14, 8, 0) as u64);
        let w = When::Week {
            day: "wed".into(),
            at: "17:45".into(),
        };
        assert_eq!(next_fire(&w, &z, 0, fri), at(2026, 12, 16, 17, 45) as u64);
        let w = When::Week {
            day: "fri".into(),
            at: "09:00".into(),
        };
        assert_eq!(next_fire(&w, &z, 0, fri), at(2026, 12, 18, 9, 0) as u64);
        let w = When::Week {
            day: "fri".into(),
            at: "09:01".into(),
        };
        assert_eq!(next_fire(&w, &z, 0, fri), fri + 60);
    }

    #[test]
    fn every_so_many_hours_counts_from_when_it_was_made() {
        let z = copenhagen();
        let w = When::Hours { hours: 3 };
        let made = 1_000_000;
        assert_eq!(next_fire(&w, &z, made, made), made + 3 * 3600);
        assert_eq!(next_fire(&w, &z, made, made + 3 * 3600), made + 6 * 3600);
        assert_eq!(
            next_fire(&w, &z, made, made + 7 * 3600 + 5),
            made + 9 * 3600
        );
        // Daylight saving changes nothing about hours.
        let dst = at(2026, 3, 29, 0, 0) as u64;
        assert_eq!(next_fire(&w, &z, dst, dst), dst + 3 * 3600);
    }

    #[test]
    fn a_when_is_read_or_refused_with_why() {
        assert_eq!(
            When::read(&json!({"every": "day", "at": "07:30"})),
            Ok(daily("07:30"))
        );
        assert_eq!(
            When::read(&json!({"every": "week", "day": "Mon", "at": "7:30"})),
            Ok(When::Week {
                day: "mon".into(),
                at: "7:30".into()
            })
        );
        for bad in [
            json!({"every": "day", "at": "24:00"}),
            json!({"every": "day", "at": "8"}),
            json!({"every": "day", "at": "08:5"}),
            json!({"every": "week", "day": "monday", "at": "08:00"}),
            json!({"every": "hours", "hours": 0}),
            json!({"every": "hours", "hours": 25}),
            json!({"every": "month", "at": "08:00"}),
            json!({"every": "day"}),
        ] {
            assert!(When::read(&bad).is_err(), "{bad}");
        }
        assert_eq!(
            when_of("week", Some("08:00"), Some("fri"), None),
            Ok(json!({"every": "week", "day": "fri", "at": "08:00"}))
        );
        assert_eq!(
            when_of("hours", None, None, Some("4")),
            Ok(json!({"every": "hours", "hours": 4}))
        );
        assert!(when_of("day", None, None, None).is_err());
        assert_eq!(daily("08:00").text(), "every day at 08:00");
        assert_eq!(
            When::Week {
                day: "mon".into(),
                at: "08:00".into()
            }
            .text(),
            "every Monday at 08:00"
        );
        assert!(plain_zone("Europe/Copenhagen"));
        assert!(plain_zone("Etc/GMT+1"));
        for bad in ["", "/etc/passwd", "../x", "Europe/../../x", "a b"] {
            assert!(!plain_zone(bad), "{bad}");
        }
    }

    fn ask(name: &str, when: Value) -> ScheduleAsk {
        ScheduleAsk {
            name: name.into(),
            when,
            prompt: "Write my morning brief".into(),
            ..ScheduleAsk::default()
        }
    }

    const NOW: u64 = 1_800_000_000;

    #[test]
    fn a_schedule_is_made_replaced_turned_off_and_removed() {
        let z = Zone::utc();
        let (s, id) = put(
            Schedules::default(),
            &ask("Brief", json!({"every": "day", "at": "07:00"})),
            "UTC",
            &z,
            "phone",
            NOW,
        )
        .unwrap();
        let t = s.get(&id).unwrap().clone();
        assert!(t.on);
        assert_eq!(t.next, next_fire(&daily("07:00"), &z, NOW, NOW));
        assert_eq!((t.last, t.by.as_str(), t.tz.as_str()), (0, "phone", "UTC"));
        // Replaced with the same time, it keeps its next fire and its last.
        let s = ran(s, &id, "sched-x", &z, NOW + 5, false);
        let mut again = ask("Brief, longer", json!({"every": "day", "at": "07:00"}));
        again.id = id.clone();
        let (s, same) = put(s, &again, "UTC", &z, "pc", NOW + 10).unwrap();
        assert_eq!(same, id);
        let t2 = s.get(&id).unwrap();
        assert_eq!(
            (t2.next, t2.last, t2.name.as_str(), t2.by.as_str()),
            (t.next, NOW + 5, "Brief, longer", "pc")
        );
        // A new time moves it.
        again.when = json!({"every": "day", "at": "09:00"});
        let (s, _) = put(s, &again, "UTC", &z, "pc", NOW + 10).unwrap();
        assert_eq!(
            s.get(&id).unwrap().next,
            next_fire(&daily("09:00"), &z, NOW, NOW + 10)
        );
        let s = set_on(s, &id, false, &z, NOW + 20).unwrap();
        assert_eq!(
            (s.get(&id).unwrap().on, s.get(&id).unwrap().next),
            (false, 0)
        );
        assert!(due(&s, &Ledger::default(), NOW + 10 * DAY as u64).is_empty());
        let s = set_on(s, &id, true, &z, NOW + 20).unwrap();
        assert!(s.get(&id).unwrap().next > NOW + 20);
        let s = remove(s, &id).unwrap();
        assert!(s.list.is_empty());
        assert_eq!(remove(s.clone(), &id), Err(NO_SUCH.to_string()));
        again.id = "nope".into();
        assert_eq!(
            put(s, &again, "UTC", &z, "pc", NOW).map(|_| ()),
            Err(NO_SUCH.to_string())
        );
    }

    #[test]
    fn a_schedule_that_says_nothing_or_too_much_is_refused() {
        let z = Zone::utc();
        let day = json!({"every": "day", "at": "07:00"});
        let mut a = ask("", day.clone());
        assert!(put(Schedules::default(), &a, "UTC", &z, "pc", NOW).is_err());
        a.name = "x".repeat(NAME_MOST + 1);
        assert!(put(Schedules::default(), &a, "UTC", &z, "pc", NOW).is_err());
        let mut a = ask("Brief", day.clone());
        a.prompt = " ".into();
        assert!(put(Schedules::default(), &a, "UTC", &z, "pc", NOW).is_err());
        let mut s = Schedules::default();
        for n in 0..MOST {
            s = put(s, &ask(&format!("n{n}"), day.clone()), "UTC", &z, "pc", NOW)
                .unwrap()
                .0;
        }
        let ids: std::collections::HashSet<_> = s.list.iter().map(|t| t.id.clone()).collect();
        assert_eq!(ids.len(), MOST);
        assert!(put(s, &ask("one more", day), "UTC", &z, "pc", NOW).is_err());
    }

    #[test]
    fn the_bot_makes_three_a_day_and_none_more_often_than_every_two_hours() {
        let z = Zone::utc();
        let by = "bot:i1";
        let hourly = ask("Check", json!({"every": "hours", "hours": 1}));
        assert!(bot_put(Schedules::default(), &hourly, "UTC", &z, by, NOW).is_err());
        let two = ask("Check", json!({"every": "hours", "hours": 2}));
        let mut s = Schedules::default();
        for n in 0..BOT_A_DAY {
            let (next, id) = bot_put(s, &two, "UTC", &z, by, NOW + n as u64).unwrap();
            assert!(next.get(&id).unwrap().by_bot());
            s = next;
        }
        assert!(bot_put(s.clone(), &two, "UTC", &z, by, NOW + 100).is_err());
        // One removed still counts; a day later there is room again.
        let first = s.list[0].id.clone();
        let s = remove(s, &first).unwrap();
        assert!(bot_put(s.clone(), &two, "UTC", &z, by, NOW + 100).is_err());
        assert!(bot_put(s, &two, "UTC", &z, by, NOW + DAY as u64 + 10).is_ok());
    }

    fn ledger_with(intent: &str, state: State) -> Ledger {
        let ask = Ask {
            intent: intent.into(),
            project: "/p".into(),
            prompt: "Brief".into(),
            ..Ask::default()
        };
        let (mut l, _, _) = bot::take(Ledger::default(), &ask, "x", &[], 1);
        l.tasks[0].state = state;
        l
    }

    #[test]
    fn a_due_schedule_fires_once_and_is_skipped_while_its_last_run_works_or_too_late() {
        let z = Zone::utc();
        let (s, id) = put(
            Schedules::default(),
            &ask("Brief", json!({"every": "hours", "hours": 2})),
            "UTC",
            &z,
            "pc",
            NOW,
        )
        .unwrap();
        let next = s.get(&id).unwrap().next;
        assert!(due(&s, &Ledger::default(), next - 1).is_empty());
        let intent = format!("sched-{id}-{next}");
        assert_eq!(
            due(&s, &Ledger::default(), next + 30),
            [Due::Fire {
                id: id.clone(),
                intent: intent.clone()
            }]
        );
        let s = ran(s, &id, &intent, &z, next + 30, true);
        let t = s.get(&id).unwrap();
        assert_eq!(
            (t.last, t.next, t.last_intent.as_str()),
            (next + 30, next + 2 * 3600, intent.as_str())
        );
        // Its run still works when the next time comes: skipped, `last` stays.
        let then = t.next;
        for state in [
            State::Queued,
            State::Starting,
            State::Working,
            State::Waiting,
        ] {
            let l = ledger_with(&intent, state);
            assert!(
                matches!(&due(&s, &l, then)[..], [Due::Skip { .. }]),
                "{state:?}"
            );
            assert!(run_now(&s, &l, &id, then).is_err());
        }
        let l = ledger_with(&intent, State::Done);
        assert!(matches!(&due(&s, &l, then)[..], [Due::Fire { .. }]));
        assert_eq!(
            run_now(&s, &l, &id, then),
            Ok(format!("sched-{id}-run{then}"))
        );
        let skipped_s = skipped(s.clone(), &id, &z, then);
        let t = skipped_s.get(&id).unwrap();
        assert_eq!((t.last, t.next), (next + 30, then + 2 * 3600));
        // A node down past a fire: less than six hours late runs once,
        // more is skipped, and either way the next is in the future.
        assert!(matches!(
            &due(&s, &l, then + LATE_MOST)[..],
            [Due::Fire { .. }]
        ));
        assert!(matches!(
            &due(&s, &l, then + LATE_MOST + 1)[..],
            [Due::Skip { .. }]
        ));
        let late = then + 30 * 3600;
        let after = ran(s.clone(), &id, "x", &z, late, true)
            .get(&id)
            .unwrap()
            .next;
        assert!(after > late && after <= late + 2 * 3600);
    }

    #[test]
    fn a_run_waits_in_the_queue_while_the_bot_is_held_or_full_and_is_refused_past_it() {
        let run = |n: usize| Ask {
            intent: format!("sched-a-{n}"),
            project: "/p".into(),
            prompt: "Brief".into(),
            ..Ask::default()
        };
        let held = Ledger {
            hold: true,
            ..Ledger::default()
        };
        // A controller's task is refused on hold; a run is queued.
        let (_, refused, _) = bot::take(held.clone(), &run(0), "pc", &[], 1);
        assert_eq!(refused, Err(bot::Refused::Held));
        let mut l = held;
        for n in 0..bot::MOST_QUEUED {
            let (next, taken, effects) = bot::take_scheduled(l, &run(n), "schedule:a", &[], 1);
            taken.expect("queued");
            assert!(!effects
                .iter()
                .any(|e| matches!(e, bot::Effect::Launch { .. })));
            l = next;
        }
        assert_eq!(l.queued(), bot::MOST_QUEUED);
        let (_, full, _) = bot::take_scheduled(l.clone(), &run(99), "schedule:a", &[], 1);
        assert_eq!(full, Err(bot::Refused::Full));
        // Freed, the oldest start.
        let (l, _) = bot::step(
            l,
            &bot::Event::Hold {
                on: false,
                by: "pc".into(),
            },
            2,
        );
        assert_eq!(l.active(), bot::MOST_ACTIVE);
        assert_eq!(l.tasks[0].by, "schedule:a");
        // On a bot that is free, a run starts at once.
        let (_, _, effects) = bot::take_scheduled(Ledger::default(), &run(0), "schedule:a", &[], 1);
        assert!(effects
            .iter()
            .any(|e| matches!(e, bot::Effect::Launch { .. })));
    }

    #[test]
    fn a_schedules_message_reads_and_errors_name_the_schedule() {
        let msg = json!({"t": "bot_schedule", "name": "Brief", "when": {"every": "weekdays", "at": "07:00"},
            "tz": "Europe/Copenhagen", "prompt": "Brief me"});
        let heard = bot::Heard::read(&msg).expect("reads");
        let bot::Heard::BotSchedule(a) = heard else {
            panic!("{heard:?}")
        };
        assert_eq!(
            (a.id.as_str(), a.tz.as_deref(), a.on),
            ("", Some("Europe/Copenhagen"), None)
        );
        assert!(matches!(
            bot::Heard::read(&json!({"t": "bot_schedule_run", "id": "ab12"})),
            Some(bot::Heard::BotScheduleRun(IdAsk { .. }))
        ));
        assert_eq!(
            refused("bot_schedule", "", "No."),
            json!({"t": "error", "for": "bot_schedule", "text": "No."})
        );
        assert_eq!(
            refused("bot_schedule_run", "ab12", "No."),
            json!({"t": "error", "for": "bot_schedule_run", "id": "ab12", "text": "No."})
        );
    }
}
