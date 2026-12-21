//! Which model each of the Hireling's two sessions runs on, and the
//! arguments that set it (docs/plan/skydive.md, steps 6 and 11). The
//! talker is fast, the doer strong; both are settings, so step 11 can
//! measure one fast model against another without a build.
//!
//! The doer has the talker's tools, its fence and no Bypass: its arguments
//! are the talker's ([`crate::hireling_talk::args`]) with only the model
//! changed and the hand over taken away, since one doer at a time means
//! the doer has nobody to hand to.
//!
//! Both start without what the human's own setup adds to every session:
//! no plugins, no CLAUDE.md, no auto memory ([`quiet_settings`]). Seen
//! 2026-12-15, those were about 45 percent of a 15.4k token prefix, cost
//! a plugin's 1.4 to 3.2 s profiler at every doer start, and misled the
//! model. The user settings themselves stay read: Horadric's hooks, which
//! drive the tiles' state, live there.

use serde_json::{json, Map, Value};

use crate::hireling_talk;

/// The talker's model when the setting is not set. An alias, so the CLI
/// runs the newest Haiku it knows and a new release needs no build.
pub const TALKER_MODEL: &str = "haiku";

/// The doer's model when the setting is not set, the newest Opus.
pub const DOER_MODEL: &str = "opus";

/// The hand over tool, as `horadric mcp` lists it.
pub const HAND_OVER_TOOL: &str = "hireling_hand_over";

/// The model a setting names, or `default` when it names none. A model
/// name is one word: anything else would be read as more flags.
pub fn model_or(saved: Option<&str>, default: &str) -> String {
    match saved.map(str::trim) {
        Some(m) if !m.is_empty() && is_model_word(m) => m.to_string(),
        _ => default.to_string(),
    }
}

/// Whether `m` can stand as a model's name: letters, digits and the few
/// marks model names use, so a setting never smuggles in a flag.
pub fn is_model_word(m: &str) -> bool {
    !m.starts_with('-')
        && m.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | '_' | '[' | ']'))
}

/// The models a Settings list offers, by id and label, with `saved` kept
/// as an entry of its own when it is none of them, and the place of
/// `saved` in the result. An older pick, such as a model the CLI no longer
/// lists, is shown and stays picked, so confirming the list never swaps it
/// for the default behind the human's back.
pub fn choices_keeping(
    mut choices: Vec<(String, String)>,
    saved: Option<&str>,
    label: impl Fn(&str) -> String,
) -> (Vec<(String, String)>, Option<usize>) {
    let Some(saved) = saved.map(str::trim).filter(|m| !m.is_empty()) else {
        return (choices, None);
    };
    if let Some(at) = choices.iter().position(|(id, _)| id == saved) {
        return (choices, Some(at));
    }
    choices.push((saved.to_string(), label(saved)));
    let at = choices.len() - 1;
    (choices, Some(at))
}

/// `args` with its `--model` set to `model`, in the `--model=` form, and
/// any other model flag taken out.
fn with_model(args: Vec<String>, model: &str) -> Vec<String> {
    let mut out = Vec::with_capacity(args.len() + 1);
    let mut it = args.into_iter();
    while let Some(a) = it.next() {
        if a == "--model" {
            it.next();
            continue;
        }
        if a.starts_with("--model=") {
            continue;
        }
        out.push(a);
    }
    out.insert(0, format!("--model={model}"));
    out
}

/// `args` with `tool` added to the list flag `flag` (`--allowedTools` or
/// `--disallowedTools`), the flag added when it is not there.
fn with_listed(mut args: Vec<String>, flag: &str, tool: &str) -> Vec<String> {
    let lead = format!("{flag}=");
    match args.iter_mut().find(|a| a.starts_with(&lead)) {
        Some(a) if a.len() == lead.len() => a.push_str(tool),
        Some(a) => {
            a.push(',');
            a.push_str(tool);
        }
        None => args.push(format!("{lead}{tool}")),
    }
    args
}

/// The talker's effort. A talker turn is a click or a sentence, and its
/// thinking took up to 2.4 s of one (seen 2026-12-15). The fast models
/// always think, so this is as little as it goes.
pub const TALKER_EFFORT: &str = "low";

/// The CLAUDE.md files a Hireling session leaves out: the human's own,
/// written for coding sessions, and any a folder above the Hireling's
/// holds. The CLI matches them against each file's whole path, slashes
/// forward, so `**/` reaches the user's folder too.
const NO_INSTRUCTIONS: &[&str] = &["**/CLAUDE.md", "**/CLAUDE.local.md", "**/.claude/rules/**"];

/// The talker's arguments: its fence, on `model` at low effort, allowed to
/// hand over, with every one of `plugins` off.
pub fn talker_args(model: &str, plugins: &[String]) -> Vec<String> {
    let mut args = with_model(hireling_talk::args(), model);
    args.push(format!("--effort={TALKER_EFFORT}"));
    let args = with_listed(
        args,
        "--allowedTools",
        &hireling_talk::mcp_tool(HAND_OVER_TOOL),
    );
    quiet_settings(args, plugins)
}

/// The doer's arguments: the talker's fence on `model`, with the hand over
/// and the writing of notes denied and every one of `plugins` off. It
/// recalls and reads the lore as the talker does, but it never hears the
/// human and reads screens all through its task, so what it leaves for
/// other sessions goes through its report. A denied tool wins over the
/// allowed list it shares with the talker. Its effort stays the human's
/// default: it is there for the hard tasks.
pub fn doer_args(model: &str, plugins: &[String]) -> Vec<String> {
    let system = crate::hireling_grants::DOER_SYSTEM;
    let args = with_model(hireling_talk::args_for(system), model);
    let args = with_listed(
        args,
        "--disallowedTools",
        &hireling_talk::mcp_tool(HAND_OVER_TOOL),
    );
    let args = with_listed(
        args,
        "--disallowedTools",
        &hireling_talk::mcp_tool(hireling_talk::LORE_NOTE),
    );
    quiet_settings(args, plugins)
}

/// `args` with their `--settings=` JSON (added when missing) also turning
/// off each of `plugins` (as `enabledPlugins` names them), the account's
/// synced plugins, the CLAUDE.md files and auto memory. The plugins go in
/// sorted, so the same setup always starts the same session.
pub fn quiet_settings(mut args: Vec<String>, plugins: &[String]) -> Vec<String> {
    const LEAD: &str = "--settings=";
    let at = args.iter().position(|a| a.starts_with(LEAD));
    let mut settings = (at.map(|i| &args[i][LEAD.len()..]))
        .and_then(|s| serde_json::from_str::<Map<String, Value>>(s).ok())
        .unwrap_or_default();
    let mut names: Vec<&String> = plugins.iter().collect();
    names.sort();
    names.dedup();
    let off: Map<String, Value> = (names.into_iter())
        .map(|p| (p.clone(), Value::Bool(false)))
        .collect();
    settings.insert("enabledPlugins".into(), Value::Object(off));
    settings.insert("syncClaudeAiPlugins".into(), json!(false));
    settings.insert("claudeMdExcludes".into(), json!(NO_INSTRUCTIONS));
    settings.insert("autoMemoryEnabled".into(), json!(false));
    let flag = format!("{LEAD}{}", Value::Object(settings));
    match at {
        Some(i) => args[i] = flag,
        None => args.push(flag),
    }
    args
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_saved_model_off_the_list_is_kept() {
        let choices = || {
            vec![
                ("claude-haiku-5-5".to_string(), "Haiku 5.5".to_string()),
                ("claude-opus-5-6".to_string(), "Opus 5.6".to_string()),
            ]
        };
        let label = |m: &str| format!("<{m}>");
        let (list, at) = choices_keeping(choices(), None, label);
        assert_eq!((list.len(), at), (2, None));
        let (list, at) = choices_keeping(choices(), Some("claude-opus-5-6"), label);
        assert_eq!((list.len(), at), (2, Some(1)));
        let (list, at) = choices_keeping(choices(), Some("claude-opus-5-5"), label);
        assert_eq!(at, Some(2));
        assert_eq!(list[2], ("claude-opus-5-5".into(), "<claude-opus-5-5>".into()));
    }

    fn models(args: &[String]) -> Vec<&String> {
        args.iter().filter(|a| a.starts_with("--model")).collect()
    }

    #[test]
    fn a_setting_names_the_model_or_the_default_stands() {
        assert_eq!(model_or(None, TALKER_MODEL), "haiku");
        assert_eq!(model_or(Some("  "), DOER_MODEL), "opus");
        assert_eq!(
            model_or(Some(" claude-sonnet-5-5 "), TALKER_MODEL),
            "claude-sonnet-5-5"
        );
        assert_eq!(model_or(Some("opus[1m]"), TALKER_MODEL), "opus[1m]");
        // Never a flag or two words.
        assert_eq!(
            model_or(Some("--dangerously-skip-permissions"), DOER_MODEL),
            DOER_MODEL
        );
        assert_eq!(model_or(Some("opus --x"), DOER_MODEL), DOER_MODEL);
    }

    #[test]
    fn each_runs_on_its_own_model_once() {
        let t = talker_args("claude-haiku-5-5", &[]);
        assert_eq!(models(&t), vec!["--model=claude-haiku-5-5"]);
        let d = doer_args("claude-opus-5-5", &[]);
        assert_eq!(models(&d), vec!["--model=claude-opus-5-5"]);
        assert_eq!(
            with_model(vec!["--model".into(), "x".into(), "--y".into()], "m"),
            vec!["--model=m".to_string(), "--y".to_string()]
        );
    }

    #[test]
    fn the_talker_may_hand_over_and_the_doer_may_not() {
        let tool = hireling_talk::mcp_tool(HAND_OVER_TOOL);
        let list = |args: &[String], flag: &str| {
            args.iter()
                .find(|a| a.starts_with(&format!("{flag}=")))
                .cloned()
                .unwrap_or_default()
        };
        let t = talker_args(TALKER_MODEL, &[]);
        assert!(list(&t, "--allowedTools").contains(&tool));
        assert!(!list(&t, "--disallowedTools").contains(&tool));
        let d = doer_args(DOER_MODEL, &[]);
        assert!(list(&d, "--disallowedTools").contains(&tool));
        assert!(!list(&d, "--allowedTools").contains(&tool));
    }

    #[test]
    fn the_doer_reads_the_lore_and_only_the_talker_notes() {
        let list = |args: &[String], flag: &str| -> Vec<String> {
            let lead = format!("{flag}=");
            (args.iter().find(|a| a.starts_with(&lead)))
                .map(|a| a[lead.len()..].split(',').map(str::to_string).collect())
                .unwrap_or_default()
        };
        let note = hireling_talk::mcp_tool(hireling_talk::LORE_NOTE);
        let d = doer_args(DOER_MODEL, &[]);
        assert!(list(&d, "--disallowedTools").contains(&note));
        for t in hireling_talk::LORE_TOOLS {
            let reads = *t != hireling_talk::LORE_NOTE;
            let tool = hireling_talk::mcp_tool(t);
            assert_eq!(!list(&d, "--disallowedTools").contains(&tool), reads, "{t}");
            assert!(!reads || list(&d, "--allowedTools").contains(&tool), "{t}");
        }
        let t = talker_args(TALKER_MODEL, &[]);
        assert!(list(&t, "--allowedTools").contains(&note));
        assert!(!list(&t, "--disallowedTools").contains(&note));
    }

    #[test]
    fn the_doer_has_the_talkers_fence_and_no_bypass() {
        let d = doer_args(DOER_MODEL, &[]);
        for flag in [
            "--tools=WebSearch,WebFetch,Read,Glob,Grep",
            "--strict-mcp-config",
            "--permission-mode=dontAsk",
        ] {
            assert!(d.iter().any(|a| a == flag), "{flag}");
        }
        assert!(!d
            .iter()
            .any(|a| a.contains("bypass") || a.contains("skip-permissions")));
        let allowed = d.iter().find(|a| a.starts_with("--allowedTools=")).unwrap();
        assert!(!allowed.contains("Bash") && !allowed.contains("browser_fill_login"));
        assert!(allowed.contains("Read(~/Documents/**)"));
    }

    #[test]
    fn the_doer_has_its_own_prompt_not_the_voices() {
        let system = |args: &[String]| {
            args.iter()
                .find_map(|a| a.strip_prefix("--system-prompt="))
                .unwrap()
                .to_string()
        };
        let d = system(&doer_args(DOER_MODEL, &[]));
        assert_eq!(d, crate::hireling_grants::DOER_SYSTEM);
        assert!(!d.contains("one short plain sentence"));
        assert!(system(&talker_args(TALKER_MODEL, &[])).contains("one short plain sentence"));
    }

    #[test]
    fn only_the_talker_thinks_little() {
        let effort = |a: &[String]| a.iter().filter(|x| x.starts_with("--effort")).count();
        let t = talker_args(TALKER_MODEL, &[]);
        assert!(t.contains(&"--effort=low".to_string()));
        assert_eq!(effort(&t), 1);
        assert_eq!(effort(&doer_args(DOER_MODEL, &[])), 0);
    }

    fn settings_of(args: &[String]) -> Value {
        let all: Vec<&String> = args
            .iter()
            .filter(|a| a.starts_with("--settings"))
            .collect();
        assert_eq!(
            all.len(),
            1,
            "one --settings, or the CLI keeps only the last"
        );
        serde_json::from_str(all[0].strip_prefix("--settings=").unwrap()).unwrap()
    }

    #[test]
    fn every_plugin_is_off_and_no_claude_md_is_read() {
        let plugins = ["vercel@market".to_string(), "github@market".to_string()];
        for args in [
            talker_args(TALKER_MODEL, &plugins),
            doer_args(DOER_MODEL, &plugins),
        ] {
            let s = settings_of(&args);
            assert_eq!(s["enabledPlugins"]["vercel@market"], false);
            assert_eq!(s["enabledPlugins"]["github@market"], false);
            assert_eq!(s["syncClaudeAiPlugins"], false);
            assert_eq!(s["autoMemoryEnabled"], false);
            assert!(s["claudeMdExcludes"][0]
                .as_str()
                .unwrap()
                .ends_with("CLAUDE.md"));
            // What the talker's own settings said still holds.
            assert_eq!(s["disableClaudeAiConnectors"], true);
        }
    }

    #[test]
    fn the_same_setup_starts_the_same_session() {
        let a = ["b@m".to_string(), "a@m".to_string(), "a@m".to_string()];
        let b = ["a@m".to_string(), "b@m".to_string()];
        assert_eq!(doer_args(DOER_MODEL, &a), doer_args(DOER_MODEL, &b));
        assert_eq!(quiet_settings(vec![], &[]).len(), 1);
    }

    #[test]
    fn a_tool_is_added_to_an_empty_or_missing_list() {
        assert_eq!(
            with_listed(vec!["--allowedTools=".into()], "--allowedTools", "t"),
            vec!["--allowedTools=t".to_string()]
        );
        assert_eq!(
            with_listed(vec![], "--allowedTools", "t"),
            vec!["--allowedTools=t".to_string()]
        );
    }
}
