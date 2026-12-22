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
    "the",
    "a",
    "an",
    "my",
    "to",
    "for",
    "in",
    "of",
    "setting",
    "settings",
    "den",
    "det",
    "til",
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

/// The rows `wanted` may name, the surest way of matching first, each row
/// once. Empty when it names none.
fn tiers(rows: &[Row], wanted: &str) -> Vec<Vec<usize>> {
    let said = plain(wanted);
    let w = without(&said, &FILLER);
    if w.is_empty() {
        return Vec::new();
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
    let mut seen = vec![false; rows.len()];
    let mut out = Vec::new();
    for way in ways {
        let hits: Vec<usize> = (0..rows.len())
            .filter(|&i| !seen[i] && !rows[i].label.is_empty() && way(&rows[i]))
            .collect();
        hits.iter().for_each(|&i| seen[i] = true);
        if !hits.is_empty() {
            out.push(hits);
        }
    }
    out
}

/// How a value goes with a row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fit {
    Yes,
    No,
    /// The row takes any words, so the value says nothing about whether it
    /// is the one meant.
    Any,
}

/// The row `wanted` names: "theme", "Sessions > Model", "default model".
/// Of several, the one the value `fits`: "model" set to Opus is no
/// dictation model, and "voice" set to a voice's name is not the switch.
/// A row named surely whose value fits nowhere is given all the same, for
/// the caller to say what it takes. Err names the rows it could be.
pub fn pick_row(rows: &[Row], wanted: &str, fits: impl Fn(usize) -> Fit) -> Result<usize, String> {
    if plain(wanted).is_empty() {
        return Err("Name a setting.".into());
    }
    let tiers = tiers(rows, wanted);
    let could = |hits: &[usize]| Err(format!("\"{wanted}\" could be: {}.", named(rows, hits)));
    for (n, hits) in tiers.iter().enumerate() {
        let fit: Vec<usize> = (hits.iter().copied())
            .filter(|&i| match fits(i) {
                Fit::Yes => true,
                Fit::No => false,
                Fit::Any => n == 0,
            })
            .collect();
        match fit.as_slice() {
            [] => {}
            [one] => return Ok(*one),
            several => return could(several),
        }
    }
    match tiers.first().map(Vec::as_slice) {
        Some([one]) => Ok(*one),
        Some(several) => could(several),
        None => Err(match closest(rows, wanted).as_slice() {
            [] => format!("There is no setting \"{wanted}\". hireling_settings lists them."),
            near => format!(
                "There is no setting \"{wanted}\". The closest are: {}.",
                named(rows, near)
            ),
        }),
    }
}

fn named(rows: &[Row], at: &[usize]) -> String {
    let names: Vec<String> = (at.iter())
        .map(|&i| format!("{} > {}", rows[i].section, rows[i].label))
        .collect();
    names.join(", ")
}

/// Every row whose name, place or `help` holds the words of `find`, for a
/// look; the closest ones when none does.
pub fn find_rows(rows: &[Row], help: &[&str], find: &str) -> Vec<usize> {
    let w = without(&plain(find), &FILLER);
    let whole = |i: usize| {
        let r = &rows[i];
        plain(&format!("{} {} {} {}", r.section, r.label, r.also, help[i]))
    };
    let mut hits: Vec<usize> = tiers(rows, find).concat();
    let more = (0..rows.len()).filter(|&i| !rows[i].label.is_empty() && holds_words(&whole(i), &w));
    let more: Vec<usize> = more.filter(|i| !hits.contains(i)).collect();
    hits.extend(more);
    match hits.is_empty() {
        true => closest(rows, find),
        false => hits,
    }
}

/// How many rows a name that fits none is answered with.
const NEAR: usize = 8;

/// The rows sharing most words with `wanted`, one letter off included.
fn closest(rows: &[Row], wanted: &str) -> Vec<usize> {
    let w = without(&plain(wanted), &FILLER);
    let mut scored: Vec<(usize, usize)> = (0..rows.len())
        .filter(|&i| !rows[i].label.is_empty())
        .map(|i| {
            let r = &rows[i];
            let words = plain(&format!("{} {} {}", r.section, r.label, r.also));
            let hits = (w.split(' '))
                .filter(|x| words.split(' ').any(|y| near(x, y)))
                .count();
            (hits, i)
        })
        .filter(|(hits, _)| *hits > 0)
        .collect();
    scored.sort_by_key(|(hits, i)| (std::cmp::Reverse(*hits), *i));
    scored.into_iter().take(NEAR).map(|(_, i)| i).collect()
}

/// Whether two words are one, or nearly: the same start, or in longer
/// words one letter more, less or other.
fn near(a: &str, b: &str) -> bool {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let (short, long) = if a.len() <= b.len() {
        (&a, &b)
    } else {
        (&b, &a)
    };
    if short == long || (short.len() >= 4 && long.starts_with(short)) {
        return true;
    }
    if short.len() < 4 || long.len() - short.len() > 1 {
        return false;
    }
    let at = short
        .iter()
        .zip(long.iter())
        .take_while(|(x, y)| x == y)
        .count();
    let from = if short.len() == long.len() {
        at + 1
    } else {
        at
    };
    short[from..] == long[at + 1..]
}

/// A shortcut as it is said, "control alt K", in the form the app writes:
/// "Ctrl+Alt+K". What is no key's name is left for the app to refuse.
pub fn spoken_chord(said: &str) -> String {
    let words = key_words(said);
    let mut out: Vec<String> = Vec::new();
    let mut words = words.iter().map(String::as_str).peekable();
    while let Some(w) = words.next() {
        out.push(match (w, words.peek().copied()) {
            ("page", Some(way @ ("up" | "down"))) => {
                words.next();
                format!("Page{way}")
            }
            ("num" | "numpad", Some(n)) if n.parse::<u8>().is_ok() => {
                words.next();
                format!("Num{n}")
            }
            _ => w.to_string(),
        });
    }
    out.join("+")
}

/// A talk key as it is said, "control and mouse five", in the form the app
/// writes: "ctrl + mouse 5". A right or left hand key is its own name.
pub fn spoken_talk_key(said: &str) -> String {
    let words: Vec<String> = (key_words(said).into_iter())
        .filter(|w| w != "button")
        .collect();
    let modifier = |w: &str| matches!(w, "ctrl" | "shift" | "alt");
    let mods = words.iter().take_while(|w| modifier(w)).count();
    let (mods, key) = words.split_at(mods);
    let mut parts = mods.to_vec();
    if !key.is_empty() {
        parts.push(key.join(" "));
    }
    parts.join(" + ")
}

/// The words of a key or a chord, by the names the app has for them.
fn key_words(said: &str) -> Vec<String> {
    let said = said.to_lowercase().replace(['+', '-', ','], " ");
    (said.split_whitespace())
        .filter(|w| !matches!(*w, "and" | "og" | "plus" | "the" | "key"))
        .map(|w| match w {
            "control" => "ctrl",
            "windows" => "win",
            "spacebar" | "mellemrum" => "space",
            "one" => "1",
            "two" => "2",
            "three" => "3",
            "four" => "4",
            "five" => "5",
            w => w,
        })
        .map(str::to_string)
        .collect()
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
        type Way<'a> = &'a dyn Fn(&str, &str) -> bool;
        let ways: [Way<'_>; 3] = [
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
        let (_, at) = newest_per_family(models).into_iter().find(|(id, _)| {
            id.strip_prefix("claude-").and_then(|r| r.split('-').next()) == Some(family)
        })?;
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
        .map(|(i, (_, l))| {
            (
                format!("claude-{}", plain(l.as_ref()).replace(' ', "-")),
                i.to_string(),
            )
        })
        .collect();
    of_family(&by_id).or_else(|| of_family(&by_label))
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROWS: &[Row] = &[
        Row {
            section: "General",
            label: "Loot sounds",
            also: "",
        },
        Row {
            section: "Sessions",
            label: "Model",
            also: "default new sessions",
        },
        Row {
            section: "Sessions",
            label: "Workflow model",
            also: "default new sessions",
        },
        Row {
            section: "Sessions",
            label: "Effort",
            also: "default new sessions",
        },
        Row {
            section: "Dictation",
            label: "Engine",
            also: "",
        },
        Row {
            section: "Dictation",
            label: "Model",
            also: "",
        },
        Row {
            section: "Hireling",
            label: "Talker's model",
            also: "",
        },
        Row {
            section: "Hireling",
            label: "Voice",
            also: "",
        },
        Row {
            section: "Hireling",
            label: "Engine",
            also: "",
        },
        Row {
            section: "Keys",
            label: "",
            also: "",
        },
    ];

    fn pick(wanted: &str) -> Result<usize, String> {
        pick_row(ROWS, wanted, |_| Fit::Yes)
    }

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
            assert_eq!(pick(said), Ok(at), "{said}");
        }
    }

    #[test]
    fn a_setting_that_could_be_two_is_answered_with_both() {
        let two = pick("engine").unwrap_err();
        assert!(two.contains("Dictation > Engine") && two.contains("Hireling > Engine"));
        assert!(pick("coffee").is_err());
        assert!(pick("").is_err());
    }

    #[test]
    fn the_value_says_which_of_two_settings_is_meant() {
        let only = |at: usize| move |i: usize| if i == at { Fit::Yes } else { Fit::No };
        assert_eq!(pick_row(ROWS, "engine", only(4)), Ok(4));
        assert_eq!(pick_row(ROWS, "model", only(1)), Ok(1));
        // "Voice" is a switch, and a voice's name fits a row named less surely.
        assert_eq!(pick_row(ROWS, "voice", |_| Fit::No), Ok(7));
        assert_eq!(pick_row(ROWS, "hireling voice", only(8)), Ok(7));
        // A row that takes any words is meant only when named surely.
        assert_eq!(pick_row(ROWS, "sounds", |_| Fit::Any), Ok(0));
    }

    #[test]
    fn a_name_that_fits_none_is_answered_with_the_closest() {
        let why = pick("speech model").unwrap_err();
        assert!(
            why.contains("Sessions > Model") && why.contains("closest"),
            "{why}"
        );
        assert!(pick("efort").unwrap_err().contains("Sessions > Effort"));
        assert!(near("theme", "themes") && near("colour", "color") && near("voice", "voise"));
        assert!(!near("voice", "model") && !near("a", "b"));
    }

    #[test]
    fn a_look_finds_rows_by_section_and_by_what_they_do() {
        let mut help = vec![""; ROWS.len()];
        help[3] = "How long new sessions think";
        assert_eq!(find_rows(ROWS, &help, "hireling"), [6, 7, 8]);
        assert_eq!(find_rows(ROWS, &help, "think"), [3]);
        assert_eq!(find_rows(ROWS, &help, "efort"), [3]);
        assert!(find_rows(ROWS, &help, "coffee").is_empty());
    }

    #[test]
    fn keys_are_read_as_they_are_said() {
        assert_eq!(spoken_chord("control alt K"), "ctrl+alt+k");
        assert_eq!(spoken_chord("Ctrl+Shift+Space"), "ctrl+shift+space");
        assert_eq!(spoken_chord("ctrl alt page up"), "ctrl+alt+Pageup");
        assert_eq!(spoken_talk_key("mouse button five"), "mouse 5");
        assert_eq!(spoken_talk_key("right control"), "right ctrl");
        assert_eq!(spoken_talk_key("Ctrl + Mouse 5"), "ctrl + mouse 5");
        assert_eq!(spoken_talk_key("control and shift"), "ctrl + shift");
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
        let labels: Vec<(&str, &str)> = ["Haiku 5.5", "Opus 5.5", "Opus 5.10"]
            .map(|l| (l, l))
            .into();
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
        let efforts = [
            ("low", "Low"),
            ("high", "High"),
            ("xhigh", "Extra high"),
            ("max", "Max"),
        ];
        assert_eq!(pick_value(&efforts, "high"), Ok(1));
        assert_eq!(pick_value(&efforts, "extra"), Ok(2));
    }
}
