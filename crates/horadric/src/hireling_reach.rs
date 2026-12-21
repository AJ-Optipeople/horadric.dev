//! The Hireling's reach into Horadric's projects in `horadric mcp`
//! (docs/plan/skydive.md, decided 2026-12-15): it lists the projects and
//! their sessions, shows one on the stage, starts a session in a project,
//! tells a session something, adds a quest to a project's log or removes
//! one, learns or forgets a word dictation mishears, and clears the
//! Hireling's own session, starts it fresh for a new topic or takes it back
//! to the thread before, once its turn ends. Each is
//! a call to the app, which decides; nothing is done here. Listed only to
//! a Hireling session, as the hand over is.
//!
//! The lore tools are answered in this process, so the app's rules for
//! the Hireling would never see them: [`lore_args`] asks the app first.

use serde_json::{json, Map, Value};

use crate::mcp::{text, tool};

fn is_hireling() -> bool {
    horadric_core::hireling_stops::is_hireling(
        std::env::var(crate::hand_over::HIRELING_ENV)
            .ok()
            .as_deref(),
    )
}

/// The app's op for tool `name`, None for a tool not of these.
fn op_of(name: &str) -> Option<&'static str> {
    Some(match name {
        "hireling_projects" => "hireling.projects",
        "hireling_sessions" => "hireling.sessions",
        "hireling_show" => "hireling.show",
        "hireling_start" => "hireling.start",
        "hireling_send" => "hireling.send",
        "hireling_quest_add" => "hireling.quest_add",
        "hireling_quest_remove" => "hireling.quest_remove",
        "hireling_word_learn" => "hireling.word_learn",
        "hireling_word_forget" => "hireling.word_forget",
        "hireling_say_learn" => "hireling.say_learn",
        "hireling_say_forget" => "hireling.say_forget",
        "hireling_clear" => "hireling.clear",
        "hireling_fresh" => "hireling.fresh",
        "hireling_back" => "hireling.back",
        _ => return None,
    })
}

pub(crate) fn tools() -> Vec<Value> {
    tools_for(is_hireling())
}

fn tools_for(hireling: bool) -> Vec<Value> {
    if !cfg!(windows) || !hireling {
        return Vec::new();
    }
    let s = |d: &str| json!({ "type": "string", "description": d });
    vec![
        tool(
            "hireling_projects",
            "The projects Horadric knows: name, folder, how many sessions run there, and a line \
             of what each is. Reads only.",
            json!({}),
            &[],
        ),
        tool(
            "hireling_sessions",
            "The sessions Horadric runs, or one project's: each one's name, id, project, whether \
             it works, waits or is done, and the start of the last thing it said. Name one \
             session to read all of its last reply. Reads only.",
            json!({
                "project": s("A project's name or folder; left out, every project"),
                "session": s("A session's name or id, for all of its last reply"),
            }),
            &[],
        ),
        tool(
            "hireling_show",
            "Shows a project, or one session of it, on Horadric's stage, the window where the \
             human works with sessions.",
            json!({
                "project": s("The project's name or folder"),
                "session": s("A session's name or id, to bring that one forward"),
            }),
            &[],
        ),
        tool(
            "hireling_start",
            "Starts a new session in a project, with the task as its first prompt: how work \
             inside a project's code gets done. Its tile shows in that project. Answers with \
             the session's name and id.",
            json!({
                "project": s("The project's name or folder"),
                "prompt": s("The task with what matters, in the human's voice and the first person, \
                 as they would type it: it arrives as their own prompt"),
                "name": s("A short name for the session's tile"),
            }),
            &["project", "prompt"],
        ),
        tool(
            "hireling_send",
            "Sends a message to a session, as if the human typed it there and pressed Enter: it \
             arrives as their own prompt. Turn the human's loose spoken thoughts into a clear, \
             well written message, keep their meaning and every request, invent no decision or \
             answer they did not give, and send it without asking them to repeat or confirm \
             the wording.",
            json!({
                "session": s("The session's name or id, from hireling_sessions"),
                "text": s("What to tell it, in the human's voice and the first person, as they would \
                 type it; never that it comes from you"),
                "project": s("The project, when the name alone could mean two sessions"),
            }),
            &["session", "text"],
        ),
        tool(
            "hireling_quest_add",
            "Adds a quest to a project's quest log, for a session to take up.",
            json!({
                "project": s("The project's name or folder"),
                "title": s("The quest in a line"),
                "notes": s("What the session working on it should know"),
            }),
            &["project", "title"],
        ),
        tool(
            "hireling_quest_remove",
            "Removes a quest from a project's quest log, notes and all. Refused for a quest a              session is on or waits on review for, and for one another quest waits for with              an After: line.",
            json!({
                "project": s("The project's name or folder"),
                "title": s("The quest's title, or its first words when those name only it"),
            }),
            &["project", "title"],
        ),
        tool(
            "hireling_word_learn",
            "Teaches the human's dictation a word it gets wrong, so it is written right from \
             the next dictation on: when the human says you misheard or misspelled a word, or \
             spells one for you.",
            json!({
                "heard": s("What dictation wrote instead, such as Horetric; left out, only \
                 the spelling of meant is kept whatever case it hears"),
                "meant": s("The word as it should be written, such as Horadric"),
            }),
            &["meant"],
        ),
        tool(
            "hireling_word_forget",
            "Takes a word hireling_word_learn taught back out of the human's dictation words.",
            json!({ "heard": s("The word as learned: what dictation wrote, or the spelling kept") }),
            &["heard"],
        ),
        tool(
            "hireling_say_learn",
            "Teaches your own voice how to say a word, so it is said so from the next sentence \
             on: when the human corrects how you pronounce a word. Give a respelling that \
             sounds right read aloud, such as Hor add rick.",
            json!({
                "written": s("The word as it is written, such as Horadric"),
                "said": s("How to say it, respelled the way it sounds, such as Hor add rick"),
            }),
            &["written", "said"],
        ),
        tool(
            "hireling_say_forget",
            "Takes a pronunciation hireling_say_learn taught back out of your voice.",
            json!({ "written": s("The word as written, as it was taught") }),
            &["written"],
        ),
        tool(
            "hireling_clear",
            "Starts you over with a fresh context, as /clear would: once this turn ends, your \
             next sentence goes to a fresh session with nothing of this conversation in front \
             of it. Nothing is deleted from your memory: lore_recall still finds what was \
             said. Only when the human asks for it.",
            json!({}),
            &[],
        ),
        tool(
            "hireling_fresh",
            "Marks a change of topic: what the human asks now has nothing to do with this \
             session so far. Do or answer what they asked in this same turn; once it ends, \
             their next sentence goes to a fresh session that starts with your handoff and \
             your last answers. Never on a session's first command or for a follow up.",
            json!({
                "handoff": s("One line: what the thread so far was about and anything still open in it"),
            }),
            &["handoff"],
        ),
        tool(
            "hireling_back",
            "Goes back to the thread before this one: once this turn ends, the human's next \
             sentence goes to the session that held it, with all it knew. One step back only. \
             Only when the human asks to go back.",
            json!({}),
            &[],
        ),
    ]
}

/// Answers one of these tools through `app`, None for any other tool.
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
    let op = op_of(name)?;
    Some((|| {
        if !cfg!(windows) || !hireling {
            return Err("Only the Hireling has this tool.".to_string());
        }
        // Only the words it named, as plain strings, reach the app.
        let mut body = Map::new();
        body.insert("op".into(), json!(op));
        for key in [
            "project", "session", "prompt", "name", "text", "title", "notes", "heard", "meant",
            "written", "said", "handoff",
        ] {
            if let Some(v) = args.get(key).and_then(Value::as_str) {
                body.insert(key.into(), json!(v));
            }
        }
        let said = app(Value::Object(body))?;
        Ok(vec![text(said["text"].as_str().unwrap_or("Done."))])
    })())
}

/// The arguments lore tool `name` is answered with for a Hireling
/// session, None for any other session or tool, whose `args` stand. The
/// Hireling runs in no project and names one, and what it names came from
/// a model that reads the screen: the app says which folder that is, of
/// the projects it knows only, and a note is left only when the app's
/// rules for what the Hireling changes let this turn leave one (the
/// talker, a turn the human began, their own words, not stopped). The
/// answer's `project` is the app's folder or absent, never the model's.
pub(crate) fn lore_args(
    name: &str,
    args: &Value,
    app: &mut impl FnMut(Value) -> Result<Value, String>,
) -> Option<Result<Value, String>> {
    vouched(is_hireling(), name, args, app)
}

fn vouched(
    hireling: bool,
    name: &str,
    args: &Value,
    app: &mut impl FnMut(Value) -> Result<Value, String>,
) -> Option<Result<Value, String>> {
    use horadric_core::hireling_talk::{LORE_NOTE, LORE_TOOLS};
    if !hireling || !LORE_TOOLS.contains(&name) {
        return None;
    }
    let mut out = args.as_object().cloned().unwrap_or_default();
    let named = (out.remove("project"))
        .and_then(|p| p.as_str().map(|p| p.trim().to_string()))
        .unwrap_or_default();
    let note = name == LORE_NOTE;
    // Reading its own memory names no folder and changes nothing: the
    // app, and the wait for it, are not needed.
    if !note && named.is_empty() {
        return Some(Ok(Value::Object(out)));
    }
    let op = match note {
        true => "hireling.lore_note",
        false => "hireling.lore_read",
    };
    Some((|| {
        let said = app(json!({ "op": op, "project": named }))?;
        let folder = said["text"]
            .as_str()
            .ok_or("Horadric did not say which project that is, so nothing was done.")?;
        if !folder.is_empty() {
            out.insert("project".into(), json!(folder));
        }
        Ok(Value::Object(out))
    })())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_lore_tool_of_the_hirelings_goes_by_the_apps_word() {
        let mut asked = Vec::new();
        let mut app = |body: Value| {
            asked.push(body.clone());
            match body["project"].as_str() {
                Some("website") => Ok(json!({ "text": "C:/work/website" })),
                Some("") => Ok(json!({ "text": "" })),
                _ => Err("no project Horadric knows is called that".to_string()),
            }
        };
        // A name becomes the folder the app knows it by.
        let a = json!({ "query": "footer", "project": " website " });
        let v = vouched(true, "lore_recall", &a, &mut app).unwrap().unwrap();
        assert_eq!(
            v,
            json!({ "query": "footer", "project": "C:/work/website" })
        );
        // A folder the app does not know is refused, whatever is there.
        let a = json!({ "text": "x", "project": "C:/Users/Ann/.ssh" });
        assert!(vouched(true, "lore_note", &a, &mut app).unwrap().is_err());
        assert!(vouched(true, "lore_find", &a, &mut app).unwrap().is_err());
        // A note to its own memory still asks: the app's rules decide.
        let a = json!({ "text": "likes short answers" });
        let v = vouched(true, "lore_note", &a, &mut app).unwrap().unwrap();
        assert_eq!(v, a);
        drop(app);
        let ops: Vec<&str> = asked.iter().filter_map(|b| b["op"].as_str()).collect();
        assert_eq!(
            ops,
            [
                "hireling.lore_read",
                "hireling.lore_note",
                "hireling.lore_read",
                "hireling.lore_note"
            ]
        );
        // The app's no is the answer, and no note is left.
        let mut no = |_: Value| Err("The human stopped the Hireling".to_string());
        let said = vouched(true, "lore_note", &a, &mut no).unwrap();
        assert_eq!(said, Err("The human stopped the Hireling".to_string()));
        // Reading its own memory asks nobody.
        let mut never = |_: Value| -> Result<Value, String> { panic!("asked") };
        let a = json!({ "query": "yesterday" });
        let v = vouched(true, "lore_recall", &a, &mut never)
            .unwrap()
            .unwrap();
        assert_eq!(v, a);
        // Any other session, and any other tool, is left as it is.
        assert!(vouched(false, "lore_note", &a, &mut never).is_none());
        assert!(vouched(true, "hireling_send", &a, &mut never).is_none());
    }

    #[test]
    fn each_tool_asks_the_app_with_its_words_and_only_the_hireling_has_them() {
        if !cfg!(windows) {
            return;
        }
        let mut sent = Value::Null;
        let mut app = |body: Value| {
            sent = body;
            Ok(json!({ "text": "Started fix-1." }))
        };
        let args = json!({ "project": "website", "prompt": "fix the footer", "extra": 3 });
        let a = answer(true, "hireling_start", &args, &mut app)
            .unwrap()
            .unwrap();
        assert_eq!(a[0]["text"], "Started fix-1.");
        assert_eq!(
            sent,
            json!({ "op": "hireling.start", "project": "website", "prompt": "fix the footer" })
        );
        assert!(answer(true, "takeover_click", &args, &mut |_| Ok(json!({}))).is_none());
        assert!(
            answer(false, "hireling_send", &args, &mut |_| Ok(json!({})))
                .unwrap()
                .is_err()
        );
        let names: Vec<String> = (tools_for(true).iter())
            .map(|t| t["name"].as_str().unwrap_or_default().to_string())
            .collect();
        let expected: Vec<String> = (horadric_core::hireling_reach::TOOLS.iter())
            .map(|t| t.to_string())
            .collect();
        assert_eq!(names, expected);
        assert!(names.iter().all(|n| op_of(n).is_some()));
        assert!(tools_for(false).is_empty());
    }
}
