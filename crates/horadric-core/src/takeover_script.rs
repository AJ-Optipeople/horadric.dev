//! A `takeover_do` script: a few takeover actions in one call, each with
//! what it expects to see after it (docs/plan/skydive.md, step 7). A model
//! trip between two obvious actions decides nothing, so they go together,
//! and each expectation is checked before the next action is sent, so the
//! run is checked and not blind.
//!
//! This is the pure part: the script's shape and its refusals, the check
//! of one expectation against what was seen, and the answer. The engine
//! (`crates/horadric/src/takeover/script.rs`) sends each action through
//! the single action's own path, asking and all, and looks at the screen.

use serde_json::{Map, Value};

/// The most actions one script carries. More is a plan, not a few obvious
/// steps, and wants a look in between.
pub const MOST: usize = 8;

/// How long an action's expectation is waited for when not told.
pub const WAIT_DEFAULT_MS: u64 = 2_000;

/// How long it may be waited for at most. A slower step is a
/// `takeover_wait` of its own, which says what changed meanwhile.
pub const WAIT_MOST_MS: u64 = 5_000;

/// And at most for the Hireling, whose human is waiting on the whole of it
/// anyway.
pub const WAIT_HIRELING_MS: u64 = 60_000;

/// What an action does: the single tools a script may chain. Reading
/// tools are left out, since a script is for doing what was already seen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verb {
    Click,
    Type,
    Press,
}

impl Verb {
    pub fn name(self) -> &'static str {
        match self {
            Verb::Click => "click",
            Verb::Type => "type",
            Verb::Press => "press",
        }
    }

    fn of(s: &str) -> Option<Verb> {
        match s {
            "click" => Some(Verb::Click),
            "type" => Some(Verb::Type),
            "press" => Some(Verb::Press),
            _ => None,
        }
    }
}

/// What is gone after an action.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Gone {
    /// The window the action was sent to.
    Window,
    /// Every window whose title contains this.
    Titled(String),
}

/// An element expected after an action.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Element {
    /// Its name or automation id, as an action names one.
    pub name: String,
    /// Its value contains this.
    pub value: Option<String>,
    /// The window to look in, when not the one acted on: a dialog the
    /// action opened.
    pub window: Option<String>,
}

/// What an action expects to see after it. All that is given must hold.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Expect {
    /// A window whose title contains this is open.
    pub appears: Option<String>,
    pub gone: Option<Gone>,
    /// The window acted on has a title containing this.
    pub title: Option<String>,
    pub element: Option<Element>,
}

impl Expect {
    pub fn is_empty(&self) -> bool {
        self.appears.is_none()
            && self.gone.is_none()
            && self.title.is_none()
            && self.element.is_none()
    }
}

/// One action of a script.
#[derive(Clone, Debug, PartialEq)]
pub struct Action {
    pub verb: Verb,
    /// The arguments of the single tool it is, with the script's window
    /// and reason filled in where it gave none.
    pub args: Value,
    pub expect: Expect,
    pub wait_ms: u64,
}

impl Action {
    /// The action in a few words, for the answer.
    pub fn what(&self) -> String {
        let s = |k: &str| self.args.get(k).and_then(Value::as_str);
        let target = s("name")
            .map(|n| format!("{n:?}"))
            .or_else(|| s("ref").map(str::to_string))
            .unwrap_or_else(|| "what has the keyboard".to_string());
        match self.verb {
            Verb::Click => format!("click {target}"),
            Verb::Type => format!(
                "type {:?} into {target}",
                cut(s("text").unwrap_or_default(), 40)
            ),
            Verb::Press => format!("press {}", s("key").unwrap_or_default()),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Script {
    pub actions: Vec<Action>,
}

/// The keys an action may carry: the single tools' own, and its check.
const ACTION_KEYS: &[&str] = &[
    "do", "window", "ref", "name", "button", "double", "text", "submit", "key", "risky", "reason",
    "expect", "wait_ms",
];

const EXPECT_KEYS: &[&str] = &["appears", "gone", "title", "element", "value", "in"];

/// Reads a script from `takeover_do`'s arguments, or says what is wrong
/// with it before anything is sent. An action without an expectation is
/// refused: a wrong guess would let the next one land where nobody looked.
pub fn parse(args: &Value) -> Result<Script, String> {
    parse_for(args, false)
}

/// [`parse`], or for the `hireling` the same with nothing refused that can
/// be done: as many actions as it sends, an action with no expectation
/// goes on once it was sent, and one may be waited for as long as
/// [`WAIT_HIRELING_MS`].
pub fn parse_for(args: &Value, hireling: bool) -> Result<Script, String> {
    let list = args
        .get("actions")
        .and_then(Value::as_array)
        .ok_or(format!(
            "give actions: a list of what to do, each with what to expect after it, like \
             {{\"window\": \"Notepad\", \"actions\": [{EXAMPLE_CLICK}, {EXAMPLE_TYPE}]}}"
        ))?;
    if list.is_empty() {
        return Err(format!(
            "actions is empty: give at least one, like [{EXAMPLE_CLICK}]"
        ));
    }
    if list.len() > MOST && !hireling {
        return Err(format!(
            "a script has at most {MOST} actions, this one has {}: send the first {MOST}, look, \
             then the rest",
            list.len()
        ));
    }
    let window = args.get("window").filter(|v| !v.is_null());
    let reason = args.get("reason").filter(|v| !v.is_null());
    let mut actions = Vec::with_capacity(list.len());
    for (i, a) in list.iter().enumerate() {
        let action =
            one(a, window, reason, hireling).map_err(|why| format!("action {}: {why}", i + 1))?;
        actions.push(action);
    }
    Ok(Script { actions })
}

/// Two actions as they are sent, for the refusals to show.
const EXAMPLE_CLICK: &str = r#"{"do": "click", "name": "Reply", "expect": {"appears": "RE:"}}"#;
const EXAMPLE_TYPE: &str = r#"{"do": "type", "name": "Subject", "text": "Hello", "expect": {"element": "Subject", "value": "Hello"}}"#;

/// The key a model most likely meant by `k`, a key no action takes.
fn meant(k: &str) -> Option<&'static str> {
    Some(match k.to_ascii_lowercase().as_str() {
        "action" | "verb" | "kind" | "op" | "type" | "tool" => "do",
        "element" | "target" | "label" | "field" | "control" => "name",
        "expects" | "expected" | "expectation" | "then" | "check" => "expect",
        "keys" | "chord" | "shortcut" | "hotkey" => "key",
        "value" | "input" | "content" | "string" => "text",
        "enter" | "press_enter" => "submit",
        "wait" | "timeout" | "timeout_ms" | "wait_for" => "wait_ms",
        "title" | "in" | "win" | "app" => "window",
        _ => return None,
    })
}

/// `a` as it should have been sent, with `set` put in and `drop` taken
/// out, as one line of JSON.
fn like(a: &Map<String, Value>, set: &[(&str, Value)], drop: &[&str]) -> String {
    let mut fixed = a.clone();
    for k in drop {
        fixed.remove(*k);
    }
    for (k, v) in set {
        fixed.insert((*k).to_string(), v.clone());
    }
    Value::Object(fixed).to_string()
}

/// The expectation to suggest for an action that gave none: the value
/// typed into the field named, else a title to look for.
fn expect_for(a: &Map<String, Value>) -> Value {
    let s = |k: &str| a.get(k).and_then(Value::as_str);
    match (s("do"), s("name"), s("text")) {
        (Some("type"), Some(name), Some(text)) => {
            serde_json::json!({ "element": name, "value": cut(text, 20) })
        }
        _ => serde_json::json!({ "title": "part of the window's title after it" }),
    }
}

fn one(
    a: &Value,
    window: Option<&Value>,
    reason: Option<&Value>,
    hireling: bool,
) -> Result<Action, String> {
    let a = a
        .as_object()
        .ok_or(format!("each action is an object, like {EXAMPLE_CLICK}"))?;
    if let Some(k) = a.keys().find(|k| !ACTION_KEYS.contains(&k.as_str())) {
        let v = a[k.as_str()].clone();
        let verb = v.as_str().and_then(Verb::of).is_some();
        // `"type": "Hello"` is the verb taken for the key, with the text.
        let fixed: Option<Vec<(&str, Value)>> = match meant(k) {
            Some("do") if k == "type" && !verb && a.get("text").is_none() => {
                Some(vec![("do", serde_json::json!("type")), ("text", v)])
            }
            Some(m) if a.get(m).is_none() => Some(vec![(m, v)]),
            _ => None,
        };
        return Err(match fixed {
            Some(set) => format!(
                "{k:?} is not known, send {} instead: {}",
                set.iter()
                    .map(|(m, _)| format!("{m:?}"))
                    .collect::<Vec<_>>()
                    .join(" and "),
                like(a, &set, &[k.as_str()])
            ),
            None => format!(
                "{k:?} is not known; an action takes {}. Send it without: {}",
                ACTION_KEYS.join(", "),
                like(a, &[], &[k.as_str()])
            ),
        });
    }
    let guess = if a.get("text").is_some() {
        "type"
    } else if a.get("key").is_some() {
        "press"
    } else {
        "click"
    };
    let verb = match a.get("do").and_then(Value::as_str) {
        Some(v) => Verb::of(v).ok_or(format!(
            "do is click, type or press, not {v:?}. Send: {}",
            like(a, &[("do", serde_json::json!(guess))], &[])
        ))?,
        None => {
            return Err(format!(
                "say what it does with do (click, type or press). Send: {}",
                like(a, &[("do", serde_json::json!(guess))], &[])
            ))
        }
    };
    let has = |k: &str| {
        a.get(k)
            .and_then(Value::as_str)
            .is_some_and(|s| !s.trim().is_empty())
    };
    match verb {
        // Typing with neither goes to what has the keyboard in the window,
        // as takeover_type does: a field the click before focused.
        Verb::Click if !has("ref") && !has("name") => {
            return Err(format!(
                "say which element to click with name (its name or automation id) or ref. Send: {}",
                like(a, &[("name", serde_json::json!("OK"))], &[])
            ))
        }
        Verb::Type if a.get("text").and_then(Value::as_str).is_none() => {
            return Err(format!(
                "say what to type with text. Send: {}",
                like(a, &[("text", serde_json::json!("what to type"))], &[])
            ))
        }
        Verb::Press if !has("key") => {
            return Err(format!(
                "say which key with key, like Enter or Control+S. Send: {}",
                like(a, &[("key", serde_json::json!("Enter"))], &[])
            ))
        }
        _ => {}
    }
    let mut args: Map<String, Value> = a
        .iter()
        .filter(|(k, _)| !matches!(k.as_str(), "do" | "expect" | "wait_ms"))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    if args.get("window").is_none_or(Value::is_null) {
        let w = window.ok_or(format!(
            "say which window, as window on the script for every action or on this action. \
             Send: {}",
            like(
                a,
                &[("window", serde_json::json!("part of its title"))],
                &[]
            )
        ))?;
        args.insert("window".into(), w.clone());
    }
    if args.get("reason").is_none_or(Value::is_null) {
        if let Some(r) = reason {
            args.insert("reason".into(), r.clone());
        }
    }
    let nothing = match a.get("expect") {
        None | Some(Value::Null) => true,
        Some(e) => e.as_object().is_some_and(Map::is_empty),
    };
    let expect = match hireling && nothing {
        true => Ok(Expect::default()),
        false => expect_of(a.get("expect")),
    };
    let expect = expect.map_err(|why| {
        let suggested = match a.get("expect") {
            Some(Value::Object(_)) => why,
            _ => format!(
                "{why}. Send: {}",
                like(a, &[("expect", expect_for(a))], &[])
            ),
        };
        suggested
    })?;
    let wait_ms = match a.get("wait_ms") {
        None | Some(Value::Null) => WAIT_DEFAULT_MS,
        Some(v) => v
            .as_u64()
            .ok_or(format!(
                "wait_ms is a number of milliseconds. Send: {}",
                like(a, &[("wait_ms", serde_json::json!(WAIT_DEFAULT_MS))], &[])
            ))?
            .min(if hireling {
                WAIT_HIRELING_MS
            } else {
                WAIT_MOST_MS
            }),
    };
    Ok(Action {
        verb,
        args: Value::Object(args),
        expect,
        wait_ms,
    })
}

fn expect_of(v: Option<&Value>) -> Result<Expect, String> {
    let e = v
        .and_then(Value::as_object)
        .ok_or("say what is seen after it with expect: appears, gone, title or element")?;
    if let Some(k) = e.keys().find(|k| !EXPECT_KEYS.contains(&k.as_str())) {
        let mut fixed = e.clone();
        let v = fixed.remove(k.as_str()).unwrap_or(Value::Null);
        let m = match k.to_ascii_lowercase().as_str() {
            "opens" | "opened" | "window" | "dialog" | "shows" => Some("appears"),
            "closes" | "closed" | "disappears" => Some("gone"),
            "name" | "exists" | "control" => Some("element"),
            "contains" | "text" | "holds" => Some("value"),
            "titled" | "window_title" => Some("title"),
            _ => None,
        };
        if let Some(m) = m.filter(|m| !fixed.contains_key(*m)) {
            fixed.insert(m.to_string(), v);
        }
        return Err(format!(
            "expect has no {k:?}; it takes {}. Send expect as {}",
            EXPECT_KEYS.join(", "),
            Value::Object(fixed)
        ));
    }
    let text = |k: &str| -> Result<Option<String>, String> {
        match e.get(k) {
            None | Some(Value::Null) => Ok(None),
            Some(Value::String(s)) if !s.trim().is_empty() => Ok(Some(s.clone())),
            Some(_) => Err(format!(
                "expect's {k} is a text that is not empty, like {{\"{k}\": \"Save\"}}"
            )),
        }
    };
    let gone = match e.get("gone") {
        None | Some(Value::Null) => None,
        Some(Value::Bool(true)) => Some(Gone::Window),
        Some(Value::String(s)) if !s.trim().is_empty() => Some(Gone::Titled(s.clone())),
        Some(_) => {
            return Err(
                "expect's gone is true (the window acted on closes) or part of a title \
                 no open window has any more, like {\"gone\": true} or {\"gone\": \"Save As\"}"
                    .into(),
            )
        }
    };
    let (value, inside) = (text("value")?, text("in")?);
    let element = match text("element")? {
        Some(name) => Some(Element {
            name,
            value,
            window: inside,
        }),
        None if value.is_some() || inside.is_some() => {
            return Err(
                "expect's value and in go with element: say which element, like \
                 {\"element\": \"Subject\", \"value\": \"Hello\"}"
                    .into(),
            )
        }
        None => None,
    };
    let expect = Expect {
        appears: text("appears")?,
        gone,
        title: text("title")?,
        element,
    };
    if expect.is_empty() {
        return Err(
            "expect is empty: say what should be seen after it, like {\"appears\": \
             \"Save As\"}, {\"gone\": true}, {\"title\": \"Notepad\"} or {\"element\": \"Send\"}"
                .into(),
        );
    }
    Ok(expect)
}

/// What was seen of an element after an action.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Found {
    /// No window to look in: the one acted on closed, or none open is
    /// titled like the one named.
    NoWindow(String),
    Missing {
        window: String,
        /// The names there most like the one wanted, best first, so the
        /// model can correct itself in one step.
        near: Vec<String>,
    },
    Present {
        window: String,
        name: String,
        /// Its value, when it has one that can be read.
        value: Option<String>,
    },
}

/// What was seen after an action, of the programs the session may look
/// at.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Seen {
    /// The open windows' titles.
    pub titles: Vec<String>,
    /// The same, read before the action was sent, when it was: `appears`
    /// and `gone` are about what the action changed, so a window open
    /// before it is no window that appeared, and one never open is no
    /// window gone. Only counted, never told.
    pub before: Option<Vec<String>>,
    /// The title of the window acted on, none once it is gone.
    pub acted: Option<String>,
    /// The element expected, when one is.
    pub element: Option<Found>,
    /// The title of the window acted on before the action.
    pub title_before: Option<String>,
    /// The element expected as it was before the action, when that is
    /// known (from the newest read of its window).
    pub element_before: Option<Found>,
    /// Whether the program was seen to change after the action, none when
    /// it is not watched and so can not be told.
    pub changed: Option<bool>,
    /// The action may do nothing but move the keyboard, which the watcher
    /// does not see ([`moves_focus`]).
    pub focus_only: bool,
}

/// An expectation held against what was seen: what held, and what did not
/// with what was seen instead.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Verdict {
    pub held: Vec<String>,
    pub missed: Vec<String>,
}

impl Verdict {
    pub fn holds(&self) -> bool {
        self.missed.is_empty()
    }
}

fn has(s: &str, part: &str) -> bool {
    s.to_lowercase().contains(&part.trim().to_lowercase())
}

/// What is said of an expectation that was so before the action already
/// and after which nothing changed.
pub const NO_EFFECT: &str = "all of it was so before the action already, and nothing in the \
     program changed after it, so nothing shows the action did anything";

/// Checks `e` against `seen`.
///
/// `appears` and `gone` are about what the action changed: a window open
/// before is no window that appeared. `title` and `element` may be either
/// a change (the title now holds "RE:", a field now holds what was typed)
/// or a state that should still hold (still in Notepad). So a part that
/// was so before the action already counts as a state check: it must
/// hold, but it shows nothing of the action. When every part given was
/// so before, the program must also be seen to change after the action,
/// or the expectation does not hold ([`NO_EFFECT`]). A program that is not
/// watched can not be told, and is taken at its word as before.
pub fn check(e: &Expect, seen: &Seen) -> Verdict {
    let mut v = Verdict::default();
    // Whether a part that held was made so by the action, and whether one
    // that held was so before already.
    let (mut fresh, mut stale) = (false, false);
    let mut said = |ok: bool, line: String| {
        if ok {
            v.held.push(line);
        } else {
            v.missed.push(line);
        }
    };
    let before = |part: &str| {
        seen.before
            .as_ref()
            .map(|b| b.iter().filter(|t| has(t, part)).count())
    };
    const TOO: &str = " (so before the action too)";
    if let Some(a) = &e.appears {
        let now = seen.titles.iter().filter(|t| has(t, a)).count();
        match (seen.titles.iter().find(|t| has(t, a)), before(a)) {
            (Some(_), Some(was)) if now <= was => said(
                false,
                format!("a window titled like {a:?} was open before the action already, and no new one opened"),
            ),
            (Some(t), _) => {
                fresh = true;
                said(true, format!("a window titled like {a:?} is open: {t:?}"))
            }
            (None, _) => said(false, format!("no window titled like {a:?} is open")),
        }
    }
    match &e.gone {
        Some(Gone::Window) => match &seen.acted {
            None => {
                fresh = true;
                said(true, "the window acted on is gone".into())
            }
            Some(t) => said(false, format!("the window acted on is still open: {t:?}")),
        },
        Some(Gone::Titled(g)) => match (seen.titles.iter().find(|t| has(t, g)), before(g)) {
            (Some(t), _) => said(false, format!("{t:?} is still open")),
            (None, Some(0)) => said(
                false,
                format!("no window titled like {g:?} was open before the action either, so its going tells nothing"),
            ),
            (None, _) => {
                fresh = true;
                said(true, format!("no window titled like {g:?} is open"))
            }
        },
        None => {}
    }
    if let Some(x) = &e.title {
        match &seen.acted {
            Some(t) if has(t, x) => {
                let was = seen.title_before.as_deref().is_some_and(|b| has(b, x));
                (fresh, stale) = (fresh || !was, stale || was);
                said(
                    true,
                    format!("the title is {t:?}{}", if was { TOO } else { "" }),
                )
            }
            Some(t) => said(false, format!("the title is {t:?}, without {x:?}")),
            None => said(
                false,
                format!("the window is gone, so its title can not hold {x:?}"),
            ),
        }
    }
    if let Some(el) = &e.element {
        let want = &el.name;
        // Whether the element was found before as it is wanted now.
        let was = match &seen.element_before {
            Some(Found::Present { value, .. }) => match (&el.value, value) {
                (None, _) => true,
                (Some(x), Some(v)) => has(v, x),
                (Some(_), None) => false,
            },
            _ => false,
        };
        let outcome: Result<String, String> = match &seen.element {
            None => Err(format!("{want:?} was not looked for")),
            Some(Found::NoWindow(w)) => Err(format!("no window {w:?} to look for {want:?} in")),
            Some(Found::Missing { window, near }) => {
                let mut line = format!("nothing named like {want:?} is in {window:?}");
                if !near.is_empty() {
                    let near: Vec<String> = near.iter().map(|n| format!("{n:?}")).collect();
                    line.push_str(&format!(" (closest: {})", near.join(", ")));
                }
                Err(line)
            }
            Some(Found::Present {
                window,
                name,
                value,
            }) => match (&el.value, value) {
                (None, _) => Ok(format!("{name:?} is in {window:?}")),
                (Some(x), Some(v)) if has(v, x) => Ok(format!("{name:?} holds {:?}", cut(v, 80))),
                (Some(x), Some(v)) => {
                    Err(format!("{name:?} holds {:?}, without {x:?}", cut(v, 80)))
                }
                (Some(x), None) => Err(format!(
                    "{name:?} is in {window:?}, but its value can not be read to find {x:?}"
                )),
            },
        };
        match outcome {
            Ok(line) => {
                (fresh, stale) = (fresh || !was, stale || was);
                said(true, format!("{line}{}", if was { TOO } else { "" }))
            }
            Err(line) => said(false, line),
        }
    }
    if v.missed.is_empty() && stale && !fresh && seen.changed == Some(false) && !seen.focus_only {
        v.missed.push(NO_EFFECT.to_string());
    }
    v
}

/// Keys that only move the keyboard or a selection: Tab to the next
/// field, Control+L to a browser's address bar, an arrow in a list.
const FOCUS_KEYS: &[&str] = &[
    "tab",
    "shift+tab",
    "f6",
    "shift+f6",
    "control+l",
    "ctrl+l",
    "alt+d",
    "control+e",
    "ctrl+e",
    "up",
    "down",
    "left",
    "right",
    "arrowup",
    "arrowdown",
    "arrowleft",
    "arrowright",
    "home",
    "end",
    "pageup",
    "pagedown",
];

/// Whether `action` may do nothing but move the keyboard: such a key, or a
/// click on the element it then expects, like a click into a field. The
/// watcher does not see the keyboard move, so its seeing no change says
/// nothing of whether such an action did its work.
pub fn moves_focus(action: &Action) -> bool {
    let s = |k: &str| action.args.get(k).and_then(Value::as_str);
    match action.verb {
        Verb::Press => {
            let key: String = s("key").unwrap_or_default().split_whitespace().collect();
            FOCUS_KEYS.contains(&key.to_lowercase().as_str())
        }
        Verb::Click => match (s("name"), &action.expect.element) {
            (Some(name), Some(el)) => has(&el.name, name) || has(name, &el.name),
            _ => false,
        },
        Verb::Type => false,
    }
}

/// How an action of a run ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Done, and all it expected was seen.
    Held { said: String, held: Vec<String> },
    /// Done, but what it expected was not seen within its wait.
    Surprise {
        said: String,
        missed: Vec<String>,
        titles: Vec<String>,
    },
    /// Not done: refused by the human, by a rule, or it failed.
    Failed(String),
}

/// One action that was run, in the words of [`Action::what`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Step {
    pub what: String,
    pub outcome: Outcome,
}

/// The run's answer, and whether it went all the way as expected. `whats`
/// names every action of the script, run or not; `stop` is why the run was
/// stopped before the action after the last step, when the human stopped
/// it.
pub fn report(steps: &[Step], whats: &[String], stop: Option<&str>) -> (bool, String) {
    let n = whats.len();
    let last = steps.last().map(|s| &s.outcome);
    let headline = match (stop, last) {
        (Some(why), _) => format!(
            "Stopped before action {} of {n}: {why}. Nothing more was sent.",
            steps.len() + 1
        ),
        (None, Some(Outcome::Failed(why))) => format!(
            "Stopped at action {} of {n} ({}): it was not done: {why}",
            steps.len(),
            whats[steps.len() - 1]
        ),
        (None, Some(Outcome::Surprise { missed, titles, .. })) => {
            let mut h = format!(
                "Stopped at action {} of {n} ({}): it was done, but not as expected: {}.",
                steps.len(),
                whats[steps.len() - 1],
                missed.join("; ")
            );
            if !titles.is_empty() {
                let open: Vec<String> = titles.iter().take(8).map(|t| format!("{t:?}")).collect();
                h.push_str(&format!(" Open now: {}.", open.join(", ")));
            }
            h
        }
        _ if steps.len() == n => format!("Ran all {n} actions, each as expected."),
        _ => format!("Ran {} of {n} actions.", steps.len()),
    };
    let mut out = headline;
    if steps.len() < n {
        out.push_str(" Look at the window before going on.");
    }
    for (i, s) in steps.iter().enumerate() {
        let (how, said) = match &s.outcome {
            Outcome::Held { said, held } => {
                (format!("as expected ({})", held.join("; ")), said.as_str())
            }
            Outcome::Surprise { said, .. } => ("done, NOT as expected".to_string(), said.as_str()),
            Outcome::Failed(_) => ("not done".to_string(), ""),
        };
        out.push_str(&format!("\n{}. {}: {how}.", i + 1, s.what));
        for line in said.lines().filter(|l| !l.trim().is_empty()) {
            out.push_str(&format!("\n   {line}"));
        }
    }
    for (i, what) in whats.iter().enumerate().skip(steps.len()) {
        out.push_str(&format!("\n{}. {what}: not run.", i + 1));
    }
    let ok = stop.is_none() && steps.len() == n && matches!(last, Some(Outcome::Held { .. }));
    (ok, out)
}

/// `s` cut to `most` characters, marked where cut.
fn cut(s: &str, most: usize) -> String {
    if s.chars().count() <= most {
        return s.to_string();
    }
    let mut c: String = s.chars().take(most).collect();
    c.push('…');
    c
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn reply_script() -> Value {
        json!({
            "window": "Inbox",
            "reason": "Reply to the test mail",
            "actions": [
                { "do": "click", "name": "Reply", "expect": { "appears": "RE:" } },
                { "do": "type", "window": "RE:", "name": "Body", "text": "Thanks",
                  "expect": { "element": "Body", "value": "Thanks", "in": "RE:" } },
                { "do": "press", "window": "RE:", "key": "Control+Enter", "expect": { "gone": true } },
            ]
        })
    }

    #[test]
    fn a_script_fills_in_its_window_and_reason() {
        let s = parse(&reply_script()).unwrap();
        assert_eq!(s.actions.len(), 3);
        assert_eq!(s.actions[0].args["window"], "Inbox");
        assert_eq!(s.actions[1].args["window"], "RE:");
        assert_eq!(s.actions[2].args["reason"], "Reply to the test mail");
        assert!(s.actions[0].args.get("expect").is_none());
        assert!(s.actions[0].args.get("do").is_none());
        assert_eq!(s.actions[2].expect.gone, Some(Gone::Window));
        assert_eq!(s.actions[0].wait_ms, WAIT_DEFAULT_MS);
        assert_eq!(s.actions[1].what(), "type \"Thanks\" into \"Body\"");
        assert_eq!(s.actions[2].what(), "press Control+Enter");
    }

    #[test]
    fn the_hireling_s_script_runs_as_long_as_it_is_and_without_expectations() {
        let actions = vec![json!({ "do": "press", "key": "Tab" }); MOST + 4];
        let s = json!({ "window": "x", "actions": actions });
        assert!(parse(&s).is_err());
        let read = parse_for(&s, true).unwrap();
        assert_eq!(read.actions.len(), MOST + 4);
        assert!(read.actions[0].expect.is_empty());
        // Nothing expected is nothing missed, so the next one is sent.
        assert!(check(&read.actions[0].expect, &Seen::default()).holds());
        let s = json!({ "window": "x", "actions": [
            { "do": "click", "name": "OK", "expect": { "gone": true }, "wait_ms": 90_000 }
        ] });
        let wait = |hireling| parse_for(&s, hireling).unwrap().actions[0].wait_ms;
        assert_eq!((wait(true), wait(false)), (WAIT_HIRELING_MS, WAIT_MOST_MS));
    }

    #[test]
    fn an_action_without_an_expectation_is_refused() {
        let s = json!({ "window": "x", "actions": [{ "do": "click", "name": "OK" }] });
        assert!(parse(&s)
            .unwrap_err()
            .starts_with("action 1: say what is seen after it"));
        let s =
            json!({ "window": "x", "actions": [{ "do": "click", "name": "OK", "expect": {} }] });
        assert!(parse(&s).unwrap_err().contains("expect is empty"));
        let s = json!({ "window": "x", "actions": [{ "do": "click", "name": "OK", "expect": { "gone": false } }] });
        assert!(parse(&s).is_err());
    }

    #[test]
    fn more_than_eight_actions_are_refused() {
        let a = json!({ "do": "press", "key": "Down", "expect": { "title": "x" } });
        let s = json!({ "window": "x", "actions": vec![a; MOST + 1] });
        assert!(parse(&s).unwrap_err().contains("at most 8"));
        let a = json!({ "do": "press", "key": "Down", "expect": { "title": "x" } });
        let s = json!({ "window": "x", "actions": vec![a; MOST] });
        assert_eq!(parse(&s).unwrap().actions.len(), MOST);
        assert!(parse(&json!({ "window": "x", "actions": [] })).is_err());
    }

    #[test]
    fn a_wrong_action_is_named_by_its_number() {
        let s = json!({ "window": "x", "actions": [
            { "do": "press", "key": "Tab", "expect": { "title": "x" } },
            { "do": "text", "name": "Log", "expect": { "title": "x" } },
        ] });
        assert!(parse(&s)
            .unwrap_err()
            .starts_with("action 2: do is click, type or press, not \"text\""));
        let s = json!({ "actions": [{ "do": "press", "key": "Tab", "expect": { "title": "x" } }] });
        assert!(parse(&s).unwrap_err().contains("which window"));
        let s =
            json!({ "window": "x", "actions": [{ "do": "click", "expect": { "title": "x" } }] });
        assert!(parse(&s).unwrap_err().contains("which element to click"));
        let s = json!({ "window": "x", "actions": [{ "do": "type", "name": "a", "expect": { "title": "x" } }] });
        assert!(parse(&s).unwrap_err().contains("what to type"));
        let s = json!({ "window": "x", "actions": [{ "do": "press", "key": "a", "expects": { "title": "x" } }] });
        assert!(parse(&s).unwrap_err().contains("\"expects\" is not known"));
        let s = json!({ "window": "x", "actions": [{ "do": "press", "key": "a", "expect": { "value": "x" } }] });
        assert!(parse(&s).unwrap_err().contains("go with element"));
    }

    #[test]
    fn the_wait_is_held_to_its_most() {
        let s = json!({ "window": "x", "actions": [
            { "do": "press", "key": "a", "wait_ms": 60000, "expect": { "title": "x" } },
        ] });
        assert_eq!(parse(&s).unwrap().actions[0].wait_ms, WAIT_MOST_MS);
    }

    #[test]
    fn an_expectation_holds_only_when_all_of_it_does() {
        let e = Expect {
            appears: Some("re:".into()),
            title: Some("Inbox".into()),
            ..Expect::default()
        };
        let seen = Seen {
            titles: vec!["Inbox - Mail".into(), "RE: Hello".into()],
            acted: Some("Inbox - Mail".into()),
            element: None,
            ..Seen::default()
        };
        let v = check(&e, &seen);
        assert!(v.holds(), "{v:?}");
        assert_eq!(v.held.len(), 2);
        let seen = Seen {
            titles: vec!["Inbox - Mail".into()],
            ..seen
        };
        let v = check(&e, &seen);
        assert!(!v.holds());
        assert_eq!(
            v.missed,
            vec!["no window titled like \"re:\" is open".to_string()]
        );
    }

    #[test]
    fn gone_is_the_window_acted_on_or_any_titled_so() {
        let closed = Expect {
            gone: Some(Gone::Window),
            ..Expect::default()
        };
        let open = Seen {
            titles: vec!["RE: Hello".into()],
            acted: Some("RE: Hello".into()),
            element: None,
            ..Seen::default()
        };
        assert!(!check(&closed, &open).holds());
        let shut = Seen {
            titles: vec![],
            acted: None,
            element: None,
            ..Seen::default()
        };
        assert!(check(&closed, &shut).holds());
        let titled = Expect {
            gone: Some(Gone::Titled("re:".into())),
            ..Expect::default()
        };
        assert!(!check(&titled, &open).holds());
        assert!(check(&titled, &shut).holds());
    }

    #[test]
    fn what_held_before_the_action_does_not_count() {
        let appears = Expect {
            appears: Some("re:".into()),
            ..Expect::default()
        };
        let titles = |t: &[&str]| t.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        // An older reply was open already: the click opened none.
        let same = Seen {
            titles: titles(&["Inbox", "RE: Old"]),
            before: Some(titles(&["Inbox", "RE: Old"])),
            ..Seen::default()
        };
        let v = check(&appears, &same);
        assert!(!v.holds());
        assert!(v.missed[0].contains("was open before"), "{v:?}");
        let opened = Seen {
            titles: titles(&["Inbox", "RE: Old", "RE: Hello"]),
            ..same.clone()
        };
        assert!(check(&appears, &opened).holds());
        // A title never open is no window gone.
        let gone = Expect {
            gone: Some(Gone::Titled("Save As".into())),
            ..Expect::default()
        };
        let never = Seen {
            titles: titles(&["Inbox"]),
            before: Some(titles(&["Inbox"])),
            ..Seen::default()
        };
        assert!(!check(&gone, &never).holds());
        let closed = Seen {
            before: Some(titles(&["Inbox", "Save As"])),
            ..never
        };
        assert!(check(&gone, &closed).holds());
    }

    #[test]
    fn an_element_is_checked_for_its_value() {
        let e = Expect {
            element: Some(Element {
                name: "Body".into(),
                value: Some("thanks".into()),
                window: None,
            }),
            ..Expect::default()
        };
        let with = |value: Option<&str>| Seen {
            element: Some(Found::Present {
                window: "RE: Hello".into(),
                name: "Body".into(),
                value: value.map(str::to_string),
            }),
            ..Seen::default()
        };
        assert!(check(&e, &with(Some("Thanks, see you"))).holds());
        assert!(!check(&e, &with(Some(""))).holds());
        assert!(!check(&e, &with(None)).holds());
        let missing = Seen {
            element: Some(Found::Missing {
                window: "RE: Hello".into(),
                near: vec!["Message body".into()],
            }),
            ..Seen::default()
        };
        let why = &check(&e, &missing).missed[0];
        assert!(why.contains("nothing named like \"Body\""), "{why}");
        assert!(why.ends_with("(closest: \"Message body\")"), "{why}");
        assert!(!check(&e, &Seen::default()).holds());
    }

    fn whats() -> Vec<String> {
        vec![
            "click \"Reply\"".into(),
            "type \"Thanks\" into \"Body\"".into(),
            "press Control+Enter".into(),
        ]
    }

    #[test]
    fn a_run_that_held_says_so() {
        let held = |said: &str| Step {
            what: String::new(),
            outcome: Outcome::Held {
                said: said.into(),
                held: vec!["ok".into()],
            },
        };
        let steps = vec![held("Clicked."), held("Typed."), held("Pressed.")];
        let (ok, said) = report(&steps, &whats(), None);
        assert!(ok);
        assert!(said.starts_with("Ran all 3 actions, each as expected."));
        assert!(said.contains("\n   Typed."));
    }

    #[test]
    fn a_surprise_stops_the_run_and_names_what_was_seen() {
        let steps = vec![
            Step {
                what: whats()[0].clone(),
                outcome: Outcome::Held {
                    said: "Clicked button \"Reply\".".into(),
                    held: vec!["a window titled like \"RE:\" is open: \"RE: Hello\"".into()],
                },
            },
            Step {
                what: whats()[1].clone(),
                outcome: Outcome::Surprise {
                    said: "Typed.".into(),
                    missed: vec!["nothing named like \"Body\" is in \"RE: Hello\"".into()],
                    titles: vec!["RE: Hello".into(), "Inbox".into()],
                },
            },
        ];
        let (ok, said) = report(&steps, &whats(), None);
        assert!(!ok);
        assert!(said.starts_with(
            "Stopped at action 2 of 3 (type \"Thanks\" into \"Body\"): it was done, but not as \
             expected: nothing named like \"Body\" is in \"RE: Hello\". Open now: \"RE: Hello\", \
             \"Inbox\". Look at the window before going on."
        ), "{said}");
        assert!(said.contains("2. type \"Thanks\" into \"Body\": done, NOT as expected."));
        assert!(said.ends_with("3. press Control+Enter: not run."));
    }

    #[test]
    fn a_refusal_or_a_stop_says_which_actions_ran() {
        let steps = vec![Step {
            what: whats()[0].clone(),
            outcome: Outcome::Failed("the user said no".into()),
        }];
        let (ok, said) = report(&steps, &whats(), None);
        assert!(!ok);
        assert!(said.starts_with(
            "Stopped at action 1 of 3 (click \"Reply\"): it was not done: the user said no"
        ));
        assert!(said.contains("2. type \"Thanks\" into \"Body\": not run."));
        let steps = vec![Step {
            what: whats()[0].clone(),
            outcome: Outcome::Held {
                said: "Clicked.".into(),
                held: vec!["ok".into()],
            },
        }];
        let (ok, said) = report(&steps, &whats(), Some("the user took the mouse"));
        assert!(!ok);
        assert!(said.starts_with("Stopped before action 2 of 3: the user took the mouse."));
        assert!(said.contains("1. click \"Reply\": as expected (ok)."));
        assert!(said.contains("3. press Control+Enter: not run."));
    }

    #[test]
    fn typing_or_pressing_needs_no_element() {
        let s = json!({ "window": "Edge", "actions": [
            { "do": "press", "key": "Control+L", "expect": { "element": "Address and search bar" } },
            { "do": "type", "text": "acme.com", "submit": true, "expect": { "title": "Acme" } },
        ] });
        let s = parse(&s).unwrap();
        assert!(s.actions[1].args.get("name").is_none());
        assert_eq!(
            s.actions[1].what(),
            "type \"acme.com\" into what has the keyboard"
        );
    }

    #[test]
    fn every_refusal_says_what_to_send_instead() {
        let refused = |a: Value| parse(&json!({ "window": "x", "actions": [a] })).unwrap_err();
        // The verb sent as the key `type`, with the text as its value.
        let why = refused(json!({ "type": "Hello", "name": "Body", "expect": { "title": "x" } }));
        assert!(why.contains("send \"do\" and \"text\" instead"), "{why}");
        assert!(
            why.contains(r#""do":"type""#) && why.contains(r#""text":"Hello""#),
            "{why}"
        );
        let why = refused(json!({ "type": "click", "name": "OK", "expect": { "gone": true } }));
        assert!(why.contains(r#""do":"click""#), "{why}");
        let why = refused(json!({ "do": "click", "element": "OK", "expect": { "gone": true } }));
        assert!(
            why.contains(r#""name":"OK""#) && !why.contains("element\":\"OK"),
            "{why}"
        );
        // No expectation: one is suggested, from the field and the text.
        let why = refused(json!({ "do": "type", "name": "Subject", "text": "Hi" }));
        assert!(
            why.contains(r#""expect":{"element":"Subject","value":"Hi"}"#),
            "{why}"
        );
        let why = refused(json!({ "do": "press", "key": "Enter" }));
        assert!(why.contains(r#""expect":{"title":"#), "{why}");
        // No verb: guessed from what the action carries.
        let why = refused(json!({ "key": "Enter", "expect": { "title": "x" } }));
        assert!(why.contains(r#""do":"press""#), "{why}");
        let why = refused(json!({ "do": "press", "expect": { "title": "x" } }));
        assert!(why.contains(r#""key":"Enter""#), "{why}");
        let why = refused(json!({ "do": "click", "name": "OK", "expect": { "opens": "Save" } }));
        assert!(why.contains(r#"{"appears":"Save"}"#), "{why}");
        let why = parse(
            &json!({ "actions": [{ "do": "press", "key": "a", "expect": { "title": "x" } }] }),
        )
        .unwrap_err();
        assert!(why.contains(r#""window":"part of its title""#), "{why}");
        let why = parse(&json!({ "window": "x" })).unwrap_err();
        assert!(why.contains("\"actions\": ["), "{why}");
    }

    fn present(value: Option<&str>) -> Found {
        Found::Present {
            window: "Notepad".into(),
            name: "Text editor".into(),
            value: value.map(str::to_string),
        }
    }

    #[test]
    fn a_title_or_element_already_so_is_only_a_state_check() {
        let title = Expect {
            title: Some("Notepad".into()),
            ..Expect::default()
        };
        let seen = Seen {
            acted: Some("Untitled - Notepad".into()),
            title_before: Some("Untitled - Notepad".into()),
            ..Seen::default()
        };
        // Still Notepad, and the program changed: the state check holds.
        let v = check(
            &title,
            &Seen {
                changed: Some(true),
                ..seen.clone()
            },
        );
        assert!(v.holds(), "{v:?}");
        assert!(v.held[0].ends_with("(so before the action too)"), "{v:?}");
        // Nothing changed at all: nothing shows the action did anything.
        let v = check(
            &title,
            &Seen {
                changed: Some(false),
                ..seen.clone()
            },
        );
        assert_eq!(v.missed, vec![NO_EFFECT.to_string()]);
        // A program not watched is taken at its word.
        assert!(check(&title, &seen).holds());
        // A title the action made: holds without any change seen.
        let made = Seen {
            acted: Some("RE: Hello".into()),
            title_before: Some("Hello".into()),
            changed: Some(false),
            ..Seen::default()
        };
        assert!(check(
            &Expect {
                title: Some("RE:".into()),
                ..Expect::default()
            },
            &made
        )
        .holds());
        // A value typed: the element was there, but not with the text.
        let typed = Expect {
            element: Some(Element {
                name: "Text editor".into(),
                value: Some("hello".into()),
                window: None,
            }),
            ..Expect::default()
        };
        let after = Seen {
            element: Some(present(Some("hello"))),
            element_before: Some(present(Some(""))),
            changed: Some(false),
            ..Seen::default()
        };
        assert!(check(&typed, &after).holds());
        let already = Seen {
            element_before: Some(present(Some("hello"))),
            ..after.clone()
        };
        assert_eq!(check(&typed, &already).missed, vec![NO_EFFECT.to_string()]);
        // A state part beside a part the action made is fine.
        let both = Expect {
            title: Some("Notepad".into()),
            ..typed.clone()
        };
        let v = check(
            &both,
            &Seen {
                acted: Some("Notepad".into()),
                title_before: Some("Notepad".into()),
                ..after
            },
        );
        assert!(v.holds(), "{v:?}");
    }

    #[test]
    fn a_step_that_only_moves_the_keyboard_is_not_taken_for_doing_nothing() {
        let actions = parse(&json!({ "window": "Edge", "actions": [
            { "do": "press", "key": "Control+L", "expect": { "element": "Address" } },
            { "do": "click", "name": "To", "expect": { "element": "To" } },
            { "do": "press", "key": "Control+S", "expect": { "title": "Edge" } },
            { "do": "click", "name": "Bold", "expect": { "element": "Italic" } },
        ] }))
        .unwrap()
        .actions;
        let only: Vec<bool> = actions.iter().map(moves_focus).collect();
        assert_eq!(only, [true, true, false, false]);
        let seen = Seen {
            element: Some(present(None)),
            element_before: Some(present(None)),
            changed: Some(false),
            ..Seen::default()
        };
        let e = Expect {
            element: Some(Element {
                name: "Text editor".into(),
                value: None,
                window: None,
            }),
            ..Expect::default()
        };
        assert!(!check(&e, &seen).holds());
        assert!(check(
            &e,
            &Seen {
                focus_only: true,
                ..seen
            }
        )
        .holds());
    }
}
