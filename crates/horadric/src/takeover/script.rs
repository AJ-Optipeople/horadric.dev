//! `takeover_do`: a few actions in one call, each checked against what it
//! expects to see before the next is sent (docs/plan/skydive.md, step 7).
//! The script's shape, the check and the answer are pure, in
//! `horadric_core::takeover_script`; this runs it.
//!
//! Every action goes through [`Takeover::tool`] as the single tool it is,
//! so the app is asked, refusals hold and `risk` and `key_risk` judge it
//! exactly as when the model sends it alone: a risky action stops the run
//! at the human's question, and only a yes goes on. The run ends at the
//! first action refused, failed or followed by what was not expected,
//! and at the human's stop, and the answer says which actions ran.

use std::thread;
use std::time::{Duration, Instant};

use horadric_core::hireling_trace::mark_here;
use horadric_core::takeover_script::{self as plan, Action, Expect, Found, Outcome, Seen, Step};
use serde_json::Value;

use super::{find, list_windows, pick_name, pick_window, ride, Takeover, Window};
use crate::mcp::text;
use crate::takeover_watch as watch;

/// How often an expectation is looked at again while it is waited for.
/// Each look may walk the window's elements, which costs tens of
/// milliseconds in a large one.
const POLL: Duration = Duration::from_millis(100);

/// Why the human stopped the Hireling since the app's last yes: a touch,
/// a double Esc or the talk chord. It drops the rest of the script between
/// actions, before the next one is even asked about. None for any other
/// session.
fn stopped() -> Option<String> {
    super::touch::stopped().map(str::to_string)
}

impl Takeover {
    /// Runs the script in `args`, its actions named as tools of `family`
    /// (`takeover`, or the older `desktop`).
    pub(super) fn run_script<A: FnMut(Value) -> Result<Value, String>>(
        &mut self,
        family: &str,
        args: &Value,
        app: &mut A,
        settle: Duration,
    ) -> Result<Vec<Value>, String> {
        // The helper is sent single actions by the session's own engine,
        // which runs the script.
        if self.part {
            return Err("a script is run by the session's engine, not the helper".into());
        }
        let script = plan::parse(args)?;
        self.still_let_in(app);
        let whats: Vec<String> = script.actions.iter().map(Action::what).collect();
        let n = script.actions.len();
        mark_here("script.start", Some(n as u64), "");
        let mut steps: Vec<Step> = Vec::with_capacity(n);
        let mut stop = None;
        // What rides along after the run is measured from before its first
        // action, so a dialog the second action opened is told as new.
        let first = ride::shown_hwnds();
        for (i, action) in script.actions.iter().enumerate() {
            // Only after this script's own first yes: a touch from the turn
            // before, which "go on" answered, is older than that yes but not
            // than the last one this process heard.
            if let Some(why) = stopped().filter(|_| i > 0) {
                stop = Some(why);
                break;
            }
            let number = Some(i as u64 + 1);
            let verb = action.verb.name();
            mark_here("script.action", number, verb);
            // Found before the action, since what it expects may be that
            // the window closes.
            let acted = find(action.args.get("window")).ok().map(|(w, _)| w);
            // What is open before, so an expectation that already held is
            // not taken for the action's doing.
            let before = acted.as_ref().map(|w| Before {
                titles: self.titles_seen(w),
                title: w.title.clone(),
                element: self.element_before(w, &action.expect),
                mark: watch::newest(),
            });
            // The expectation is the wait between actions; only the last
            // waits the settle a single action does, to hand the keyboard
            // back again after a dialog that took the front late.
            let wait = if i + 1 == n { settle } else { Duration::ZERO };
            let answer = self.tool(&format!("{family}_{verb}"), &action.args, app, wait);
            let outcome = match (answer, acted) {
                (Err(why), _) => Outcome::Failed(why),
                (Ok(content), Some(w)) => self.expect(&w, action, said_of(&content), before),
                (Ok(content), None) => Outcome::Surprise {
                    said: said_of(&content),
                    missed: vec!["the window it was sent to was not found to look at".into()],
                    titles: Vec::new(),
                },
            };
            let held = matches!(outcome, Outcome::Held { .. });
            let how = match &outcome {
                Outcome::Held { .. } => "held",
                Outcome::Surprise { .. } => "surprise",
                Outcome::Failed(_) => "failed",
            };
            mark_here("script.checked", number, how);
            steps.push(Step {
                what: whats[i].clone(),
                outcome,
            });
            if !held {
                break;
            }
        }
        if let Some(a) = self.snap.acted.as_mut() {
            a.before = first;
        }
        let (ok, mut said) = plan::report(&steps, &whats, stop.as_deref());
        mark_here(
            "script.end",
            Some(steps.len() as u64),
            if ok { "held" } else { "stopped" },
        );
        if ok {
            Ok(vec![text(said)])
        } else {
            // A run that stopped answers with an error, which nothing rides
            // along with; what the screen shows now is what the model needs
            // most then, so it goes in the error.
            if ride::is_hireling() {
                if let Some(screen) = self.after_action_told(app) {
                    said.push_str(
                        "

",
                    );
                    said.push_str(&screen.text);
                }
            }
            Err(said)
        }
    }

    /// The element `e` expects as the newest read of its window had it,
    /// so one that was there already is not taken for the action's doing.
    /// None when that window was not read, which counts as not there.
    fn element_before(&self, acted: &Window, e: &Expect) -> Option<Found> {
        let el = e.element.as_ref()?;
        let w = match &el.window {
            Some(q) => pick_window(&self.windows_seen(acted), q).cloned()?,
            None => acted.clone(),
        };
        Some(match self.snap.named_like(w.hwnd, &el.name)? {
            Some((name, value)) => Found::Present {
                window: w.title,
                name,
                value,
            },
            None => Found::Missing {
                window: w.title,
                near: Vec::new(),
            },
        })
    }

    /// Asks the app, from its grants alone and with no question, whether
    /// this session may still look at each program it was let into, and
    /// forgets those it may not. The checks read their windows unasked,
    /// and a grant this process keeps may have ended in the app since (the
    /// Hireling's do after a quiet while and when the PC locks).
    fn still_let_in<A: FnMut(Value) -> Result<Value, String>>(&mut self, app: &mut A) {
        let open = list_windows();
        let pids: Vec<u32> = self.granted.keys().copied().collect();
        for pid in pids {
            let Some(w) = open.iter().find(|w| w.pid == pid) else {
                continue;
            };
            if super::recheck(app, w, "look at its windows for a script's checks").is_err() {
                self.revoke(pid);
            }
        }
    }

    /// Waits up to the action's wait for what it expects, looking again
    /// every [`POLL`], and says how it ended.
    fn expect(
        &mut self,
        acted: &Window,
        action: &Action,
        said: String,
        before: Option<Before>,
    ) -> Outcome {
        let begun = Instant::now();
        let most = Duration::from_millis(action.wait_ms);
        loop {
            let mut seen = self.seen_now(acted, &action.expect);
            if let Some(b) = &before {
                seen.before = Some(b.titles.clone());
                seen.title_before = Some(b.title.clone());
                seen.element_before = b.element.clone();
                seen.focus_only = plan::moves_focus(action);
                // Only a watched program that is not stuck can be said not
                // to have changed.
                seen.changed = (watch::following(acted.pid) && watch::stalled().is_none())
                    .then(|| !watch::peek(b.mark, Some(acted.pid)).0.is_empty());
            }
            let v = plan::check(&action.expect, &seen);
            if v.holds() {
                return Outcome::Held { said, held: v.held };
            }
            // The human's stop does not wait out an expectation of seconds.
            if let Some(why) = stopped() {
                return Outcome::Failed(why);
            }
            if begun.elapsed() >= most {
                return Outcome::Surprise {
                    said,
                    missed: v.missed,
                    titles: seen.titles,
                };
            }
            thread::sleep(POLL);
        }
    }

    /// What is on screen now of the programs this session may look at:
    /// the one acted on, and those the app let it into. Nothing of any
    /// other program is read or told, not even a title.
    fn seen_now(&mut self, acted: &Window, e: &Expect) -> Seen {
        let mine = self.windows_seen(acted);
        let now = mine
            .iter()
            .find(|w| w.hwnd == acted.hwnd && w.pid == acted.pid)
            .cloned();
        let element = match &e.element {
            None => None,
            Some(el) => {
                let place = match &el.window {
                    Some(q) => pick_window(&mine, q).cloned().ok_or_else(|| q.clone()),
                    None => now.clone().ok_or_else(|| acted.title.clone()),
                };
                Some(match place {
                    Err(q) => Found::NoWindow(q),
                    Ok(w) => self.element_in(&w, &el.name, el.value.is_some()),
                })
            }
        };
        Seen {
            titles: mine.into_iter().map(|w| w.title).collect(),
            acted: now.map(|w| w.title),
            element,
            ..Seen::default()
        }
    }

    /// The windows a script may look at after acting on `acted`: those of
    /// its program and of the programs the app let this session into,
    /// without the ones the companion never reads for the Hireling.
    fn windows_seen(&self, acted: &Window) -> Vec<Window> {
        let hireling = super::ride::is_hireling();
        list_windows()
            .into_iter()
            .filter(|w| w.pid == acted.pid || self.granted.contains_key(&w.pid))
            .filter(|w| !hireling || !horadric_ui::companion::front::never_read(w.hwnd))
            .collect()
    }

    fn titles_seen(&self, acted: &Window) -> Vec<String> {
        self.windows_seen(acted)
            .into_iter()
            .map(|w| w.title)
            .collect()
    }

    /// The element of `w` named like `wanted`, found as an action finds
    /// it, with its value when `value` asks for it.
    fn element_in(&mut self, w: &Window, wanted: &str, value: bool) -> Found {
        let Ok(all) = self.all(w) else {
            return Found::Missing {
                window: w.title.clone(),
                near: Vec::new(),
            };
        };
        let names: Vec<String> = all.iter().map(|a| a.name.clone()).collect();
        let ids: Vec<String> = all.iter().map(|a| a.automation_id.clone()).collect();
        let Some(i) = pick_name(&names, &ids, &vec![true; all.len()], wanted) else {
            let near = horadric_core::tree_diff::closest(&names, wanted, 5);
            return Found::Missing {
                window: w.title.clone(),
                near: near.into_iter().map(|i| names[i].clone()).collect(),
            };
        };
        let aim = &all[i];
        let name = if aim.name.is_empty() {
            wanted.to_string()
        } else {
            aim.name.clone()
        };
        let value = if value {
            self.value_text(w, Some(aim)).map(|(v, _)| v)
        } else {
            None
        };
        Found::Present {
            window: w.title.clone(),
            name,
            value,
        }
    }
}

/// What was so before an action, to tell what the action did from what
/// held already.
struct Before {
    titles: Vec<String>,
    /// The title of the window acted on.
    title: String,
    element: Option<Found>,
    /// The watcher's newest change before the action.
    mark: u64,
}

/// The text of a single tool's answer.
fn said_of(content: &[Value]) -> String {
    content
        .iter()
        .filter_map(|c| c.get("text").and_then(Value::as_str))
        .collect::<Vec<_>>()
        .join("\n")
}
