//! The app's side of the orb: its chord, and what the human did on it.

use super::App;
use crate::orb::{self, Event};

impl App {
    /// The Hireling's chord: the cube up and listening; up already, the
    /// keyboard for typing to it; typing, away and deaf.
    pub(super) fn orb_chord(&mut self) {
        orb::init(&self.shared);
        orb::chord();
    }

    /// What the human did on the orb. The Hireling's session takes the
    /// text, takeover the answers to its questions.
    pub(super) fn orb_event(&mut self, e: Event) {
        match e {
            Event::Text(text) => super::hireling::say(self, text),
            Event::Summoned => {
                // Loading the voice now spares the first sentence it.
                crate::voice::warm();
                self.hireling_summon();
                self.hireling_doer_warm();
                self.hireling_listen();
                self.talk_first_start();
            }
            Event::Answer { id, yes } => self.takeover_orb_answer(id, yes),
            Event::Voice(on) => {
                crate::voice::set_on(on);
                self.save();
            }
            Event::Fog(_) | Event::Face(_) => self.save(),
            Event::Mic(true) => self.hireling_listen(),
            Event::Mic(false) => self.hireling_deaf(),
            Event::Show => self.hireling_show_own(),
            // A hush only cuts the voice; this one stops the work as well.
            Event::Stop => {
                self.hireling_stop();
                // Taken now, so the orb shows the stop at once.
                self.hireling_tend();
            }
            Event::Hush => self.hireling_hush(),
            Event::PickKeys => self.talk_pick_again(),
            Event::Hidden => {
                // Put away, nobody is left to answer what it asked.
                self.takeover_orb_put_away();
                self.talk_pick_away();
                crate::voice::stop();
                self.hireling_deaf();
            }
        }
    }
}
