//! The light that moves inside a terminal's glass as you type. A typed
//! letter gathers from slices settling into its cell white hot and cools
//! to its own colour, and a deleted one crumbles to ash: the same, run
//! backwards. The cursor glides from cell to cell. The runes cut here are
//! shared by everything else that draws them.
//!
//! Like the rain, all of it is a function of the time alone, so a pane
//! keeps no particles between frames, only when each burst began.

use std::time::{Duration, Instant};

use alacritty_terminal::vte::ansi::Rgb;

use crate::frame::Frame;
use crate::motion;
use crate::theme::Color;

/// The cursor sliding from one cell to the next. Short, so typing never
/// feels behind the keys.
pub const GLIDE: Duration = Duration::from_millis(70);
/// A typed letter cooling from warm to its own colour. Short: a burn that
/// lingers pulls the eye off the words being written.
pub const BURN: Duration = Duration::from_millis(450);
/// The most a typed letter's warmth covers its own colour.
const BURN_COVER: f32 = 0.5;
/// A typed letter's slices settling into its cell. Short: a letter still
/// in pieces for long reads as a key that did not take.
pub const GATHER: Duration = Duration::from_millis(240);
/// A deleted letter falling apart.
pub const ASH: Duration = Duration::from_millis(700);
/// The slices a deleted letter breaks into.
pub const SHARDS: usize = 6;

/// A cursor moving this soon after a key moved because of it. A program
/// moving it about as it redraws would otherwise smear every frame.
const TYPED: Duration = Duration::from_millis(150);
/// The cursor jumping further than this, in DIPs, lands at once: a new
/// prompt, a cleared screen.
const LEAP: f32 = 400.0;
/// More letters than this at once is a paste, not typing.
const PASTE: usize = 48;

/// Elder runes as strokes in a box one high and about half wide, the top
/// at 0. Each stroke is a polyline. Straight cuts only, as they were
/// carved: a knife does not curve in wood.
pub const RUNES: [&[&[(f32, f32)]]; 12] = [
    // Fehu
    &[
        &[(-0.15, 0.0), (-0.15, 1.0)],
        &[(-0.15, 0.3), (0.25, 0.0)],
        &[(-0.15, 0.55), (0.25, 0.25)],
    ],
    // Uruz
    &[&[(-0.2, 1.0), (-0.2, 0.0), (0.2, 0.3), (0.2, 1.0)]],
    // Thurisaz
    &[
        &[(-0.15, 0.0), (-0.15, 1.0)],
        &[(-0.15, 0.25), (0.22, 0.5), (-0.15, 0.75)],
    ],
    // Ansuz
    &[
        &[(-0.15, 0.0), (-0.15, 1.0)],
        &[(-0.15, 0.0), (0.22, 0.25)],
        &[(-0.15, 0.3), (0.22, 0.55)],
    ],
    // Raidho
    &[&[
        (-0.18, 1.0),
        (-0.18, 0.0),
        (0.2, 0.22),
        (-0.18, 0.45),
        (0.2, 1.0),
    ]],
    // Kenaz
    &[&[(0.15, 0.1), (-0.15, 0.5), (0.15, 0.9)]],
    // Hagalaz
    &[
        &[(-0.2, 0.0), (-0.2, 1.0)],
        &[(0.2, 0.0), (0.2, 1.0)],
        &[(-0.2, 0.35), (0.2, 0.65)],
    ],
    // Algiz
    &[
        &[(0.0, 0.0), (0.0, 1.0)],
        &[(-0.28, 0.0), (0.0, 0.4), (0.28, 0.0)],
    ],
    // Tiwaz
    &[
        &[(0.0, 0.0), (0.0, 1.0)],
        &[(-0.28, 0.3), (0.0, 0.0), (0.28, 0.3)],
    ],
    // Sowilo
    &[&[(0.2, 0.0), (-0.2, 0.35), (0.2, 0.65), (-0.2, 1.0)]],
    // Dagaz
    &[&[
        (-0.25, 0.0),
        (-0.25, 1.0),
        (0.25, 0.0),
        (0.25, 1.0),
        (-0.25, 0.0),
    ]],
    // Othala
    &[&[
        (-0.2, 1.0),
        (0.2, 0.55),
        (0.0, 0.3),
        (-0.2, 0.55),
        (0.2, 1.0),
    ]],
];

/// FNV-1a over the words, stable across runs and builds.
fn hash(words: &[u64]) -> u64 {
    words.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, &w| {
        w.to_le_bytes()
            .iter()
            .fold(h, |h, &b| (h ^ b as u64).wrapping_mul(0x0100_0000_01b3))
    })
}

/// A number from 0 to 1 hashed from the words.
fn unit(words: &[u64]) -> f32 {
    (hash(words) % 10_000) as f32 / 10_000.0
}

/// How hot something still burns `since` seconds after it was lit, going
/// out over `over`.
pub fn cool(since: f32, over: Duration) -> f32 {
    if since < 0.0 {
        return 0.0;
    }
    (1.0 - since / over.as_secs_f32()).max(0.0).powi(2)
}

/// The colour of a letter `heat` from warm gold down to cold, and how much
/// of it covers the letter's own colour. Never white hot and never all of
/// it: typing is read while it happens.
pub fn heat_color(heat: f32) -> Color {
    let gold = Color {
        r: 1.0,
        g: 0.74,
        b: 0.28,
        a: 1.0,
    };
    let ember = Color {
        r: 0.90,
        g: 0.32,
        b: 0.08,
        a: 1.0,
    };
    let h = heat.clamp(0.0, 1.0);
    // The last of the heat lets the letter's own colour through.
    ember
        .mix(gold, h)
        .with_alpha(BURN_COVER * (h / 0.35).min(1.0))
}

/// A slice of a falling apart letter: how far it has drifted, in cells,
/// and how much is left of it. Slice 0 is the top.
pub fn shard(seed: u64, slice: usize, t: f32) -> (f32, f32, f32) {
    let i = slice as u64;
    // The top goes first, as a page burns from where the flame licks,
    // but only just: a letter left whole in its cell for a moment reads
    // as a key that did not take.
    let start = 0.12 * slice as f32 / SHARDS as f32 + 0.04 * unit(&[seed, i, 1]);
    let k = ((t - start) / (1.0 - start)).clamp(0.0, 1.0);
    let rise = 0.15 + (0.5 + 0.7 * unit(&[seed, i, 2])) * motion::ease_out(k);
    let drift = (unit(&[seed, i, 3]) - 0.5) * 0.9 * k;
    let left = 0.7 * (1.0 - motion::ease_in_out(k));
    (drift, -rise, left)
}

/// A slice of a letter gathering, `k` of the way there: ash run backwards,
/// from a little of the way it would have drifted. It starts nearly in
/// place and nearly solid, since this is typing.
pub fn gather(seed: u64, slice: usize, k: f32) -> (f32, f32, f32) {
    let k = k.clamp(0.0, 1.0);
    let (dx, dy, _) = shard(seed, slice, 1.0);
    let far = 0.15 * (1.0 - motion::ease_out(k));
    (dx * far, dy * far, 0.7 + 0.3 * motion::ease_out(k))
}

/// The stretches of a run of `len` cells starting at `col` left to draw
/// once the cells in `hidden` are taken out, as (first index, count).
pub fn unhidden(col: usize, len: usize, hidden: &[usize]) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut from = 0;
    for i in 0..len {
        if hidden.contains(&(col + i)) {
            if i > from {
                out.push((from, i - from));
            }
            from = i + 1;
        }
    }
    if len > from {
        out.push((from, len - from));
    }
    out
}

/// The colour of ash `t` of the way through falling apart: the last of an
/// ember, then grey.
pub fn ash_color(t: f32) -> Color {
    let ember = Color {
        r: 0.95,
        g: 0.45,
        b: 0.15,
        a: 1.0,
    };
    let grey = Color {
        r: 0.42,
        g: 0.40,
        b: 0.38,
        a: 1.0,
    };
    grey.mix(ember, (1.0 - t * 2.5).clamp(0.0, 1.0))
}

/// One cell's letter, as drawn.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Ink {
    pub glyph: u16,
    pub style: u8,
    pub color: Rgb,
}

/// The letters along `row` of `frame`, `cols` wide, None where nothing is
/// written. `blank` is the space's glyph in a style: a run carries the
/// spaces between its words.
pub fn line(frame: &Frame, row: usize, cols: usize, blank: impl Fn(u8) -> u16) -> Vec<Option<Ink>> {
    let mut cells = vec![None; cols];
    for r in frame.runs.iter().filter(|r| r.row == row) {
        let space = blank(r.style);
        for (i, &glyph) in r.glyphs.iter().enumerate() {
            if glyph != 0 && glyph != space {
                if let Some(c) = cells.get_mut(r.col + i) {
                    *c = Some(Ink {
                        glyph,
                        style: r.style,
                        color: r.color,
                    });
                }
            }
        }
    }
    cells
}

/// A letter being burnt in: where, what, how hot, how far its slices
/// have gathered (1 when whole), and its seed.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Burn {
    pub row: usize,
    pub col: usize,
    pub ink: Ink,
    pub heat: f32,
    pub gather: f32,
    pub seed: u64,
}

/// A deleted letter falling apart: where it was, what it was, how far
/// through, and its seed.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Ash {
    pub row: usize,
    pub col: usize,
    pub ink: Ink,
    pub t: f32,
    pub seed: u64,
}

/// What moves inside a pane's glass besides its text. Empty when nothing
/// does, which is most of the time.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Fx {
    pub burns: Vec<Burn>,
    pub ashes: Vec<Ash>,
    /// Where the gliding cursor is now, from the grid's top left, in place
    /// of its cell.
    pub caret: Option<(f32, f32)>,
}

impl Fx {
    /// How soon the next frame is wanted, None for no more.
    pub fn next_frame(&self) -> Option<Duration> {
        (self.caret.is_some() || !self.burns.is_empty() || !self.ashes.is_empty())
            .then_some(motion::FRAME_FAST)
    }
}

/// What a pane is showing as it draws, for [`Glass::step`].
pub struct Seen {
    /// The cursor's cell while the pane has the keyboard, drawn or not.
    pub caret: Option<(usize, usize)>,
    /// The letters on the cursor's row.
    pub line: Vec<Option<Ink>>,
    /// A cell's width and height, in DIPs.
    pub cell: (f32, f32),
    /// When a key last went to the program.
    pub typed: Option<Instant>,
    /// Windows lets things move. Off, the glass holds still.
    pub animate: bool,
}

/// Where a cursor went from and to, in DIPs.
type Path = ((f32, f32), (f32, f32));

/// The light in one pane's glass, kept from frame to frame: when each
/// burst began.
#[derive(Default)]
pub struct Glass {
    caret: Option<(usize, usize)>,
    line: Vec<Option<Ink>>,
    glide: Option<(Instant, Path)>,
    burns: Vec<(Instant, usize, usize, Ink)>,
    ashes: Vec<(Instant, usize, usize, Ink, u64)>,
    shed: u64,
}

impl Glass {
    /// Moves everything on to `now` and says what to draw.
    pub fn step(&mut self, now: Instant, seen: &Seen) -> Fx {
        self.typing(now, seen);

        if !seen.animate {
            *self = Glass {
                caret: self.caret,
                line: std::mem::take(&mut self.line),
                ..Glass::default()
            };
            return Fx::default();
        }

        let age = |s: &Instant| now.saturating_duration_since(*s);
        self.burns.retain(|(s, ..)| age(s) < BURN);
        self.ashes.retain(|(s, ..)| age(s) < ASH);
        let caret = self.glide.and_then(|(s, (from, to))| {
            let elapsed = age(&s);
            (elapsed < GLIDE).then(|| glide(from, to, elapsed))
        });
        if caret.is_none() {
            self.glide = None;
        }

        Fx {
            burns: self
                .burns
                .iter()
                .map(|&(s, row, col, ink)| Burn {
                    row,
                    col,
                    ink,
                    heat: 1.0 - motion::progress(age(&s), BURN),
                    gather: motion::progress(age(&s), GATHER),
                    seed: hash(&[row as u64, col as u64, ink.glyph as u64]),
                })
                .collect(),
            ashes: self
                .ashes
                .iter()
                .map(|&(s, row, col, ink, seed)| Ash {
                    row,
                    col,
                    ink,
                    t: motion::progress(age(&s), ASH),
                    seed,
                })
                .collect(),
            caret,
        }
    }

    /// Reads what a key just did to the cursor's row. Letters that appeared
    /// as the cursor moved right were typed and burn in. Letters that went
    /// as it moved left were deleted and fall to ash. An arrow key moves it
    /// over letters that stay, and nothing happens to them.
    fn typing(&mut self, now: Instant, seen: &Seen) {
        let moved = std::mem::replace(&mut self.caret, seen.caret);
        let old = std::mem::replace(&mut self.line, seen.line.clone());
        let (Some(from), Some(to)) = (moved, seen.caret) else {
            self.glide = None;
            return;
        };
        if from == to {
            return;
        }
        let typed = seen
            .typed
            .is_some_and(|k| now.saturating_duration_since(k) < TYPED);
        let (w, h) = seen.cell;
        let dip = |(row, col): (usize, usize)| (col as f32 * w, row as f32 * h);
        let (a, b) = (dip(from), dip(to));
        let far = ((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2)).sqrt();
        if !(typed && seen.animate && far < LEAP) {
            self.glide = None;
            return;
        }
        let at = self.glide.map_or(a, |(s, (p, q))| {
            glide(p, q, now.saturating_duration_since(s))
        });
        self.glide = Some((now, (at, b)));

        let (row, new) = (to.0, &seen.line);
        if from.0 != row || old.len() != new.len() {
            return;
        }
        let glyph = |l: &[Option<Ink>], c: usize| l.get(c).copied().flatten().map(|i| i.glyph);
        if to.1 > from.1 && to.1 - from.1 <= PASTE {
            for col in from.1..to.1 {
                if let Some(ink) = new[col].filter(|_| glyph(new, col) != glyph(&old, col)) {
                    self.burns.push((now, row, col, ink));
                }
            }
        } else if to.1 < from.1 && from.1 - to.1 <= PASTE {
            for col in to.1..from.1 {
                if let Some(ink) = old[col].filter(|_| glyph(new, col) != glyph(&old, col)) {
                    self.shed = self.shed.wrapping_add(1);
                    self.ashes.push((now, row, col, ink, self.shed));
                }
            }
        }
    }
}

/// Where a gliding cursor is `elapsed` after it left `from` for `to`.
pub fn glide(from: (f32, f32), to: (f32, f32), elapsed: Duration) -> (f32, f32) {
    let t = motion::ease_out(motion::progress(elapsed, GLIDE));
    (from.0 + (to.0 - from.0) * t, from.1 + (to.1 - from.1) * t)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frame::Run;

    const MS: fn(u64) -> Duration = Duration::from_millis;

    #[test]
    fn every_rune_fits_its_box() {
        for rune in RUNES {
            for stroke in rune {
                assert!(stroke.len() >= 2);
                for &(x, y) in *stroke {
                    assert!((-0.3..=0.3).contains(&x) && (0.0..=1.0).contains(&y));
                }
            }
        }
    }

    #[test]
    fn heat_runs_from_gold_to_ember_and_lets_go() {
        let hot = heat_color(1.0);
        let warm = heat_color(0.5);
        let cold = heat_color(0.0);
        assert!(hot.b > warm.b && warm.g > cold.g);
        assert_eq!(hot.a, BURN_COVER);
        assert_eq!(cold.a, 0.0);
    }

    #[test]
    fn ash_rises_scatters_and_is_gone() {
        for s in 0..SHARDS {
            let (_, up, left) = shard(4, s, 0.0);
            assert!(up < 0.0 && left < 1.0, "it leaves its cell at once");
            let (_, up, left) = shard(4, s, 1.0);
            assert!(up < -0.4 && left < 1e-6);
        }
        let (_, _, top) = shard(4, 0, 0.3);
        let (_, _, bottom) = shard(4, SHARDS - 1, 0.3);
        assert!(top <= bottom);
        assert!(ash_color(0.0).r > ash_color(1.0).r);
    }

    const RED: Rgb = Rgb { r: 200, g: 0, b: 0 };

    fn frame(text: &str, row: usize) -> Frame {
        Frame {
            background: Rgb { r: 0, g: 0, b: 0 },
            fills: Vec::new(),
            runs: vec![Run {
                row,
                col: 2,
                style: 0,
                color: RED,
                glyphs: text.chars().map(|c| c as u16).collect(),
            }],
            loose: Vec::new(),
            strokes: Vec::new(),
            caret: None,
        }
    }

    fn row(text: &str) -> Vec<Option<Ink>> {
        line(&frame(text, 1), 1, 12, |_| ' ' as u16)
    }

    #[test]
    fn a_line_has_letters_where_ink_is() {
        let l = row("a b");
        assert_eq!(l.len(), 12);
        assert_eq!(l[2].map(|i| i.glyph), Some('a' as u16));
        assert_eq!(l[3], None);
        assert_eq!(l[4].map(|i| (i.glyph, i.color)), Some(('b' as u16, RED)));
        assert!(line(&frame("a", 0), 1, 12, |_| 32)
            .iter()
            .all(Option::is_none));
    }

    fn typing(col: usize, text: &str, typed: Option<Instant>) -> Seen {
        Seen {
            caret: Some((1, col)),
            line: row(text),
            cell: (10.0, 20.0),
            typed,
            animate: true,
        }
    }

    #[test]
    fn a_typed_letter_burns_in_and_cools() {
        let mut g = Glass::default();
        let t0 = Instant::now();
        g.step(t0, &typing(4, "ab", None));
        let fx = g.step(t0 + MS(20), &typing(5, "abc", Some(t0)));
        assert_eq!(fx.burns.len(), 1);
        let b = fx.burns[0];
        assert_eq!((b.row, b.col, b.ink.glyph), (1, 4, 'c' as u16));
        assert!(b.heat > 0.9 && b.gather < 0.2);
        let fx2 = g.step(t0 + MS(20) + GATHER, &typing(5, "abc", Some(t0)));
        assert_eq!(fx2.burns[0].gather, 1.0);
        assert!(fx.caret.is_some() && fx.next_frame() == Some(motion::FRAME_FAST));
        let fx = g.step(t0 + MS(20) + BURN, &typing(5, "abc", Some(t0)));
        assert_eq!(fx, Fx::default());
    }

    #[test]
    fn a_gathering_letter_settles_into_its_cell() {
        for s in 0..SHARDS {
            let (dx, dy, a) = gather(7, s, 0.0);
            assert!(dy < 0.0 && a >= 0.4 && dx.abs() < 0.5);
            assert_eq!(gather(7, s, 1.0), (0.0, 0.0, 1.0));
        }
    }

    #[test]
    fn hidden_cells_split_a_run() {
        assert_eq!(unhidden(3, 4, &[]), [(0, 4)]);
        assert_eq!(unhidden(3, 4, &[4, 9]), [(0, 1), (2, 2)]);
        assert_eq!(unhidden(3, 2, &[3, 4]), []);
        assert_eq!(unhidden(3, 3, &[5]), [(0, 2)]);
    }

    #[test]
    fn a_deleted_letter_falls_to_ash() {
        let mut g = Glass::default();
        let t0 = Instant::now();
        g.step(t0, &typing(5, "abc", None));
        let fx = g.step(t0 + MS(20), &typing(4, "ab", Some(t0)));
        assert!(fx.burns.is_empty());
        assert_eq!(fx.ashes.len(), 1);
        assert_eq!((fx.ashes[0].col, fx.ashes[0].ink.glyph), (4, 'c' as u16));
    }

    #[test]
    fn arrows_over_letters_change_nothing() {
        let mut g = Glass::default();
        let t0 = Instant::now();
        g.step(t0, &typing(5, "abc", None));
        let fx = g.step(t0 + MS(20), &typing(3, "abc", Some(t0)));
        assert!(fx.burns.is_empty() && fx.ashes.is_empty());
        let fx = g.step(t0 + MS(40), &typing(5, "abc", Some(t0 + MS(30))));
        assert!(fx.burns.is_empty() && fx.ashes.is_empty());
    }

    #[test]
    fn a_program_redrawing_burns_nothing() {
        let mut g = Glass::default();
        let t0 = Instant::now();
        g.step(t0, &typing(4, "ab", None));
        let fx = g.step(t0 + MS(500), &typing(9, "abcdefg", Some(t0)));
        assert!(fx.burns.is_empty() && fx.caret.is_none());
    }

    #[test]
    fn a_glide_starts_where_it_left_and_lands() {
        assert_eq!(glide((0.0, 0.0), (10.0, 20.0), MS(0)), (0.0, 0.0));
        assert_eq!(glide((0.0, 0.0), (10.0, 20.0), GLIDE), (10.0, 20.0));
        let (x, _) = glide((0.0, 0.0), (10.0, 0.0), GLIDE / 2);
        assert!(x > 5.0, "eases out, so past halfway at half time");
    }

    #[test]
    fn a_quiet_pane_has_nothing_moving() {
        let mut g = Glass::default();
        let quiet = Seen {
            caret: None,
            line: Vec::new(),
            cell: (10.0, 20.0),
            typed: None,
            animate: true,
        };
        let fx = g.step(Instant::now(), &quiet);
        assert_eq!(fx, Fx::default());
        assert_eq!(fx.next_frame(), None);
    }

    #[test]
    fn without_animation_nothing_burns() {
        let mut g = Glass::default();
        let t0 = Instant::now();
        g.step(t0, &typing(4, "ab", None));
        let still = Seen {
            animate: false,
            ..typing(5, "abc", Some(t0))
        };
        assert_eq!(g.step(t0 + MS(20), &still), Fx::default());
    }
}
