//! The Hireling's mark: its rune, alone, at the point its action lands
//! on. No light round the screens, no plate, no name and no travel: the
//! cube is the Hireling's face, and this only says where.
//!
//! It never holds the action up. The call is answered first and the mark
//! is painted after, so it shows where the action landed, in time for the
//! human to stop or undo. Only when the Hireling's actions are not
//! instant, and so wait anyway, does it stand at the target through that
//! wait, which is then the aim shown before the act.
//!
//! One window for all of them: a new action takes the mark from the one
//! before, so fast actions never pile marks up. It is gone when its
//! flourish is over, and its window is a [`Layer`], which the mouse goes
//! through and which is never activated.

use std::time::Instant;

use windows::Win32::Foundation::POINT;
use windows::Win32::Graphics::Gdi::{MonitorFromPoint, MONITOR_DEFAULTTONEAREST};

use super::layer::Layer;
use super::mark;
use super::rules::flash_alpha;
use crate::backdrop;
use crate::render;
use crate::theme;

enum State {
    Off,
    /// At the target of a call that waits out its glide.
    Aiming,
    Landed(Instant),
}

pub(super) struct Flash {
    layer: Option<Layer>,
    /// The point, in physical screen pixels.
    at: (f32, f32),
    rune: usize,
    /// What its sparks are thrown by, so two flashes differ.
    seed: u64,
    state: State,
}

impl Flash {
    pub(super) fn new() -> Self {
        Flash {
            layer: None,
            at: (0.0, 0.0),
            rune: 0,
            seed: 0,
            state: State::Off,
        }
    }

    /// Whether anything of it is on screen.
    pub(super) fn live(&self) -> bool {
        !matches!(self.state, State::Off)
    }

    /// Whether it changes by itself, so frames must run for it.
    pub(super) fn flaring(&self) -> bool {
        matches!(self.state, State::Landed(_))
    }

    pub(super) fn aiming(&self) -> bool {
        matches!(self.state, State::Aiming)
    }

    /// Stands at `at`, cool, while its call waits.
    pub(super) fn aim(&mut self, gpu: &render::Gpu, at: (f32, f32), rune: usize) {
        self.at = at;
        self.rune = rune;
        self.state = State::Aiming;
        self.paint(gpu, 1.0, None);
    }

    /// The action went: the rune flares at `at`, taking the place of
    /// whatever mark was up.
    pub(super) fn land(
        &mut self,
        gpu: &render::Gpu,
        at: (f32, f32),
        rune: usize,
        seed: u64,
        now: Instant,
    ) {
        self.at = at;
        self.rune = rune;
        self.seed = seed;
        self.state = State::Landed(now);
        // With animations off it stands still for as long, and goes.
        self.paint(gpu, 1.0, backdrop::animations_on().then_some(0.0));
    }

    pub(super) fn hide(&mut self) {
        self.state = State::Off;
        if let Some(l) = self.layer.as_mut() {
            l.hide();
        }
    }

    /// One frame of the flourish, and its end.
    pub(super) fn tick(&mut self, gpu: &render::Gpu, now: Instant) {
        let State::Landed(since) = self.state else {
            return;
        };
        let age = now.duration_since(since);
        match flash_alpha(age, mark::flourish()) {
            None => self.hide(),
            Some(alpha) if backdrop::animations_on() => {
                self.paint(gpu, alpha, Some(age.as_secs_f32()));
            }
            Some(alpha) => {
                if let Some(l) = self.layer.as_mut() {
                    let pos = l.pos;
                    l.place(pos, alpha);
                }
            }
        }
    }

    fn paint(&mut self, gpu: &render::Gpu, alpha: f32, landed: Option<f32>) {
        // The point's own monitor, so the mark has that screen's scale.
        let monitor = unsafe {
            MonitorFromPoint(
                POINT {
                    x: self.at.0 as i32,
                    y: self.at.1 as i32,
                },
                MONITOR_DEFAULTTONEAREST,
            )
        };
        let scale = super::monitor_scale(monitor);
        let size = (
            (mark::FLASH_SIZE.0 * scale).round() as i32,
            (mark::FLASH_SIZE.1 * scale).round() as i32,
        );
        let off = (mark::TIP * scale).round() as i32;
        let pos = (
            self.at.0.round() as i32 - off,
            self.at.1.round() as i32 - off,
        );
        if self.layer.as_ref().is_some_and(|l| l.scale != scale) {
            self.layer = None;
        }
        if self.layer.is_none() {
            match Layer::new(gpu, pos, size, scale) {
                Ok(l) => self.layer = Some(l),
                Err(_) => {
                    self.state = State::Off;
                    return;
                }
            }
        }
        let Some(layer) = self.layer.as_mut() else {
            return;
        };
        let scene = mark::MarkScene {
            rune: self.rune,
            tint: theme::working(),
            name: None,
            landed: landed.map(|age| (age, self.seed)),
        };
        if layer.paint(|p| unsafe { mark::draw(p, &scene) }).is_ok() {
            let fresh = !layer.shown;
            layer.present(pos, alpha);
            if fresh {
                // Over the plate of another session at work beside it.
                layer.raise();
            }
        }
    }
}
