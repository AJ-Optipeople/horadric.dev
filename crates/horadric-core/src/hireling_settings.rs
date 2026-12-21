//! Finding a setting and a value for it by what the human said, for the
//! Hireling's `hireling_set`. The rows and the lists are the Settings
//! window's own, given here as words; `horadric-ui` does the changing.

use crate::hireling_act::{holds_words, plain};
use crate::usage::newest_per_family;

/// A row of the Settings window, as it is looked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Row<'a> {
    pub section: &'a str,
    pub label: &'a str,
    /// Other words it is known by and the window does not show, such as
    /// "default" for what new sessions start with.
    pub also: &'a str,
}

/// Words that say nothing about which row or value is meant.
const FILLER: [&str; 14] = [
    "the", "a", "an", "my", "to", "for", "in", "of", "setting", "settings", "den", "det", "til",
    "indstilling",
];
/// Words that ask for the newest of a family of models.
const NEWEST: [&str; 5] = ["newest", "latest", "nyeste", "seneste", "new"];

/// `w` without the words of `drop`, or as it was when none would be left.
fn without(w: &str, drop: &[&str]) -> String {
    let kept: Vec<&str> = w.split(' ').filter(|x| !drop.contains(x)).collect();
    match kept.is_empty() {
        true => w.to_string(),
        false => kept.join(" "),
    }
}

/// The row `wanted` names: "theme", "Sessions > Model", "default model".
/// Err names the rows it could be, or that there is none.
pub fn pick_row(rows: &[Row], wanted: &str) -> Result<usize, String> {
    let said = plain(wanted);
    let w = without(&said, &FILLER);
    if w.is_empty() {
        return Err("Name a setting.".into());
    }
    let ways: [&dyn Fn(&Row) -> bool; 5] = [
        &|r| plain(&format!("{} {}", r.section, r.label)) == said,
        &|r| plain(r.label) == said || without(&plain(r.label), &FILLER) == w,
        // The row's whole name, and the rest says where it stands.
        &|r| {
            let label = without(&plain(r.label), &FILLER);
            let place = plain(&format!("{} {}", r.section, r.also));
            holds_words(&w, &label)
                && w.split(' ')
                    .filter(|x| !holds_words(&label, x))
                    .all(|x| holds_words(&place, x))
        },
        &|r| holds_words(&plain(r.label), &w),
        &|r| holds_words(&plain(&format!("{} {} {}", r.section, r.label, r.also)), &w),
    ];
    for way in ways {
        let hits: Vec<usize> = (0..rows.len())
            .filter(|&i| !rows[i].label.is_empty() && way(&rows[i]))
            .collect();
        match hits.as_slice() {
            [] => {}
            [one] => return Ok(*one),
            several => {
                let names: Vec<String> = several
                    .iter()
                    .map(|&i| format!("{} > {}", rows[i].section, rows[i].label))
                    .collect();
                return Err(format!("\"{wanted}\" could be: {}.", names.join(", ")));
            }
        }
    }
    Err(format!(
        "There is no setting \"{wanted}\". hireling_settings lists them."
    ))
}

/// Whether `said` means on or off, in English or Danish.
pub fn on_off(said: &str) -> Option<bool> {
    match plain(said).as_str() {
        "on" | "yes" | "true" | "enable" | "enabled" | "turn on" | "switch on" | "til"
        | "tændt" | "tænd" | "ja" | "slå til" | "aktiver" => Some(true),
        "off" | "no" | "false" | "disable" | "disabled" | "turn off" | "switch off" | "fra"
        | "slukket" | "sluk" | "nej" | "slå fra" | "deaktiver" => Some(false),
        _ => None,
    }
}

/// The place in `choices` (id and label, the label twice where a list has
/// no ids) of the value `said` names. "Newest Opus", and Opus alone, is
/// the newest of that family. Err answers with the choices.
pub fn pick_value<S: AsRef<str>>(choices: &[(S, S)], said: &str) -> Result<usize, String> {
    let w = plain(said);
    let at = |hit: &dyn Fn(&str, &str) -> bool| -> Vec<usize> {
        (0..choices.len())
            .filter(|&i| hit(&plain(choices[i].0.as_ref()), &plain(choices[i].1.as_ref())))
            .collect()
    };
    if let Some(&i) = at(&|id, label| !w.is_empty() && (id == w || label == w)).first() {
        return Ok(i);
    }
    let bare = without(&without(&w, &FILLER), &["model", "modellen"]);
    let named = without(&bare, &NEWEST);
    if let Some(i) = newest(choices, &named) {
        return Ok(i);
    }
    if let Some(on) = on_off(said) {
        let word = if on { "on" } else { "off" };
        if let Some(&i) = at(&|_, label| label == word).first() {
            return Ok(i);
        }
    }
    if !named.is_empty() {
        let ways: [&dyn Fn(&str, &str) -> bool; 3] = [
            &|id, label| id == named || label == named,
            &|_, label| label.starts_with(&format!("{named} ")),
            &|_, label| holds_words(label, &named),
        ];
        for way in ways {
            match at(way).as_slice() {
                [] => {}
                [one] => return Ok(*one),
                _ => break,
            }
        }
    }
    let all: Vec<&str> = choices.iter().map(|(_, label)| label.as_ref()).collect();
    Err(format!(
        "\"{said}\" is not one of the choices. They are: {}.",
        all.join(", ")
    ))
}

/// The newest model in `choices` of the family `family`.
fn newest<S: AsRef<str>>(choices: &[(S, S)], family: &str) -> Option<usize> {
    let of_family = |models: &[(String, String)]| -> Option<usize> {
        let (_, at) = newest_per_family(models)
            .into_iter()
            .find(|(id, _)| id.strip_prefix("claude-").and_then(|r| r.split('-').next()) == Some(family))?;
        at.parse().ok()
    };
    // The place stands in for the name, since it is what is asked for.
    let by_id: Vec<(String, String)> = choices
        .iter()
        .enumerate()
        .map(|(i, (id, _))| (id.as_ref().to_string(), i.to_string()))
        .collect();
    // A list of labels alone, or a family there only with a long context.
    let by_label: Vec<(String, String)> = choices
        .iter()
        .enumerate()
        .map(|(i, (_, l))| (format!("claude-{}", plain(l.as_ref()).replace(' ', "-")), i.to_string()))
        .collect();
    of_family(&by_id).or_else(|| of_family(&by_label))
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROWS: &[Row] = &[
        Row { section: "General", label: "Loot sounds", also: "" },
        Row { section: "Sessions", label: "Model", also: "default new sessions" },
        Row { section: "Sessions", label: "Workflow model", also: "default new sessions" },
        Row { section: "Sessions", label: "Effort", also: "default new sessions" },
        Row { section: "Dictation", label: "Engine", also: "" },
        Row { section: "Dictation", label: "Model", also: "" },
        Row { section: "Hireling", label: "Talker's model", also: "" },
        Row { section: "Hireling", label: "Voice", also: "" },
        Row { section: "Hireling", label: "Engine", also: "" },
        Row { section: "Keys", label: "", also: "" },
    ];

    #[test]
    fn a_setting_is_found_by_what_it_is_called() {
        for (said, at) in [
            ("default model", 1),
            ("the default model", 1),
            ("Sessions > Model", 1),
            ("workflow model", 2),
            ("dictation model", 5),
            ("model for dictation", 5),
            ("talker model", 6),
            ("the Hireling's voice", 7),
            ("effort", 3),
            ("sounds", 0),
            ("hireling engine", 8),
        ] {
            assert_eq!(pick_row(ROWS, said), Ok(at), "{said}");
        }
    }

    #[test]
    fn a_setting_that_could_be_two_is_answered_with_both() {
        let two = pick_row(ROWS, "engine").unwrap_err();
        assert!(two.contains("Dictation > Engine") && two.contains("Hireling > Engine"));
        assert!(pick_row(ROWS, "coffee").is_err());
        assert!(pick_row(ROWS, "").is_err());
    }

    const MODELS: &[(&str, &str)] = &[
        ("", "Default"),
        ("claude-opus-5-5", "Opus 5.5"),
        ("claude-opus-5-6", "Opus 5.6"),
        ("claude-opus-5-6[1m]", "Opus 5.6 1M"),
        ("claude-sonnet-5-6", "Sonnet 5.6"),
    ];

    #[test]
    fn a_model_is_found_by_name_or_as_the_newest_of_its_family() {
        for (said, at) in [
            ("newest opus", 2),
            ("the newest Opus model", 2),
            ("den nyeste opus", 2),
            ("Opus", 2),
            ("opus 5.5", 1),
            ("opus 5 point 5", 1),
            ("claude-opus-5-6", 2),
            ("Opus 5.6 1M", 3),
            ("latest sonnet", 4),
            ("default", 0),
        ] {
            assert_eq!(pick_value(MODELS, said), Ok(at), "{said}");
        }
    }

    #[test]
    fn a_list_with_no_ids_has_a_newest_too() {
        let labels: Vec<(&str, &str)> = ["Haiku 5.5", "Opus 5.5", "Opus 5.10"].map(|l| (l, l)).into();
        assert_eq!(pick_value(&labels, "newest opus"), Ok(2));
        let long = [("claude-opus-5-6[1m]", "Opus 5.6 1M")];
        assert_eq!(pick_value(&long, "opus"), Ok(0));
    }

    #[test]
    fn an_unclear_value_is_answered_with_the_choices() {
        for said in ["5.6", "newest", "gemini", ""] {
            let why = pick_value(MODELS, said).unwrap_err();
            assert!(why.contains("Sonnet 5.6"), "{said}: {why}");
        }
    }

    #[test]
    fn on_and_off_are_heard_in_both_languages() {
        let list = [("off", "Off"), ("on", "On")];
        assert_eq!(pick_value(&list, "slå til"), Ok(1));
        assert_eq!(pick_value(&list, "turn off"), Ok(0));
        assert_eq!(on_off("Fra"), Some(false));
        assert_eq!(on_off("tændt"), Some(true));
        assert_eq!(on_off("maybe"), None);
    }

    #[test]
    fn a_value_is_found_by_part_of_its_name() {
        let efforts = [("low", "Low"), ("high", "High"), ("xhigh", "Extra high"), ("max", "Max")];
        assert_eq!(pick_value(&efforts, "high"), Ok(1));
        assert_eq!(pick_value(&efforts, "extra"), Ok(2));
    }
}
