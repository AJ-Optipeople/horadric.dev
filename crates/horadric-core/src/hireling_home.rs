//! Horadric's own windows as the Hireling sees them in its list. It works
//! in every one of them exactly as the human does, the orb, Settings and
//! Horadric's questions to the human included (decided 2026-12-20, "treat
//! it exactly as if it was actually me", which ends the 2026-12-15 rule
//! that kept those three the human's).

/// What a Horadric window is called in the Hireling's list: its own
/// title, or, for the many with none, what it is by its class.
pub fn title_for(class: &str, title: &str) -> String {
    if !title.trim().is_empty() && title.trim() != "Horadric" {
        return title.trim().to_string();
    }
    let what = match class {
        "HoradricCluster" => "tiles of a project",
        "HoradricTerminal" => "stage",
        "HoradricSettings" => "Settings",
        "HoradricQuestLog" => "quest log",
        "HoradricStart" => "start",
        "HoradricUsage" => "usage",
        "HoradricBrowser" => "browser",
        "HoradricFinder" => "finder",
        "HoradricMenu" => "menu",
        other => other.strip_prefix("Horadric").unwrap_or(other),
    };
    format!("Horadric {what}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_window_with_no_title_is_named_by_what_it_is() {
        assert_eq!(
            title_for("HoradricCluster", ""),
            "Horadric tiles of a project"
        );
        assert_eq!(title_for("HoradricTerminal", "Horadric"), "Horadric stage");
        assert_eq!(title_for("HoradricRetinue", ""), "Horadric Retinue");
        assert_eq!(title_for("HoradricSettings", "Settings"), "Settings");
    }
}
