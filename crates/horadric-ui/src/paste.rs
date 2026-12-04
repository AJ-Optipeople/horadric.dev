//! What a paste or a drop should put in a terminal.
//!
//! A terminal can only carry text, so files reach the program as their
//! paths.

/// What the clipboard holds that a paste can use.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    Text(String),
    /// Files copied in Explorer, pasted as their paths.
    Files,
    Nothing,
}

/// Picks what to paste. Text wins over files.
pub fn choose(text: Option<String>, files: bool) -> Source {
    match text {
        Some(t) if !t.is_empty() => Source::Text(t),
        _ if files => Source::Files,
        _ => Source::Nothing,
    }
}

/// Paths the way Windows Terminal pastes a drop: quoted when they hold a
/// space, separated by spaces.
pub fn quote_paths<S: AsRef<str>>(paths: &[S]) -> String {
    paths
        .iter()
        .map(|p| {
            let p = p.as_ref();
            if p.contains(' ') {
                format!("\"{p}\"")
            } else {
                p.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(s: &str) -> Option<String> {
        Some(s.to_string())
    }

    #[test]
    fn text_then_files_then_nothing() {
        assert_eq!(choose(text("hello"), true), Source::Text("hello".into()));
        assert_eq!(choose(None, true), Source::Files);
        assert_eq!(choose(text(""), true), Source::Files);
        assert_eq!(choose(None, false), Source::Nothing);
    }

    #[test]
    fn paths_are_quoted_only_when_they_must_be() {
        assert_eq!(quote_paths(&["C:\\a.png"]), "C:\\a.png");
        assert_eq!(
            quote_paths(&["C:\\My Pics\\b.png", "C:\\c.png"]),
            "\"C:\\My Pics\\b.png\" C:\\c.png"
        );
        assert_eq!(quote_paths::<&str>(&[]), "");
    }
}
