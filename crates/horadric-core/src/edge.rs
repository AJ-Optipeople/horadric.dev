//! The Hireling at the screen's rim: its second face beside the cube.
//!
//! A hard black band along the top edge of the screen, a few pixels tall
//! at rest so it reads as the monitor's bezel, whose lower outline moves
//! with whoever speaks, as if something lives just outside the screen and
//! looks in. No fog, no glow, no gradient: only the outline moves.
//!
//! This is the shape alone: given what the Hireling does, the level heard
//! or spoken and the time, how far down the black reaches at each point
//! along the edge. The window that draws it is `orb/edge.rs` in the UI.

use serde::{Deserialize, Serialize};

use crate::cube::Mood;

/// Which face the Hireling shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Face {
    /// The rune cube floating over the work.
    #[default]
    Cube,
    /// The band at the screen's top edge.
    Edge,
}

impl Face {
    /// For serde, so the default is not written to the state file.
    pub fn is_cube(&self) -> bool {
        *self == Face::Cube
    }
}

/// The band at rest, in DIPs: thin enough to pass for the bezel.
pub const REST: f32 = 3.0;
/// Muted, thinner still and never moving: the one sign it does not hear.
pub const MUTED: f32 = 1.5;
/// How much further the black comes down while the Hireling speaks,
/// before its waves.
pub const SWELL: f32 = 7.0;
/// The Hireling's own waves at a full voice, on top of the swell.
pub const OWN: f32 = 14.0;
/// The human's ripples at a full voice.
pub const HUMAN: f32 = 6.0;
/// The humps that drift along while a task is being worked on.
pub const BUSY: f32 = 4.0;
/// The slow breath while it waits on a yes or no.
pub const ASK: f32 = 5.0;
/// The deepest the black ever reaches: the window is this tall and no
/// taller, so it covers as little as it can.
pub const TALLEST: f32 = REST + SWELL + OWN + HUMAN + BUSY;

/// The Hireling's waves: long and slow, so they roll.
const OWN_WAVES: [(f32, f32); 2] = [(430.0, 0.42), (270.0, -0.27)];
/// The human's ripples: short and quick, so they tremble. Nine or more of
/// them fit in one of the Hireling's waves, which is what tells the two
/// apart at a glance.
const HUMAN_WAVES: [(f32, f32); 2] = [(46.0, 2.3), (29.0, -3.1)];
/// The drifting humps: how far apart, and how fast they travel, in DIPs
/// and DIPs a second.
const BUSY_APART: f32 = 520.0;
const BUSY_SPEED: f32 = 70.0;
/// One breath of a question, in seconds.
const ASK_S: f32 = 1.8;

/// How quickly each part comes and goes, in seconds to most of the way.
/// The human's ripples follow the voice closely; the Hireling's waves
/// lag, which rounds them further.
const HUMAN_S: f32 = 0.07;
const OWN_S: f32 = 0.16;
const PART_S: f32 = 0.3;
/// Nearer its goal than this, a part is there.
const NEAR: f32 = 0.002;

/// What moves the band now.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Drive {
    /// The microphone is closed.
    pub muted: bool,
    /// The human's voice, 0 to 1, while it is heard.
    pub human: f32,
    /// The Hireling's own voice, 0 to 1, and whether it speaks at all:
    /// between words the level is nothing and the swell still holds.
    pub own: f32,
    pub speaking: bool,
    /// It thinks, acts, or a task is with the doer.
    pub busy: bool,
    /// It waits on a yes or no.
    pub asking: bool,
}

impl Drive {
    /// The drive for what the cube would show: `mood` as the orb has it,
    /// `level` the microphone's while hearing and the voice's while
    /// speaking, `handed` whether a task is with the doer.
    pub fn of(mood: Mood, level: f32, handed: bool) -> Drive {
        let level = level.clamp(0.0, 1.0);
        Drive {
            muted: mood == Mood::Muted,
            human: if mood == Mood::Hearing { level } else { 0.0 },
            own: if mood == Mood::Speaking { level } else { 0.0 },
            speaking: mood == Mood::Speaking,
            busy: handed || matches!(mood, Mood::Thinking | Mood::Acting),
            asking: mood == Mood::Asking,
        }
    }
}

/// The band, eased from one drive to the next so nothing jumps.
#[derive(Clone, Debug)]
pub struct Edge {
    at: f64,
    base: f32,
    human: f32,
    own: f32,
    swell: f32,
    busy: f32,
    asking: f32,
    settled: bool,
}

impl Edge {
    pub fn new(t: f64) -> Edge {
        Edge {
            at: t,
            base: REST,
            human: 0.0,
            own: 0.0,
            swell: 0.0,
            busy: 0.0,
            asking: 0.0,
            settled: true,
        }
    }

    /// Runs the band on to `t` under `drive`.
    pub fn advance(&mut self, t: f64, drive: &Drive) {
        // A long gap (the band stood still) is not caught up in one leap.
        let dt = ((t - self.at) as f32).clamp(0.0, 0.1);
        self.at = t;
        let on = |b: bool| if b { 1.0 } else { 0.0 };
        let mut settled = true;
        let mut ease = |v: &mut f32, goal: f32, over: f32| {
            let next = *v + (goal - *v) * (1.0 - (-dt / over).exp());
            *v = if (goal - next).abs() < NEAR { goal } else { next };
            settled &= *v == goal;
        };
        ease(&mut self.base, if drive.muted { MUTED } else { REST }, PART_S);
        ease(&mut self.human, drive.human, HUMAN_S);
        ease(&mut self.own, drive.own, OWN_S);
        ease(&mut self.swell, on(drive.speaking), PART_S);
        ease(&mut self.busy, on(drive.busy && !drive.muted), PART_S);
        ease(&mut self.asking, on(drive.asking), PART_S);
        self.settled = settled;
    }

    /// Whether the next frame would differ from this one: false at rest,
    /// so a still band costs nothing.
    pub fn moving(&self) -> bool {
        !self.settled
            || self.human > 0.0
            || self.own > 0.0
            || self.busy > 0.0
            || self.asking > 0.0
    }

    /// How far down the black reaches at `x` along an edge `width` wide,
    /// all in DIPs, never past [`TALLEST`].
    pub fn depth(&self, x: f32, width: f32) -> f32 {
        let t = self.at as f32;
        let tau = std::f32::consts::TAU;
        // 0 to 1, two waves running against each other so no crest
        // repeats.
        let waves = |set: &[(f32, f32); 2]| {
            let w = |(long, hz): (f32, f32)| 0.5 + 0.5 * (tau * (x / long - t * hz)).sin();
            0.6 * w(set[0]) + 0.4 * w(set[1])
        };
        // The Hireling leans in at the middle of the edge and thins out
        // toward the corners, where the window buttons are.
        let lean = if width > 0.0 {
            0.35 + 0.65 * (std::f32::consts::PI * (x / width).clamp(0.0, 1.0)).sin()
        } else {
            1.0
        };
        let hump = 0.5 + 0.5 * (tau * (x - t * BUSY_SPEED) / BUSY_APART).sin();
        let breath = 0.5 - 0.5 * (tau * t / ASK_S).cos();
        let depth = self.base
            + lean * (self.swell * SWELL + self.own * OWN * waves(&OWN_WAVES))
            + self.human * HUMAN * waves(&HUMAN_WAVES)
            // Squared, so the humps stand apart with flat edge between.
            + self.busy * BUSY * hump * hump
            + self.asking * ASK * breath;
        depth.clamp(0.0, TALLEST)
    }

    /// The lower outline from left to right, a point every `step` DIPs
    /// and one at the far end.
    pub fn outline(&self, width: f32, step: f32) -> Vec<[f32; 2]> {
        let step = step.max(0.5);
        let n = (width / step).ceil().max(1.0) as usize;
        (0..=n)
            .map(|i| {
                let x = (i as f32 * step).min(width);
                [x, self.depth(x, width)]
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const W: f32 = 1920.0;

    /// The band after two seconds of `drive`, drawn at 60 frames a second.
    fn after(drive: Drive) -> Edge {
        let mut e = Edge::new(0.0);
        for i in 1..=120 {
            e.advance(i as f64 / 60.0, &drive);
        }
        e
    }

    fn crests(e: &Edge) -> usize {
        let d: Vec<f32> = e.outline(W, 2.0).iter().map(|p| p[1]).collect();
        d.windows(3).filter(|w| w[1] > w[0] && w[1] >= w[2]).count()
    }

    #[test]
    fn at_rest_the_band_is_a_flat_still_bezel() {
        let rest = after(Drive::of(Mood::Listening, 0.9, false));
        assert!(!rest.moving());
        assert!(rest.outline(W, 4.0).iter().all(|p| p[1] == REST));
        // Muted, thinner and as still, even with a task out.
        let muted = after(Drive::of(Mood::Muted, 0.0, true));
        assert!(!muted.moving());
        assert!(muted.outline(W, 4.0).iter().all(|p| p[1] == MUTED));
    }

    #[test]
    fn the_humans_ripples_and_the_hirelings_waves_are_told_apart() {
        let human = after(Drive::of(Mood::Hearing, 1.0, false));
        let own = after(Drive::of(Mood::Speaking, 1.0, false));
        assert!(human.moving() && own.moving());
        // Many small quick ripples against a few large round waves.
        assert!(crests(&human) > 4 * crests(&own), "{} {}", crests(&human), crests(&own));
        let deepest = |e: &Edge| e.outline(W, 2.0).iter().map(|p| p[1]).fold(0.0, f32::max);
        assert!(deepest(&own) > deepest(&human) + SWELL);
        assert!(deepest(&human) <= REST + HUMAN + 0.01);
        // Between words the swell holds, flat, so it is still its turn.
        let pause = after(Drive::of(Mood::Speaking, 0.0, false));
        assert!((pause.depth(W / 2.0, W) - (REST + SWELL)).abs() < 0.05);
    }

    #[test]
    fn nothing_reaches_past_the_window_and_work_drifts_along() {
        let all = after(Drive {
            muted: false,
            human: 1.0,
            own: 1.0,
            speaking: true,
            busy: true,
            asking: true,
        });
        assert!(all.outline(W, 1.0).iter().all(|p| p[1] <= TALLEST));

        let busy = Drive::of(Mood::Listening, 0.0, true);
        let mut e = after(busy);
        assert!(e.moving());
        let peak = |e: &Edge| {
            // The first hump's top, within one spacing of the left end.
            (0..BUSY_APART as usize)
                .map(|x| (x, e.depth(x as f32, W)))
                .fold((0, 0.0), |a, b| if b.1 > a.1 { b } else { a })
                .0 as f32
        };
        let before = peak(&e);
        e.advance(3.0, &busy);
        let moved = (peak(&e) - before).rem_euclid(BUSY_APART);
        assert!((moved - BUSY_SPEED).abs() < 3.0, "{moved}");
        // Handed back, it settles to the bezel again.
        let mut e = e;
        for i in 1..=120 {
            e.advance(3.0 + i as f64 / 60.0, &Drive::default());
        }
        assert!(!e.moving());
    }
}
