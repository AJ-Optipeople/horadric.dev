//! The window of the Hireling's edge face: a hard black band along the
//! middle of one monitor's top edge whose lower outline moves with whoever speaks
//! (the shape is `horadric_core::edge`), traced by a thin lit rim in the
//! runes' colour so it is found on a dark program too.
//!
//! One window, a DirectComposition surface drawn through Direct2D with
//! per pixel alpha, as the cube's picture is. Layered and transparent and
//! answering every hit test with `HTTRANSPARENT`, so no click, wheel or
//! hover ever lands on it: title bars and tabs under it work as if it
//! were not there. It never takes the keyboard, and has no hand as the
//! cube has, so nothing is done on it; the chord, the mute shortcut and
//! Settings are how the human reaches the Hireling in this face. The one
//! exception is its tag ([`super::tag`]), hung from its middle only while
//! it asks for the talk keys.
//!
//! It is only as wide as the band (`horadric_core::edge::span`), centred
//! on the monitor, and only as tall as the deepest swell and the rim's
//! short falloff under it, and draws only while the
//! outline moves: at rest it is a still strip and costs nothing.

use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::time::Instant;

use horadric_core::cube::Mood;
use horadric_core::cube::Rgb;
use horadric_core::edge::{
    span, taper, Drive, Edge as Band, RIM_FALL, RIM_GLOW, RIM_LINE, TAPER, WINDOW,
};
use windows::core::{w, Interface, Result, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_COLOR_F, D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_BEGIN_HOLLOW, D2D1_FIGURE_END_CLOSED,
    D2D1_FIGURE_END_OPEN, D2D1_GRADIENT_STOP, D2D_RECT_F,
};
use windows::Win32::Graphics::Direct2D::{
    ID2D1DeviceContext, ID2D1Factory, ID2D1RenderTarget, ID2D1SolidColorBrush, ID2D1StrokeStyle,
    D2D1_ANTIALIAS_MODE_ALIASED, D2D1_BITMAP_OPTIONS_CANNOT_DRAW, D2D1_BITMAP_OPTIONS_TARGET,
    D2D1_BITMAP_PROPERTIES1, D2D1_CAP_STYLE_FLAT, D2D1_DASH_STYLE_SOLID, D2D1_EXTEND_MODE_CLAMP,
    D2D1_GAMMA_2_2, D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES,
    D2D1_LINE_JOIN_ROUND, D2D1_STROKE_STYLE_PROPERTIES,
};
use windows::Win32::Graphics::DirectComposition::{
    IDCompositionDevice, IDCompositionSurface, IDCompositionTarget, IDCompositionVisual,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_ALPHA_MODE_PREMULTIPLIED, DXGI_FORMAT_B8G8R8A8_UNORM,
};
use windows::Win32::Graphics::Dxgi::IDXGISurface;
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetWindowLongPtrW, KillTimer, RegisterClassW,
    SetLayeredWindowAttributes, SetTimer, SetWindowLongPtrW, SetWindowPos, ShowWindow,
    CREATESTRUCTW, GWLP_USERDATA, HTTRANSPARENT, HWND_TOPMOST, LWA_ALPHA, MA_NOACTIVATE,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SW_SHOWNOACTIVATE, WM_CLOSE,
    WM_DISPLAYCHANGE, WM_DPICHANGED, WM_MOUSEACTIVATE, WM_NCCREATE, WM_NCDESTROY, WM_NCHITTEST,
    WM_TIMER, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_NOREDIRECTIONBITMAP,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};
use windows_numerics::{Matrix3x2, Vector2};

use super::float::{devices, premultiplied};
use super::tag::Tag;
use crate::render::Gpu;

/// Known to the Hireling's guards and the list of Horadric's popups
/// (`hireling_home::kind_of`, `tree_diff::HORADRIC_POPUPS`) as the orb's.
const CLASS: PCWSTR = w!("HoradricEdge");

const FRAME: usize = 1;
/// A frame while the outline moves, in milliseconds: Windows' timer
/// ticks no finer than this anyway.
const FRAME_MS: u32 = 16;
/// After a frame that could not be drawn, how long until the next try.
const RETRY_MS: u32 = 250;
/// A point of the outline every this many DIPs: the shortest ripple is
/// about thirty long, so this keeps it round.
const STEP: f32 = 3.0;
/// How many strokes the rim's falloff is stacked from: enough that a
/// step is a pixel or so at twice the scale.
const FALL_STEPS: usize = 6;
/// How many stops trace the rim's fade over each taper: enough that the
/// straight runs between them follow the curve.
const FADE_STOPS: usize = 12;

/// The rim this frame: how bright, 0 to 1, and its colour.
#[derive(Clone, Copy)]
struct Rim {
    alpha: f32,
    ink: Rgb,
}

/// What draws and composes.
struct Gfx {
    comp: IDCompositionDevice,
    dc: ID2D1DeviceContext,
    _target: IDCompositionTarget,
    _root: IDCompositionVisual,
    surface: IDCompositionSurface,
    factory: ID2D1Factory,
    black: ID2D1SolidColorBrush,
    /// Round joins: a wide stroke along sharp ripples would spike with
    /// mitred ones.
    round: ID2D1StrokeStyle,
}

impl Gfx {
    unsafe fn new(gpu: &Gpu, hwnd: HWND, px: (i32, i32)) -> Result<Gfx> {
        let (_, comp, dc) = devices(gpu)?;
        let target = comp.CreateTargetForHwnd(hwnd, true)?;
        let root = comp.CreateVisual()?;
        let surface = comp.CreateSurface(
            px.0.max(1) as u32,
            px.1.max(1) as u32,
            DXGI_FORMAT_B8G8R8A8_UNORM,
            DXGI_ALPHA_MODE_PREMULTIPLIED,
        )?;
        root.SetContent(&surface)?;
        target.SetRoot(&root)?;
        let rt: ID2D1RenderTarget = dc.cast()?;
        let black = rt.CreateSolidColorBrush(
            &D2D1_COLOR_F {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: 1.0,
            },
            None,
        )?;
        let round = gpu.d2d.CreateStrokeStyle(
            &D2D1_STROKE_STYLE_PROPERTIES {
                startCap: D2D1_CAP_STYLE_FLAT,
                endCap: D2D1_CAP_STYLE_FLAT,
                dashCap: D2D1_CAP_STYLE_FLAT,
                lineJoin: D2D1_LINE_JOIN_ROUND,
                miterLimit: 1.0,
                dashStyle: D2D1_DASH_STYLE_SOLID,
                dashOffset: 0.0,
            },
            None,
        )?;
        Ok(Gfx {
            comp,
            dc,
            _target: target,
            _root: root,
            surface,
            factory: gpu.d2d.clone(),
            black,
            round,
        })
    }

    /// Draws the band under `outline` (DIPs, left to right) with its rim
    /// and hands it to the compositor.
    unsafe fn paint(&self, scale: f32, width: f32, outline: &[[f32; 2]], rim: Rim) -> Result<()> {
        let mut at = POINT::default();
        let dxgi: IDXGISurface = self.surface.BeginDraw(None, &mut at)?;
        let drawn = self.draw(&dxgi, at, scale, width, outline, rim);
        self.surface.EndDraw()?;
        drawn?;
        self.comp.Commit()
    }

    unsafe fn draw(
        &self,
        dxgi: &IDXGISurface,
        at: POINT,
        scale: f32,
        width: f32,
        outline: &[[f32; 2]],
        rim: Rim,
    ) -> Result<()> {
        let dpi = 96.0 * scale;
        let bitmap = self.dc.CreateBitmapFromDxgiSurface(
            dxgi,
            Some(&D2D1_BITMAP_PROPERTIES1 {
                pixelFormat: premultiplied(),
                dpiX: dpi,
                dpiY: dpi,
                bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
                ..Default::default()
            }),
        )?;
        let dc = &self.dc;
        dc.SetTarget(&bitmap);
        dc.SetDpi(dpi, dpi);
        dc.BeginDraw();
        // The compositor may hand out a part of a larger surface.
        dc.SetTransform(&Matrix3x2::translation(
            at.x as f32 / scale,
            at.y as f32 / scale,
        ));
        let rt: ID2D1RenderTarget = dc.cast()?;
        rt.PushAxisAlignedClip(
            &D2D_RECT_F {
                left: 0.0,
                top: 0.0,
                right: width,
                bottom: WINDOW,
            },
            D2D1_ANTIALIAS_MODE_ALIASED,
        );
        dc.Clear(Some(&D2D1_COLOR_F::default()));
        let filled = self.fill(&rt, width, outline, rim);
        rt.PopAxisAlignedClip();
        let ended = dc.EndDraw(None, None);
        dc.SetTarget(None);
        filled?;
        ended
    }

    /// The silhouette: the screen's top edge, down the right side, back
    /// along the outline, filled black, with the rim along the outline.
    unsafe fn fill(
        &self,
        rt: &ID2D1RenderTarget,
        width: f32,
        outline: &[[f32; 2]],
        rim: Rim,
    ) -> Result<()> {
        let lit = rim.alpha > 0.0 && outline.len() > 1;
        let edge = if lit {
            let e = self.factory.CreatePathGeometry()?;
            let sink = e.Open()?;
            let p = outline[0];
            sink.BeginFigure(Vector2 { X: p[0], Y: p[1] }, D2D1_FIGURE_BEGIN_HOLLOW);
            for p in &outline[1..] {
                sink.AddLine(Vector2 { X: p[0], Y: p[1] });
            }
            sink.EndFigure(D2D1_FIGURE_END_OPEN);
            sink.Close()?;
            Some(e)
        } else {
            None
        };
        // The rim's light fades along the band as its depth does, so it
        // thins to nothing at the tips instead of stopping in a cut where
        // the window ends. Opacity carries how bright it is this frame.
        let light = if lit {
            let ink = |a: f32| D2D1_COLOR_F {
                r: (rim.ink[0] / 255.0).clamp(0.0, 1.0),
                g: (rim.ink[1] / 255.0).clamp(0.0, 1.0),
                b: (rim.ink[2] / 255.0).clamp(0.0, 1.0),
                a,
            };
            let mut stops = Vec::with_capacity(2 * FADE_STOPS + 2);
            for i in 0..=FADE_STOPS {
                let u = TAPER * i as f32 / FADE_STOPS as f32;
                stops.push(D2D1_GRADIENT_STOP {
                    position: u,
                    color: ink(taper(u, 1.0)),
                });
            }
            for i in (0..=FADE_STOPS).rev() {
                let u = TAPER * i as f32 / FADE_STOPS as f32;
                stops.push(D2D1_GRADIENT_STOP {
                    position: 1.0 - u,
                    color: ink(taper(u, 1.0)),
                });
            }
            let stops =
                rt.CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)?;
            Some(rt.CreateLinearGradientBrush(
                &D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                    startPoint: Vector2 { X: 0.0, Y: 0.0 },
                    endPoint: Vector2 { X: width, Y: 0.0 },
                },
                None,
                &stops,
            )?)
        } else {
            None
        };
        // The falloff first, so the black covers its upper half and the
        // light only falls below the edge. Strokes of one colour stacked
        // from wide to narrow, crowded toward the line so it fades fast
        // and ends softly.
        if let (Some(e), Some(light)) = (&edge, &light) {
            light.SetOpacity((rim.alpha * RIM_GLOW / FALL_STEPS as f32).clamp(0.0, 1.0));
            for i in (1..=FALL_STEPS).rev() {
                let k = i as f32 / FALL_STEPS as f32;
                let reach = RIM_LINE * 0.5 + RIM_FALL * k * k;
                rt.DrawGeometry(e, light, reach * 2.0, &self.round);
            }
        }
        let g = self.factory.CreatePathGeometry()?;
        let sink = g.Open()?;
        sink.BeginFigure(Vector2 { X: 0.0, Y: 0.0 }, D2D1_FIGURE_BEGIN_FILLED);
        for p in outline {
            sink.AddLine(Vector2 { X: p[0], Y: p[1] });
        }
        sink.AddLine(Vector2 { X: width, Y: 0.0 });
        sink.EndFigure(D2D1_FIGURE_END_CLOSED);
        sink.Close()?;
        rt.FillGeometry(&g, &self.black, None);
        if let (Some(e), Some(light)) = (&edge, &light) {
            light.SetOpacity(rim.alpha.clamp(0.0, 1.0));
            rt.DrawGeometry(e, light, RIM_LINE, &self.round);
        }
        Ok(())
    }
}

/// Where the band lies: its left, top and width in screen pixels, centred
/// on its monitor's top edge, and that monitor's scale.
#[derive(Clone, Copy, PartialEq)]
struct Place {
    left: i32,
    top: i32,
    width: i32,
    scale: f32,
}

impl Place {
    /// The top edge of the monitor at a screen point. The monitor's own
    /// top, not its work area's: a bezel is above a taskbar docked there.
    fn at(p: (i32, i32)) -> Place {
        unsafe {
            let m = MonitorFromPoint(POINT { x: p.0, y: p.1 }, MONITOR_DEFAULTTONEAREST);
            let mut info = MONITORINFO {
                cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            let (mut dx, mut dy) = (96u32, 96u32);
            let _ = GetDpiForMonitor(m, MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
            let scale = dx.max(96) as f32 / 96.0;
            let (left, top, whole) = if GetMonitorInfoW(m, &mut info).as_bool() {
                let r = info.rcMonitor;
                (r.left, r.top, (r.right - r.left).max(1))
            } else {
                (0, 0, 1280)
            };
            let width = ((span(whole as f32 / scale) * scale).round() as i32).clamp(1, whole);
            Place {
                left: left + (whole - width) / 2,
                top,
                width,
                scale,
            }
        }
    }

    fn height(&self) -> i32 {
        (WINDOW * self.scale).ceil() as i32
    }

    /// The edge's length in DIPs.
    fn dips(&self) -> f32 {
        self.width as f32 / self.scale
    }
}

/// The band at the screen's edge. Every call is on the UI thread that
/// made it.
pub struct Edge {
    hwnd: Cell<HWND>,
    gfx: RefCell<Option<Gfx>>,
    /// The app's, which lives as long as the app.
    gpu: *const Gpu,
    born: Instant,
    band: RefCell<Band>,
    mood: Cell<Mood>,
    level: Cell<f32>,
    handed: Cell<bool>,
    place: Cell<Place>,
    /// The frame timer is set, and for how long.
    timer: Cell<Option<u32>>,
    on_painted: Box<dyn Fn()>,
    /// The tag while it asks for the talk keys.
    tag: RefCell<Option<Box<Tag>>>,
}

fn register_class() {
    thread_local!(static DONE: Cell<bool> = const { Cell::new(false) });
    if DONE.with(|d| d.replace(true)) {
        return;
    }
    unsafe {
        let Ok(instance) = GetModuleHandleW(None) else {
            return;
        };
        let wc = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: instance.into(),
            lpszClassName: CLASS,
            ..Default::default()
        };
        RegisterClassW(&wc);
    }
}

impl Edge {
    /// The band, up along the top of the monitor at the screen point
    /// `on`. `handed` is whether a task is with the doer already.
    /// `on_painted` hears each frame that reached the screen.
    pub fn new(
        gpu: &Gpu,
        on: (i32, i32),
        handed: bool,
        on_painted: Box<dyn Fn()>,
    ) -> Result<Box<Edge>> {
        register_class();
        let place = Place::at(on);
        let edge = Box::new(Edge {
            hwnd: Cell::new(HWND::default()),
            gfx: RefCell::new(None),
            gpu: gpu as *const Gpu,
            born: Instant::now(),
            band: RefCell::new(Band::new(0.0)),
            mood: Cell::new(Mood::Listening),
            level: Cell::new(0.0),
            handed: Cell::new(handed),
            place: Cell::new(place),
            timer: Cell::new(None),
            on_painted,
            tag: RefCell::new(None),
        });
        unsafe {
            let instance = GetModuleHandleW(None)?;
            let hwnd = CreateWindowExW(
                WS_EX_NOREDIRECTIONBITMAP
                    | WS_EX_LAYERED
                    | WS_EX_TRANSPARENT
                    | WS_EX_TOPMOST
                    | WS_EX_NOACTIVATE
                    | WS_EX_TOOLWINDOW,
                CLASS,
                w!("Hireling"),
                WS_POPUP,
                place.left,
                place.top,
                place.width,
                place.height(),
                None,
                None,
                Some(instance.into()),
                Some(&*edge as *const Edge as *const c_void),
            )?;
            edge.hwnd.set(hwnd);
            // A layered window shows nothing until it is given its alpha.
            SetLayeredWindowAttributes(hwnd, Default::default(), 255, LWA_ALPHA)?;
            *edge.gfx.borrow_mut() = Some(Gfx::new(gpu, hwnd, (place.width, place.height()))?);
            edge.tick();
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        }
        Ok(edge)
    }

    pub fn hwnd(&self) -> HWND {
        self.hwnd.get()
    }

    fn now(&self) -> f64 {
        self.born.elapsed().as_secs_f64()
    }

    pub fn set_mood(&self, mood: Mood) {
        if self.mood.replace(mood) != mood {
            self.kick();
        }
    }

    /// The level heard while hearing, or spoken while speaking, 0 to 1.
    pub fn set_voice(&self, level: f32) {
        let level = level.clamp(0.0, 1.0);
        if (level - self.level.replace(level)).abs() > 1e-3 {
            self.kick();
        }
    }

    /// A task went to the doer, or came back.
    pub fn set_handed(&self, on: bool) {
        if self.handed.replace(on) != on {
            self.kick();
        }
    }

    /// The asking for the talk keys, its line and hint, on the tag; None
    /// takes the tag down.
    pub fn set_pick(&self, pick: Option<(&str, &str)>) {
        let Some((line, hint)) = pick else {
            self.tag.borrow_mut().take();
            return;
        };
        if let Some(tag) = self.tag.borrow().as_ref() {
            tag.set_text(line, hint);
            return;
        }
        let place = self.place.get();
        let anchor = (place.left + place.width / 2, place.top);
        let gpu = unsafe { &*self.gpu };
        match Tag::new(gpu, anchor, place.scale, line, hint, super::on_tag) {
            Ok(tag) => *self.tag.borrow_mut() = Some(tag),
            Err(e) => eprintln!("horadric: the edge's tag: {e}"),
        }
    }

    /// The tag takes the keyboard, while there is one.
    pub fn take_keys(&self) {
        if let Some(tag) = self.tag.borrow().as_ref() {
            tag.take_keys();
        }
    }

    pub fn tag_hwnd(&self) -> Option<HWND> {
        self.tag.borrow().as_ref().map(|t| t.hwnd())
    }

    /// Whether `h` is the tag's window.
    pub fn owns_tag(&self, h: HWND) -> bool {
        self.tag.borrow().as_ref().is_some_and(|t| t.hwnd() == h)
    }

    /// Back above the other topmost windows.
    pub fn raise(&self) {
        unsafe {
            let _ = SetWindowPos(
                self.hwnd.get(),
                Some(HWND_TOPMOST),
                0,
                0,
                0,
                0,
                SWP_NOACTIVATE | SWP_NOSIZE | SWP_NOMOVE,
            );
        }
    }

    /// Something changed: the frames run again.
    fn kick(&self) {
        self.schedule(Some(FRAME_MS));
    }

    fn schedule(&self, ms: Option<u32>) {
        let hwnd = self.hwnd.get();
        if hwnd.is_invalid() || self.timer.get() == ms {
            return;
        }
        unsafe {
            match ms {
                Some(ms) => {
                    SetTimer(Some(hwnd), FRAME, ms, None);
                }
                None => {
                    let _ = KillTimer(Some(hwnd), FRAME);
                }
            }
        }
        self.timer.set(ms);
    }

    /// One frame: the band run on to now and drawn, and the timer kept
    /// only while the next frame would differ.
    fn tick(&self) {
        let place = self.place.get();
        let (outline, rim, moving) = {
            let mut band = self.band.borrow_mut();
            let drive = Drive::of(self.mood.get(), self.level.get(), self.handed.get());
            band.advance(self.now(), &drive);
            let rim = Rim {
                alpha: band.rim(),
                ink: band.ink(),
            };
            (band.outline(place.dips(), STEP), rim, band.moving())
        };
        let painted = match self.gfx.borrow().as_ref() {
            Some(g) => unsafe { g.paint(place.scale, place.dips(), &outline, rim) },
            None => Err(windows::core::Error::empty()),
        };
        if painted.is_err() {
            // A lost device, or none yet: made anew, drawn at the next try.
            let gpu = unsafe { &*self.gpu };
            let made = unsafe { Gfx::new(gpu, self.hwnd.get(), (place.width, place.height())) };
            if let Err(e) = &made {
                eprintln!("horadric: the edge could not draw: {e}");
            }
            *self.gfx.borrow_mut() = made.ok();
            self.schedule(Some(RETRY_MS));
            return;
        }
        (self.on_painted)();
        self.schedule(moving.then_some(FRAME_MS));
    }

    /// The screens changed: the band is laid along its monitor's top
    /// edge again, at its size and scale now.
    fn fit(&self) {
        let was = self.place.get();
        let place = Place::at((was.left + was.width / 2, was.top + 1));
        if place == was {
            return;
        }
        self.place.set(place);
        unsafe {
            let _ = SetWindowPos(
                self.hwnd.get(),
                None,
                place.left,
                place.top,
                place.width,
                place.height(),
                SWP_NOACTIVATE | SWP_NOZORDER,
            );
        }
        // The surface has the old size: made anew at the next frame.
        *self.gfx.borrow_mut() = None;
        self.kick();
    }

    unsafe fn handle(&self, msg: u32, wparam: WPARAM) -> Option<LRESULT> {
        match msg {
            WM_TIMER if wparam.0 == FRAME => {
                self.tick();
                Some(LRESULT(0))
            }
            // Nothing of the mouse's is ever the band's.
            WM_NCHITTEST => Some(LRESULT(HTTRANSPARENT as isize)),
            WM_MOUSEACTIVATE => Some(LRESULT(MA_NOACTIVATE as isize)),
            WM_DISPLAYCHANGE | WM_DPICHANGED => {
                self.fit();
                Some(LRESULT(0))
            }
            // Only the host puts it away.
            WM_CLOSE => Some(LRESULT(0)),
            _ => None,
        }
    }
}

impl Drop for Edge {
    fn drop(&mut self) {
        unsafe {
            let hwnd = self.hwnd.get();
            *self.gfx.borrow_mut() = None;
            if !hwnd.is_invalid() {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                let _ = DestroyWindow(hwnd);
            }
        }
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if msg == WM_NCCREATE {
        let cs = &*(lparam.0 as *const CREATESTRUCTW);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, cs.lpCreateParams as isize);
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Edge;
    if ptr.is_null() || msg == WM_NCDESTROY {
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    match (*ptr).handle(msg, wparam) {
        Some(r) => r,
        None => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}
