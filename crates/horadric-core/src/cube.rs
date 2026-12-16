//! The Hireling's cube: the rune stone of horadric.dev as one small real
//! time 3D cube, floating over the desktop with only fog round it. The
//! human chose it on 2026-12-15 over a window with a stone, a row of
//! runes, words and buttons: "a single awesome animated cube, no
//! background". Its motion and its runes' colours say what the Hireling is
//! doing; at most one quiet line of text sits under it.
//!
//! The look and the motion are ported from the designer's prototype
//! (orb-cube.html, the "stone" treatment, with "cage" and "shards" kept as
//! a parameter while the human chooses), value for value: the same easing
//! of each part toward its state's target, the same lights, the same fog.
//! The prototype steps a simulation by the frame's time; here it steps by
//! a fixed [`STEP`], so a given story told at given times always shows the
//! same frame however often it was drawn, and a test or an offscreen shot
//! gets exactly what the window shows.
//!
//! What changes the cube ([`Cube::set_mood`], [`Cube::act`],
//! [`Cube::set_line`], [`Cube::advance`]) is kept apart from what reads it
//! ([`Cube::frame`], [`Cube::interval`]).
//!
//! Space, as the prototype's: the cube's corners at plus and minus one
//! (units of half an edge), x right, y up, z toward the eye, seen straight
//! on without perspective, so every face is a parallelogram.

use std::f32::consts::{FRAC_PI_2, FRAC_PI_4, PI, TAU};

pub type V3 = [f32; 3];
pub type V2 = [f32; 2];
/// An sRGB colour, 0 to 255 a channel, as the prototype writes them.
pub type Rgb = [f32; 3];

fn dot(a: V3, b: V3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn clamp(v: f32, a: f32, b: f32) -> f32 {
    v.max(a).min(b)
}
/// Smoothstep from `a` to `b`.
pub fn sstep(a: f32, b: f32, x: f32) -> f32 {
    let t = clamp((x - a) / (b - a), 0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}
/// One step of the prototype's easing: `cur` goes toward `to` by the part
/// an exponential decay of rate `k` covers in `dt`. First order, so it
/// never goes past its target and swings back.
pub fn ease(cur: f32, to: f32, dt: f32, k: f32) -> f32 {
    cur + (to - cur) * (1.0 - (-dt * k).exp())
}
pub fn mixc(a: Rgb, b: Rgb, t: f32) -> Rgb {
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
    ]
}
fn hex(h: u32) -> Rgb {
    [
        ((h >> 16) & 255) as f32,
        ((h >> 8) & 255) as f32,
        (h & 255) as f32,
    ]
}

// ---------------------------------------------------------------- shape

/// How the cube is built. Stone is the default, the designer's choice;
/// the other two stay a parameter while the human picks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Treatment {
    /// The website's basalt cut down to flat facets: bevelled edges, a
    /// lit top, runes cut in with a hot core.
    #[default]
    Stone,
    /// No body: the near edges as crisp lines, runes floating on the faces.
    Cage,
    /// Six plates a hair apart, parting when it hears and jolting on an
    /// action.
    Shards,
}

impl Treatment {
    pub const ALL: [Treatment; 3] = [Treatment::Stone, Treatment::Cage, Treatment::Shards];

    pub fn name(self) -> &'static str {
        match self {
            Treatment::Stone => "stone",
            Treatment::Cage => "cage",
            Treatment::Shards => "shards",
        }
    }
}

/// A face: its outward normal, its rune's right (`u`) and up (`v`), and
/// which of [`GLYPHS`] is cut in it.
#[derive(Debug, Clone, Copy)]
pub struct FaceDef {
    pub n: V3,
    pub u: V3,
    pub v: V3,
    pub g: usize,
}

/// The faces as the website numbers them, with its rune axes, so each
/// rune reads the same way round as on the site's stone.
pub const FACES: [FaceDef; 6] = [
    FaceDef {
        n: [1.0, 0.0, 0.0],
        u: [0.0, 0.0, 1.0],
        v: [0.0, 1.0, 0.0],
        g: 0,
    },
    FaceDef {
        n: [-1.0, 0.0, 0.0],
        u: [0.0, 0.0, -1.0],
        v: [0.0, 1.0, 0.0],
        g: 3,
    },
    FaceDef {
        n: [0.0, 1.0, 0.0],
        u: [1.0, 0.0, 0.0],
        v: [0.0, 0.0, -1.0],
        g: 1,
    },
    FaceDef {
        n: [0.0, -1.0, 0.0],
        u: [1.0, 0.0, 0.0],
        v: [0.0, 0.0, 1.0],
        g: 5,
    },
    FaceDef {
        n: [0.0, 0.0, 1.0],
        u: [-1.0, 0.0, 0.0],
        v: [0.0, 1.0, 0.0],
        g: 4,
    },
    FaceDef {
        n: [0.0, 0.0, -1.0],
        u: [1.0, 0.0, 0.0],
        v: [0.0, 1.0, 0.0],
        g: 2,
    },
];

/// The stone's six runes (the website's stone-shader.ts SEG, the icon's
/// stone.html): straight strokes from -1 to 1, y up, as (x1, y1, x2, y2).
pub const GLYPHS: [&[[f32; 4]]; 6] = [
    &[
        [0.0, -1.0, 0.0, 1.0],
        [0.0, 0.2, -0.62, 0.82],
        [0.0, 0.2, 0.62, 0.82],
        [-0.42, -0.5, 0.42, -0.5],
    ],
    &[
        [-0.6, 0.9, 0.6, -0.9],
        [0.6, 0.9, -0.6, -0.9],
        [-0.6, 0.9, 0.6, 0.9],
        [-0.6, -0.9, 0.6, -0.9],
    ],
    &[
        [-0.7, 1.0, -0.7, -1.0],
        [-0.7, 0.45, 0.7, 1.0],
        [-0.7, -0.15, 0.7, 0.4],
        [0.7, -1.0, 0.05, -0.45],
    ],
    &[
        [0.0, 1.0, 0.62, 0.0],
        [0.62, 0.0, 0.0, -1.0],
        [0.0, -1.0, -0.62, 0.0],
        [-0.62, 0.0, 0.0, 1.0],
        [0.0, 1.0, 0.0, -1.0],
    ],
    &[
        [-0.8, -0.7, 0.0, 0.9],
        [0.0, 0.9, 0.8, -0.7],
        [0.8, -0.7, -0.8, -0.7],
        [0.0, 0.9, 0.0, -0.2],
    ],
    &[
        [-0.7, 0.85, 0.7, 0.3],
        [0.7, 0.3, -0.7, -0.25],
        [-0.7, -0.25, 0.7, -0.8],
        [0.0, 1.0, 0.0, -1.0],
    ],
];

/// The rune's size on its face: the shader's .46 over the stone's half
/// width .94.
pub const GLYPH_S: f32 = 0.49;

/// The most strokes a rune has.
pub const STROKES: usize = 5;

// ---------------------------------------------------------------- the real stone

/// How the cube is drawn: the website's stone ray marched on the
/// graphics card, or the flat facets Direct2D draws, which stay as the
/// fallback and as a setting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Look {
    Real,
    Flat,
}

/// Where the real stone's shader stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shader {
    /// Still compiling, or read from its cache: the flat cube meanwhile.
    Pending,
    Ready,
    /// It would not compile or load, or its device failed it.
    Failed,
}

impl Look {
    /// The look to draw now. The real stone only on a real graphics card
    /// with its shader ready, and not when the human chose the simple
    /// cube or Windows saves its battery: a ray marched stone at fifteen
    /// frames a second is a cost a battery should not pay for a corner
    /// of the screen.
    pub fn choose(simple: bool, saver: bool, hardware: bool, shader: Shader) -> Look {
        if !simple && !saver && hardware && shader == Shader::Ready {
            Look::Real
        } else {
            Look::Flat
        }
    }
}

/// The real stone's picture reaches this far from the cube's middle, in
/// half edges: a corner (the square root of 3) at the voice's fullest
/// swell (6 percent), and the stone's roughness, which stands proud of the
/// facets by under a hundredth.
pub const STONE_REACH: f32 = 1.9;

/// The side of the real stone's square picture in device pixels at
/// `density` device pixels to a DIP: even, so the cube's middle, which
/// sits on a whole pixel, is its middle too.
pub fn stone_side(density: f32) -> u32 {
    (STONE_REACH * HALF * density).ceil() as u32 * 2
}

/// The real stone's own half width in its shader's units: the website's
/// box of 0.8 rounded by 0.14. A half edge of the cube is this many.
pub const STONE_HALF: f32 = 0.94;

/// How far the stone's edges are bevelled, in half edges.
pub const BEV: f32 = 0.16;

/// One flat facet of the bevelled stone: its normal and its corners.
#[derive(Debug, Clone)]
pub struct FacetDef {
    pub n: V3,
    pub pts: Vec<V3>,
}

/// The bevelled stone: 6 faces, 12 edge strips, 8 corner triangles.
pub fn facets() -> Vec<FacetDef> {
    let a = 1.0 - BEV;
    let pt = |ax: [usize; 3], vals: [f32; 3]| {
        let mut p = [0.0; 3];
        for q in 0..3 {
            p[ax[q]] = vals[q];
        }
        p
    };
    let mut out = Vec::with_capacity(26);
    for i in 0..3 {
        for s in [-1.0f32, 1.0] {
            let (j, k) = ((i + 1) % 3, (i + 2) % 3);
            let mut n = [0.0; 3];
            n[i] = s;
            let pts = [[a, a], [a, -a], [-a, -a], [-a, a]]
                .iter()
                .map(|c| pt([i, j, k], [s, c[0], c[1]]))
                .collect();
            out.push(FacetDef { n, pts });
        }
    }
    let r2 = std::f32::consts::FRAC_1_SQRT_2;
    for i in 0..3 {
        let (j, k) = ((i + 1) % 3, (i + 2) % 3);
        for si in [-1.0f32, 1.0] {
            for sj in [-1.0f32, 1.0] {
                let mut n = [0.0; 3];
                n[i] = si * r2;
                n[j] = sj * r2;
                out.push(FacetDef {
                    n,
                    pts: vec![
                        pt([i, j, k], [si, sj * a, a]),
                        pt([i, j, k], [si, sj * a, -a]),
                        pt([i, j, k], [si * a, sj, -a]),
                        pt([i, j, k], [si * a, sj, a]),
                    ],
                });
            }
        }
    }
    let r3 = 1.0 / 3f32.sqrt();
    for sx in [-1.0f32, 1.0] {
        for sy in [-1.0f32, 1.0] {
            for sz in [-1.0f32, 1.0] {
                out.push(FacetDef {
                    n: [sx * r3, sy * r3, sz * r3],
                    pts: vec![
                        [sx, sy * a, sz * a],
                        [sx * a, sy, sz * a],
                        [sx * a, sy * a, sz],
                    ],
                });
            }
        }
    }
    out
}

/// The plain cube's corners, for the cage: x from bit 0, y 1, z 2.
pub fn corner(i: usize) -> V3 {
    let s = |bit: usize| if i & bit != 0 { 1.0 } else { -1.0 };
    [s(1), s(2), s(4)]
}

/// The cube's twelve edges, each with the two faces it joins, as indices
/// into [`FACES`].
pub fn edges() -> Vec<(usize, usize, usize, usize)> {
    let face = |ax: usize, s: f32| ax * 2 + if s > 0.0 { 0 } else { 1 };
    let mut out = Vec::with_capacity(12);
    for a in 0..8 {
        for b in a + 1..8 {
            let d = a ^ b;
            if d != 1 && d != 2 && d != 4 {
                continue;
            }
            let ax = match d {
                1 => 0,
                2 => 1,
                _ => 2,
            };
            let (o1, o2) = ((ax + 1) % 3, (ax + 2) % 3);
            let c = corner(a);
            out.push((a, b, face(o1, c[o1]), face(o2, c[o2])));
        }
    }
    out
}

/// The light, fixed to the viewer: up and to the left and a little in
/// front, as the website's key light rakes the stone. A turning stone's
/// facets brighten and darken as they come round.
pub fn key() -> V3 {
    let k = [-0.55f32, 0.85, 0.35];
    let l = dot(k, k).sqrt();
    [k[0] / l, k[1] / l, k[2] / l]
}

pub const BASALT_DARK: Rgb = [8.0, 9.0, 11.0];
pub const BASALT_LIGHT: Rgb = [84.0, 87.0, 97.0];

/// A facet's one flat colour from how squarely it meets the light: no
/// gradient, so the faces part by tone alone.
pub fn shade(n: V3) -> Rgb {
    let d = dot(n, key()).max(0.0);
    let t = 0.1 + 0.9 * d;
    mixc(BASALT_DARK, BASALT_LIGHT, t * t * 0.45 + t * 0.55)
}

/// The rim round the stone's outline: one pixel, a cool grey, so the dark
/// stone parts from a dark window behind it.
pub const RIM: Rgb = [0x35 as f32, 0x39 as f32, 0x43 as f32];

/// The convex hull, Andrew's walk, in the order the prototype makes it.
pub fn hull(pts: &[V2]) -> Vec<V2> {
    let mut p = pts.to_vec();
    p.sort_by(|a, b| a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1])));
    let cross = |o: V2, a: V2, b: V2| (a[0] - o[0]) * (b[1] - o[1]) - (a[1] - o[1]) * (b[0] - o[0]);
    let mut lo: Vec<V2> = Vec::new();
    let mut hi: Vec<V2> = Vec::new();
    for &q in &p {
        while lo.len() >= 2 && cross(lo[lo.len() - 2], lo[lo.len() - 1], q) <= 0.0 {
            lo.pop();
        }
        lo.push(q);
    }
    for &q in p.iter().rev() {
        while hi.len() >= 2 && cross(hi[hi.len() - 2], hi[hi.len() - 1], q) <= 0.0 {
            hi.pop();
        }
        hi.push(q);
    }
    hi.pop();
    lo.pop();
    lo.extend(hi);
    lo
}

/// Whether `p` lies inside the convex outline `poly`, either way round.
pub fn inside(poly: &[V2], p: V2) -> bool {
    if poly.len() < 3 {
        return false;
    }
    let mut sign = 0.0f32;
    for i in 0..poly.len() {
        let (a, b) = (poly[i], poly[(i + 1) % poly.len()]);
        let c = (b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0]);
        if c.abs() < 1e-9 {
            continue;
        }
        if sign == 0.0 {
            sign = c.signum();
        } else if c.signum() != sign {
            return false;
        }
    }
    true
}

// ---------------------------------------------------------------- state

/// What the Hireling is doing, as the cube shows it: the prototype's
/// states. The microphone is open whenever the orb is up and not muted,
/// so the cube at rest is listening.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Mood {
    #[default]
    Listening,
    /// A voice is heard: the level passed to [`Cube::advance`] drives it.
    Hearing,
    Thinking,
    Acting,
    /// Speaking: the level passed in is the voice's own.
    Speaking,
    Asking,
    /// The human is typing to it.
    Typing,
    Paused,
    Muted,
    Error,
}

impl Mood {
    pub const ALL: [Mood; 10] = [
        Mood::Listening,
        Mood::Hearing,
        Mood::Thinking,
        Mood::Acting,
        Mood::Speaking,
        Mood::Asking,
        Mood::Typing,
        Mood::Paused,
        Mood::Muted,
        Mood::Error,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Mood::Listening => "listening",
            Mood::Hearing => "hearing",
            Mood::Thinking => "thinking",
            Mood::Acting => "acting",
            Mood::Speaking => "speaking",
            Mood::Asking => "asking",
            Mood::Typing => "typing",
            Mood::Paused => "paused",
            Mood::Muted => "muted",
            Mood::Error => "error",
        }
    }

    /// Horadric's lamp colour for the state: the same lights the tiles
    /// and the Folio use, so blue is working, green done, amber waiting
    /// on you and red wrong everywhere. Muted keeps listening's blue, its
    /// runes dark.
    pub fn ink(self) -> Rgb {
        hex(match self {
            Mood::Listening | Mood::Hearing | Mood::Thinking | Mood::Typing | Mood::Muted => {
                0x3DB4FF
            }
            Mood::Acting => 0x3DD68C,
            Mood::Speaking => 0x9A9CFF,
            Mood::Asking => 0xFFB224,
            Mood::Paused => 0x6E6882,
            Mood::Error => 0xE5484D,
        })
    }
}

/// The cube's half edge at 100 percent, in DIPs: about 64 to 76 pixels
/// across on screen as it turns, big enough for its runes to read, small
/// enough to sit in a corner.
pub const HALF: f32 = 23.0;
/// The window round it, in DIPs, the prototype's crop: room for the fog
/// and the line, with the cube's middle `CUBE_Y` down and the line's
/// baseline `LINE_DY` under that.
pub const CROP_W: f32 = 168.0;
pub const CROP_H: f32 = 140.0;
pub const CUBE_Y: f32 = 60.0;
pub const LINE_DY: f32 = 58.0;

/// The base turn: once round in thirty seconds. At the corners of the
/// cube, eight pixels a second: alive, never busy.
pub const BASE_SPIN: f32 = TAU / 30.0;
/// Seen a little from above, as the website shows the stone, so its top
/// and two sides show at once and it reads as a cube.
pub const PITCH: f32 = 25.0 * PI / 180.0;
/// The pitch breathes two degrees either way every nine seconds, so even
/// a stopped cube is not a picture.
const PITCH_SWAY: f32 = 2.0 * PI / 180.0;
const PITCH_SWAY_S: f32 = 9.0;
/// Thinking tumbles the cube round the screen's own across axis once
/// every 2.6 seconds: the second axis, seen from across a room.
const TUMBLE: f32 = TAU / 2.6;
/// An action's snap: a quarter turn in this long, eased out past its end
/// and back, a click you can see.
const SNAP_DUR: f32 = 0.26;
/// Paused leans to one side: stopped, and plainly so.
const PAUSE_ROLL: f32 = 16.0 * PI / 180.0;

/// The simulation's fixed step. A frame is drawn at most this far behind
/// the time it is asked for, and the same events at the same times give
/// the same frame whatever the frame rate.
pub const STEP: f64 = 1.0 / 240.0;

/// The most of the past [`Cube::advance`] steps through.
const CATCH_UP: f64 = 60.0;

/// How long the text line takes to fade in or out.
const LINE_FADE: f32 = 0.25;

/// The fog drifts at this frame rate: it is soft and slow, and a faster
/// one would only cost.
pub const FOG_FPS: f32 = 15.0;

#[derive(Debug, Clone, Copy, PartialEq)]
struct Snap {
    from: f32,
    to: f32,
    t0: f64,
}

/// The story of the cube and where its simulation stands.
#[derive(Debug, Clone, PartialEq)]
pub struct Cube {
    mood: Mood,
    since: f64,
    clock: f64,
    // The pose, as the prototype's P.
    yaw: f32,
    spin: f32,
    pitch_x: f32,
    pitch: f32,
    roll: f32,
    tumble: f32,
    scale: f32,
    part: f32,
    snap: Option<Snap>,
    snaps: u32,
    /// The voice level, eased: quick to rise, slower to fall.
    level: f32,
    // The runes, as the prototype's R.
    col: Rgb,
    bright: f32,
    lit: f32,
    dim: f32,
    // The fog, as the prototype's FOG.
    fog_speed: f32,
    fog_alpha: f32,
    /// Fog time, kept as f64: its waves share no period to wrap it by.
    fog_t: f64,
    /// Held still: muted, or the machine saves its battery.
    fog_held: bool,
    line_on: bool,
    line_at: f64,
}

/// The diagonal (a corner toward the viewer) at or past `y` by a little.
fn diag_above(y: f32) -> f32 {
    FRAC_PI_4 + ((y + 0.15 - FRAC_PI_4) / FRAC_PI_2).ceil() * FRAC_PI_2
}
fn nearest_diag(y: f32) -> f32 {
    FRAC_PI_4 + ((y - FRAC_PI_4) / FRAC_PI_2).round() * FRAC_PI_2
}
/// Out past the end and back: the snap's overshoot.
fn back_out(t: f32) -> f32 {
    let s = 1.4;
    let t = t - 1.0;
    t * t * ((s + 1.0) * t + s) + 1.0
}

impl Cube {
    pub fn new(t: f64) -> Cube {
        Cube {
            mood: Mood::Listening,
            since: t,
            clock: t,
            yaw: 0.9,
            spin: BASE_SPIN,
            pitch_x: 0.0,
            pitch: PITCH,
            roll: 0.0,
            tumble: 0.0,
            scale: 1.0,
            part: 0.07,
            snap: None,
            snaps: 0,
            level: 0.0,
            col: Mood::Listening.ink(),
            bright: 0.55,
            lit: 1.0,
            dim: 0.4,
            fog_speed: 1.0,
            fog_alpha: 1.0,
            fog_t: 0.0,
            fog_held: false,
            line_on: false,
            line_at: t - f64::from(LINE_FADE),
        }
    }

    pub fn mood(&self) -> Mood {
        self.mood
    }

    /// The time the simulation stands at.
    pub fn clock(&self) -> f64 {
        self.clock
    }

    /// Goes over to `mood` from `t`; every part eases from where it is.
    pub fn set_mood(&mut self, mood: Mood, t: f64) {
        if mood == self.mood {
            return;
        }
        self.mood = mood;
        self.since = t;
        if mood != Mood::Acting {
            self.snap = None;
            self.snaps = 0;
        }
    }

    /// An action just happened, at `t`: a quarter turn, snapped. The first
    /// turns to a corner facing the viewer, each after a quarter on.
    pub fn act(&mut self, t: f64) {
        if self.mood != Mood::Acting {
            return;
        }
        let from = self.snap.map_or(self.yaw, |s| s.to);
        let to = if self.snaps == 0 {
            diag_above(self.yaw)
        } else {
            from + FRAC_PI_2
        };
        self.snap = Some(Snap {
            from: self.yaw,
            to,
            t0: t,
        });
        self.snaps += 1;
    }

    /// Holds the fog still, or lets it drift: still while muted or while
    /// the machine saves its battery, where a drifting haze is not worth
    /// a frame.
    pub fn hold_fog(&mut self, held: bool) {
        self.fog_held = held;
    }

    /// Whether a line of text shows under the cube, for its fade.
    pub fn set_line(&mut self, on: bool, t: f64) {
        if on == self.line_on {
            return;
        }
        let now = self.line_progress(t);
        self.line_on = on;
        // From where it is, so a quick off and on does not jump.
        let done = if on { now } else { 1.0 - now };
        self.line_at = t - f64::from(done * LINE_FADE);
    }

    /// How far the line's fade has come, 0 gone to 1 shown, at an even pace.
    fn line_progress(&self, t: f64) -> f32 {
        let k = clamp((t - self.line_at) as f32 / LINE_FADE, 0.0, 1.0);
        if self.line_on {
            k
        } else {
            1.0 - k
        }
    }

    fn line_alpha(&self, t: f64) -> f32 {
        sstep(0.0, 1.0, self.line_progress(t))
    }

    /// Runs the simulation up to `t` with `voice` the level heard, or
    /// spoken, 0 to 1, in fixed steps.
    pub fn advance(&mut self, t: f64, voice: f32) {
        // A clock far behind (the machine slept) would take a while to
        // catch up step by step, and nothing of it would be seen. A minute
        // is a few milliseconds of steps, and covers every shot.
        if t - self.clock > CATCH_UP {
            self.clock = t - CATCH_UP;
        }
        while self.clock + STEP <= t {
            self.clock += STEP;
            self.step(STEP as f32, voice);
        }
    }

    /// One step of the prototype's `step`.
    fn step(&mut self, dt: f32, voice: f32) {
        let now = self.clock;
        let k = self.mood;
        let e = (now - self.since) as f32;
        let l = match k {
            Mood::Hearing => voice,
            Mood::Speaking => 0.85 * voice + 0.1 * (voice > 0.0) as u8 as f32,
            _ => 0.0,
        };
        self.level = if l > self.level {
            ease(self.level, l, dt, 30.0)
        } else {
            ease(self.level, l, dt, 9.0)
        };
        let level = self.level;

        let (mut spin_t, mut roll_t, mut scale_t, mut part_t, mut pitch_t) =
            (BASE_SPIN, 0.0, 1.0, 0.07, 0.0);
        let mut hold_yaw = None;
        let (mut bright_t, mut lit_t, mut dim_t) = (0.55, 1.0, 0.4);
        let (mut fog_speed, mut fog_alpha) = (1.0, 1.0);
        match k {
            Mood::Listening => {}
            Mood::Hearing => {
                spin_t = BASE_SPIN + level * TAU / 3.0;
                scale_t = 1.0 + 0.06 * level;
                part_t = 0.07 + 0.22 * level;
                bright_t = 1.0;
                lit_t = level;
                dim_t = 0.45;
                fog_speed = 1.0 + 1.5 * level;
            }
            Mood::Thinking => {
                bright_t = 1.0;
                fog_speed = 2.2;
                fog_alpha = 1.15;
            }
            Mood::Acting => {
                spin_t = 0.0;
                bright_t = 0.75;
                fog_speed = 1.6;
            }
            Mood::Speaking => {
                spin_t = BASE_SPIN * 0.6;
                pitch_t = 0.12 * level;
                bright_t = 0.5 + 0.5 * level;
                fog_speed = 1.3;
            }
            Mood::Asking => {
                spin_t = 0.0;
                hold_yaw = Some(nearest_diag(self.yaw));
                bright_t = 0.6 + 0.4 * (0.5 + 0.5 * (TAU * e / 1.6).sin());
            }
            Mood::Typing => {
                spin_t = 0.0;
                hold_yaw = Some(nearest_diag(self.yaw));
                bright_t = 0.75;
            }
            Mood::Paused => {
                spin_t = 0.0;
                roll_t = PAUSE_ROLL;
                bright_t = 0.7;
                fog_speed = 0.25;
                fog_alpha = 0.8;
            }
            Mood::Muted => {
                spin_t = BASE_SPIN * 0.5;
                bright_t = 0.0;
                fog_speed = 0.6;
                fog_alpha = 0.6;
            }
            Mood::Error => {
                spin_t = 0.0;
                bright_t = 1.0;
                roll_t = if e < 1.2 {
                    0.12 * (-5.0 * e).exp() * (TAU * 7.0 * e).sin()
                } else {
                    0.0
                };
            }
        }

        if k == Mood::Acting {
            if let Some(s) = self.snap {
                let since = (now - s.t0) as f32;
                let st = clamp(since / SNAP_DUR, 0.0, 1.0);
                self.yaw = s.from + (s.to - s.from) * back_out(st);
                part_t = 0.07 + 0.16 * (-9.0 * since).exp();
                bright_t = 0.75 + 0.25 * (-5.0 * since).exp();
            }
            self.spin = 0.0;
        } else if let Some(h) = hold_yaw {
            self.yaw = ease(self.yaw, h, dt, 6.0);
            self.spin = 0.0;
        } else {
            let rate = if k == Mood::Hearing { 10.0 } else { 3.0 };
            self.spin = ease(self.spin, spin_t, dt, rate);
            self.yaw += self.spin * dt;
        }
        // Kept small, so a cube up for days turns as smoothly as on day one.
        if self.yaw.abs() > 64.0 * TAU {
            let wrap = (self.yaw / TAU).trunc() * TAU;
            self.yaw -= wrap;
            if let Some(s) = &mut self.snap {
                s.from -= wrap;
                s.to -= wrap;
            }
        }

        if k == Mood::Thinking {
            self.tumble += TUMBLE * dt;
        } else {
            // Finishes the turn it is in, then stops upright.
            let tgt = (self.tumble / TAU - 1e-6).ceil() * TAU;
            if self.tumble < tgt {
                self.tumble =
                    tgt.min(self.tumble + TUMBLE.min((tgt - self.tumble) * 4.0 + 0.4) * dt);
            }
        }
        if self.tumble > 64.0 * TAU {
            self.tumble -= (self.tumble / TAU).trunc() * TAU;
        }
        self.roll = if k == Mood::Error {
            roll_t
        } else {
            ease(self.roll, roll_t, dt, 6.0)
        };
        self.scale = ease(self.scale, scale_t, dt, 14.0);
        self.part = ease(
            self.part,
            part_t,
            dt,
            if k == Mood::Acting { 30.0 } else { 12.0 },
        );
        self.pitch_x = ease(self.pitch_x, pitch_t, dt, 12.0);
        let sway = ((now % f64::from(PITCH_SWAY_S)) as f32) * TAU / PITCH_SWAY_S;
        self.pitch = PITCH + self.pitch_x + sway.sin() * PITCH_SWAY;

        self.col = mixc(self.col, k.ink(), 1.0 - (-dt * 5.0).exp());
        let fast = matches!(k, Mood::Acting | Mood::Speaking);
        self.bright = ease(self.bright, bright_t, dt, if fast { 18.0 } else { 5.0 });
        self.lit = if k == Mood::Hearing {
            level
        } else {
            ease(self.lit, lit_t, dt, 6.0)
        };
        self.dim = ease(self.dim, dim_t, dt, 6.0);

        self.fog_speed = ease(self.fog_speed, fog_speed, dt, 1.5);
        self.fog_alpha = ease(self.fog_alpha, fog_alpha, dt, 1.5);
        if !self.fog_held {
            self.fog_t += f64::from(dt * self.fog_speed);
        }
    }

    /// The view: a point of the cube's space to the eye's (x right, y up,
    /// z toward the eye), the prototype's camera from the yaw and the
    /// pitch, then the tumble about the eye's across axis and the roll
    /// about its line of sight.
    fn view(&self) -> impl Fn(V3) -> V3 {
        let (cy, sy) = (self.yaw.cos(), self.yaw.sin());
        let (cp, sp) = (self.pitch.cos(), self.pitch.sin());
        let ro = [cp * sy, sp, -cp * cy];
        let fw = [-ro[0], -ro[1], -ro[2]];
        let rl = fw[2].hypot(fw[0]);
        let rt = [fw[2] / rl, 0.0, -fw[0] / rl];
        let up = [
            fw[1] * rt[2] - fw[2] * rt[1],
            fw[2] * rt[0] - fw[0] * rt[2],
            fw[0] * rt[1] - fw[1] * rt[0],
        ];
        let (ct, st) = (self.tumble.cos(), self.tumble.sin());
        let (cr, sr) = (self.roll.cos(), self.roll.sin());
        move |p: V3| {
            let x = dot(p, rt);
            let y = dot(p, up);
            let z = dot(p, ro);
            let y1 = y * ct - z * st;
            let z1 = y * st + z * ct;
            [x * cr - y1 * sr, x * sr + y1 * cr, z1]
        }
    }

    /// The same view as [`Cube::view`] as a matrix, row by row: the eye's
    /// x, y and z of a point `p` of the cube are each row dotted with
    /// `p`. The real stone's shader turns its rays by it.
    fn rotation(&self) -> [V3; 3] {
        let tv = self.view();
        let cols = [
            tv([1.0, 0.0, 0.0]),
            tv([0.0, 1.0, 0.0]),
            tv([0.0, 0.0, 1.0]),
        ];
        [0, 1, 2].map(|r| [cols[0][r], cols[1][r], cols[2][r]])
    }

    /// Everything to draw now, `treatment` the cube's build.
    pub fn frame(&self, treatment: Treatment) -> Frame {
        let tv = self.view();
        let faces: Vec<FaceView> = FACES
            .iter()
            .map(|f| {
                let n = tv(f.n);
                FaceView {
                    z: n[2],
                    n,
                    u: tv(f.u),
                    v: tv(f.v),
                    g: f.g,
                    col: shade(n),
                }
            })
            .collect();
        let all = facets();
        let mut shown = Vec::new();
        let mut pts = Vec::with_capacity(all.len() * 4);
        for f in &all {
            let n = tv(f.n);
            let p: Vec<V3> = f.pts.iter().map(|&p| tv(p)).collect();
            pts.extend(p.iter().map(|q| [q[0], q[1]]));
            if n[2] > 1e-4 {
                shown.push(Facet {
                    col: shade(n),
                    pts: p.iter().map(|q| [q[0], q[1]]).collect(),
                });
            }
        }
        let corners: Vec<V3> = (0..8).map(|i| tv(corner(i))).collect();
        let outline = match treatment {
            Treatment::Cage => hull(&corners.iter().map(|c| [c[0], c[1]]).collect::<Vec<_>>()),
            _ => hull(&pts),
        };
        Frame {
            treatment,
            rot: self.rotation(),
            scale: self.scale,
            part: self.part,
            faces,
            facets: shown,
            corners,
            outline,
            ink: Ink {
                col: self.col,
                bright: self.bright,
                lit: self.lit,
                dim: self.dim,
            },
            fog_t: self.fog_t,
            fog_alpha: self.fog_alpha,
            line: self.line_alpha(self.clock),
        }
    }

    /// How long the drawing may wait after now before what it shows has
    /// visibly changed, for a cube `px` device pixels to the half edge,
    /// with the fog on or not. None when nothing moves.
    ///
    /// Half a pixel is the step the eye takes for smooth at these sizes,
    /// with edges antialiased; one part in a hundred of a colour is under
    /// what shows. The fog drifts at [`FOG_FPS`] at most: soft and slow,
    /// a faster rate would only cost. So the calm turn draws about as
    /// often as the fog, sixteen times a second at 100 percent, and a
    /// tumble or a snap at the screen's rate.
    pub fn interval(&self, px: f32, fog: bool) -> Option<f32> {
        const H: f64 = 0.02;
        const STEP_PX: f32 = 0.5;
        const STEP_INK: f32 = 0.01;
        let mut later = self.clone();
        // Voice is not known ahead: the present level is assumed held.
        later.advance(self.clock + H, self.level);
        let a = self.frame(Treatment::Stone);
        let b = later.frame(Treatment::Stone);
        let moved = a
            .outline
            .iter()
            .zip(&b.outline)
            .map(|(p, q)| (p[0] - q[0]).hypot(p[1] - q[1]))
            .chain(
                a.faces
                    .iter()
                    .zip(&b.faces)
                    .map(|(p, q)| (p.n[0] - q.n[0]).hypot(p.n[1] - q.n[1])),
            )
            .fold(0.0f32, f32::max)
            .max((a.scale - b.scale).abs() * 1.7)
            .max((a.part - b.part).abs());
        let inked = (0..3)
            .map(|i| (a.ink.col[i] - b.ink.col[i]).abs() / 255.0)
            .fold(0.0f32, f32::max)
            .max((a.ink.bright - b.ink.bright).abs())
            .max((a.ink.lit - b.ink.lit).abs())
            .max((a.ink.dim - b.ink.dim).abs())
            .max((a.line - b.line).abs())
            .max((a.fog_alpha - b.fog_alpha).abs() * 0.4);
        let h = H as f32;
        let geo = moved * px / h;
        let ink = inked / h;
        let by_geo = (geo > 0.02).then(|| STEP_PX / geo);
        let by_ink = (ink > 1e-3).then(|| STEP_INK / ink);
        let by_fog = (fog && !self.fog_held && self.fog_speed > 0.0).then_some(1.0 / FOG_FPS);
        [by_geo, by_ink, by_fog]
            .into_iter()
            .flatten()
            .reduce(f32::min)
    }
}

/// A face of the cube in the eye's space.
#[derive(Debug, Clone, PartialEq)]
pub struct FaceView {
    /// How squarely it faces the eye: above zero it is seen.
    pub z: f32,
    pub n: V3,
    pub u: V3,
    pub v: V3,
    /// Which of [`GLYPHS`] is cut in it.
    pub g: usize,
    pub col: Rgb,
}

impl FaceView {
    /// The affine map, in Direct2D's 3x2 order (m11 m12 m21 m22 dx dy),
    /// taking a point of the rune's glyph space (-1 to 1, y up) to the
    /// screen in half edges about the cube's middle, y down, with the face
    /// pushed `push` half edges out (1 for its own plane).
    pub fn glyph_matrix(&self, push: f32) -> [f32; 6] {
        let s = GLYPH_S;
        [
            self.u[0] * s,
            -self.u[1] * s,
            self.v[0] * s,
            -self.v[1] * s,
            self.n[0] * push,
            -self.n[1] * push,
        ]
    }

    /// How much a rune on this face shows, by how edge on it is.
    pub fn rune_vis(&self) -> f32 {
        sstep(0.06, 0.35, self.z)
    }
}

/// Maps a point through a 3x2 matrix.
pub fn apply(m: &[f32; 6], p: V2) -> V2 {
    [
        p[0] * m[0] + p[1] * m[2] + m[4],
        p[0] * m[1] + p[1] * m[3] + m[5],
    ]
}

/// A flat facet of the stone facing the eye, in the eye's x and y (y up).
#[derive(Debug, Clone, PartialEq)]
pub struct Facet {
    pub col: Rgb,
    pub pts: Vec<V2>,
}

/// How the runes burn now.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Ink {
    pub col: Rgb,
    pub bright: f32,
    /// How many of a rune's strokes are lit, as a part: hearing lights
    /// them one by one with the voice.
    pub lit: f32,
    /// How bright an unlit stroke is, as a part of a lit one.
    pub dim: f32,
}

impl Ink {
    /// The brightness of stroke `i` of `n`.
    pub fn stroke(&self, i: usize, n: usize) -> f32 {
        let lit = clamp(self.lit * n as f32 - i as f32, 0.0, 1.0);
        self.bright * (self.dim + (1.0 - self.dim) * lit)
    }

    /// Every stroke's brightness, glyph by glyph as [`GLYPHS`] numbers
    /// them, five a glyph: the real stone's shader table, where a rune of
    /// four strokes repeats its last, as the website's does.
    pub fn strokes(&self) -> [[f32; STROKES]; 6] {
        let mut out = [[0.0; STROKES]; 6];
        for (g, row) in out.iter_mut().enumerate() {
            let n = GLYPHS[g].len();
            for (i, b) in row.iter_mut().enumerate() {
                *b = self.stroke(i.min(n - 1), n);
            }
        }
        out
    }

    /// The dark cut a stroke sits in, and its bright core, on a face of
    /// colour `face` showing `vis`, at brightness `br`. Muted, both stay
    /// the stone's own dark: a rune cut, not lit.
    pub fn cut(&self, face: Rgb, vis: f32, br: f32) -> (Rgb, Rgb) {
        let dead_cut = [4.0, 4.0, 5.0];
        let dead_core = mixc(face, [0.0; 3], 0.35);
        let cut = mixc(
            mixc(dead_cut, face, 1.0 - vis),
            mixc(self.col, [0.0; 3], 0.5),
            br,
        );
        let core = mixc(
            mixc(dead_core, face, 1.0 - vis),
            mixc(self.col, [255.0; 3], 0.12 * br),
            br,
        );
        (cut, core)
    }
}

/// One frame of the cube, in half edges about its middle, y up.
#[derive(Debug, Clone, PartialEq)]
pub struct Frame {
    pub treatment: Treatment,
    /// The view as a matrix, row by row: eye x, y, z of a point of the
    /// cube are each row dotted with it.
    pub rot: [V3; 3],
    /// The cube's size, 1 at rest; a voice swells it.
    pub scale: f32,
    /// How far apart the shards stand.
    pub part: f32,
    /// All six faces, in [`FACES`] order; those with `z` above 0 are seen.
    pub faces: Vec<FaceView>,
    /// The stone's facets that face the eye.
    pub facets: Vec<Facet>,
    pub corners: Vec<V3>,
    /// The outline round all of it: what takes the mouse.
    pub outline: Vec<V2>,
    pub ink: Ink,
    pub fog_t: f64,
    pub fog_alpha: f32,
    /// The text line's opacity.
    pub line: f32,
}

/// Stroke widths, in DIPs at 100 percent: the dark cut and its core.
pub const CUT_W: f32 = 2.4;
pub const CORE_W: f32 = 1.05;

/// The text line's ink: its own lines (what it does or says) take a little
/// of the runes' colour, what it heard does not. Light over a dark window,
/// dark over a light one.
pub fn line_ink(dark_under: bool, own: bool, col: Rgb) -> Rgb {
    let base = if dark_under {
        [138.0, 142.0, 152.0]
    } else {
        [52.0, 55.0, 62.0]
    };
    if own {
        mixc(base, col, if dark_under { 0.45 } else { 0.3 })
    } else {
        base
    }
}

/// The hint's ink, quieter than a line.
pub fn hint_ink(dark_under: bool) -> Rgb {
    if dark_under {
        [91.0, 95.0, 104.0]
    } else {
        [110.0, 114.0, 122.0]
    }
}

/// Whether a backdrop of mean brightness `luma` (0 to 255, Rec. 709) is
/// dark, for the line's ink.
pub fn dark_under(luma: f32) -> bool {
    luma < 128.0
}

/// The most characters the line holds: the crop is 168 DIPs and the line's
/// monospaced face takes about 6.4 a character, and what spills past the
/// crop is cut off by the window's edge, mid letter.
pub const LINE_CHARS: usize = 24;

/// What the Hireling does or says, as the line shows it: its first
/// sentence, then as many whole words as fit, an ellipsis saying more was
/// cut. The voice says the rest.
pub fn said_line(text: &str) -> String {
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let first = [". ", "! ", "? "]
        .iter()
        .filter_map(|end| text.find(end).map(|i| i + 1))
        .min()
        .map_or(text.as_str(), |i| &text[..i]);
    let first = first.strip_suffix('.').unwrap_or(first);
    if first.chars().count() <= LINE_CHARS {
        return first.to_string();
    }
    let mut kept = String::new();
    for word in first.split(' ') {
        let more = kept.chars().count() + usize::from(!kept.is_empty()) + word.chars().count();
        if more + 1 > LINE_CHARS {
            break;
        }
        if !kept.is_empty() {
            kept.push(' ');
        }
        kept.push_str(word);
    }
    if kept.is_empty() {
        kept = first.chars().take(LINE_CHARS - 1).collect();
    }
    let kept = kept.trim_end_matches([',', ';', ':']);
    format!("{kept}…")
}

/// Words being heard, as the line shows them: the newest that fit, from
/// a word's start, since the newest are what the human looks for.
pub fn heard_line(text: &str) -> String {
    tail(
        &text.split_whitespace().collect::<Vec<_>>().join(" "),
        LINE_CHARS,
    )
}

/// The end of `text` in at most `most` characters, from a word's start
/// when one is in reach, an ellipsis before it when cut.
pub fn tail(text: &str, most: usize) -> String {
    let n = text.chars().count();
    if n <= most {
        return text.to_string();
    }
    let cut: String = text.chars().skip(n - (most - 1)).collect();
    let from_word = match cut.find(' ') {
        Some(i) if i + 1 < cut.len() => &cut[i + 1..],
        _ => cut.as_str(),
    };
    format!("…{from_word}")
}

// ---------------------------------------------------------------- fog

/// One fog sprite: its middle in half edges from the cube's (y up), how
/// far it orbits and how fast, its width in half edges, its turn a unit
/// of fog time, its opacity and its phase.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sprite {
    pub back: bool,
    pub ox: f32,
    pub oy: f32,
    pub orbit: f32,
    pub w: f32,
    pub size: f32,
    pub rot: f32,
    pub a: f32,
    pub ph: f32,
}

// The table below reads as one row per sprite only with positional
// arguments; the fields are named once, in `Sprite`, right above.
#[allow(clippy::too_many_arguments)]
const fn sprite(
    back: bool,
    ox: f32,
    oy: f32,
    orbit: f32,
    w: f32,
    size: f32,
    rot: f32,
    a: f32,
    ph: f32,
) -> Sprite {
    Sprite {
        back,
        ox,
        oy,
        orbit,
        w,
        size,
        rot,
        a,
        ph,
    }
}

/// Four large sprites behind the cube and three fainter ones in front,
/// low at its foot as the website's fog banks.
pub const SPRITES: [Sprite; 7] = [
    sprite(true, -0.7, 0.1, 0.5, 0.09, 4.2, 0.06, 0.40, 0.0),
    sprite(true, 0.8, -0.2, 0.6, -0.07, 3.8, -0.09, 0.36, 1.7),
    sprite(true, 0.1, 0.6, 0.4, 0.11, 3.4, 0.12, 0.30, 3.1),
    sprite(true, -0.2, -0.5, 0.7, -0.05, 4.4, -0.05, 0.34, 4.4),
    sprite(false, -0.9, -1.15, 0.6, 0.08, 3.0, 0.1, 0.16, 0.9),
    sprite(false, 0.7, -1.25, 0.5, -0.1, 2.8, -0.08, 0.14, 2.6),
    sprite(false, 0.0, -1.4, 0.7, 0.06, 3.4, 0.05, 0.12, 5.2),
];

/// A sprite placed: middle (half edges, y up), width (half edges), turn
/// (radians) and opacity.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Placed {
    pub at: V2,
    pub width: f32,
    pub angle: f32,
    pub alpha: f32,
}

/// Over a light window the fog reads as a grey smudge: the back sprites
/// thin as the backdrop's brightness (0 to 255) rises, to this part.
const FOG_ON_LIGHT: f32 = 0.35;

/// How thick the fog is, over the sprites' own opacities above: the one
/// knob for its amount. Raised from 1 on 2026-12-15, "please make the
/// smoke a little more prominent": in the stills it was hardly there.
pub const FOG_STRENGTH: f32 = 1.8;
/// How much larger each wisp is than the sprites above say, raised with
/// the strength so the fog reads as denser, not only darker.
pub const FOG_GROW: f32 = 1.15;

/// Where sprite `s` is at fog time `t`, `alpha` the fog's opacity now and
/// `luma` the backdrop's mean brightness.
pub fn place(s: &Sprite, t: f64, alpha: f32, luma: f32) -> Placed {
    place_with(s, t, alpha, luma, FOG_STRENGTH, FOG_GROW)
}

/// [`place`] with the fog's strength and growth given, for a shot that
/// shows the fog as it was beside the fog as it is.
pub fn place_with(s: &Sprite, t: f64, alpha: f32, luma: f32, strength: f32, grow: f32) -> Placed {
    // In f64 until each wave's sine: fog time grows without bound.
    let wave = |k: f32, ph: f32| (t * f64::from(k) + f64::from(ph)).sin() as f32;
    let ang = f64::from(s.ph) + t * f64::from(s.w * 2.4);
    let x = s.ox + ang.cos() as f32 * s.orbit;
    let y = s.oy + (ang * 0.8).sin() as f32 * s.orbit * 0.5 + wave(0.2, s.ph) * 0.15;
    let width = s.size * grow * (1.0 + 0.08 * wave(0.3, s.ph));
    let light = if s.back {
        1.0 - (1.0 - FOG_ON_LIGHT) * sstep(90.0, 200.0, luma)
    } else {
        1.0
    };
    let a = s.a * strength * alpha * (0.7 + 0.3 * wave(0.45, s.ph * 2.0)) * light;
    Placed {
        at: [x, y],
        width,
        angle: (f64::from(s.ph) + t * f64::from(s.rot)).rem_euclid(std::f64::consts::TAU) as f32,
        alpha: clamp(a, 0.0, 1.0),
    }
}

/// The fog sprite's side in pixels.
pub const FOG_PX: usize = 128;
/// The fog's colour: a grey a little blue, so it is smoke, not shadow.
/// Lifted from 58, 61, 70 with [`FOG_STRENGTH`]: over a dark terminal a
/// darker smoke could hardly show however thick it was.
pub const FOG_RGB: Rgb = [70.0, 74.0, 84.0];

/// The prototype's hash: `fract(sin(n 127.1 + 311.7) 43758.5453)`, in f64
/// as JavaScript has it, so the sprite is the same pixel for pixel.
fn hash(n: f64) -> f64 {
    let x = (n * 127.1 + 311.7).sin() * 43758.5453;
    x - x.floor()
}

/// The sprite's opacity, row by row: soft noise in a falloff that is
/// nothing at its rim, so no edge shows over any window.
pub fn fog_sprite() -> Vec<f32> {
    let n = FOG_PX;
    let vn = |x: f64, y: f64| {
        let (ix, iy) = (x.floor(), y.floor());
        let (mut fx, mut fy) = (x - ix, y - iy);
        fx = fx * fx * (3.0 - 2.0 * fx);
        fy = fy * fy * (3.0 - 2.0 * fy);
        let hh = |a: f64, b: f64| hash(a * 57.3 + b * 113.1 + 7.0);
        (hh(ix, iy) * (1.0 - fx) + hh(ix + 1.0, iy) * fx) * (1.0 - fy)
            + (hh(ix, iy + 1.0) * (1.0 - fx) + hh(ix + 1.0, iy + 1.0) * fx) * fy
    };
    let mut out = Vec::with_capacity(n * n);
    for y in 0..n {
        for x in 0..n {
            let u = x as f64 / n as f64 * 2.0 - 1.0;
            let v = y as f64 / n as f64 * 2.0 - 1.0;
            let r = u.hypot(v);
            let (mut sum, mut a, mut f) = (0.0, 0.5, 3.0);
            for _ in 0..4 {
                sum += a * vn(u * f + 11.0, v * f + 3.0);
                a *= 0.5;
                f *= 2.05;
            }
            let fall = (1.0 - r).clamp(0.0, 1.0).powf(1.6);
            out.push((fall * f64::from(sstep(0.28, 0.78, sum as f32))) as f32);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near(a: f32, b: f32, eps: f32) -> bool {
        (a - b).abs() <= eps
    }

    fn at(mood: Mood, t: f64) -> Cube {
        let mut c = Cube::new(0.0);
        c.set_mood(mood, 0.0);
        c.advance(t, 0.0);
        c
    }

    #[test]
    fn the_line_says_the_first_sentence_in_whole_words_that_fit() {
        assert_eq!(said_line("On it."), "On it");
        assert_eq!(
            said_line("Stopped. Nothing more is done until you say."),
            "Stopped"
        );
        assert_eq!(
            said_line("Drafted the reply for Thursday at ten"),
            "Drafted the reply for…"
        );
        assert_eq!(said_line("clicking reply"), "clicking reply");
        for s in [
            "That did not finish: the window went away before it could be read",
            "Paused, since you took the mouse or keys. Say go on to carry on.",
            "Supercalifragilisticexpialidocious-and-more",
        ] {
            let l = said_line(s);
            assert!(l.chars().count() <= LINE_CHARS, "{l}");
            assert!(l.ends_with('…'), "{l}");
        }
        assert_eq!(
            said_line("Paused, since you took the mouse"),
            "Paused, since you took…"
        );
    }

    #[test]
    fn the_line_shows_the_newest_words_heard() {
        assert_eq!(heard_line("move it to friday"), "move it to friday");
        let l = heard_line("please move the meeting with acme to friday at ten");
        assert!(l.chars().count() <= LINE_CHARS, "{l}");
        assert!(l.ends_with("friday at ten"));
        assert!(l.starts_with('…'));
        // From a word's start, never half a word.
        assert_eq!(l, "…acme to friday at ten");
    }

    #[test]
    fn the_stone_has_twenty_six_facets_all_facing_outward() {
        let f = facets();
        assert_eq!(f.len(), 26);
        for facet in &f {
            let mid = facet
                .pts
                .iter()
                .fold([0.0; 3], |m, p| [m[0] + p[0], m[1] + p[1], m[2] + p[2]]);
            assert!(dot(mid, facet.n) > 0.0);
            // Flat: every corner the same distance along the normal.
            let d0 = dot(facet.pts[0], facet.n);
            assert!(facet.pts.iter().all(|p| near(dot(*p, facet.n), d0, 1e-5)));
        }
        assert_eq!(edges().len(), 12);
    }

    #[test]
    fn the_view_turns_without_stretching() {
        let c = at(Mood::Thinking, 1.3);
        let tv = c.view();
        for i in 0..8 {
            let p = tv(corner(i));
            assert!(near(dot(p, p), 3.0, 1e-4));
        }
    }

    #[test]
    fn at_most_three_faces_show_and_the_top_is_lit_brightest() {
        for t in [0.0, 1.0, 2.5, 7.0] {
            let f = at(Mood::Listening, t).frame(Treatment::Stone);
            assert!(f.faces.iter().filter(|x| x.z > 1e-4).count() <= 3);
        }
        let f = at(Mood::Listening, 0.0).frame(Treatment::Stone);
        let top = &f.faces[2];
        assert!(top.z > 0.0);
        assert!(f
            .faces
            .iter()
            .filter(|x| x.z > 0.0)
            .all(|x| x.col[0] <= top.col[0]));
    }

    #[test]
    fn a_glyph_matrix_lands_a_rune_on_its_face() {
        let f = at(Mood::Listening, 2.0).frame(Treatment::Stone);
        for face in f.faces.iter().filter(|x| x.z > 0.1) {
            let m = face.glyph_matrix(1.0);
            // The middle of glyph space is the middle of the face.
            let mid = apply(&m, [0.0, 0.0]);
            assert!(near(mid[0], face.n[0], 1e-6) && near(mid[1], -face.n[1], 1e-6));
            // A glyph's corner lies on the face's plane, inside its square.
            let c = apply(&m, [1.0, 1.0]);
            let want = [
                face.n[0] + (face.u[0] + face.v[0]) * GLYPH_S,
                -(face.n[1] + (face.u[1] + face.v[1]) * GLYPH_S),
            ];
            assert!(near(c[0], want[0], 1e-5) && near(c[1], want[1], 1e-5));
        }
    }

    #[test]
    fn the_outline_holds_the_cube_and_nothing_beside_it() {
        let f = at(Mood::Listening, 0.0).frame(Treatment::Stone);
        assert!(inside(&f.outline, [0.0, 0.0]));
        assert!(!inside(&f.outline, [2.0, 0.0]));
        for x in &f.facets {
            for p in &x.pts {
                assert!(inside(&f.outline, [p[0] * 0.98, p[1] * 0.98]));
            }
        }
    }

    #[test]
    fn the_same_story_gives_the_same_frame_however_often_it_was_drawn() {
        let mut once = Cube::new(0.0);
        once.set_mood(Mood::Thinking, 0.0);
        once.advance(3.0, 0.0);
        let mut often = Cube::new(0.0);
        often.set_mood(Mood::Thinking, 0.0);
        let mut t: f64 = 0.0;
        while t < 3.0 {
            t += 0.016_7;
            often.advance(t.min(3.0), 0.0);
        }
        often.advance(3.0, 0.0);
        assert_eq!(once.frame(Treatment::Stone), often.frame(Treatment::Stone));
    }

    #[test]
    fn an_action_snaps_a_quarter_turn_in_a_quarter_second() {
        let mut c = at(Mood::Acting, 1.0);
        c.act(1.0);
        c.advance(1.5, 0.0);
        let first = c.yaw;
        assert!(
            near((first - FRAC_PI_4).rem_euclid(FRAC_PI_2), 0.0, 1e-4)
                || near((first - FRAC_PI_4).rem_euclid(FRAC_PI_2), FRAC_PI_2, 1e-4)
        );
        c.act(1.5);
        c.advance(1.5 + f64::from(SNAP_DUR) / 2.0, 0.0);
        // Halfway through, it is partway there, eased out.
        assert!(c.yaw > first && c.yaw < first + FRAC_PI_2 * 1.2);
        c.advance(2.0, 0.0);
        assert!(near(c.yaw, first + FRAC_PI_2, 1e-4));
    }

    #[test]
    fn thinking_tumbles_and_stops_upright_after() {
        let mut c = at(Mood::Thinking, 1.0);
        assert!(c.tumble > 1.0);
        c.set_mood(Mood::Listening, 1.0);
        c.advance(4.0, 0.0);
        assert!(near(c.tumble.rem_euclid(TAU), 0.0, 1e-4));
    }

    #[test]
    fn hearing_swells_with_the_voice_and_lights_strokes_by_level() {
        let mut c = Cube::new(0.0);
        c.set_mood(Mood::Hearing, 0.0);
        c.advance(1.0, 1.0);
        let loud = c.frame(Treatment::Stone);
        assert!(loud.scale > 1.04);
        assert!(loud.ink.stroke(3, 4) > 0.9);
        c.advance(3.0, 0.0);
        let quiet = c.frame(Treatment::Stone);
        assert!(quiet.ink.stroke(3, 4) < 0.5);
    }

    #[test]
    fn muted_runes_go_dark_and_paused_leans() {
        let m = at(Mood::Muted, 3.0).frame(Treatment::Stone);
        assert!(m.ink.bright < 0.01);
        let p = at(Mood::Paused, 3.0);
        assert!(near(p.roll, PAUSE_ROLL, 1e-3));
    }

    #[test]
    fn a_dark_cut_stays_dark_when_unlit() {
        let ink = Ink {
            col: Mood::Listening.ink(),
            bright: 0.0,
            lit: 1.0,
            dim: 0.4,
        };
        let (cut, core) = ink.cut(shade([0.0, 1.0, 0.0]), 1.0, 0.0);
        assert_eq!(cut, [4.0, 4.0, 5.0]);
        assert!(core[0] < 60.0);
    }

    #[test]
    fn listening_draws_about_as_often_as_the_fog_and_thinking_every_frame() {
        let c = at(Mood::Listening, 5.0);
        let idle = c.interval(HALF, true).unwrap();
        assert!(near(idle, 1.0 / FOG_FPS, 0.02), "{idle}");
        let calm = c.interval(HALF, false).unwrap();
        assert!((0.03..0.2).contains(&calm), "{calm}");
        let busy = at(Mood::Thinking, 5.0).interval(HALF, false).unwrap();
        assert!(busy < 1.0 / 60.0, "{busy}");
    }

    #[test]
    fn held_fog_stands_still() {
        let mut c = Cube::new(0.0);
        c.hold_fog(true);
        c.advance(5.0, 0.0);
        assert_eq!(c.frame(Treatment::Stone).fog_t, 0.0);
    }

    #[test]
    fn the_line_fades_in_and_out_from_where_it_is() {
        let mut c = Cube::new(0.0);
        c.set_line(true, 0.0);
        c.advance(0.1, 0.0);
        let mid = c.frame(Treatment::Stone).line;
        assert!(mid > 0.0 && mid < 1.0);
        c.set_line(false, c.clock());
        assert!(near(c.frame(Treatment::Stone).line, mid, 1e-5));
        c.advance(1.0, 0.0);
        assert_eq!(c.frame(Treatment::Stone).line, 0.0);
    }

    #[test]
    fn the_fog_sprite_is_nothing_at_its_rim() {
        let s = fog_sprite();
        let n = FOG_PX;
        for i in 0..n {
            assert_eq!(s[i], 0.0);
            assert_eq!(s[i * n], 0.0);
        }
        assert!(s.iter().cloned().fold(0.0, f32::max) > 0.3);
    }

    #[test]
    fn back_fog_thins_over_a_light_window_and_front_fog_does_not() {
        let back = &SPRITES[0];
        let front = &SPRITES[5];
        assert!(place(back, 1.0, 1.0, 240.0).alpha < place(back, 1.0, 1.0, 20.0).alpha * 0.5);
        assert_eq!(
            place(front, 1.0, 1.0, 240.0).alpha,
            place(front, 1.0, 1.0, 20.0).alpha
        );
    }

    #[test]
    fn the_rotation_is_the_view_as_a_matrix() {
        for (mood, t) in [
            (Mood::Thinking, 1.3),
            (Mood::Paused, 2.0),
            (Mood::Error, 0.4),
        ] {
            let c = at(mood, t);
            let tv = c.view();
            let r = c.frame(Treatment::Stone).rot;
            for i in 0..8 {
                let p = corner(i);
                let want = tv(p);
                for k in 0..3 {
                    assert!(near(dot(r[k], p), want[k], 1e-5));
                }
            }
            // Orthonormal, so the shader's rays may be turned back by its
            // transpose.
            for a in 0..3 {
                for b in 0..3 {
                    let want = if a == b { 1.0 } else { 0.0 };
                    assert!(near(dot(r[a], r[b]), want, 1e-5));
                }
            }
        }
    }

    #[test]
    fn the_stroke_table_matches_the_strokes_and_repeats_a_short_runes_last() {
        let ink = Ink {
            col: Mood::Hearing.ink(),
            bright: 1.0,
            lit: 0.5,
            dim: 0.4,
        };
        let table = ink.strokes();
        for (g, glyph) in GLYPHS.iter().enumerate() {
            let n = glyph.len();
            let row = &table[g];
            for (i, got) in row[..n].iter().enumerate() {
                assert_eq!(got, &ink.stroke(i, n));
            }
            for got in &row[n..STROKES] {
                assert_eq!(got, &row[n - 1]);
            }
        }
        // Half lit: the first strokes burn, the last are dim.
        assert!(table[0][0] > 0.99 && table[0][3] < 0.5);
    }

    #[test]
    fn the_real_stone_only_on_a_real_card_with_its_shader_and_no_saver() {
        assert_eq!(Look::choose(false, false, true, Shader::Ready), Look::Real);
        assert_eq!(Look::choose(true, false, true, Shader::Ready), Look::Flat);
        assert_eq!(Look::choose(false, true, true, Shader::Ready), Look::Flat);
        assert_eq!(Look::choose(false, false, false, Shader::Ready), Look::Flat);
        assert_eq!(
            Look::choose(false, false, true, Shader::Pending),
            Look::Flat
        );
        assert_eq!(Look::choose(false, false, true, Shader::Failed), Look::Flat);
    }

    #[test]
    fn the_stone_picture_holds_the_cube_at_its_fullest() {
        for density in [1.0, 1.25, 1.5, 2.0, 3.0] {
            let side = stone_side(density);
            assert_eq!(side % 2, 0);
            // A corner at the voice's swell, in device pixels from the middle.
            let reach = 3f32.sqrt() * 1.06 * HALF * density;
            assert!(reach + 1.0 < side as f32 / 2.0, "{density}");
        }
        let mut c = Cube::new(0.0);
        c.set_mood(Mood::Hearing, 0.0);
        c.advance(2.0, 1.0);
        assert!(c.frame(Treatment::Stone).scale <= 1.06 + 1e-4);
    }

    #[test]
    fn the_fog_strength_raises_every_wisp_alike() {
        for s in &SPRITES {
            let was = place_with(s, 2.0, 1.0, 20.0, 1.0, 1.0);
            let now = place(s, 2.0, 1.0, 20.0);
            assert!(near(now.alpha, (was.alpha * FOG_STRENGTH).min(1.0), 1e-5));
            assert!(near(now.width, was.width * FOG_GROW, 1e-4));
            // Still soft: no wisp opaque.
            assert!(now.alpha < 0.8);
        }
    }

    #[test]
    fn hull_and_inside_agree_on_a_square() {
        let h = hull(&[[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0], [0.5, 0.5]]);
        assert_eq!(h.len(), 4);
        assert!(inside(&h, [0.5, 0.5]));
        assert!(!inside(&h, [1.5, 0.5]));
    }
}
