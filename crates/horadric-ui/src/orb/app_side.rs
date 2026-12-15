//! The app's side of the orb: its chord, and what the human did on it.

use super::App;
use crate::orb::{self, Event};

impl App {
    /// The Hireling's chord: the orb up, or away.
    pub(super) fn orb_chord(&mut self) {
        orb::init(&self.shared);
        orb::toggle();
    }

    /// What the human did on the orb. The Hireling's session takes the
    /// text and the answers; until it is behind the orb, the orb says so.
    pub(super) fn orb_event(&mut self, e: Event) {
        match e {
            Event::Text(text) => super::hireling::say(self, text),
            Event::Summoned => self.hireling_summon(),
            Event::Answer { .. } => {
                orb::set_line("The Hireling is not here yet.");
            }
            Event::Voice(_) | Event::Hidden => {}
        }
    }
}
