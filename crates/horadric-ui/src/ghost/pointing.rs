//! Pointing without acting, drawn: a thin frame round what a session
//! points at with its name beside it, or a small number beside each
//! control that can be pressed.
//!
//! "Where is the export button?" is a question about the screen, so it is
//! answered on the screen, with nothing clicked. The numbers are the same
//! answer for everything at once: the human says one, and the click goes
//! to that control (see `hireling/reflex.rs`).
//!
//! One window for all of it, a [`Layer`], which the mouse goes through
//! and which is never activated: a frame must not take the click it shows
//! the place for. Lines and a rune, as the mark is drawn, and each line
//! on a dark bed so it reads on white paper and on a dark editor alike.
//! Nothing glows and nothing moves: it is painted once when it goes up.
//!
//! It is up for a few seconds, and a beat looks meanwhile at whether it
//! still shows what is so (`shown.rs` has the rules). The beat runs only
//! while something is up, so an idle app pays nothing for it.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Instant;

use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::Graphics::Gdi::{MonitorFromPoint, MONITOR_DEFAULTTONEAREST};
use windows::Win32::UI::WindowsAndMessaging::{
    DestroyWindow, GetForegroundWindow, GetWindowRect, GetWindowThreadProcessId, IsIconic,
    IsWindow, IsWindowVisible, KillTimer, SetTimer,
};

use super::layer::{d2rect, Layer, Pen, Pose};
use super::mark;
use super::shown::{self, Kind, Numbered, Rect, Show};
use crate::render;
use crate::theme;
use crate::window::Shared;

/// The beat's timer on the clock window, beside the overlay's own.
pub(super) const TICK: usize = 4;
/// How often what is up is looked at, in ms: quick enough that a frame
/// does not hang where a window was dragged away from.
const TICK_MS: u32 = 120;

/// Room round everything drawn, in DIPs: a frame stands this far off its
/// element, and its bed is wider than its line.
const PAD: f32 = 6.0;
/// A frame's distance from its element, its corner and its line.
const OFF: f32 = 3.0;
const CORNER: f32 = 4.0;
const LINE: f32 = 1.5;
/// A label's height and the rune in it.
const LABEL_H: f32 = 20.0;
const LABEL_RUNE: f32 = 11.0;
const LABEL_GAP: f32 = 4.0;

/// What is on screen now.
struct Up {
    show: Show,
    /// The program's window, and where it was when this went up.
    hwnd: isize,
    place: Rect,
    /// The program in front then, for when another takes the front.
    front: u32,
    until: Instant,
    /// The human's sentence then, the stops' word, and whether the
    /// Hireling was paused already.
    sentence: String,
    stop: Option<u64>,
    paused: bool,
}

struct Pointing {
    shared: Rc<Shared>,
    /// A window never shown, where the beat comes.
    clock: HWND,
    layer: Option<Layer>,
    up: Option<Up>,
}

thread_local! {
    static POINTING: RefCell<Option<Pointing>> = const { RefCell::new(None) };
}

impl Drop for Pointing {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.clock);
        }
    }
}

fn window_rect(hwnd: isize) -> Option<Rect> {
    let h = HWND(hwnd as *mut _);
    let mut r = RECT::default();
    unsafe {
        if hwnd == 0 || !IsWindow(Some(h)).as_bool() || !IsWindowVisible(h).as_bool() {
            return None;
        }
        if IsIconic(h).as_bool() || GetWindowRect(h, &mut r).is_err() {
            return None;
        }
    }
    Some([r.left, r.top, r.right, r.bottom])
}

/// The program that has the front, by process, 0 when none does.
fn front_program() -> u32 {
    let mut pid = 0u32;
    unsafe {
        let h = GetForegroundWindow();
        if !h.is_invalid() {
            GetWindowThreadProcessId(h, Some(&mut pid));
        }
    }
    pid
}

/// Puts `show` up over window `hwnd`, in place of whatever was up.
/// `session` is the name of the session that asked, for its rune. What
/// does not lie in the window is not drawn (`shown::kept_in`), and with
/// nothing left, or a window that is not on screen, nothing goes up.
pub(in crate::app) fn show(shared: &Rc<Shared>, hwnd: isize, show: Show, session: &str) {
    let kept = window_rect(hwnd).and_then(|place| Some((shown::kept_in(show, place)?, place)));
    POINTING.with(|p| {
        let Ok(mut slot) = p.try_borrow_mut() else {
            return;
        };
        if slot.is_none() && super::registered() {
            if let Ok(clock) = super::unseen_window() {
                *slot = Some(Pointing {
                    shared: Rc::clone(shared),
                    clock,
                    layer: None,
                    up: None,
                });
            }
        }
        let Some(pointing) = slot.as_mut() else {
            return;
        };
        let Some((show, place)) = kept else {
            return pointing.down();
        };
        let lasts = match show.kind {
            Kind::Point => shown::POINT_FOR,
            Kind::Numbers => shown::NUMBERS_FOR,
        };
        pointing.up = Some(Up {
            show,
            hwnd,
            place,
            front: front_program(),
            until: Instant::now() + lasts,
            sentence: super::super::hireling::sentence(),
            stop: super::stopword::last_stop(),
            paused: super::super::hireling::paused(),
        });
        if pointing.paint(mark::rune_of(session)) {
            unsafe {
                SetTimer(Some(pointing.clock), TICK, TICK_MS, None);
            }
        } else {
            pointing.down();
        }
    });
}

/// Takes down whatever is up: an action was allowed, or the human asked.
pub(in crate::app) fn unshow() {
    on(|p| p.down());
}

/// What number `n` means now, for the human who said it.
pub(in crate::app) fn numbered(n: u32) -> Numbered {
    on(|p| shown::numbered(p.up.as_ref().map(|u| (&u.show, u.hwnd)), n)).unwrap_or(Numbered::NotUp)
}

/// The numbers wait a while longer: the human said one that is not among
/// them, and may say another.
pub(in crate::app) fn numbers_wait() {
    on(|p| {
        if let Some(u) = p.up.as_mut().filter(|u| u.show.kind == Kind::Numbers) {
            u.until = Instant::now() + shown::NUMBERS_FOR;
        }
    });
}

/// The beat, from the clock window's timer.
pub(super) fn tick() {
    on(|p| {
        // With nothing up the beat was left running, and stops here too.
        if p.up.as_mut().is_none_or(Up::over) {
            p.down();
        }
    });
}

fn on<R>(f: impl FnOnce(&mut Pointing) -> R) -> Option<R> {
    POINTING.with(|p| p.try_borrow_mut().ok()?.as_mut().map(f))
}

impl Up {
    /// Whether this no longer shows what is so, and comes down. Looked at
    /// on the beat. A new sentence it outlives (a number, said to the
    /// numbers) becomes the one it stands by.
    fn over(&mut self) -> bool {
        if Instant::now() >= self.until {
            return true;
        }
        // Moved, resized, minimized, hidden or closed.
        if window_rect(self.hwnd) != Some(self.place) {
            return true;
        }
        // Another program took the front. Not Horadric: the human typing
        // to the orb is still looking at this window.
        let front = front_program();
        if front != self.front && front != 0 && front != std::process::id() {
            return true;
        }
        let paused = super::super::hireling::paused();
        if (paused && !self.paused) || super::stopword::last_stop() != self.stop {
            return true;
        }
        self.paused = paused;
        let sentence = super::super::hireling::sentence();
        if shown::new_sentence(&self.sentence, &sentence) {
            let said = sentence.lines().last().unwrap_or_default();
            if shown::sentence_ends(self.show.kind, said) {
                return true;
            }
        }
        self.sentence = sentence;
        false
    }
}

/// A rectangle in a layer's DIPs: x, y, width, height.
type Dip = (f32, f32, f32, f32);

impl Pointing {
    fn down(&mut self) {
        self.up = None;
        unsafe {
            let _ = KillTimer(Some(self.clock), TICK);
        }
        if let Some(l) = self.layer.as_mut() {
            l.hide();
        }
    }

    /// Paints what is up and puts it on screen. False when it could not.
    fn paint(&mut self, rune: usize) -> bool {
        let Some(up) = self.up.as_ref() else {
            return false;
        };
        let gpu = &self.shared.gpu;
        let w = up.place;
        // The window's own monitor, so lines and text have its scale.
        let monitor = unsafe {
            MonitorFromPoint(
                POINT {
                    x: (w[0] + w[2]) / 2,
                    y: (w[1] + w[3]) / 2,
                },
                MONITOR_DEFAULTTONEAREST,
            )
        };
        let scale = super::monitor_scale(monitor);
        let screen = super::monitor_rects(monitor).map_or(w, |(all, _)| all);
        let px = |dip: f32| (dip * scale).round() as i32;
        // Each frame's label, measured, and where it goes on the screen.
        let labels: Vec<Option<(String, Rect)>> = (0..up.show.items.len())
            .map(|i| {
                let text = shown::label(&up.show, i);
                if up.show.kind != Kind::Point || text.is_empty() {
                    return None;
                }
                let wide =
                    render::line_width(gpu, &gpu.chip, &text).ceil() + 8.0 + LABEL_RUNE + 14.0;
                let size = (px(wide.min(360.0)), px(LABEL_H));
                let frame = grown(up.show.items[i].rect, px(OFF));
                let (x, y) = shown::label_place(frame, size, px(LABEL_GAP), screen);
                Some((text, [x, y, x + size.0, y + size.1]))
            })
            .collect();
        // The layer covers no more of the screen than what is drawn.
        let mut all: Option<Rect> = None;
        let mut take = |r: Rect| {
            all = Some(match all {
                Some(a) => [
                    a[0].min(r[0]),
                    a[1].min(r[1]),
                    a[2].max(r[2]),
                    a[3].max(r[3]),
                ],
                None => r,
            });
        };
        for (i, item) in up.show.items.iter().enumerate() {
            match up.show.kind {
                Kind::Point => take(grown(item.rect, px(OFF))),
                Kind::Numbers => take(item.badge.unwrap_or(item.rect)),
            }
            if let Some((_, r)) = &labels[i] {
                take(*r);
            }
        }
        let Some(all) = all.map(|a| grown(a, px(PAD))) else {
            return false;
        };
        let pos = (all[0], all[1]);
        let size = (all[2] - all[0], all[3] - all[1]);
        if self.layer.as_ref().is_some_and(|l| l.scale != scale) {
            self.layer = None;
        }
        match self.layer.as_mut() {
            Some(l) => {
                if l.resize(size).is_err() {
                    return false;
                }
            }
            None => match Layer::new(gpu, pos, size, scale) {
                Ok(l) => self.layer = Some(l),
                Err(_) => return false,
            },
        }
        let Some(layer) = self.layer.as_mut() else {
            return false;
        };
        // Screen pixels to the layer's DIPs.
        let dip = |r: Rect| -> Dip {
            (
                (r[0] - pos.0) as f32 / scale,
                (r[1] - pos.1) as f32 / scale,
                (r[2] - r[0]) as f32 / scale,
                (r[3] - r[1]) as f32 / scale,
            )
        };
        let tint = theme::working();
        let show = &up.show;
        let painted = layer.paint(|p| unsafe {
            for (i, item) in show.items.iter().enumerate() {
                match show.kind {
                    Kind::Point => {
                        frame(p, dip(grown(item.rect, px(OFF))), tint);
                        if let Some((text, at)) = &labels[i] {
                            label(p, gpu, dip(*at), text, rune, tint);
                        }
                    }
                    Kind::Numbers => {
                        if let Some(b) = item.badge {
                            badge(p, gpu, dip(b), item.n, tint);
                        }
                    }
                }
            }
        });
        if painted.is_err() {
            return false;
        }
        layer.present(pos, 1.0);
        // Over the cube and a plate of another session at work.
        layer.raise();
        true
    }
}

fn grown(r: Rect, by: i32) -> Rect {
    [r[0] - by, r[1] - by, r[2] + by, r[3] + by]
}

/// A thin line round an element, on a bed a little wider than itself.
unsafe fn frame(p: &Pen, (x, y, w, h): Dip, tint: theme::Color) {
    let bed = theme::Color::rgb(0x000000).with_alpha(0.55);
    p.stroke_rounded(d2rect(x, y, w, h), CORNER, bed, LINE + 2.0);
    p.stroke_rounded(d2rect(x, y, w, h), CORNER, tint, LINE);
}

/// The name beside a frame, on a small dark plate, the session's rune
/// before it: the same plate the mark carries a session's name on.
unsafe fn label(
    p: &Pen,
    gpu: &render::Gpu,
    (x, y, w, h): Dip,
    text: &str,
    rune: usize,
    tint: theme::Color,
) {
    p.fill_rounded(
        d2rect(x, y, w, h),
        4.0,
        theme::plate_bottom().with_alpha(0.94),
    );
    p.stroke_rounded(
        d2rect(x + 0.5, y + 0.5, w - 1.0, h - 1.0),
        4.0,
        tint.with_alpha(0.6),
        1.0,
    );
    let at = (x + 7.0 + LABEL_RUNE / 2.0, y + h / 2.0);
    p.rune(rune, Pose::upright(at, LABEL_RUNE), tint, 1.3, 1.0);
    let left = x + 7.0 + LABEL_RUNE + 4.0;
    p.text(
        &gpu.chip,
        theme::text(),
        text,
        d2rect(left, y, x + w - 6.0 - left, h),
    );
}

/// One number, on the same plate, small enough to stand beside a button.
unsafe fn badge(p: &Pen, gpu: &render::Gpu, (x, y, w, h): Dip, n: u32, tint: theme::Color) {
    p.fill_rounded(
        d2rect(x, y, w, h),
        3.0,
        theme::plate_bottom().with_alpha(0.96),
    );
    p.stroke_rounded(
        d2rect(x + 0.5, y + 0.5, w - 1.0, h - 1.0),
        3.0,
        tint.with_alpha(0.85),
        1.0,
    );
    p.text(
        &gpu.small_centre,
        theme::text(),
        &n.to_string(),
        d2rect(x, y, w, h),
    );
}
