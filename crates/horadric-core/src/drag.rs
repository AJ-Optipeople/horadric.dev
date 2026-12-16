//! A drag of the mouse for the input tools (`desk_drag`, `remote_drag`,
//! `takeover_drag`): press at a point, glide through the others, let go.
//! Drag and drop is one stroke from one point to another; a drawing in
//! Paint is strokes through many points. The tools differ in how they
//! send it, so what a drag is, how it is read from a call and the moves
//! it glides through are here.

use serde_json::{json, Value};

use crate::remote::{batch_body, whole};

/// A point in the pixels of whichever screen or window the tool aims at.
pub type Point = (i32, i32);

/// The most pixels between two moves of a glide, either way. A program
/// such as Paint joins the moves it hears with straight lines, and a drop
/// target that hears one jump sees no drag over it.
pub const STEP: i32 = 12;

/// The fewest moves from one point to another in a plain drag: drag and
/// drop starts only once the pointer has moved past a few pixels while
/// pressed, and the target must see it arrive.
pub const DRAG_MOVES: usize = 8;

/// The most strokes, points given and moves glided through in one call.
/// A glide is about ten milliseconds a move, so the moves are the time
/// the call takes: half a minute at most.
pub const STROKES_MOST: usize = 100;
pub const POINTS_MOST: usize = 2000;
pub const MOVES_MOST: usize = 3000;

/// The pause between two moves. Windows merges the moves a program has
/// not read yet into the last one, so moves sent back to back reach it
/// as a single jump and a curve comes out a straight line.
pub const MOVE_MS: u64 = 10;

/// Held still after the press before moving, so the program has taken
/// the press before the pointer leaves the spot.
pub const PRESS_MS: u64 = 50;

/// Held still at the last point before letting go, so a drop target
/// under it has seen the pointer arrive.
pub const DROP_MS: u64 = 100;

/// One call's drag: its strokes as given, the button and the modifier
/// keys held throughout each stroke.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Drag {
    pub strokes: Vec<Vec<Point>>,
    /// left, right or middle.
    pub button: &'static str,
    /// Each modifier's virtual key and name.
    pub hold: Vec<(u16, &'static str)>,
    /// Given as from and to, so it is said as a drag and glides through
    /// at least [`DRAG_MOVES`].
    plain: bool,
}

/// A point of a call: `[x, y]` or `{"x": x, "y": y}`, any numbers,
/// rounded as a click's are.
fn point(v: &Value, what: &str) -> Result<Point, String> {
    let (x, y) = match v {
        Value::Array(xy) if xy.len() == 2 => (whole(&xy[0]), whole(&xy[1])),
        Value::Object(_) => (v.get("x").and_then(whole), v.get("y").and_then(whole)),
        _ => (None, None),
    };
    match (x, y) {
        (Some(x), Some(y)) if x >= 0 && y >= 0 => Ok((x, y)),
        (Some(_), Some(_)) => Err(format!(
            "{what} is off the top or left edge: no point is negative"
        )),
        _ => Err(format!("{what} is a point: [x, y] in pixels")),
    }
}

/// The modifier keys `hold` names, such as Shift or Ctrl+Shift.
fn modifiers(hold: Option<&Value>) -> Result<Vec<(u16, &'static str)>, String> {
    let text = match hold {
        None | Some(Value::Null) => return Ok(Vec::new()),
        Some(Value::String(s)) => s,
        Some(_) => return Err("hold is text: Shift, Ctrl, Alt, or some joined by +".into()),
    };
    let mut out: Vec<(u16, &'static str)> = Vec::new();
    for word in text.split('+').map(str::trim).filter(|w| !w.is_empty()) {
        let key = match word.to_lowercase().as_str() {
            "shift" => (0x10, "Shift"),
            "ctrl" | "control" => (0x11, "Ctrl"),
            "alt" => (0x12, "Alt"),
            _ => {
                return Err(format!(
                    "hold is Shift, Ctrl or Alt, or some joined by +, not {word:?}"
                ))
            }
        };
        if !out.contains(&key) {
            out.push(key);
        }
    }
    Ok(out)
}

impl Drag {
    /// Reads a drag tool's arguments, or says what is wrong with them:
    /// `from` and `to` for a drag, or `strokes` for a drawing, with
    /// `button` and `hold`.
    pub fn parse(args: &Value) -> Result<Drag, String> {
        let button = match args.get("button").and_then(Value::as_str).unwrap_or("left") {
            "left" => "left",
            "right" => "right",
            "middle" => "middle",
            other => return Err(format!("button is left, right or middle, not {other:?}")),
        };
        let hold = modifiers(args.get("hold"))?;
        let given = |k: &str| args.get(k).is_some_and(|v| !v.is_null());
        let (strokes, plain) = match (given("from") || given("to"), given("strokes")) {
            (true, true) => {
                return Err("say from and to for a drag, or strokes for a drawing, not both".into())
            }
            (false, false) => {
                return Err(
                    "say where: from and to for a drag, or strokes, each a list of points, to draw"
                        .into(),
                )
            }
            (true, false) => {
                let from = point(args.get("from").unwrap_or(&Value::Null), "from")?;
                let to = point(args.get("to").unwrap_or(&Value::Null), "to")?;
                (vec![vec![from, to]], true)
            }
            (false, true) => {
                let Some(list) = args["strokes"].as_array().filter(|l| !l.is_empty()) else {
                    return Err("strokes is a list of strokes, each a list of [x, y] points".into());
                };
                if list.len() > STROKES_MOST {
                    return Err(format!(
                        "{} strokes are more than the {STROKES_MOST} one call draws",
                        list.len()
                    ));
                }
                let mut strokes = Vec::new();
                for (i, s) in list.iter().enumerate() {
                    let Some(points) = s.as_array().filter(|p| !p.is_empty()) else {
                        return Err(format!(
                            "stroke {} is not a list of points: each stroke is a list of [x, y]",
                            i + 1
                        ));
                    };
                    let stroke = points
                        .iter()
                        .enumerate()
                        .map(|(j, p)| point(p, &format!("point {} of stroke {}", j + 1, i + 1)))
                        .collect::<Result<Vec<_>, _>>()?;
                    strokes.push(stroke);
                }
                (strokes, false)
            }
        };
        let given: usize = strokes.iter().map(Vec::len).sum();
        if given > POINTS_MOST {
            return Err(format!(
                "{given} points are more than the {POINTS_MOST} one call takes: split the drawing"
            ));
        }
        let drag = Drag {
            strokes,
            button,
            hold,
            plain,
        };
        let moves: usize = drag.paths().iter().map(Vec::len).sum();
        if moves > MOVES_MOST {
            return Err(format!(
                "the strokes glide through {moves} moves of at most {STEP} pixels, more than the \
                 {MOVES_MOST} one call makes: split the drawing over calls"
            ));
        }
        Ok(drag)
    }

    /// Each stroke as the moves it glides through, its first point first.
    pub fn paths(&self) -> Vec<Vec<Point>> {
        let fewest = if self.plain { DRAG_MOVES } else { 1 };
        self.strokes.iter().map(|s| glide(s, fewest)).collect()
    }

    /// The same drag with every point moved by `f`, for a tool whose
    /// points are of a scaled picture: the glide is then made in the
    /// pixels it is sent in, so its steps stay small there.
    pub fn map(&self, f: impl Fn(Point) -> Point) -> Drag {
        Drag {
            strokes: (self.strokes.iter())
                .map(|s| s.iter().map(|&p| f(p)).collect())
                .collect(),
            ..self.clone()
        }
    }

    /// Every point given, for a tool that checks each lands where it may.
    pub fn points(&self) -> impl Iterator<Item = Point> + '_ {
        self.strokes.iter().flatten().copied()
    }

    /// What it does, as the human is asked about it: "drag from 1,2 to
    /// 3,4" or "draw 2 strokes through 40 points".
    pub fn what(&self) -> String {
        self.said("drag", "draw")
    }

    /// What it did, for the tool's answer.
    pub fn done(&self) -> String {
        self.said("dragged", "drew")
    }

    fn said(&self, drag: &str, draw: &str) -> String {
        let mut out = match (self.plain, self.strokes.as_slice()) {
            (true, [s]) if s.len() == 2 => {
                format!("{drag} from {},{} to {},{}", s[0].0, s[0].1, s[1].0, s[1].1)
            }
            _ => {
                let n = self.strokes.len();
                let points: usize = self.strokes.iter().map(Vec::len).sum();
                let strokes = if n == 1 { "stroke" } else { "strokes" };
                format!("{draw} {n} {strokes} through {points} points")
            }
        };
        if self.button != "left" {
            out.push_str(&format!(" with the {} button", self.button));
        }
        if !self.hold.is_empty() {
            let names: Vec<&str> = self.hold.iter().map(|(_, n)| *n).collect();
            out.push_str(&format!(" holding {}", names.join("+")));
        }
        out
    }

    /// The bodies a hand of the screen share protocol is posted, one
    /// after another with `gap_ms` between: one stroke pressed, each move
    /// a body of its own so the gap falls between them, and empty bodies
    /// (`alive`) where it holds still.
    pub fn hand_bodies(&self, gap_ms: u64) -> Result<Vec<String>, String> {
        let gap = gap_ms.max(1);
        let still = |ms: u64| ms.div_ceil(gap) as usize;
        let alive = batch_body(&[json!({ "kind": "alive" })])?;
        let key = |vk: u16, down: bool| json!({ "kind": "key", "vk": vk, "down": down });
        let mut out = Vec::new();
        for path in self.paths() {
            let (first, last) = (path[0], path[path.len() - 1]);
            let mut press: Vec<Value> = self.hold.iter().map(|(vk, _)| key(*vk, true)).collect();
            press.push(json!({ "kind": "move", "x": first.0, "y": first.1 }));
            press
                .push(json!({ "kind": "down", "x": first.0, "y": first.1, "button": self.button }));
            out.push(batch_body(&press)?);
            out.extend(std::iter::repeat_n(alive.clone(), still(PRESS_MS)));
            for p in &path[1..] {
                out.push(batch_body(&[
                    json!({ "kind": "move", "x": p.0, "y": p.1 }),
                ])?);
            }
            out.extend(std::iter::repeat_n(alive.clone(), still(DROP_MS)));
            let mut lift =
                vec![json!({ "kind": "up", "x": last.0, "y": last.1, "button": self.button })];
            lift.extend(self.hold.iter().rev().map(|(vk, _)| key(*vk, false)));
            out.push(batch_body(&lift)?);
        }
        Ok(out)
    }
}

/// The moves through `stroke`, its points and enough between each two
/// that no move goes more than [`STEP`] pixels either way, and at least
/// `fewest` from one point to the next. A point that repeats the one
/// before it is no move.
pub fn glide(stroke: &[Point], fewest: usize) -> Vec<Point> {
    let Some(&first) = stroke.first() else {
        return Vec::new();
    };
    let mut out = vec![first];
    for pair in stroke.windows(2) {
        let ((ax, ay), (bx, by)) = (pair[0], pair[1]);
        let (dx, dy) = (i64::from(bx) - i64::from(ax), i64::from(by) - i64::from(ay));
        let far = dx.abs().max(dy.abs());
        if far == 0 {
            continue;
        }
        let n = (far as u64)
            .div_ceil(STEP as u64)
            .max(fewest as u64)
            .min(far as u64);
        for i in 1..=n {
            // Rounded to the nearest pixel, so the steps are even.
            let at = |a: i32, d: i64| (a as f64 + d as f64 * i as f64 / n as f64).round() as i32;
            let p = (at(ax, dx), at(ay, dy));
            if out.last() != Some(&p) {
                out.push(p);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn apart(a: Point, b: Point) -> i32 {
        (a.0 - b.0).abs().max((a.1 - b.1).abs())
    }

    #[test]
    fn a_glide_passes_every_point_in_small_steps() {
        let stroke = [(0, 0), (100, 0), (100, 37), (40, 90)];
        let path = glide(&stroke, 1);
        assert_eq!(path[0], (0, 0));
        assert_eq!(*path.last().unwrap(), (40, 90));
        for p in stroke {
            assert!(path.contains(&p), "{p:?} in {path:?}");
        }
        for pair in path.windows(2) {
            let d = apart(pair[0], pair[1]);
            assert!((1..=STEP).contains(&d), "{pair:?}");
        }
    }

    #[test]
    fn a_glide_goes_straight_and_skips_what_does_not_move() {
        assert_eq!(glide(&[(10, 10), (10, 10)], 1), [(10, 10)]);
        assert_eq!(glide(&[(5, 5)], 1), [(5, 5)]);
        assert_eq!(glide(&[], 1), Vec::<Point>::new());
        assert_eq!(
            glide(&[(0, 0), (24, -24)], 1),
            [(0, 0), (12, -12), (24, -24)]
        );
        // At least as many moves as asked, though never less than a pixel.
        assert_eq!(glide(&[(0, 0), (16, 0)], 8).len(), 9);
        assert_eq!(
            glide(&[(0, 0), (3, 0)], 8),
            [(0, 0), (1, 0), (2, 0), (3, 0)]
        );
    }

    #[test]
    fn a_drag_is_read_from_from_and_to() {
        let d = Drag::parse(&json!({ "from": [10, 20], "to": { "x": 300.4, "y": 40 } })).unwrap();
        assert_eq!(d.strokes, [vec![(10, 20), (300, 40)]]);
        assert_eq!(d.button, "left");
        assert_eq!(d.done(), "dragged from 10,20 to 300,40");
        assert!(d.paths()[0].len() > DRAG_MOVES);
        let d = Drag::parse(
            &json!({ "from": [0, 0], "to": [5, 0], "button": "right", "hold": "ctrl+Shift" }),
        )
        .unwrap();
        assert_eq!(d.hold, [(0x11, "Ctrl"), (0x10, "Shift")]);
        assert_eq!(
            d.what(),
            "drag from 0,0 to 5,0 with the right button holding Ctrl+Shift"
        );
    }

    #[test]
    fn a_drawing_is_read_from_strokes() {
        let d =
            Drag::parse(&json!({ "strokes": [[[0, 0], [50, 50], [100, 0]], [[10, 10]]] })).unwrap();
        assert_eq!(d.strokes.len(), 2);
        assert_eq!(d.done(), "drew 2 strokes through 4 points");
        assert_eq!(d.points().count(), 4);
    }

    #[test]
    fn what_is_wrong_is_said() {
        let e = |args: Value| Drag::parse(&args).unwrap_err();
        assert!(e(json!({})).contains("say where"));
        assert!(e(json!({ "from": [1, 2] })).contains("to is a point"));
        assert!(
            e(json!({ "from": [1, 2], "to": [3, 4], "strokes": [[[1, 1]]] })).contains("not both")
        );
        assert!(e(json!({ "from": [-1, 2], "to": [3, 4] })).contains("negative"));
        assert!(e(json!({ "strokes": [] })).contains("list of strokes"));
        assert!(e(json!({ "strokes": [[]] })).contains("stroke 1"));
        assert!(e(json!({ "strokes": [[[1, 1], [2]]] })).contains("point 2 of stroke 1"));
        assert!(e(json!({ "from": [1, 2], "to": [3, 4], "button": "back" })).contains("button"));
        assert!(e(json!({ "from": [1, 2], "to": [3, 4], "hold": "Win" })).contains("Win"));
        let many = vec![json!([[0, 0]]); STROKES_MOST + 1];
        assert!(e(json!({ "strokes": many })).contains("strokes are more"));
        let far = json!({ "strokes": [[[0, 0], [STEP * MOVES_MOST as i32, 0]]] });
        assert!(e(far).contains("split the drawing"));
    }

    #[test]
    fn a_hand_gets_the_press_each_move_and_the_lift_apart() {
        let d = Drag::parse(&json!({ "from": [0, 0], "to": [24, 0], "hold": "Shift" })).unwrap();
        let bodies: Vec<Value> = (d.hand_bodies(10).unwrap().iter())
            .map(|b| serde_json::from_str(b).unwrap())
            .collect();
        let alive = json!([{ "kind": "alive" }]);
        assert_eq!(
            bodies[0],
            json!([
                { "kind": "key", "vk": 0x10, "down": true },
                { "kind": "move", "x": 0, "y": 0 },
                { "kind": "down", "x": 0, "y": 0, "button": "left" },
            ])
        );
        let still = (PRESS_MS / 10) as usize;
        assert!(bodies[1..=still].iter().all(|b| *b == alive));
        let moves = d.paths()[0].len() - 1;
        assert_eq!(
            bodies[still + 1],
            json!([{ "kind": "move", "x": 3, "y": 0 }])
        );
        let drop = (DROP_MS / 10) as usize;
        assert_eq!(bodies.len(), 1 + still + moves + drop + 1);
        assert_eq!(
            bodies.last().unwrap(),
            &json!([
                { "kind": "up", "x": 24, "y": 0, "button": "left" },
                { "kind": "key", "vk": 0x10, "down": false },
            ])
        );
    }
}
