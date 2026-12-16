//! Words dictation should know: a personal dictionary, as Wispr Flow has,
//! applied to what Whisper wrote. A prompt asks Whisper nicely and did not
//! fix "pains" or "horridrick"; a list of what it hears and what was
//! meant fixes them every time.
//!
//! The list is a text file the human edits:
//!
//! ```text
//! horridrick => Horadric
//! Folio
//! [horadric.dev]
//! pains => panes
//! ```
//!
//! A line with `=>` (or `->`) puts the words on the right where those on
//! the left were heard, as whole words whatever their case. A line of
//! words alone spells them that way, whatever case Whisper gave them. A
//! `[folder]` line makes the lines under it count only in the project of
//! that folder's name, where "pains" may well be "panes" and elsewhere not.

/// Written into a new list, so the file explains itself when opened.
pub const HEADER: &str = "\
# Words dictation should know, one a line:
#   pains => panes     what it wrote => what you meant
#   Horadric           spelled so, whatever case it heard
# Lines under [folder] count only in the project of that folder's name.
# Lines starting with # are ignored. Saved, it applies from the next dictation.

";

/// Written into a new list of how the Hireling says words. It is the same
/// format and machinery as dictation's list, read the other way round:
/// the words on the left are those in the text, on the right how to say them.
pub const SAY_HEADER: &str = "# How the Hireling says words, one a line:
#   Horadric => Hor add rick     how it is written => how it is said
# Respell a word the way it sounds right. Whole words, whatever their case.
# Lines starting with # are ignored. Saved, it applies from the next sentence.

";

/// One fix: the words heard, lower case, and what is written instead.
#[derive(Debug, Clone, PartialEq)]
struct Fix {
    heard: Vec<char>,
    meant: String,
}

/// The fixes that count in one project, longest first, so "horrid rick"
/// is tried before "horrid".
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Words {
    fixes: Vec<Fix>,
    /// The spellings meant, once each, the project's own first: they are
    /// what Whisper is nudged toward.
    spellings: Vec<String>,
}

fn lower(s: &str) -> Vec<char> {
    s.chars()
        .map(|c| c.to_lowercase().next().unwrap_or(c))
        .collect()
}

/// An apostrophe ends a word here, so "Folio" fixes "folio's" too.
fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

impl Words {
    /// The fixes in `list` that count in the project whose folder is named
    /// `project`: those above any `[folder]` line, and those under its own.
    pub fn parse(list: &str, project: Option<&str>) -> Words {
        let mut fixes = Vec::new();
        let (mut own, mut global) = (Vec::<String>::new(), Vec::<String>::new());
        let mut counts = true;
        let mut in_folder = false;
        for line in list.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
                counts = project.is_some_and(|p| p.eq_ignore_ascii_case(name.trim()));
                in_folder = true;
                continue;
            }
            if !counts {
                continue;
            }
            let (heard, meant) = match line.split_once("=>").or_else(|| line.split_once("->")) {
                Some((h, m)) => (h.trim(), m.trim()),
                None => (line, line),
            };
            let heard = lower(&heard.split_whitespace().collect::<Vec<_>>().join(" "));
            if heard.is_empty() {
                continue;
            }
            if !meant.is_empty() {
                let spellings = if in_folder { &mut own } else { &mut global };
                spellings.push(meant.to_string());
            }
            fixes.push(Fix {
                heard,
                meant: meant.to_string(),
            });
        }
        fixes.sort_by_key(|f| std::cmp::Reverse(f.heard.len()));
        let mut spellings: Vec<String> = Vec::new();
        for s in own.into_iter().chain(global) {
            if !spellings.iter().any(|k| k.eq_ignore_ascii_case(&s)) {
                spellings.push(s);
            }
        }
        Words { fixes, spellings }
    }

    /// The list in the file at `path` for `project`, none when there is
    /// no file yet.
    pub fn load(path: &std::path::Path, project: Option<&str>) -> Words {
        std::fs::read_to_string(path)
            .map(|list| Words::parse(&list, project))
            .unwrap_or_default()
    }

    /// The spellings meant and the words kept, once each whatever their
    /// case, the project's own before those that count everywhere.
    pub fn spellings(&self) -> &[String] {
        &self.spellings
    }

    pub fn is_empty(&self) -> bool {
        self.fixes.is_empty()
    }

    /// `text` with every fix made. A fix at the start of a sentence, heard
    /// with a capital, keeps it: "Pains" becomes "Panes".
    pub fn apply(&self, text: &str) -> String {
        if self.fixes.is_empty() {
            return text.to_string();
        }
        let chars: Vec<char> = text.chars().collect();
        let low: Vec<char> = chars
            .iter()
            .map(|c| c.to_lowercase().next().unwrap_or(*c))
            .collect();
        let mut out = String::with_capacity(text.len());
        let mut i = 0;
        while i < chars.len() {
            let starts_word = is_word(chars[i]) && (i == 0 || !is_word(chars[i - 1]));
            let fix = starts_word
                .then(|| {
                    self.fixes.iter().find(|f| {
                        let end = i + f.heard.len();
                        low.get(i..end).is_some_and(|s| s == f.heard.as_slice())
                            && chars.get(end).is_none_or(|c| !is_word(*c))
                    })
                })
                .flatten();
            match fix {
                Some(f) => {
                    let mut meant = f.meant.chars();
                    if chars[i].is_uppercase() {
                        if let Some(first) = meant.next() {
                            out.extend(first.to_uppercase());
                        }
                    }
                    out.extend(meant);
                    i += f.heard.len();
                }
                None => {
                    out.push(chars[i]);
                    i += 1;
                }
            }
        }
        out
    }
}

/// `s` on one line with single spaces, so a word learned is written as
/// the list reads it.
fn one_line(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// What a line of the list fixes, lower case: the words heard, or the
/// word kept. None for a blank line, a comment or a `[folder]` line.
fn heard_in(line: &str) -> Option<String> {
    let line = line.trim();
    if line.is_empty() || line.starts_with('#') || line.starts_with('[') {
        return None;
    }
    let heard = match line.split_once("=>").or_else(|| line.split_once("->")) {
        Some((h, _)) => h,
        None => line,
    };
    Some(one_line(heard).to_lowercase())
}

/// The lines of `text`, the line ending it uses, and the index of its
/// first `[folder]` line (the end of the lines everywhere counts).
fn split(text: &str) -> (Vec<&str>, &'static str, usize) {
    let lines: Vec<&str> = text.lines().collect();
    let eol = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let folder = lines
        .iter()
        .position(|l| {
            let l = l.trim();
            l.starts_with('[') && l.ends_with(']')
        })
        .unwrap_or(lines.len());
    (lines, eol, folder)
}

fn join_lines(lines: &[String], eol: &str) -> String {
    let mut out = lines.join(eol);
    if !out.is_empty() {
        out.push_str(eol);
    }
    out
}

/// `text`, a list of words, with `heard => meant` learned where it counts
/// everywhere: in place of a line that already fixes `heard` there, else
/// after the last such line, ahead of any `[folder]`. With nothing heard,
/// `meant` is a word kept as spelled. Comments and the rest stay as they are.
pub fn learned(text: &str, heard: &str, meant: &str) -> String {
    let (heard, meant) = (one_line(heard), one_line(meant));
    let (key, entry) = if heard.is_empty() || heard.eq_ignore_ascii_case(&meant) {
        (meant.to_lowercase(), meant.clone())
    } else {
        (heard.to_lowercase(), format!("{heard} => {meant}"))
    };
    let (lines, eol, folder) = split(text);
    let mut out: Vec<String> = lines.iter().map(|l| l.to_string()).collect();
    let mut replaced = false;
    let mut i = 0;
    let mut end = folder;
    while i < end {
        if heard_in(&out[i]).as_deref() == Some(key.as_str()) {
            if replaced {
                out.remove(i);
                end -= 1;
                continue;
            }
            out[i] = entry.clone();
            replaced = true;
        }
        i += 1;
    }
    if !replaced {
        // Ahead of a [folder] the blank lines before it stay between them.
        let mut at = end;
        if end < out.len() {
            while at > 0 && out[at - 1].trim().is_empty() {
                at -= 1;
            }
        }
        out.insert(at, entry);
    }
    join_lines(&out, eol)
}

/// `text` without the lines that count everywhere and fix `heard`, the
/// words heard or a word kept, whatever its case. Lines under a
/// `[folder]` stay: they were written for one project on purpose.
pub fn forgotten(text: &str, heard: &str) -> String {
    let key = one_line(heard).to_lowercase();
    let (lines, eol, folder) = split(text);
    let out: Vec<String> = lines
        .iter()
        .enumerate()
        .filter(|(i, l)| *i >= folder || heard_in(l).as_deref() != Some(key.as_str()))
        .map(|(_, l)| l.to_string())
        .collect();
    join_lines(&out, eol)
}

/// Writes `text` to `path` whole or not at all, so dictation reading it
/// meanwhile never finds half a list.
fn write(path: &std::path::Path, text: &str) -> Result<(), String> {
    let tmp = path.with_extension("txt.tmp");
    std::fs::write(&tmp, text).map_err(|e| format!("writing {}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, path).map_err(|e| format!("saving {}: {e}", path.display()))
}

/// Learns `heard => meant` into the list at `path` ([`learned`]), made with
/// its header first if there is none yet.
pub fn learn(path: &std::path::Path, heard: &str, meant: &str) -> Result<(), String> {
    learn_with(path, HEADER, heard, meant)
}

/// [`learn`] for a list with a header of its own, as the Hireling's
/// pronunciations have.
pub fn learn_with(
    path: &std::path::Path,
    header: &str,
    heard: &str,
    meant: &str,
) -> Result<(), String> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => header.to_string(),
        Err(e) => return Err(format!("reading {}: {e}", path.display())),
    };
    write(path, &learned(&text, heard, meant))
}

/// Forgets `heard` in the list at `path` ([`forgotten`]). True when a line
/// went.
pub fn forget(path: &std::path::Path, heard: &str) -> Result<bool, String> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(format!("reading {}: {e}", path.display())),
    };
    let left = forgotten(&text, heard);
    if left.lines().count() == text.lines().count() {
        return Ok(false);
    }
    write(path, &left)?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIST: &str = "\
# a comment
horridrick => Horadric
horrid rick -> Horadric
Folio
[horadric.dev]
pains => panes
[elsewhere]
tiles => files
";

    #[test]
    fn a_fix_is_made_on_whole_words_whatever_their_case() {
        let w = Words::parse(LIST, Some("horadric.dev"));
        assert_eq!(
            w.apply("Pains in horridrick, and the folio's spains."),
            "Panes in Horadric, and the Folio's spains."
        );
        assert_eq!(w.apply("I said horrid rick."), "I said Horadric.");
    }

    #[test]
    fn project_lines_count_only_in_their_project() {
        let here = Words::parse(LIST, Some("horadric.dev"));
        assert_eq!(here.apply("the tiles"), "the tiles");
        let there = Words::parse(LIST, Some("Elsewhere"));
        assert_eq!(there.apply("pains and tiles"), "pains and files");
        let none = Words::parse(LIST, None);
        assert_eq!(none.apply("pains, horridrick"), "pains, Horadric");
    }

    #[test]
    fn the_header_alone_fixes_nothing() {
        assert!(Words::parse(HEADER, Some("x")).is_empty());
        assert_eq!(Words::default().apply("as is"), "as is");
    }

    #[test]
    fn spellings_are_the_projects_first_and_once_each() {
        let w = Words::parse(LIST, Some("horadric.dev"));
        assert_eq!(w.spellings(), ["panes", "Horadric", "Folio"]);
        assert!(Words::parse(HEADER, None).spellings().is_empty());
    }

    #[test]
    fn a_word_learned_goes_ahead_of_the_folders() {
        let text = learned(LIST, " Horetric ", "Horadric");
        assert_eq!(
            text,
            "# a comment\nhorridrick => Horadric\nhorrid rick -> Horadric\nFolio\n\
             Horetric => Horadric\n[horadric.dev]\npains => panes\n[elsewhere]\ntiles => files\n"
        );
        let w = Words::parse(&text, None);
        assert_eq!(w.apply("in horetric"), "in Horadric");
    }

    #[test]
    fn a_word_learned_again_replaces_its_line() {
        let text = learned(LIST, "HORRIDRICK", "Horadrim");
        assert!(text.contains("\nHORRIDRICK => Horadrim\nhorrid rick"));
        assert!(!text.contains("horridrick => Horadric"));
        // A folder's own line for the word is left alone.
        let text = learned(LIST, "pains", "pain");
        assert!(text.contains("pains => panes"));
        assert!(text.contains("Folio\npains => pain\n[horadric.dev]"));
    }

    #[test]
    fn a_word_kept_needs_nothing_heard() {
        let text = learned(HEADER, "", "Warriv");
        assert_eq!(text, format!("{HEADER}Warriv\n"));
        assert_eq!(learned(&text, "  ", "Warriv"), text);
        let text = learned("a => b\r\n\r\n[x]\r\n", "", "Folio");
        assert_eq!(text, "a => b\r\nFolio\r\n\r\n[x]\r\n");
        assert_eq!(learned("", "Folio", "folio"), "folio\n");
    }

    #[test]
    fn forgetting_takes_only_the_lines_everywhere() {
        let text = forgotten(LIST, "Horridrick");
        assert!(!text.contains("horridrick =>"));
        assert!(text.contains("horrid rick -> Horadric"));
        let text = forgotten(&text, "folio");
        assert!(!text.contains("Folio"));
        assert_eq!(forgotten(LIST, "pains"), LIST);
        assert!(text.starts_with("# a comment\n"));
    }

    #[test]
    fn a_pronunciation_is_made_on_the_written_word() {
        assert!(Words::parse(SAY_HEADER, None).is_empty());
        let text = learned(SAY_HEADER, "Horadric", "Hor add rick");
        assert!(
            text.starts_with(SAY_HEADER)
                && text.ends_with(
                    "Horadric => Hor add rick
"
                )
        );
        let w = Words::parse(&text, None);
        assert_eq!(
            w.apply("Horadric shows horadric's tiles."),
            "Hor add rick shows Hor add rick's tiles."
        );
        // The said words are not fixed again, nor a part of a longer word.
        assert_eq!(w.apply("Horadrics"), "Horadrics");
    }

    #[test]
    fn learn_and_forget_keep_the_file() {
        let dir = std::env::temp_dir().join(format!("horadric-words-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("dictation-words.txt");
        let _ = std::fs::remove_file(&path);
        assert_eq!(forget(&path, "x"), Ok(false));
        learn(&path, "horetric", "Horadric").unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.starts_with(HEADER) && text.ends_with("horetric => Horadric\n"));
        assert_eq!(forget(&path, "Horetric"), Ok(true));
        assert_eq!(forget(&path, "Horetric"), Ok(false));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), HEADER);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
