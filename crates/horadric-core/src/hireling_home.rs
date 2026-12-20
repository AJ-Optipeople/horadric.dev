//! The Hireling in Horadric's own windows (decided 2026-12-15,
//! docs/plan/skydive.md). It may look at and operate them as any other
//! program's: the tiles, the stage and its Folios, Settings. Two kinds stay
//! the human's: the orb, where the human's Yes to the Hireling is given,
//! and every window where Horadric asks the human for a permission or a
//! confirmation. A window that shows sessions (the stage, a cluster of
//! tiles) holds such a question while one of its sessions waits on a
//! permission or a dialog, so it is the human's for that long too.
//!
//! Windows are told apart by their class, which is the same in every
//! Horadric process, the app's, a dev instance's and the elevated
//! helper's alike.

use crate::session::{Phase, WaitReason};

/// What a window of Horadric's is to the Hireling.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Own {
    /// The orb, where the human answers the Hireling.
    Orb,
    /// A window that asks the human: a dialog with buttons, a question in
    /// words, a notification a click answers, the Thinking plate with its
    /// Bypass switch.
    Asks,
    /// A window that shows sessions, which may be asking the human.
    Shows,
    /// Settings, where the Hireling's own safety is set: whether it asks,
    /// whether it works in programs that run as administrator, its keys
    /// (decided 2026-12-15). It may look, never change them.
    Settings,
    /// Anything else: the quest log, the browser, a menu.
    Plain,
}

/// The Settings window's class, also for a list or menu it owns.
pub const SETTINGS_CLASS: &str = "HoradricSettings";

/// What the window of class `class` is.
pub fn kind_of(class: &str) -> Own {
    match class {
        // The cube is the orb drawn as one (orb/float.rs).
        // The edge is the orb drawn as a band (orb/edge.rs), with its tag.
        "HoradricOrb" | "HoradricCube" | "HoradricEdge" | "HoradricEdgeTag" => Own::Orb,
        "HoradricDialog" | "HoradricAsk" | "HoradricToast" | "HoradricGhost" => Own::Asks,
        "HoradricTerminal" | "HoradricCluster" => Own::Shows,
        SETTINGS_CLASS => Own::Settings,
        _ => Own::Plain,
    }
}

const ORB: &str = "the Hireling never operates its own orb, where the human answers it; \
    nothing was done";

const SETTINGS: &str = "Horadric's Settings are the human's to change, the Hireling's own among \
    them, so the Hireling never operates them; nothing was done. It may open them for the human \
    to look at, and say which setting to change";

const ASKS: &str = "this is Horadric asking the human for a permission or a confirmation, \
    which only the human answers; nothing was done";

const ASKING: &str = "a session shown in this window of Horadric's is asking the human for a \
    permission, which only the human answers; nothing was done. Leave it until they have";

/// Whether the Hireling may operate a window of kind `kind`, `asking`
/// when a session it shows waits on the human's permission now. Why not
/// when it may not.
pub fn may_operate(kind: Own, asking: bool) -> Result<(), &'static str> {
    match kind {
        Own::Orb => Err(ORB),
        Own::Asks => Err(ASKS),
        Own::Settings => Err(SETTINGS),
        Own::Shows if asking => Err(ASKING),
        Own::Shows | Own::Plain => Ok(()),
    }
}

/// Whether a session in `phase` puts a permission or a dialog to the
/// human, which its window must then keep for them.
pub fn asks_permission(phase: &Phase) -> bool {
    matches!(
        phase,
        Phase::Waiting(WaitReason::Permission) | Phase::Waiting(WaitReason::Dialog)
    )
}

/// Whether the engine lists Horadric's window of class `class` to the
/// Hireling, which may then aim at it: all but the ones it never
/// operates.
pub fn listed(class: &str) -> bool {
    !matches!(kind_of(class), Own::Orb | Own::Asks)
}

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
    fn the_orb_and_the_questions_stay_the_humans() {
        assert_eq!(may_operate(kind_of("HoradricOrb"), false), Err(ORB));
        assert_eq!(may_operate(kind_of("HoradricCube"), false), Err(ORB));
        assert!(!listed("HoradricCube"));
        for class in [
            "HoradricDialog",
            "HoradricAsk",
            "HoradricToast",
            "HoradricGhost",
        ] {
            assert_eq!(may_operate(kind_of(class), false), Err(ASKS), "{class}");
            assert!(!listed(class), "{class}");
        }
        assert!(!listed("HoradricOrb"));
    }

    #[test]
    fn tiles_and_stage_are_operated_unless_a_session_there_asks() {
        for class in ["HoradricTerminal", "HoradricCluster"] {
            assert!(may_operate(kind_of(class), false).is_ok());
            assert_eq!(may_operate(kind_of(class), true), Err(ASKING));
            assert!(listed(class));
        }
        // A plain window holds no session's question.
        assert!(may_operate(kind_of("HoradricQuestLog"), true).is_ok());
        assert!(may_operate(kind_of("Notepad"), false).is_ok());
    }

    #[test]
    fn settings_are_looked_at_and_never_changed() {
        assert_eq!(may_operate(kind_of(SETTINGS_CLASS), false), Err(SETTINGS));
        assert!(listed(SETTINGS_CLASS));
    }

    #[test]
    fn a_permission_or_a_dialog_asks_and_a_question_or_an_error_does_not() {
        assert!(asks_permission(&Phase::Waiting(WaitReason::Permission)));
        assert!(asks_permission(&Phase::Waiting(WaitReason::Dialog)));
        assert!(!asks_permission(&Phase::Waiting(WaitReason::Input)));
        assert!(!asks_permission(&Phase::Working));
    }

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
