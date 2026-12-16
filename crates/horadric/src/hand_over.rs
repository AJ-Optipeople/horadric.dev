//! The Hireling's hand over in `horadric mcp`: the talker, on a fast model,
//! gives a task it should not try alone to the doer, a session on a
//! stronger model (docs/plan/skydive.md, step 6). The app starts the doer,
//! lends it the talker's grants and tells the talker the result when it
//! is done; nothing is decided here.

use serde_json::{json, Value};

use crate::mcp::{text, tool};

/// Set to `1` in a Hireling session's environment, the talker's and the
/// doer's. Only those are offered the hand over.
pub(crate) const HIRELING_ENV: &str = "HORADRIC_HIRELING";

const NAME: &str = "hireling_hand_over";

/// The op the app answers, see `App::hireling_call`.
pub(crate) const OP: &str = "hireling.hand_over";

pub(crate) fn is_tool(name: &str) -> bool {
    name == NAME
}

fn is_hireling() -> bool {
    horadric_core::hireling_stops::is_hireling(std::env::var(HIRELING_ENV).ok().as_deref())
}

pub(crate) fn tools() -> Vec<Value> {
    tools_for(is_hireling())
}

fn tools_for(hireling: bool) -> Vec<Value> {
    if !cfg!(windows) || !hireling {
        return Vec::new();
    }
    vec![tool(
        NAME,
        "Hands a task you should not try alone to the doer, a session on a stronger model that \
         works on it while you stay with the user. Use it for work of many steps, or anything \
         you are unsure how to do. Name the programs it is about: the doer may operate them as \
         you may, without the user being asked again, and you may only look at them until it is \
         done. It answers at once; when the doer is done you are told what it did, and then \
         tell the user in a line. One task at a time.",
        json!({
            "task": { "type": "string",
                "description": "The task in a sentence or two, with what the user said that matters" },
            "programs": { "type": "array", "items": { "type": "string" },
                "description": "The programs it is about, by name (notepad, explorer). Left out: the ones you are operating now" },
        }),
        &["task"],
    )]
}

/// Answers the hand over through `app`, None for any other tool.
pub(crate) fn call(
    name: &str,
    args: &Value,
    app: &mut impl FnMut(Value) -> Result<Value, String>,
) -> Option<Result<Vec<Value>, String>> {
    answer(is_hireling(), name, args, app)
}

fn answer(
    hireling: bool,
    name: &str,
    args: &Value,
    app: &mut impl FnMut(Value) -> Result<Value, String>,
) -> Option<Result<Vec<Value>, String>> {
    if !is_tool(name) {
        return None;
    }
    Some((|| {
        if !cfg!(windows) || !hireling {
            return Err("Only the Hireling hands a task over.".to_string());
        }
        let task = args
            .get("task")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .ok_or("say the task: task")?;
        let programs: Vec<&str> = args
            .get("programs")
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(Value::as_str).collect())
            .unwrap_or_default();
        let said = app(json!({ "op": OP, "task": task, "programs": programs }))?;
        let words = said["text"].as_str().unwrap_or("Handed to the doer.");
        Ok(vec![text(words)])
    })())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_hand_over_says_its_task_and_programs_to_the_app() {
        if !cfg!(windows) {
            return;
        }
        let mut sent = Value::Null;
        let mut app = |body: Value| {
            sent = body;
            Ok(json!({ "text": "The doer has it." }))
        };
        let args = json!({ "task": " rename the files ", "programs": ["explorer"] });
        let a = answer(true, NAME, &args, &mut app).unwrap().unwrap();
        assert_eq!(a[0]["text"], "The doer has it.");
        assert_eq!(sent["op"], OP);
        assert_eq!(sent["task"], "rename the files");
        assert_eq!(sent["programs"], json!(["explorer"]));
        let none = answer(true, NAME, &json!({ "task": " " }), &mut |_| Ok(json!({})));
        assert!(none.unwrap().is_err());
        assert!(answer(true, "other_tool", &args, &mut |_| Ok(json!({}))).is_none());
        // Any other session is neither offered it nor answered.
        assert!(answer(false, NAME, &args, &mut |_| Ok(json!({})))
            .unwrap()
            .is_err());
        assert_eq!(tools_for(true).len(), 1);
        assert!(tools_for(false).is_empty());
    }
}
