//! Doing by name what a menu, a button or a shortcut in Horadric does:
//! the pure half of `acting.rs` in `horadric-ui`, which answers the menus
//! and questions for the Hireling while the click's own function runs.
//!
//! Names come from a voice, so they are matched loosely, but a name that
//! fits two things is never settled by a guess: the answer says which
//! there are, and the Hireling asks for one of them.

/// How many names an answer gives when a name was not found.
const NAMED: usize = 40;
/// How much of a dialog's text an answer repeats, in characters.
const TEXT_MOST: usize = 600;

/// `s` as it is compared: lower case words with punctuation as spaces.
/// An apostrophe is dropped, so "Talker's" and "talkers" are one, and
/// "point" between numbers is how a voice says the dot.
pub fn plain(s: &str) -> String {
    let spaced: String = s
        .chars()
        .filter(|c| !matches!(c, '\'' | '\u{2019}'))
        .flat_map(char::to_lowercase)
        .map(|c| if c.is_alphanumeric() { c } else { ' ' })
        .collect();
    let words: Vec<&str> = spaced.split_whitespace().collect();
    let number = |w: Option<&&str>| w.is_some_and(|w| w.bytes().all(|b| b.is_ascii_digit()));
    let mut out: Vec<&str> = Vec::with_capacity(words.len());
    for (i, w) in words.iter().enumerate() {
        let dot = matches!(*w, "point" | "punkt" | "komma")
            && i > 0
            && number(words.get(i - 1))
            && number(words.get(i + 1));
        if !dot {
            out.push(w);
        }
    }
    out.join(" ")
}

/// Whether every word of `few` is among the words of `many`, a plural s
/// aside. Both as [`plain`] gives them.
pub(crate) fn holds_words(many: &str, few: &str) -> bool {
    let stem = |w: &str| match w.len() {
        0..=3 => w.to_string(),
        _ => w.trim_end_matches('s').to_string(),
    };
    let many: Vec<String> = many.split(' ').map(stem).collect();
    !few.is_empty() && few.split(' ').all(|w| many.contains(&stem(w)))
}

/// A line of a menu, as the app's own menus are made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Line {
    Action {
        id: usize,
        /// With what stands right aligned after a tab.
        label: String,
        checked: bool,
    },
    /// Shown but not to be picked: a heading, or what cannot be done now.
    Disabled(String),
    Separator,
    Submenu(String, Vec<Line>),
}

/// A line of a menu with the way down to it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice {
    /// None for a line that can not be picked.
    pub id: Option<usize>,
    /// "Other PCs > The bot > Join".
    pub path: String,
    /// What stood after the tab: a shortcut, a folder, a count.
    pub detail: String,
    /// Ticked, so picking it most often turns it off.
    pub checked: bool,
}

impl Choice {
    /// The line's own name, without the way down to it.
    fn label(&self) -> &str {
        self.path.rsplit(" > ").next().unwrap_or(&self.path)
    }
}

/// Every line of a menu and its submenus, in order. Lines that read the
/// same are numbered, so that each can be named.
pub fn flatten(lines: &[Line]) -> Vec<Choice> {
    let mut out: Vec<Choice> = Vec::new();
    walk(lines, "", &mut out);
    for i in 0..out.len() {
        let same = |c: &Choice| c.id.is_some() && c.detail == out[i].detail;
        let twins = out[..i]
            .iter()
            .filter(|c| same(c) && (c.path == out[i].path || twin_of(&c.path, &out[i].path)))
            .count();
        if twins > 0 && out[i].id.is_some() {
            out[i].path = format!("{} ({})", out[i].path, twins + 1);
        }
    }
    out
}

/// Whether `path` is `of` with a twin's number after it.
fn twin_of(path: &str, of: &str) -> bool {
    path.strip_prefix(of)
        .and_then(|r| r.strip_prefix(" ("))
        .and_then(|r| r.strip_suffix(')'))
        .is_some_and(|n| n.parse::<usize>().is_ok())
}

fn walk(lines: &[Line], under: &str, out: &mut Vec<Choice>) {
    let split = |label: &str| match label.split_once('\t') {
        Some((a, b)) => (a.trim().to_string(), b.trim().to_string()),
        None => (label.trim().to_string(), String::new()),
    };
    let path = |name: &str| match under {
        "" => name.to_string(),
        _ => format!("{under} > {name}"),
    };
    for line in lines {
        match line {
            Line::Separator => {}
            Line::Submenu(label, inner) => walk(inner, &path(&split(label).0), out),
            Line::Disabled(label) => {
                let (name, detail) = split(label);
                out.push(Choice {
                    id: None,
                    path: path(&name),
                    detail,
                    checked: false,
                });
            }
            Line::Action { id, label, checked } => {
                let (name, detail) = split(label);
                out.push(Choice {
                    id: Some(*id),
                    path: path(&name),
                    detail,
                    checked: *checked,
                });
            }
        }
    }
}

/// A line found by name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub id: usize,
    pub path: String,
    pub checked: bool,
    /// What the name went on with past this line, for the next menu or
    /// question: "Cast > Fix the clock" picks Cast, which asks where.
    pub rest: Option<String>,
    /// What tells it from another line of the same path.
    pub detail: String,
}

/// The line `found` was, in the same menu opened again to pick it: its
/// name may stand there twice, told apart by its detail alone, and the
/// detail may be an age that went on meanwhile.
pub fn again(choices: &[Choice], found: &Found) -> Result<Found, String> {
    let same: Vec<&Choice> = choices
        .iter()
        .filter(|c| c.id.is_some() && c.path == found.path)
        .collect();
    let one = |fits: &dyn Fn(&Choice) -> bool| {
        let mut all = same.iter().filter(|c| fits(c));
        all.next().filter(|_| all.next().is_none())
    };
    let hit = one(&|c| c.detail == found.detail)
        .or_else(|| one(&|c| c.id == Some(found.id)))
        .or_else(|| one(&|_| true));
    match hit {
        Some(c) => Ok(Found {
            id: c.id.unwrap_or_default(),
            checked: c.checked,
            detail: c.detail.clone(),
            ..found.clone()
        }),
        None => pick_line(choices, &found.path),
    }
}

/// How a name may fit a line, surest first.
const STRICT: [fn(&Choice, &str) -> bool; 3] = [
    |c, w| plain(&c.path) == w || plain(&format!("{} {}", c.path, c.detail)) == w,
    |c, w| plain(c.label()) == w || plain(&format!("{} {}", c.label(), c.detail)) == w,
    |c, w| plain(&c.path).ends_with(&format!(" {w}")) && w.starts_with(&parent_tail(c)),
];
const LOOSE: [fn(&Choice, &str) -> bool; 2] = [
    |c, w| plain(c.label()).starts_with(&format!("{w} ")),
    |c, w| holds_words(&plain(&format!("{} {}", c.path, c.detail)), w),
];
/// The same words, but for those a voice adds, leaves out or swaps.
const SAME: [fn(&Choice, &str) -> bool; 1] = [same];

/// Words that say nothing about which line is meant.
const FILL: [&str; 13] = [
    "the", "this", "that", "a", "an", "my", "it", "please", "current", "den", "det", "denne",
    "dette",
];
/// What a line is about, as against what it does to it.
const THINGS: [&str; 9] = [
    "session", "project", "quest", "stone", "tile", "chat", "terminal", "tab", "turn",
];

/// The words of `s` that matter: what is done, then what to.
fn bare(s: &str) -> (Vec<String>, Vec<&'static str>) {
    let (mut does, mut things) = (Vec::new(), Vec::new());
    for w in plain(s)
        .split(' ')
        .filter(|w| !w.is_empty() && !FILL.contains(w))
    {
        match THINGS
            .iter()
            .find(|t| **t == w || w.strip_suffix('s') == Some(t))
        {
            Some(t) => things.push(*t),
            None => does.push(match w {
                "close" => "end".to_string(),
                "remove" => "delete".to_string(),
                w => w.to_string(),
            }),
        }
    }
    // To open or show a thing is what picking its line does.
    let rest: Vec<String> = does
        .iter()
        .filter(|w| !matches!(w.as_str(), "open" | "show"))
        .cloned()
        .collect();
    if !rest.is_empty() || !things.is_empty() {
        does = rest;
    }
    does.sort();
    things.sort_unstable();
    things.dedup();
    (does, things)
}

fn same(c: &Choice, w: &str) -> bool {
    let (does, to) = bare(c.label());
    let (said, about) = bare(w);
    if does.is_empty() && to.is_empty() {
        return false;
    }
    // Named another thing than the line is about, it is not the line:
    // "end session" closes no project.
    let fits = match (to.is_empty(), about.is_empty()) {
        (_, true) => !does.is_empty(),
        (true, false) => !ends(&c.path),
        (false, false) => about.iter().all(|t| to.contains(t)),
    };
    does == said && fits
}

/// Whether the line at `path` ends or deletes something, by the word each
/// step down to it begins with. Such a line is run only when it was named.
pub fn ends(path: &str) -> bool {
    path.split(" > ").any(|part| {
        let part = plain(part);
        let first = part.split(' ').next().unwrap_or_default();
        matches!(
            first,
            "end"
                | "close"
                | "delete"
                | "remove"
                | "forget"
                | "quit"
                | "exit"
                | "stop"
                | "clear"
                | "discard"
                | "kill"
                | "leave"
                | "disarm"
                | "merge"
                | "ship"
        ) || [
            "cast out",
            "sign out",
            "log out",
            "start over",
            "switch off",
            "take it back",
        ]
        .iter()
        .any(|w| part.starts_with(w))
    })
}

/// The submenu a line stands in, so that "The bot > Join" may leave out
/// what is above, while the end of a label alone names nothing.
fn parent_tail(c: &Choice) -> String {
    let mut parts = c.path.rsplit(" > ");
    parts.next();
    parts.next().map(plain).unwrap_or_else(|| "\0".into())
}

/// `said` without a leading open or show, as "open settings" is said of a
/// line that reads "Settings".
fn led(said: &str) -> &str {
    let (first, rest) = said.trim().split_once(' ').unwrap_or((said, ""));
    match plain(first).as_str() {
        "open" | "show" | "vis" if !rest.trim().is_empty() => {
            let rest = rest.trim_start();
            rest.strip_prefix("the ").unwrap_or(rest)
        }
        _ => said,
    }
}

/// The line `wanted` names for sure: whole, or but for words that say
/// nothing. None when there is no such line here, Err when it is several,
/// or one that can not be picked now.
pub fn sure_line(choices: &[Choice], wanted: &str) -> Result<Option<Found>, String> {
    if let Some(found) = named_line(choices, wanted)? {
        return Ok(Some(found));
    }
    same_line(choices, wanted)
}

/// The line that reads as `wanted` does but for words that say nothing.
pub fn same_line(choices: &[Choice], wanted: &str) -> Result<Option<Found>, String> {
    match plain(wanted) {
        w if w.is_empty() => Ok(None),
        w => fit(choices, wanted, &w, &SAME),
    }
}

/// The line `wanted` names whole, or with its next one after it.
pub fn named_line(choices: &[Choice], wanted: &str) -> Result<Option<Found>, String> {
    let found = named(choices, wanted)?;
    match (found, led(wanted)) {
        (None, rest) if rest != wanted => named(choices, rest),
        (found, _) => Ok(found),
    }
}

fn named(choices: &[Choice], wanted: &str) -> Result<Option<Found>, String> {
    let whole = plain(wanted);
    if whole.is_empty() {
        return Ok(None);
    }
    if let Some(found) = fit(choices, wanted, &whole, &STRICT)? {
        return Ok(Some(found));
    }
    let parts: Vec<&str> = wanted.split('>').map(str::trim).collect();
    for n in (1..parts.len()).rev() {
        let head = plain(&parts[..n].join(" "));
        if head.is_empty() {
            continue;
        }
        if let Some(found) = fit(choices, &parts[..n].join(" > "), &head, &STRICT)? {
            let rest = parts[n..].join(" > ");
            return Ok(Some(Found {
                rest: (!rest.is_empty()).then_some(rest),
                ..found
            }));
        }
    }
    Ok(None)
}

/// The one line `wanted` names by some of its words. One that ends or
/// deletes something is given back as a choice, not as found.
pub fn near_line(choices: &[Choice], wanted: &str) -> Result<Option<Found>, String> {
    let whole = plain(wanted);
    if whole.is_empty() {
        return Ok(None);
    }
    let found = fit(choices, wanted, &whole, &LOOSE)?;
    match found {
        Some(f) if ends(&f.path) => Err(format!(
            "\"{wanted}\" may mean \"{}\". Nothing was done: if that is what is meant, call \
             again with its whole name.",
            f.path
        )),
        found => Ok(found),
    }
}

/// The line `wanted` names. Err says why none, with the lines there are.
pub fn pick_line(choices: &[Choice], wanted: &str) -> Result<Found, String> {
    if plain(wanted).is_empty() {
        return Err(format!("Name one of: {}.", names(choices.iter())));
    }
    if let Some(found) = sure_line(choices, wanted)? {
        return Ok(found);
    }
    if let Some(found) = near_line(choices, wanted)? {
        return Ok(found);
    }
    let parts: Vec<&str> = wanted.split('>').map(str::trim).collect();
    // A submenu named by itself opens nothing: say what is in it.
    let top = plain(parts[0]);
    let inside: Vec<&Choice> = choices
        .iter()
        .filter(|c| {
            let mut above: Vec<&str> = c.path.split(" > ").collect();
            above.pop();
            above.iter().any(|a| plain(a) == top)
        })
        .collect();
    Err(match inside.is_empty() {
        true => format!(
            "There is no \"{wanted}\" here. There is: {}.",
            names(choices.iter())
        ),
        false => format!("\"{}\" holds: {}.", parts[0], names(inside.into_iter())),
    })
}

/// The one line `w` fits by the first of `ways` that fits any. Err when
/// it fits several, or only lines that can not be picked.
fn fit(
    choices: &[Choice],
    wanted: &str,
    w: &str,
    ways: &[fn(&Choice, &str) -> bool],
) -> Result<Option<Found>, String> {
    let mut dead = false;
    for way in ways {
        let hits: Vec<&Choice> = choices.iter().filter(|c| way(c, w)).collect();
        let live: Vec<(&Choice, usize)> = hits
            .iter()
            .filter_map(|c| c.id.map(|id| (*c, id)))
            .collect();
        match live.as_slice() {
            [] => dead |= !hits.is_empty(),
            [(c, id)] => {
                return Ok(Some(Found {
                    id: *id,
                    path: c.path.clone(),
                    checked: c.checked,
                    rest: None,
                    detail: c.detail.clone(),
                }))
            }
            several => {
                return Err(format!(
                    "\"{wanted}\" could be: {}.",
                    names(several.iter().map(|(c, _)| *c))
                ))
            }
        }
    }
    match dead {
        true => Err(format!("\"{wanted}\" is there but can not be picked now.")),
        false => Ok(None),
    }
}

/// The lines that can be picked, by name, for an answer.
fn names<'a>(choices: impl Iterator<Item = &'a Choice>) -> String {
    let all: Vec<String> = choices
        .filter(|c| c.id.is_some())
        .map(|c| match c.detail.is_empty() {
            true => c.path.clone(),
            false => format!("{} ({})", c.path, c.detail),
        })
        .collect();
    listed(&all)
}

fn listed(all: &[String]) -> String {
    match all.len() {
        0 => "nothing".into(),
        n if n > NAMED => format!("{}, and {} more", all[..NAMED].join(", "), n - NAMED),
        _ => all.join(", "),
    }
}

/// The buttons that go back rather than ahead, as [`plain`] reads them.
const BACK: [&str; 9] = [
    "cancel",
    "not now",
    "keep",
    "keep it",
    "refuse",
    "leave it running",
    "done",
    "no",
    "nej",
];

/// The button that goes ahead: the first that does not back out. Not the
/// one Enter presses, which is often Cancel. None when all back out.
pub fn yes_button<S: AsRef<str>>(buttons: &[S]) -> Option<usize> {
    buttons
        .iter()
        .position(|b| !BACK.contains(&plain(b.as_ref()).as_str()))
}

/// Words that back out of a question, beside a plain no.
const NOES: [&str; 22] = [
    "cancel",
    "stop",
    "abort",
    "leave it",
    "never mind",
    "nevermind",
    "forget it",
    "skip",
    "not now",
    "keep it",
    "do not",
    "do not do it",
    "annuller",
    "fortryd",
    "afbryd",
    "lad det være",
    "lad den være",
    "glem det",
    "ikke nu",
    "behold",
    "behold det",
    "behold den",
];

/// The button `said` names, or for a yes or a no the one that goes ahead
/// or back. None when it names none, or several: the question then stays
/// open, as an answer it does not understand must not press one.
pub fn find_button<S: AsRef<str>>(buttons: &[S], said: &str) -> Option<usize> {
    if let Some(i) = one_button(buttons, said) {
        return Some(i);
    }
    // "No, keep it" says one thing twice, "yes, but later" does not.
    let mut parts: Vec<&str> = said
        .split([',', '.', ';', '!', '\n'])
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .collect();
    if let [one] = parts.as_slice() {
        let (first, rest) = one.split_once(' ')?;
        crate::ask::sense(first)?;
        parts = vec![first, rest];
    }
    let mut found = parts.iter().map(|p| one_button(buttons, p));
    let first = found.next()??;
    found.all(|b| b == Some(first)).then_some(first)
}

fn one_button<S: AsRef<str>>(buttons: &[S], said: &str) -> Option<usize> {
    let w = plain(said);
    if w.is_empty() {
        return None;
    }
    let told = |s: &str| -> String {
        let words: Vec<&str> = s.split(' ').filter(|w| !FILL.contains(w)).collect();
        words.join(" ")
    };
    let ways: [&dyn Fn(&str) -> bool; 4] = [
        &|b| b == w,
        &|b| !told(b).is_empty() && told(b) == told(&w),
        &|b| b.starts_with(&format!("{w} ")),
        &|b| holds_words(b, &w),
    ];
    for way in ways {
        let hits: Vec<usize> = (0..buttons.len())
            .filter(|&i| way(&plain(buttons[i].as_ref())))
            .collect();
        match hits.as_slice() {
            [] => {}
            [one] => return Some(*one),
            _ => return None,
        }
    }
    use crate::ask::Sense;
    match crate::ask::sense(said) {
        Some(Sense::Yes) => yes_button(buttons),
        None if !NOES.contains(&w.as_str()) => None,
        Some(Sense::Always) => None,
        _ => buttons
            .iter()
            .position(|b| BACK.contains(&plain(b.as_ref()).as_str())),
    }
}

/// A menu or question on the screen that waits on the human, after or
/// apart from what the Hireling did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asks {
    /// Its own, never used again.
    pub number: u32,
    pub title: String,
    pub prompt: String,
    /// Its lines or buttons. Empty for one answered in words.
    pub offers: Vec<String>,
}

impl Asks {
    pub fn told(&self) -> String {
        let prompt = match cut(&self.prompt) {
            p if p.is_empty() => String::new(),
            p => format!(": {p}"),
        };
        let mut offers = self
            .offers
            .iter()
            .take(OFFERED)
            .cloned()
            .collect::<Vec<_>>()
            .join("; ");
        match self.offers.len() {
            0 => offers = "answered in words".into(),
            n if n > OFFERED => offers.push_str(&format!("; and {} more", n - OFFERED)),
            _ => {}
        }
        format!(
            "Question {} \"{}\"{prompt} ({offers}).",
            self.number, self.title
        )
    }
}

/// How many choices of an open question are told.
const OFFERED: usize = 12;

/// What the Hireling is told of what stands on the screen. Empty for
/// nothing.
pub fn open_told(all: &[Asks]) -> String {
    match all {
        [] => String::new(),
        all => format!(
            "Horadric asks on the screen now, which hireling_do answers with the action \"answer \
             open question\", its number in text and the answer in answers: {}",
            all.iter().map(Asks::told).collect::<Vec<_>>().join(" ")
        ),
    }
}

/// The question `said` names, by its number or its whole title and by
/// nothing less: an answer must not land on another.
pub fn pick_open(all: &[Asks], said: &str) -> Result<usize, String> {
    let w = plain(said);
    let number = w.rsplit(' ').next().and_then(|n| n.parse::<u32>().ok());
    let bare = number.is_some_and(|n| w == n.to_string() || w == format!("question {n}"));
    let hits: Vec<usize> = (all.iter().enumerate())
        .filter(|(_, a)| match (bare, number) {
            (true, Some(n)) => a.number == n,
            _ => !w.is_empty() && plain(&a.title) == w,
        })
        .map(|(i, _)| i)
        .collect();
    match (hits.as_slice(), all) {
        ([one], _) => Ok(*one),
        (_, []) => Err("Horadric asks nothing on the screen now.".into()),
        ([], _) => Err(format!(
            "Nothing was answered: no question of that name is open. {}",
            open_told(all)
        )),
        _ => Err(format!(
            "Nothing was answered: several are called that, so say the number. {}",
            open_told(all)
        )),
    }
}

/// What became of one menu or question on the way, for the answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// A menu line was picked. `was_on` when it was ticked, so it most
    /// likely turned something off.
    Picked { line: String, was_on: bool },
    /// The menu has no such line: nothing was done.
    Missed(String),
    /// A question was answered with these words, None for a secret.
    Typed { title: String, with: Option<String> },
    /// A question or a menu was closed with no answer: call again with it.
    Unanswered {
        title: String,
        prompt: String,
        /// Some of what it takes.
        offers: Vec<String>,
        /// Why the answer given was not taken.
        why: Option<String>,
    },
    /// Horadric said this, in a notice.
    Told { title: String, text: String },
    /// A dialog's button was pressed.
    Pressed {
        title: String,
        text: String,
        button: String,
        /// The other buttons, which `answers` could have named.
        others: Vec<String>,
    },
}

/// Whether what was asked for is not done yet: its line was not found, or
/// a question went unanswered.
pub fn unfinished(steps: &[Step]) -> bool {
    steps
        .iter()
        .any(|s| matches!(s, Step::Missed(_) | Step::Unanswered { .. }))
}

/// What happened, in the words the Hireling is answered with.
pub fn says(steps: &[Step]) -> String {
    let lines: Vec<String> = steps
        .iter()
        .map(|s| match s {
            Step::Picked { line, was_on: true } => format!("Picked \"{line}\", which was on."),
            Step::Picked { line, .. } => format!("Picked \"{line}\"."),
            Step::Missed(why) => why.clone(),
            Step::Typed {
                title,
                with: Some(w),
            } => format!("Answered \"{title}\" with \"{w}\"."),
            Step::Typed { title, with: None } => format!("Answered \"{title}\"."),
            Step::Unanswered {
                title,
                prompt,
                offers,
                why,
            } => {
                let mut out = format!("Not done: \"{title}\" needs an answer.");
                for more in [prompt, why.as_ref().unwrap_or(&String::new())] {
                    if !more.is_empty() {
                        out.push_str(&format!(" {}", more.trim_end()));
                        if !out.ends_with(['.', '?', '!', ':']) {
                            out.push('.');
                        }
                    }
                }
                if !offers.is_empty() {
                    out.push_str(&format!(" It takes: {}.", listed(offers)));
                }
                out.push_str(" Call again with it.");
                out
            }
            Step::Told { title, text } => match text.is_empty() {
                true => format!("Horadric says: {title}."),
                false => format!("Horadric says: {title}. {}", cut(text)),
            },
            Step::Pressed {
                title,
                text,
                button,
                others,
            } => {
                let mut out = format!("\"{title}\": {}", cut(text));
                match others.is_empty() {
                    true => {}
                    false => out.push_str(&format!(
                        " Pressed \"{button}\"; it also had {}.",
                        listed(others)
                    )),
                }
                out
            }
        })
        .collect();
    match lines.is_empty() {
        true => "Done, nothing was asked.".into(),
        false => lines.join("\n"),
    }
}

fn cut(text: &str) -> String {
    match text.char_indices().nth(TEXT_MOST) {
        Some((at, _)) => format!("{}\u{2026}", &text[..at]),
        None => text.to_string(),
    }
}

/// Something Horadric does that no menu offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Deed {
    Show,
    Fold,
    Unfold,
    MoveProject,
    Park,
    BringBack,
    Swap,
    Zoom,
    Unzoom,
    WarTable,
    Tidy,
    ScrollUp,
    ScrollDown,
    ScrollTop,
    ScrollBottom,
    ScrollTiles,
    WidenDock,
    NarrowDock,
    FoldList,
    UnfoldList,
    FontBigger,
    FontSmaller,
    FontReset,
    Find,
    GoTo,
    ShowTab,
    OpenFile,
    OpenForge,
    NewNote,
    NewDeck,
    NewTable,
    NewFolder,
    RenameFile,
    CopyFile,
    MoveFile,
    DeleteFile,
    BringFile,
    Reword,
    MoveSlide,
    CopySlide,
    NewSlide,
    DeleteSlide,
    AskOfFile,
    Rewind,
    AddFolder,
    ChatCommand,
    StopTurn,
    Approve,
    ApproveAlways,
    Refuse,
    CommentEdit,
    ChangeEdit,
    AnswerQuestion,
    AnswerOpen,
    ReloadApp,
    TrustFolder,
    WatchSubagent,
    ShowBrowsers,
    SuggestQuests,
    NewQuest,
    AnswerQuest,
    CloseWatch,
    ReadWake,
    ReadQuest,
    CarryOnQuest,
    MoveStone,
    CloseFile,
    CloseSanctuary,
    CloseQuestLog,
    CloseContext,
    CloseSettings,
    CloseAwayCard,
}

/// A deed's name, what else it is called, and what it needs beside it.
pub struct Act {
    pub deed: Deed,
    pub name: &'static str,
    also: &'static [&'static str],
    pub needs: &'static str,
}

const fn act(
    deed: Deed,
    name: &'static str,
    also: &'static [&'static str],
    needs: &'static str,
) -> Act {
    Act {
        deed,
        name,
        also,
        needs,
    }
}

/// The deeds with no menu.
pub const ACTS: &[Act] = &[
    act(
        Deed::Show,
        "Show on the stage",
        &[
            "show",
            "open",
            "switch to",
            "go to session",
            "show session",
            "show project",
            "focus",
        ],
        "session or project",
    ),
    act(
        Deed::Fold,
        "Fold the tiles",
        &["fold", "collapse", "fold project"],
        "project",
    ),
    act(
        Deed::Unfold,
        "Unfold the tiles",
        &["unfold", "expand", "unfold project"],
        "project",
    ),
    act(
        Deed::MoveProject,
        "Move the project",
        &["move tiles", "move column"],
        "project, text: left, right, up or down",
    ),
    act(Deed::Park, "Park", &["park session"], "session"),
    act(
        Deed::BringBack,
        "Bring back",
        &["unpark", "bring session back"],
        "session",
    ),
    act(
        Deed::Swap,
        "Swap panes",
        &["swap", "swap sessions", "move session", "swap tiles"],
        "session, text: the other session",
    ),
    act(
        Deed::Zoom,
        "Zoom the pane",
        &["zoom", "zoom in", "maximise pane"],
        "session",
    ),
    act(
        Deed::Unzoom,
        "Show the whole grid",
        &["unzoom", "zoom out", "stop zooming"],
        "",
    ),
    act(
        Deed::WarTable,
        "Turn the war table over",
        &["war table", "open war table", "close war table"],
        "session",
    ),
    act(
        Deed::Tidy,
        "Arrange the tiles",
        &[
            "arrange",
            "tidy",
            "tidy the tiles",
            "put tiles in place",
            "line up the tiles",
        ],
        "",
    ),
    act(
        Deed::ScrollUp,
        "Scroll up",
        &["scroll back", "page up"],
        "session, text: how many screens, 1 when left out",
    ),
    act(
        Deed::ScrollDown,
        "Scroll down",
        &["scroll on", "page down"],
        "session, text: how many screens, 1 when left out",
    ),
    act(
        Deed::ScrollTop,
        "Scroll to the top",
        &["go to the top"],
        "session",
    ),
    act(
        Deed::ScrollBottom,
        "Scroll to the bottom",
        &["go to the bottom"],
        "session",
    ),
    act(
        Deed::ScrollTiles,
        "Scroll the tiles",
        &["scroll the column", "scroll the project's column"],
        "project, text: up or down, and how many steps",
    ),
    act(
        Deed::WidenDock,
        "Widen the docked pane",
        &[
            "widen the browser",
            "make the browser bigger",
            "widen the sanctuary",
            "grow the dock",
        ],
        "project, text: its share of the stage in percent, a step more when left out",
    ),
    act(
        Deed::NarrowDock,
        "Narrow the docked pane",
        &[
            "narrow the browser",
            "make the browser smaller",
            "narrow the sanctuary",
            "shrink the dock",
        ],
        "project, text: its share of the stage in percent, a step less when left out",
    ),
    act(
        Deed::FoldList,
        "Fold a list in the tiles",
        &[
            "fold the files",
            "fold the quests",
            "fold the quest log",
            "fold the runestones",
            "fold the lists",
        ],
        "project, text: files, quests, runestones or all",
    ),
    act(
        Deed::UnfoldList,
        "Unfold a list in the tiles",
        &[
            "unfold the files",
            "unfold the quests",
            "unfold the quest log",
            "unfold the runestones",
            "unfold the lists",
        ],
        "project, text: files, quests, runestones or all",
    ),
    act(
        Deed::FontBigger,
        "Bigger text",
        &["font bigger", "bigger font", "larger text"],
        "",
    ),
    act(
        Deed::FontSmaller,
        "Smaller text",
        &["font smaller", "smaller font"],
        "",
    ),
    act(
        Deed::FontReset,
        "Normal text size",
        &["reset font", "normal font"],
        "",
    ),
    act(
        Deed::Find,
        "Find in the session",
        &["find", "search", "find in session", "find in chat"],
        "session, text",
    ),
    act(
        Deed::GoTo,
        "Go to an address",
        &[
            "go to",
            "open page",
            "open address",
            "navigate",
            "go to page",
        ],
        "project, text: the address",
    ),
    act(
        Deed::ShowTab,
        "Show a tab",
        &["switch tab", "select tab"],
        "project, text: its title",
    ),
    act(
        Deed::OpenFile,
        "Open a file",
        &["open file", "show file", "view file"],
        "project, text: its path",
    ),
    act(
        Deed::OpenForge,
        "Open the Forge",
        &["forge", "files"],
        "project",
    ),
    act(
        Deed::NewNote,
        "New note",
        &["new markdown file", "new document"],
        "project, text: its path or name, when it has one",
    ),
    act(
        Deed::NewDeck,
        "New deck",
        &["new presentation", "new slides"],
        "project, text: its path or name, when it has one",
    ),
    act(
        Deed::NewTable,
        "New table",
        &["new csv", "new sheet"],
        "project, text: its path or name, when it has one",
    ),
    act(
        Deed::NewFolder,
        "New folder",
        &["make a folder", "create a folder"],
        "project, text: its path",
    ),
    act(
        Deed::RenameFile,
        "Rename a file",
        &["rename file", "rename a folder"],
        "project, text: its path, answers: the new name",
    ),
    act(
        Deed::CopyFile,
        "Duplicate a file",
        &["duplicate file", "copy file", "duplicate a folder"],
        "project, text: its path",
    ),
    act(
        Deed::MoveFile,
        "Move a file",
        &["move file", "move a folder"],
        "project, text: its path, answers: the folder to move it to, top for the project's own",
    ),
    act(
        Deed::DeleteFile,
        "Delete a file",
        &["delete file", "delete files", "delete a folder"],
        "project, text: its path, one to a line; it goes to the Recycle Bin",
    ),
    act(
        Deed::BringFile,
        "Copy a file into the project",
        &["bring a file in", "add a file", "upload a file"],
        "project, text: its whole path, answers: the folder to put it in",
    ),
    act(
        Deed::Reword,
        "Change words in a file",
        &["edit a file", "edit the page", "change text in a file"],
        "project, text: its path, the file shown when left out, answers: the words there now, \
         then the new ones",
    ),
    act(
        Deed::MoveSlide,
        "Move a slide",
        &["move slide"],
        "project, text: its number, answers: its new number",
    ),
    act(
        Deed::CopySlide,
        "Duplicate a slide",
        &["duplicate slide", "copy a slide"],
        "project, text: its number",
    ),
    act(
        Deed::NewSlide,
        "New slide",
        &["add a slide", "insert a slide"],
        "project, text: the number of the one to put it after",
    ),
    act(
        Deed::DeleteSlide,
        "Delete a slide",
        &["delete slide"],
        "project, text: its number",
    ),
    act(
        Deed::AskOfFile,
        "Say what to change in the file shown",
        &["pin a change", "ask for a change to the file"],
        "project, text: what to change, sent to the one who wrote the file",
    ),
    act(
        Deed::Rewind,
        "Rewind the chat",
        &["rewind", "rewind session"],
        "session, text: how many prompts back, 1 when left out",
    ),
    act(
        Deed::AddFolder,
        "Add a folder to the chat",
        &["add folder"],
        "session, text: the folder",
    ),
    act(
        Deed::ChatCommand,
        "Run a chat command",
        &["slash command", "run command"],
        "session, text: the command with its words, such as /export",
    ),
    act(
        Deed::StopTurn,
        "Stop the turn",
        &["stop", "interrupt", "stop session"],
        "session",
    ),
    act(
        Deed::Approve,
        "Allow what it asks",
        &[
            "allow",
            "approve",
            "approve permission",
            "approve permission card",
            "approve card",
            "approve plan",
            "allow it once",
            "approve session",
        ],
        "session",
    ),
    act(
        Deed::ApproveAlways,
        "Always allow what it asks",
        &["always allow", "allow always", "approve always"],
        "session",
    ),
    act(
        Deed::Refuse,
        "Refuse what it asks",
        &[
            "refuse",
            "deny",
            "reject",
            "refuse permission",
            "keep planning",
        ],
        "session, text: why",
    ),
    act(
        Deed::CommentEdit,
        "Comment on its edit",
        &[
            "comment on lines",
            "comment on the edit",
            "send the edit back with comments",
        ],
        "session, text: a line for each comment, such as 42: words or 42 to 44: words, notes: \
         the reason beside them",
    ),
    act(
        Deed::ChangeEdit,
        "Change its edit and allow it",
        &["edit its edit", "change the edit", "change its edit"],
        "session, text: all the edit is to write; without it, it says what that is now",
    ),
    act(
        Deed::AnswerQuestion,
        "Answer its question",
        &[
            "answer",
            "answer question",
            "fill in its form",
            "answer its form",
        ],
        "session, answers: one for each question or field of a form",
    ),
    act(
        Deed::AnswerOpen,
        "Answer what Horadric asks",
        &[
            "answer open question",
            "answer the dialog",
            "answer the menu",
            "press the button",
        ],
        "text: the question's number or title, answers: the answer",
    ),
    act(
        Deed::ReloadApp,
        "Reload Horadric",
        &["restart horadric", "reload the app", "restart the app"],
        "",
    ),
    act(
        Deed::TrustFolder,
        "Trust the folder",
        &["trust", "trust project"],
        "session",
    ),
    act(
        Deed::WatchSubagent,
        "Watch a subagent",
        &["show subagent", "open subagent"],
        "session, text: its task",
    ),
    act(
        Deed::CloseWatch,
        "Close the watched subagent",
        &[
            "close subagent",
            "stop watching the subagent",
            "close the subagent's pane",
        ],
        "project",
    ),
    act(
        Deed::ReadWake,
        "Read a wake of Warriv",
        &[
            "read wake",
            "read warriv's wake",
            "read what warriv did",
            "show warriv's wake",
        ],
        "project, text: when it was or a quest it was about, the newest when left out",
    ),
    act(
        Deed::ShowBrowsers,
        "Show the browsers it opened",
        &["show its browsers"],
        "session",
    ),
    act(
        Deed::SuggestQuests,
        "Suggest quests",
        &["give quests", "find quests"],
        "project",
    ),
    act(
        Deed::NewQuest,
        "New quest",
        &["add quest", "add a quest to the log"],
        "project, text: its title, notes",
    ),
    act(
        Deed::AnswerQuest,
        "Answer a quest",
        &["answer quest"],
        "quest, text",
    ),
    act(
        Deed::ReadQuest,
        "Read a past quest",
        &["read quest"],
        "project, quest",
    ),
    act(
        Deed::CarryOnQuest,
        "Carry on a past quest",
        &["carry on quest"],
        "project, quest",
    ),
    act(
        Deed::MoveStone,
        "Move the stone",
        &["move stone"],
        "stone, text: its new place, 1 for the first",
    ),
    act(
        Deed::CloseFile,
        "Close the file",
        &["close file", "close view"],
        "project",
    ),
    act(
        Deed::CloseSanctuary,
        "Close the Arcane Sanctuary",
        &["close sanctuary"],
        "project",
    ),
    act(
        Deed::CloseQuestLog,
        "Close the quest log",
        &["close quest log"],
        "",
    ),
    act(
        Deed::CloseContext,
        "Close the context panel",
        &["close context"],
        "",
    ),
    act(Deed::CloseSettings, "Close Settings", &[], ""),
    act(
        Deed::CloseAwayCard,
        "Close the away card",
        &["close welcome back card"],
        "",
    ),
];

/// The deeds as lines, each id its place in [`ACTS`].
pub fn act_lines() -> Vec<Choice> {
    (ACTS.iter().enumerate())
        .map(|(id, a)| Choice {
            id: Some(id),
            path: a.name.into(),
            detail: a.needs.into(),
            checked: false,
        })
        .collect()
}

/// The deed `said` names for sure, by its name or what else it is called.
pub fn sure_act(said: &str) -> Option<Deed> {
    let is = |name: &str| {
        let c = Choice {
            id: None,
            path: name.into(),
            detail: String::new(),
            checked: false,
        };
        // A quest or a stone is what other lines are about.
        let about = |s: &str, t: &str| bare(s).1.contains(&t);
        let other = |t: &str| about(said, t) && !about(name, t);
        same(&c, &plain(said)) && !["quest", "stone", "tab"].iter().any(|t| other(t))
    };
    let whole = |name: &str| plain(name) == plain(said);
    let find = |fits: &dyn Fn(&str) -> bool| {
        (ACTS.iter()).find(|a| fits(a.name) || a.also.iter().any(|n| fits(n)))
    };
    find(&whole).or_else(|| find(&is)).map(|a| a.deed)
}

/// Titles as lines to pick among by name: quests, stones, tabs.
pub fn titled<'a>(titles: impl Iterator<Item = &'a str>) -> Vec<Choice> {
    let mut out: Vec<Choice> = (titles.enumerate())
        .map(|(id, t)| Choice {
            id: Some(id),
            path: t.replace(" > ", " "),
            detail: String::new(),
            checked: false,
        })
        .collect();
    for i in 0..out.len() {
        let twins = out[..i]
            .iter()
            .filter(|c| twin_of(&c.path, &out[i].path) || c.path == out[i].path);
        let n = twins.count();
        if n > 0 {
            out[i].path = format!("{} ({})", out[i].path, n + 1);
        }
    }
    out
}

/// The title `said` names, by its place. A title is no action, so a part
/// of it is enough when only one has it.
pub fn pick_title(titles: &[Choice], said: &str) -> Result<usize, String> {
    let w = plain(said);
    if w.is_empty() {
        return Err(format!("Say which: {}.", names(titles.iter())));
    }
    for ways in [&STRICT[..], &LOOSE[..]] {
        if let Some(f) = fit(titles, said, &w, ways)? {
            return Ok(f.id);
        }
    }
    Err(format!(
        "There is no \"{said}\". There is: {}.",
        names(titles.iter())
    ))
}

/// The lines of `all` for `find`, in words for an answer: those that hold
/// its words, else those that hold any of them.
pub fn found_lines<'a>(all: &'a [Choice], find: &str) -> Vec<&'a Choice> {
    let w = plain(find);
    let text = |c: &Choice| plain(&format!("{} {}", c.path, c.detail));
    let whole: Vec<&Choice> = all.iter().filter(|c| holds_words(&text(c), &w)).collect();
    if !whole.is_empty() {
        return whole;
    }
    let telling: Vec<&str> = w
        .split(' ')
        .filter(|w| w.chars().count() > 2 && !FILL.contains(w))
        .collect();
    (all.iter())
        .filter(|c| telling.iter().any(|w| holds_words(&text(c), w)))
        .collect()
}

/// A line as an answer lists it.
pub fn shown(c: &Choice) -> String {
    let mut out = c.path.clone();
    if !c.detail.is_empty() {
        out.push_str(&format!(" ({})", c.detail));
    }
    match (c.checked, c.id) {
        (true, _) => out.push_str(", on"),
        (_, None) => out.push_str(", can not be picked"),
        _ => {}
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_open_question_is_answered_only_by_its_name() {
        let q = |number, title: &str| Asks {
            number,
            title: title.into(),
            prompt: String::new(),
            offers: vec!["Merge".into(), "Not now".into()],
        };
        let all = [q(3, "Merge completed quest"), q(4, "Quest"), q(7, "Quest")];
        assert_eq!(pick_open(&all, "merge completed quest"), Ok(0));
        assert_eq!(pick_open(&all, "question 7"), Ok(2));
        assert_eq!(pick_open(&all, "4"), Ok(1));
        for no in ["merge", "yes", "Quest", "5", "", "question"] {
            assert!(pick_open(&all, no).is_err(), "{no}");
        }
        assert!(pick_open(&all, "quest").unwrap_err().contains("Question 7"));
        assert_eq!(sure_act("answer open question"), Some(Deed::AnswerOpen));
        assert_eq!(sure_act("answer the question"), Some(Deed::AnswerQuestion));
        assert_eq!(sure_act("reload horadric"), Some(Deed::ReloadApp));
        assert_ne!(sure_act("reload"), Some(Deed::ReloadApp));
    }

    fn act(id: usize, label: &str) -> Line {
        Line::Action {
            id,
            label: label.into(),
            checked: false,
        }
    }

    fn tray() -> Vec<Choice> {
        flatten(&[
            Line::Submenu(
                "New session".into(),
                vec![
                    act(10, "site\tC:\\work"),
                    act(11, "site\tC:\\play"),
                    Line::Separator,
                    act(12, "Choose a folder\u{2026}"),
                ],
            ),
            Line::Submenu(
                "Other PCs".into(),
                vec![
                    Line::Disabled("Signed in".into()),
                    Line::Submenu("The bot".into(), vec![act(20, "Join a bot\u{2026}")]),
                    act(21, "Sign out"),
                ],
            ),
            Line::Action {
                id: 30,
                label: "Fog".into(),
                checked: true,
            },
            Line::Disabled("Update".into()),
            act(31, "End all sessions\u{2026}"),
            act(32, "Reload\tF5"),
        ])
    }

    #[test]
    fn a_menu_is_flat_with_the_way_down_to_each_line() {
        let all = tray();
        assert_eq!(all[0].path, "New session > site");
        assert_eq!(all[0].detail, "C:\\work");
        assert!(all
            .iter()
            .any(|c| c.path == "Other PCs > The bot > Join a bot\u{2026}" && c.id == Some(20)));
        assert!(all.iter().any(|c| c.path == "Update" && c.id.is_none()));
    }

    #[test]
    fn lines_that_read_the_same_are_numbered() {
        let all = flatten(&[
            act(1, "Stop fixer"),
            act(2, "Stop fixer"),
            act(3, "Stop fixer"),
        ]);
        let paths: Vec<&str> = all.iter().map(|c| c.path.as_str()).collect();
        assert_eq!(paths, ["Stop fixer", "Stop fixer (2)", "Stop fixer (3)"]);
        assert_eq!(pick_line(&all, "stop fixer 2").unwrap().id, 2);
        assert_eq!(pick_line(&all, "stop fixer").unwrap().id, 1);
    }

    #[test]
    fn a_line_is_found_by_its_path_its_name_or_its_words() {
        let all = tray();
        for (said, id) in [
            ("Other PCs > The bot > Join a bot", 20),
            ("the bot > join a bot", 20),
            ("sign out", 21),
            ("New session > site C:\\play", 11),
            ("reload", 32),
            ("open the fog", 30),
            ("Reload F5", 32),
            ("end all", 31),
            ("all sessions end", 31),
            ("close all the sessions", 31),
            ("choose a folder", 12),
        ] {
            assert_eq!(pick_line(&all, said).map(|f| f.id), Ok(id), "{said}");
        }
        assert!(pick_line(&all, "fog").unwrap().checked);
    }

    #[test]
    fn a_name_that_does_not_settle_it_is_answered_with_the_lines() {
        let all = tray();
        let two = pick_line(&all, "site").unwrap_err();
        assert!(
            two.contains("C:\\work") && two.contains("C:\\play"),
            "{two}"
        );
        let held = pick_line(&all, "Other PCs").unwrap_err();
        assert!(held.contains("Sign out") && !held.contains("Fog"), "{held}");
        assert!(pick_line(&all, "update")
            .unwrap_err()
            .contains("not be picked"));
        assert!(pick_line(&all, "make coffee")
            .unwrap_err()
            .contains("Reload"));
        assert!(pick_line(&all, " ... ").is_err());
        // Part of a word is no word: Disarm is not Arm.
        assert!(pick_line(&flatten(&[act(1, "Disarm")]), "arm").is_err());
    }

    #[test]
    fn a_path_past_the_line_is_kept_for_the_next_menu() {
        let stone = flatten(&[act(1, "Cast"), act(2, "Cast once on this PC")]);
        let f = pick_line(&stone, "Cast > Fix the clock").unwrap();
        assert_eq!((f.id, f.rest.as_deref()), (1, Some("Fix the clock")));
        assert_eq!(pick_line(&stone, "cast").unwrap().rest, None);
    }

    /// Every set of buttons the app's own dialogs have, with the one that
    /// goes ahead.
    const BUTTONS: &[(&[&str], Option<usize>)] = &[
        (&["OK"], Some(0)),
        (&["Close"], Some(0)),
        (&["Keep running", "Stop them", "Cancel"], Some(0)),
        (&["Cancel", "End"], Some(1)),
        (&["End", "Cancel"], Some(0)),
        (&["Update now", "Not now"], Some(0)),
        (&["Forget everywhere", "Cancel"], Some(0)),
        (&["Cast out", "Cancel"], Some(0)),
        (
            &["End, leave it running", "End and switch it off", "Cancel"],
            Some(0),
        ),
        (
            &[
                "Close, leave them running",
                "Close and switch them off",
                "Cancel",
            ],
            Some(0),
        ),
        (&["Remove", "Keep"], Some(0)),
        (&["Close", "Keep"], Some(0)),
        (&["Not now", "Arm"], Some(1)),
        (&["Not now", "Take it"], Some(1)),
        (&["Not now", "Arm in the cloud"], Some(1)),
        (&["Clone", "Pick a folder", "Refuse"], Some(0)),
        (&["Pick a folder", "Refuse"], Some(0)),
        (&["Not now", "Cast"], Some(1)),
        (&["Not now", "Switch off"], Some(1)),
        (&["Not now", "It is off"], Some(1)),
        (&["Not now", "It was not armed"], Some(1)),
        (&["Leave it running", "Switch off"], Some(1)),
        (&["Keep it", "Remove"], Some(1)),
        (&["Merge", "Not now"], Some(0)),
        (&["Accept", "Edit quest", "Not now"], Some(0)),
        (&["Accept again", "Edit quest", "Not now"], Some(0)),
        (&["Delete", "Keep it"], Some(0)),
        (&["Approve", "Cancel"], Some(0)),
        (&["Let it ship public", "Cancel"], Some(0)),
        (&["Rename", "Cancel"], Some(0)),
        (&["Rename", "Remove", "Cancel"], Some(0)),
        (&["Log in", "Cancel"], Some(0)),
        (&["Log in", "Use the projects' login", "Cancel"], Some(0)),
        (&["Restart them", "Cancel"], Some(0)),
        (&["Rename", "Delete", "Keep"], Some(0)),
        (&["Delete it", "Keep it"], Some(0)),
        (&["Forget them too", "Cancel"], Some(0)),
        (&["Add a folder", "Done"], Some(0)),
        (&["Add a folder", "Remove one", "Done"], Some(0)),
        (&["Log in", "Keep"], Some(0)),
        (&["Log in", "Remove", "Keep"], Some(0)),
        (&["Who is it", "Log in", "Remove", "Keep"], Some(0)),
        (&["Cancel"], None),
    ];

    #[test]
    fn the_button_that_goes_ahead_is_found_in_every_dialog() {
        for (buttons, yes) in BUTTONS {
            assert_eq!(yes_button(buttons), *yes, "{buttons:?}");
        }
    }

    #[test]
    fn a_button_is_found_by_name() {
        for (buttons, _) in BUTTONS {
            for (i, b) in buttons.iter().enumerate() {
                assert_eq!(find_button(buttons, b), Some(i), "{b}");
            }
        }
        let close = [
            "End, leave them running",
            "End and switch them off",
            "Cancel",
        ];
        assert_eq!(find_button(&close, "switch off"), Some(1));
        assert_eq!(find_button(&close, "end"), None);
        assert_eq!(find_button(&close, "no"), Some(2));
        assert_eq!(find_button(&["Not now", "Arm"], "yes"), Some(1));
        assert_eq!(find_button(&close, "Fix the clock"), None);
    }

    #[test]
    fn a_no_backs_out_and_an_answer_not_understood_presses_nothing() {
        let delete = ["Delete", "Keep it"];
        let end = ["Cancel", "End"];
        for no in [
            "no",
            "nej",
            "nej tak",
            "cancel",
            "annuller",
            "fortryd",
            "No, keep it",
            "lad være",
            "nej, lad det være",
            "never mind",
            "don't",
            "don't do it",
            "keep it",
            "no thanks",
            "ikke nu",
            "nej behold den",
        ] {
            assert_eq!(find_button(&delete, no), Some(1), "{no}");
        }
        for no in ["nej tak", "keep it", "no", "stop"] {
            assert_eq!(find_button(&end, no), Some(0), "{no}");
        }
        for yes in [
            "yes",
            "ja tak",
            "yes, delete it",
            "delete",
            "ok",
            "yes delete it",
        ] {
            assert_eq!(find_button(&delete, yes), Some(0), "{yes}");
        }
        for odd in [
            "yes, but later",
            "no, delete it",
            "do not delete it",
            "maybe",
            "always",
            "",
        ] {
            assert_eq!(find_button(&delete, odd), None, "{odd}");
        }
        // Nothing here backs out, so a no presses nothing.
        assert_eq!(find_button(&["OK"], "no"), None);
    }

    #[test]
    fn a_line_picked_by_its_detail_is_picked_again() {
        let menu = |age: &str| {
            let (one, two) = (format!("Fix it\t{age} ago"), "Fix it\t3 days ago");
            flatten(&[act(7, &one), act(8, two)])
        };
        let all = menu("2 min");
        assert!(pick_line(&all, "Fix it")
            .unwrap_err()
            .contains("3 days ago"));
        for (said, id) in [("Fix it (3 days ago)", 8), ("Fix it 2 min ago", 7)] {
            let found = pick_line(&all, said).unwrap();
            assert_eq!(found.id, id);
            assert_eq!(again(&all, &found).unwrap().id, id);
            assert_eq!(again(&menu("3 min"), &found).unwrap().id, id, "{said}");
        }
    }

    #[test]
    fn the_answer_says_what_happened_and_what_it_needs() {
        let steps = [
            Step::Picked {
                line: "Rename".into(),
                was_on: false,
            },
            Step::Unanswered {
                title: "Rename session".into(),
                prompt: "Leave it empty and Claude names it again.".into(),
                offers: Vec::new(),
                why: None,
            },
        ];
        assert!(unfinished(&steps));
        assert_eq!(
            says(&steps),
            "Picked \"Rename\".\nNot done: \"Rename session\" needs an answer. Leave it empty \
             and Claude names it again. Call again with it."
        );
        let secret = [Step::Typed {
            title: "Restore".into(),
            with: None,
        }];
        assert!(!unfinished(&secret));
        assert_eq!(says(&secret), "Answered \"Restore\".");
    }

    #[test]
    fn every_deed_is_found_by_its_names() {
        for a in ACTS {
            assert_eq!(sure_act(a.name), Some(a.deed), "{}", a.name);
            for n in a.also {
                assert_eq!(sure_act(n), Some(a.deed), "{n}");
            }
        }
        assert_eq!(sure_act("approve the permission card"), Some(Deed::Approve));
        assert_eq!(sure_act("fold this project"), Some(Deed::Fold));
        assert_eq!(sure_act("end session"), None);
        assert_eq!(sure_act("close"), None);
        assert_eq!(sure_act("approve this quest"), None);
        assert_eq!(sure_act("arrange tiles"), Some(Deed::Tidy));
    }

    #[test]
    fn what_ends_something_is_not_run_by_a_guess() {
        let all = tray();
        for said in ["end", "end sessions", "sign"] {
            assert!(
                pick_line(&all, said).unwrap_err().contains("whole name"),
                "{said}"
            );
        }
        let project = flatten(&[act(1, "End all sessions"), act(2, "Close project")]);
        assert_eq!(pick_line(&project, "close the project").unwrap().id, 2);
        assert!(pick_line(&project, "end session").is_err());
        assert!(pick_line(&project, "close session").is_err());
        let pane = flatten(&[act(1, "Close"), act(2, "Back")]);
        assert!(pick_line(&pane, "end session").is_err());
        assert_eq!(pick_line(&pane, "close").unwrap().id, 1);
    }

    #[test]
    fn a_name_may_have_words_that_say_nothing() {
        let tile = flatten(&[
            act(1, "Show terminal"),
            act(2, "Rename\u{2026}"),
            act(3, "Undo last turn"),
            act(4, "End session"),
        ]);
        for (said, id) in [
            ("open terminal", 1),
            ("rename this session", 2),
            ("undo the last turn", 3),
            ("undo", 3),
            ("end this session", 4),
            ("close the session", 4),
            ("end", 4),
        ] {
            assert_eq!(pick_line(&tile, said).map(|f| f.id), Ok(id), "{said}");
        }
    }

    #[test]
    fn a_title_is_found_by_a_part_of_it() {
        let all = titled(["Fix the clock", "Delete old logs", "Fix the bell"].into_iter());
        assert_eq!(pick_title(&all, "clock"), Ok(0));
        assert_eq!(pick_title(&all, "old logs"), Ok(1));
        assert!(pick_title(&all, "fix the").unwrap_err().contains("bell"));
    }
}
