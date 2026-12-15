//! Which model each of the Hireling's two sessions runs on, and the
//! arguments that set it (docs/plan/skydive.md, steps 6 and 11). The
//! talker is fast, the doer strong; both are settings, so step 11 can
//! measure one fast model against another without a build.
//!
//! The doer has the talker's tools, its fence and no Bypass: its arguments
//! are the talker's ([`crate::hireling_talk::args`]) with only the model
//! changed and the hand over taken away, since one doer at a time means
//! the doer has nobody to hand to.

use crate::hireling_talk;

/// The talker's model when the setting is not set.
pub const TALKER_MODEL: &str = "claude-haiku-5-5";

/// The doer's model when the setting is not set.
pub const DOER_MODEL: &str = "claude-opus-5-5";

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

/// The talker's arguments: its fence, on `model`, allowed to hand over.
pub fn talker_args(model: &str) -> Vec<String> {
    let args = with_model(hireling_talk::args(), model);
    with_listed(
        args,
        "--allowedTools",
        &hireling_talk::mcp_tool(HAND_OVER_TOOL),
    )
}

/// The doer's arguments: the talker's fence on `model`, with the hand over
/// denied.
pub fn doer_args(model: &str) -> Vec<String> {
    let args = with_model(hireling_talk::args(), model);
    with_listed(
        args,
        "--disallowedTools",
        &hireling_talk::mcp_tool(HAND_OVER_TOOL),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn models(args: &[String]) -> Vec<&String> {
        args.iter().filter(|a| a.starts_with("--model")).collect()
    }

    #[test]
    fn a_setting_names_the_model_or_the_default_stands() {
        assert_eq!(model_or(None, TALKER_MODEL), "claude-haiku-5-5");
        assert_eq!(model_or(Some("  "), DOER_MODEL), "claude-opus-5-5");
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
        let t = talker_args("claude-haiku-5-5");
        assert_eq!(models(&t), vec!["--model=claude-haiku-5-5"]);
        let d = doer_args("claude-opus-5-5");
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
        let t = talker_args(TALKER_MODEL);
        assert!(list(&t, "--allowedTools").contains(&tool));
        assert!(!list(&t, "--disallowedTools").contains(&tool));
        let d = doer_args(DOER_MODEL);
        assert!(list(&d, "--disallowedTools").contains(&tool));
        assert!(!list(&d, "--allowedTools").contains(&tool));
    }

    #[test]
    fn the_doer_has_the_talkers_fence_and_no_bypass() {
        let d = doer_args(DOER_MODEL);
        for flag in [
            "--tools=",
            "--strict-mcp-config",
            "--permission-mode=dontAsk",
        ] {
            assert!(d.iter().any(|a| a == flag), "{flag}");
        }
        assert!(!d
            .iter()
            .any(|a| a.contains("bypass") || a.contains("skip-permissions")));
        let allowed = d.iter().find(|a| a.starts_with("--allowedTools=")).unwrap();
        assert!(!allowed.contains("Bash") && !allowed.contains("browser_"));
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
