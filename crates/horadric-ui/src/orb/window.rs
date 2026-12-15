//! The orb's window: a small opaque plate, always on top, never in the
//! taskbar, that takes clicks (a click let through to the program behind
//! would land somewhere the human did not mean) but never the focus, but
//! for its text field. Drawn with Direct2D like the dictation plate.
//!
//! What it shows, top to bottom: the rune stone (the icon's own baked
//! stone, its runes lit in the state's colour, turning while it thinks or
//! acts), the state's word with a row of runes cut and lit as it works,
//! the voice switch and the cross, the mic switch under them with Show
//! beside it, which puts the Hireling's session on the stage; the words
//! heard; its line; a question
//! with Yes and No; the field.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ffi::c_void;
use std::rc::Rc;
use std::time::Instant;

use windows::core::{w, Interface, Result, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_PIXEL_FORMAT, D2D_RECT_F, D2D_SIZE_U,
};
use windows::Win32::Graphics::Direct2D::{
    ID2D1Bitmap, ID2D1RenderTarget, ID2D1SolidColorBrush,
    ID2D1StrokeStyle, D2D1_ANTIALIAS_MODE_ALIASED, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
    D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, D2D1_BITMAP_PROPERTIES, D2D1_CAP_STYLE_ROUND,
    D2D1_DASH_STYLE_SOLID, D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_LINE_JOIN_ROUND,
    D2D1_OPACITY_MASK_CONTENT_GRAPHICS, D2D1_ROUNDED_RECT, D2D1_STROKE_STYLE_PROPERTIES,
};
use windows::Win32::Graphics::DirectWrite::{
    IDWriteTextFormat, IDWriteTextLayout, DWRITE_TEXT_METRICS, DWRITE_WORD_WRAPPING_NO_WRAP,
};
use windows::Win32::Graphics::Dwm::{
    DwmSetWindowAttribute, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
    DWM_WINDOW_CORNER_PREFERENCE,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, InvalidateRect, MonitorFromPoint, MonitorFromWindow, ValidateRect, HMONITOR,
    MONITORINFO, MONITORINFOEXW, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Input::{GetCurrentInputMessageSource, IMO_INJECTED, INPUT_MESSAGE_SOURCE};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetCapture, GetKeyState, ReleaseCapture, SetCapture, SetFocus, TrackMouseEvent, TME_LEAVE,
    TRACKMOUSEEVENT, VIRTUAL_KEY, VK_BACK, VK_CONTROL, VK_DELETE, VK_END, VK_ESCAPE, VK_HOME,
    VK_LEFT, VK_MENU, VK_RETURN, VK_RIGHT, VK_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetCaretBlinkTime, GetCursorPos,
    GetForegroundWindow, GetWindowLongPtrW, GetWindowRect, IsIconic, IsWindow, IsWindowVisible,
    KillTimer, LoadCursorW, RegisterClassW, SetCursor, SetForegroundWindow, SetTimer,
    SetWindowLongPtrW, SetWindowPos, ShowWindow, CREATESTRUCTW, GWLP_USERDATA, HTCLIENT,
    HWND_TOPMOST, IDC_ARROW, IDC_HAND, IDC_IBEAM, MA_NOACTIVATE, SWP_NOACTIVATE, SWP_NOSIZE,
    SWP_NOZORDER, SW_SHOWNOACTIVATE, WM_CAPTURECHANGED, WM_CHAR, WM_DPICHANGED, WM_ERASEBKGND,
    WM_KEYDOWN, WM_KILLFOCUS, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEACTIVATE,
    WM_MOUSEMOVE, WM_NCCREATE, WM_NCDESTROY, WM_PAINT, WM_SETCURSOR, WM_SETFOCUS,
    WM_TIMER, WNDCLASSW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};
use windows_numerics::Vector2;

use super::place::{self, Box4};
use super::{spots, with_model, Event, OrbState};
use crate::clipboard;
use crate::field::{self, Field};
use crate::layout::Rect;
use crate::render::{self, color, Gpu};
use crate::sparks::RUNES;
use crate::theme::{self, Color};
use crate::window::Shared;

const CLASS: PCWSTR = w!("HoradricOrb");
/// Not in the `windows` crate's WindowsAndMessaging.
const WM_MOUSELEAVE: u32 = 0x02A3;

/// In DIPs.
pub(super) const WIDTH: f32 = 340.0;
const PAD: f32 = 12.0;
/// The stone and the state's row beside it.
const HEAD: f32 = 64.0;
const STONE: (f32, f32, f32) = (8.0, 6.0, 52.0);
const ROW_X: f32 = 70.0;
const RUNE_COUNT: usize = 6;
const RUNE_H: f32 = 13.0;
const RUNE_STEP: f32 = 15.0;
const BUTTON_H: f32 = 26.0;
const FIELD_H: f32 = 30.0;
/// From a screen edge, and how near a click may come before it moves.
const MARGIN: f32 = 16.0;
const CLEAR: f32 = 24.0;
/// The most lines of its line, and of a question.
const LINE_MAX: u32 = 2;
const QUESTION_MAX: u32 = 4;
/// Pixels a press must move before it is a drag and not a click.
const DRAG_SLOP: i32 = 3;

const FRAME: usize = 1;
const FRAME_MS: u32 = 33;
/// How fast the stone turns while it works, in degrees a second.
pub(super) const TURN_SPEED: f32 = 120.0;

/// Something on the orb a click does something with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Part {
    Voice,
    Mic,
    Show,
    Close,
    Yes,
    No,
    Field,
}

/// Where everything is, in DIPs, for what is shown now.
#[derive(Debug, Clone, Copy)]
pub(super) struct Spots {
    voice: Rect,
    mic: Rect,
    show: Rect,
    close: Rect,
    heard: Option<Rect>,
    line: Option<Rect>,
    question: Option<Rect>,
    yes: Option<Rect>,
    no: Option<Rect>,
    field: Rect,
    pub(super) height: f32,
}

/// The parts laid out for a line `line_h` tall, 0 for none, a question
/// `question_h` tall, and whether words heard are shown.
fn lay_out(heard: bool, line_h: f32, question_h: Option<f32>) -> Spots {
    let inner = WIDTH - 2.0 * PAD;
    let close = Rect::new(WIDTH - PAD - 22.0, 8.0, 22.0, 22.0);
    let voice = Rect::new(close.x - 6.0 - 70.0, 8.0, 70.0, 22.0);
    // Under the voice switch, clear of the row of runes.
    let mic = Rect::new(voice.x, voice.bottom() + 4.0, voice.w, voice.h);
    // Left of the mic switch, still clear of the row of runes.
    let show = Rect::new(mic.x - 6.0 - 52.0, mic.y, 52.0, mic.h);
    let mut y = HEAD;
    let heard = heard.then(|| {
        let r = Rect::new(PAD, y, inner, 18.0);
        y += 20.0;
        r
    });
    let line = (line_h > 0.0).then(|| {
        let r = Rect::new(PAD, y, inner, line_h);
        y += line_h + 6.0;
        r
    });
    let (question, yes, no) = match question_h {
        Some(h) => {
            let q = Rect::new(PAD, y, inner, h);
            y += h + 6.0;
            let no = Rect::new(WIDTH - PAD - 72.0, y, 72.0, BUTTON_H);
            let yes = Rect::new(no.x - 8.0 - 72.0, y, 72.0, BUTTON_H);
            y += BUTTON_H + 8.0;
            (Some(q), Some(yes), Some(no))
        }
        None => (None, None, None),
    };
    let field = Rect::new(PAD, y, inner, FIELD_H);
    y += FIELD_H + PAD;
    Spots {
        voice,
        mic,
        show,
        close,
        heard,
        line,
        question,
        yes,
        no,
        field,
        height: y,
    }
}

impl Spots {
    fn hit(&self, p: (f32, f32)) -> Option<Part> {
        let on = |r: Option<Rect>| r.is_some_and(|r| r.contains(p.0, p.1));
        [
            (Some(self.voice), Part::Voice),
            (Some(self.mic), Part::Mic),
            (Some(self.show), Part::Show),
            (Some(self.close), Part::Close),
            (self.yes, Part::Yes),
            (self.no, Part::No),
            (Some(self.field), Part::Field),
        ]
        .into_iter()
        .find(|(r, _)| on(*r))
        .map(|(_, part)| part)
    }
}

/// What the device keeps for one render target: the window's, or the
/// bitmap `orb shot` draws into.
pub(super) struct Gfx {
    pub(super) rt: ID2D1RenderTarget,
    brush: ID2D1SolidColorBrush,
    /// The stone's frames drawn so far, the stone and its runes' light.
    stones: HashMap<usize, (ID2D1Bitmap, ID2D1Bitmap)>,
}

impl Gfx {
    pub(super) fn new(rt: ID2D1RenderTarget) -> Result<Gfx> {
        let brush = unsafe { rt.CreateSolidColorBrush(&color(theme::text()), None)? };
        Ok(Gfx {
            rt,
            brush,
            stones: HashMap::new(),
        })
    }
}

/// Text laid out, kept while it and its width stay the same.
#[derive(Default)]
struct Kept {
    heard: Option<(String, IDWriteTextLayout)>,
    line: Option<(String, IDWriteTextLayout)>,
    question: Option<(String, IDWriteTextLayout)>,
}

/// Everything the face shows at one moment, the model's part and the
/// window's. Drawing reads this and nothing else, so `orb shot` draws the
/// very same face with no window, microphone or session behind it.
#[derive(Clone)]
pub(super) struct Shown {
    pub(super) state: OrbState,
    pub(super) voice: bool,
    pub(super) mic: bool,
    pub(super) listening: bool,
    /// Speech heard this moment.
    pub(super) hearing: bool,
    pub(super) limit: bool,
    pub(super) heard: String,
    pub(super) line: String,
    pub(super) question: Option<String>,
    pub(super) field: Field,
    /// The field has the keyboard.
    pub(super) typing: bool,
    pub(super) blink_on: bool,
    pub(super) hot: Option<Part>,
    /// The stone's turn past the icon's angle, in degrees.
    pub(super) turn: f32,
}

/// What the face is drawn with beyond one render target: the round
/// stroke, and the text it laid out, kept between frames.
pub(super) struct Painter {
    kept: RefCell<Kept>,
    round: Option<ID2D1StrokeStyle>,
    /// The field's text scrolled to keep the caret in sight.
    scroll: Cell<f32>,
}

impl Painter {
    pub(super) fn new(gpu: &Gpu) -> Painter {
        let round = unsafe {
            gpu.d2d
                .CreateStrokeStyle(
                    &D2D1_STROKE_STYLE_PROPERTIES {
                        startCap: D2D1_CAP_STYLE_ROUND,
                        endCap: D2D1_CAP_STYLE_ROUND,
                        dashCap: D2D1_CAP_STYLE_ROUND,
                        lineJoin: D2D1_LINE_JOIN_ROUND,
                        miterLimit: 1.0,
                        dashStyle: D2D1_DASH_STYLE_SOLID,
                        dashOffset: 0.0,
                    },
                    None,
                )
                .ok()
        };
        Painter {
            kept: RefCell::new(Kept::default()),
            round,
            scroll: Cell::new(0.0),
        }
    }
}

struct Orb {
    hwnd: Cell<HWND>,
    shared: Rc<Shared>,
    scale: Cell<f32>,
    /// In pixels.
    pos: Cell<(i32, i32)>,
    size: Cell<(i32, i32)>,
    spots: Cell<Spots>,
    gfx: RefCell<Option<Gfx>>,
    painter: Painter,
    since: Instant,
    ticked: Cell<Instant>,
    /// The stone's turn past the icon's angle, in degrees.
    turn: Cell<f32>,
    hot: Cell<Option<Part>>,
    tracking: Cell<bool>,
    /// A press on the plate: where the pointer was, in screen pixels, and
    /// where the window was. A drag once it moves past the slop.
    press: Cell<Option<((i32, i32), (i32, i32))>>,
    dragged: Cell<bool>,
    /// Selecting in the field with the button held.
    selecting: Cell<bool>,
    /// The field has the keyboard.
    typing: Cell<bool>,
    /// The window in front before the field took the keyboard, to give it
    /// back to.
    before: Cell<HWND>,
    /// When the caret last moved, so it shows solid while typing.
    blink_from: Cell<Instant>,
    blink_on: Cell<bool>,
    high: Cell<Option<u16>>,
    /// The cross was clicked: hidden once the message is handled.
    gone: Cell<bool>,
    /// Speech was heard at the last frame, so a change is drawn.
    hearing: Cell<bool>,
}

thread_local! {
    static ORB: RefCell<Option<Box<Orb>>> = const { RefCell::new(None) };
}

fn with_orb<T>(f: impl FnOnce(&Orb) -> T) -> Option<T> {
    ORB.with(|o| o.borrow().as_deref().map(f))
}

/// True if it was not up and now is.
pub(super) fn open(shared: &Rc<Shared>) -> bool {
    if with_orb(|o| o.raise()).is_some() {
        return false;
    }
    match Orb::open(Rc::clone(shared)) {
        Ok(orb) => {
            ORB.with(|o| *o.borrow_mut() = Some(orb));
            true
        }
        Err(e) => {
            eprintln!("horadric: orb: {e}");
            false
        }
    }
}

/// True if it was up and now is not.
pub(super) fn close() -> bool {
    let Some(orb) = ORB.with(|o| o.borrow_mut().take()) else {
        return false;
    };
    orb.give_back();
    unsafe {
        let _ = DestroyWindow(orb.hwnd.get());
    }
    true
}

pub(super) fn hwnd() -> Option<HWND> {
    with_orb(|o| o.hwnd.get())
}

pub(super) fn clear_of(at: (i32, i32)) -> bool {
    with_orb(|o| o.clear_of(at)).unwrap_or(false)
}

pub(super) fn redraw() {
    with_orb(|o| {
        o.fit();
        o.invalidate();
    });
}

/// The monitor's work area and device name.
fn monitor_info(monitor: HMONITOR) -> (Box4, String) {
    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
    unsafe {
        if GetMonitorInfoW(monitor, &mut info as *mut MONITORINFOEXW as *mut MONITORINFO).as_bool()
        {
            let w = info.monitorInfo.rcWork;
            let end = info
                .szDevice
                .iter()
                .position(|c| *c == 0)
                .unwrap_or(info.szDevice.len());
            (
                [w.left, w.top, w.right, w.bottom],
                String::from_utf16_lossy(&info.szDevice[..end]),
            )
        } else {
            ([0, 0, 1280, 720], String::new())
        }
    }
}

fn scale_of(monitor: HMONITOR) -> f32 {
    let (mut dx, mut dy) = (96u32, 96u32);
    unsafe {
        let _ = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
    }
    dx.max(96) as f32 / 96.0
}

/// The window in front, if one is shown and not minimized, and the
/// monitor the orb goes on: that window's, else the pointer's.
fn front() -> (Option<HWND>, HMONITOR) {
    unsafe {
        let fg = GetForegroundWindow();
        let shown = !fg.is_invalid() && IsWindowVisible(fg).as_bool() && !IsIconic(fg).as_bool();
        if shown {
            return (Some(fg), MonitorFromWindow(fg, MONITOR_DEFAULTTONEAREST));
        }
        let mut p = POINT::default();
        let _ = GetCursorPos(&mut p);
        (None, MonitorFromPoint(p, MONITOR_DEFAULTTONEAREST))
    }
}

fn window_rect(hwnd: HWND) -> Option<Box4> {
    let mut r = RECT::default();
    unsafe { GetWindowRect(hwnd, &mut r).ok()? };
    Some([r.left, r.top, r.right, r.bottom])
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
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            ..Default::default()
        };
        RegisterClassW(&wc);
    }
}

fn d2(r: &Rect) -> D2D_RECT_F {
    D2D_RECT_F {
        left: r.x,
        top: r.y,
        right: r.x + r.w,
        bottom: r.y + r.h,
    }
}

fn bitmap(rt: &ID2D1RenderTarget, bgra: &[u8]) -> Result<ID2D1Bitmap> {
    let size = crate::turning::SIZE as u32;
    let props = D2D1_BITMAP_PROPERTIES {
        pixelFormat: D2D1_PIXEL_FORMAT {
            format: DXGI_FORMAT_B8G8R8A8_UNORM,
            alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
        },
        dpiX: 96.0,
        dpiY: 96.0,
    };
    unsafe {
        rt.CreateBitmap(
            D2D_SIZE_U {
                width: size,
                height: size,
            },
            Some(bgra.as_ptr() as *const c_void),
            size * 4,
            &props,
        )
    }
}

fn line_count(l: &IDWriteTextLayout) -> (u32, f32) {
    let mut m = DWRITE_TEXT_METRICS::default();
    unsafe {
        let _ = l.GetMetrics(&mut m);
    }
    (m.lineCount.max(1), m.height)
}

/// The height of up to `max` lines of `l`.
fn lines_high(l: &IDWriteTextLayout, max: u32) -> f32 {
    let (n, h) = line_count(l);
    h / n as f32 * n.min(max) as f32
}

/// The colour of the stone's runes and the row of runes for `state`.
fn ink(state: OrbState) -> Color {
    match state {
        OrbState::Idle | OrbState::Paused => theme::idle(),
        OrbState::Listening | OrbState::Thinking => theme::working(),
        OrbState::Acting => theme::done(),
        OrbState::Speaking => theme::palette().magic,
        OrbState::Asking => theme::waiting(),
    }
}

pub(super) fn spins(state: OrbState) -> bool {
    matches!(state, OrbState::Thinking | OrbState::Acting)
}

fn moves(state: OrbState) -> bool {
    !matches!(
        state,
        OrbState::Idle | OrbState::Paused | OrbState::Asking
    )
}

/// The state shown for `state` with the microphone open (`listening`)
/// and speech heard this moment (`hearing`), and whether its runes move.
/// Idle with the microphone open is Listening, its runes still until a
/// voice is heard: moving all the while it is up, the orb would draw
/// thirty frames a second for nothing and catch the eye for nothing.
fn look(state: OrbState, listening: bool, hearing: bool) -> (OrbState, bool) {
    if state == OrbState::Idle && listening {
        (OrbState::Listening, hearing)
    } else {
        (state, moves(state))
    }
}

/// How rune `i` of the row shows at `t` seconds for `state`: how much of
/// it is cut, 0 to 1, and how lit, 0 to 1.
fn rune_look(state: OrbState, i: usize, t: f32) -> (f32, f32) {
    let n = RUNE_COUNT as f32;
    let i = i as f32;
    match state {
        OrbState::Idle => (1.0, 0.25),
        OrbState::Paused => (1.0, 0.12),
        OrbState::Asking => (1.0, 0.9),
        // Cut one after another and cut again, as a hand would.
        OrbState::Listening => {
            let cycle = (t * 0.9).rem_euclid(1.4);
            ((cycle * n - i).clamp(0.0, 1.0), 0.85)
        }
        // One rune lit at a time, passing along the row.
        OrbState::Thinking => {
            let at = (t * 5.0).rem_euclid(n);
            let d = (at - i).abs().min(n - (at - i).abs());
            (1.0, (1.0 - d * 0.45).max(0.2))
        }
        // Lit in turn and left lit, the row filling as the work goes on.
        OrbState::Acting => {
            let lit = (t * 3.0).rem_euclid(n + 2.0);
            (1.0, if i < lit { 0.95 } else { 0.2 })
        }
        // Each rune taking its turn with the voice.
        OrbState::Speaking => (1.0, 0.35 + 0.6 * (t * 6.0 + i * 1.3).sin().abs()),
    }
}

impl Orb {
    fn open(shared: Rc<Shared>) -> Result<Box<Self>> {
        register_class();
        let (front, monitor) = front();
        let s = scale_of(monitor);
        let painter = Painter::new(&shared.gpu);
        let orb = Box::new(Orb {
            hwnd: Cell::new(HWND::default()),
            shared,
            scale: Cell::new(s),
            pos: Cell::new((0, 0)),
            size: Cell::new((0, 0)),
            spots: Cell::new(lay_out(false, 0.0, None)),
            gfx: RefCell::new(None),
            painter,
            since: Instant::now(),
            ticked: Cell::new(Instant::now()),
            turn: Cell::new(0.0),
            hot: Cell::new(None),
            tracking: Cell::new(false),
            press: Cell::new(None),
            dragged: Cell::new(false),
            selecting: Cell::new(false),
            typing: Cell::new(false),
            before: Cell::new(HWND::default()),
            blink_from: Cell::new(Instant::now()),
            blink_on: Cell::new(true),
            high: Cell::new(None),
            gone: Cell::new(false),
            hearing: Cell::new(false),
        });
        let spots = orb.measure();
        orb.spots.set(spots);
        let size = (
            (WIDTH * s).round() as i32,
            (spots.height * s).round() as i32,
        );
        orb.size.set(size);
        let (work, device) = monitor_info(monitor);
        let pos = match spots::get(&device) {
            Some(offset) => place::kept(work, size, offset),
            None => place::corner(
                work,
                size,
                front.and_then(window_rect),
                (MARGIN * s).round() as i32,
            ),
        };
        orb.pos.set(pos);
        unsafe {
            // Born where it shows and at its size: a window that starts
            // elsewhere and moves has been seen not to paint.
            let hwnd = CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
                CLASS,
                w!("Hireling"),
                WS_POPUP,
                pos.0,
                pos.1,
                size.0,
                size.1,
                None,
                None,
                Some(GetModuleHandleW(None)?.into()),
                Some(&*orb as *const Orb as *const c_void),
            )?;
            orb.hwnd.set(hwnd);
            let pref: DWM_WINDOW_CORNER_PREFERENCE = DWMWCP_ROUND;
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_WINDOW_CORNER_PREFERENCE,
                &pref as *const _ as *const c_void,
                std::mem::size_of::<DWM_WINDOW_CORNER_PREFERENCE>() as u32,
            );
            crate::backdrop::border(hwnd, None);
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            SetTimer(Some(hwnd), FRAME, FRAME_MS, None);
        }
        Ok(orb)
    }

    fn invalidate(&self) {
        unsafe {
            let _ = InvalidateRect(Some(self.hwnd.get()), None, false);
        }
    }

    /// Back on top of the other topmost windows, for a summons while up.
    fn raise(&self) {
        unsafe {
            let _ = SetWindowPos(
                self.hwnd.get(),
                Some(HWND_TOPMOST),
                0,
                0,
                0,
                0,
                SWP_NOACTIVATE | SWP_NOSIZE | windows::Win32::UI::WindowsAndMessaging::SWP_NOMOVE,
            );
        }
    }

    fn move_to(&self, pos: (i32, i32), size: (i32, i32)) {
        self.pos.set(pos);
        unsafe {
            let _ = SetWindowPos(
                self.hwnd.get(),
                None,
                pos.0,
                pos.1,
                size.0,
                size.1,
                SWP_NOACTIVATE | SWP_NOZORDER,
            );
        }
    }

    fn monitor(&self) -> HMONITOR {
        let (x, y) = self.pos.get();
        let (w, h) = self.size.get();
        unsafe {
            MonitorFromPoint(
                POINT {
                    x: x + w / 2,
                    y: y + h / 2,
                },
                MONITOR_DEFAULTTONEAREST,
            )
        }
    }

    fn clear_of(&self, at: (i32, i32)) -> bool {
        let s = self.scale.get();
        let (work, _) = monitor_info(self.monitor());
        let size = self.size.get();
        match place::clear_of(
            work,
            size,
            self.pos.get(),
            at,
            (CLEAR * s).round() as i32,
        ) {
            Some(pos) => {
                self.move_to(pos, size);
                true
            }
            None => false,
        }
    }

    /// What it shows now: the model and the window's own state.
    fn shown(&self) -> Shown {
        with_model(|m| Shown {
            state: m.state,
            voice: m.voice,
            mic: m.mic,
            listening: m.listening,
            hearing: self.hearing.get(),
            limit: m.limit,
            heard: m.heard.clone(),
            line: m.line.clone(),
            question: m.question.as_ref().map(|q| q.text.clone()),
            field: m.field.clone(),
            typing: self.typing.get(),
            blink_on: self.blink_on.get(),
            hot: self.hot.get(),
            turn: self.turn.get(),
        })
    }

    fn measure(&self) -> Spots {
        self.painter.measure(&self.shared.gpu, &self.shown())
    }
}

impl Painter {
    /// `text` laid out in `slot` at `width`, made again only when it changed.
    fn layout_in(
        &self,
        gpu: &Gpu,
        slot: impl Fn(&mut Kept) -> &mut Option<(String, IDWriteTextLayout)>,
        text: &str,
        fmt: &IDWriteTextFormat,
        width: f32,
        one_line: bool,
    ) -> Option<IDWriteTextLayout> {
        if text.is_empty() {
            return None;
        }
        let mut kept = self.kept.borrow_mut();
        let entry = slot(&mut kept);
        if let Some((t, l)) = entry.as_ref() {
            if t == text {
                return Some(l.clone());
            }
        }
        let l = if one_line {
            self.last_words(gpu, text, fmt, width)?
        } else {
            render::wrapped(gpu, fmt, text, width).ok()?
        };
        *entry = Some((text.to_string(), l.clone()));
        Some(l)
    }

    /// Words heard on one line, losing words from their front until they
    /// fit, so the newest are the ones in sight.
    fn last_words(&self, gpu: &Gpu, text: &str, fmt: &IDWriteTextFormat, width: f32) -> Option<IDWriteTextLayout> {
        let mut from = 0;
        loop {
            let shown = if from == 0 {
                text.to_string()
            } else {
                format!("…{}", &text[from..])
            };
            let l = render::wrapped(gpu, fmt, &shown, width).ok()?;
            unsafe {
                let _ = l.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
            }
            let next = text[from..].find(' ').map(|i| from + i + 1);
            match next {
                Some(n) if render::text_size(&l).0 > width => from = n,
                _ => return Some(l),
            }
        }
    }

    /// The parts laid out for what `shown` holds.
    pub(super) fn measure(&self, gpu: &Gpu, shown: &Shown) -> Spots {
        let (heard, line, question) = (&shown.heard, &shown.line, &shown.question);
        let inner = WIDTH - 2.0 * PAD;
        let line_h = self
            .layout_in(gpu, |k| &mut k.line, line, &gpu.small, inner, false)
            .map_or(0.0, |l| lines_high(&l, LINE_MAX));
        let question_h = question.as_ref().and_then(|q| {
            self.layout_in(gpu, |k| &mut k.question, q, &gpu.small, inner, false)
                .map(|l| lines_high(&l, QUESTION_MAX))
        });
        lay_out(!heard.is_empty(), line_h, question_h)
    }
}

impl Orb {
    /// Lays the parts out again, and grows or shrinks the window to them:
    /// down from its top in the upper half of its screen, up from its
    /// bottom in the lower, so it never runs off the edge it sits by.
    fn fit(&self) {
        let spots = self.measure();
        self.spots.set(spots);
        let s = self.scale.get();
        let size = ((WIDTH * s).round() as i32, (spots.height * s).round() as i32);
        let was = self.size.get();
        if size == was {
            return;
        }
        self.size.set(size);
        let (work, _) = monitor_info(self.monitor());
        let (x, mut y) = self.pos.get();
        if y + was.1 / 2 > (work[1] + work[3]) / 2 {
            y += was.1 - size.1;
        }
        let y = y.clamp(work[1], (work[3] - size.1).max(work[1]));
        self.move_to((x, y), size);
        if let Some(rt) = self.gfx.borrow().as_ref().and_then(|g| g.rt.cast().ok()) {
            let _ = render::resize_target(&rt, size.0 as u32, size.1 as u32);
        }
    }

    /// One frame: the stone turned on, and a paint if anything moves.
    fn tick(&self) {
        let now = Instant::now();
        let dt = now.duration_since(self.ticked.replace(now)).as_secs_f32().min(0.1);
        let (state, listening) = with_model(|m| (m.state, m.listening));
        let hearing = listening && crate::dictate::open::hearing();
        let (_, moving) = look(state, listening, hearing);
        let alive = crate::backdrop::animations_on();
        let mut paint = self.hearing.replace(hearing) != hearing;
        let turn = self.turn.get();
        if alive && (spins(state) || turn != 0.0) {
            let next = turn + dt * TURN_SPEED;
            // Done working, it turns on to the icon's own face and rests.
            let next = if !spins(state) && next >= 360.0 {
                0.0
            } else {
                next.rem_euclid(360.0 * 64.0)
            };
            self.turn.set(next);
            paint = true;
        } else if !alive && turn != 0.0 {
            self.turn.set(0.0);
            paint = true;
        }
        if alive && moving {
            paint = true;
        }
        if self.typing.get() {
            let blink = unsafe { GetCaretBlinkTime() }.clamp(200, 2000) as f32 / 1000.0;
            let on = (self.blink_from.get().elapsed().as_secs_f32() / blink) as u32 % 2 == 0;
            if self.blink_on.replace(on) != on {
                paint = true;
            }
        }
        if paint {
            self.invalidate();
        }
    }

    fn gfx(&self) -> Option<std::cell::RefMut<'_, Gfx>> {
        let mut slot = self.gfx.borrow_mut();
        if slot.is_none() {
            let (w, h) = self.size.get();
            let dpi = (self.scale.get() * 96.0).round() as u32;
            let made = render::hwnd_target(&self.shared.gpu, self.hwnd.get(), w as u32, h as u32, dpi, false)
                .and_then(|rt| Gfx::new(rt.into()));
            match made {
                Ok(g) => *slot = Some(g),
                Err(e) => {
                    eprintln!("horadric: render target for the orb: {e}");
                    return None;
                }
            }
        }
        Some(std::cell::RefMut::map(slot, |s| s.as_mut().unwrap()))
    }

    fn paint(&self) {
        let ok = {
            let Some(mut g) = self.gfx() else {
                return;
            };
            let t = if crate::backdrop::animations_on() {
                self.since.elapsed().as_secs_f32()
            } else {
                0.0
            };
            let shown = self.shown();
            unsafe { self.painter.draw(&self.shared.gpu, &mut g, &shown, &self.spots.get(), t) }
        };
        if !ok {
            // The device was lost: made again on the next paint.
            *self.gfx.borrow_mut() = None;
        } else {
            super::painted();
        }
    }
}

impl Painter {
    /// One frame of the face: `shown` laid out as `spots`, its runes as
    /// they are `t` seconds in. False when the device was lost.
    pub(super) unsafe fn draw(&self, gpu: &Gpu, g: &mut Gfx, shown: &Shown, spots: &Spots, t: f32) -> bool {
        let Shown {
            state,
            voice,
            mic,
            listening,
            limit,
            ref question,
            ref heard,
            ref line,
            ..
        } = *shown;
        let (state, moving) = look(state, listening, shown.hearing);
        let rt: &ID2D1RenderTarget = &g.rt;
        rt.BeginDraw();
        rt.Clear(Some(&color(theme::surface())));
        let lit = ink(state);

        // The stone, its runes lit in the state's colour.
        let f = crate::turning::frame_at(shown.turn);
        if let std::collections::hash_map::Entry::Vacant(e) = g.stones.entry(f) {
            let (stone, light) = crate::turning::frame(f);
            if let (Ok(a), Ok(b)) = (bitmap(rt, &stone), bitmap(rt, &light)) {
                e.insert((a, b));
            }
        }
        if let Some((stone, light)) = g.stones.get(&f) {
            let dest = D2D_RECT_F {
                left: STONE.0,
                top: STONE.1,
                right: STONE.0 + STONE.2,
                bottom: STONE.1 + STONE.2,
            };
            rt.DrawBitmap(
                stone,
                Some(&dest),
                1.0,
                D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                None,
            );
            // An opacity mask draws only without antialiasing.
            rt.SetAntialiasMode(D2D1_ANTIALIAS_MODE_ALIASED);
            let strength = match state {
                OrbState::Paused => 0.35,
                OrbState::Idle => 0.6,
                _ => 1.0,
            };
            g.brush.SetColor(&color(lit.fade(strength)));
            rt.FillOpacityMask(
                light,
                &g.brush,
                D2D1_OPACITY_MASK_CONTENT_GRAPHICS,
                Some(&dest),
                None,
            );
            rt.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
        }

        // The state's word, and the row of runes under it.
        self.text(g, &gpu.small_bold, state.word(), theme::text(), Rect::new(ROW_X, 10.0, 120.0, 20.0));
        for i in 0..RUNE_COUNT {
            // Listening and still, the row stands whole and lit: the
            // microphone is open, and that must be plain to see.
            let (cut, light) = match state {
                OrbState::Listening if !moving || t == 0.0 => (1.0, 0.7),
                _ => rune_look(state, i, t),
            };
            let c = theme::text_dim().mix(lit, light).fade(0.35 + 0.65 * light);
            let at = (ROW_X + 6.0 + i as f32 * RUNE_STEP, 44.0);
            self.rune(g, i * 5 % RUNES.len(), at, RUNE_H, c, 1.6, cut);
        }

        // A limit of the account past 80 percent: one rune, cut whole, in
        // the colour of what waits, beside the state's word.
        if limit {
            self.rune(g, 3, (ROW_X + 128.0, 20.0), 12.0, theme::waiting(), 1.4, 1.0);
        }

        // The voice switch and the cross.
        let hot = shown.hot;
        let voice_r = spots.voice;
        if hot == Some(Part::Voice) {
            self.rounded(g, &voice_r, 11.0, theme::hover_fill(), None);
        }
        self.rounded(
            g,
            &voice_r,
            11.0,
            if voice { theme::working() } else { theme::text_dim() },
            Some(1.0),
        );
        let (word, ink_v) = if voice {
            ("Voice on", theme::text())
        } else {
            ("Muted", theme::text_dim())
        };
        self.text(g, &gpu.small_centre, word, ink_v, voice_r);
        if !voice {
            // A cut through the word, as a struck rune.
            g.brush.SetColor(&color(theme::text_dim()));
            rt.DrawLine(
                Vector2 { X: voice_r.x + 10.0, Y: voice_r.y + voice_r.h - 6.0 },
                Vector2 { X: voice_r.x + voice_r.w - 10.0, Y: voice_r.y + 6.0 },
                &g.brush,
                1.2,
                self.round.as_ref(),
            );
        }
        // The mic switch: filled while the microphone is open, so being
        // heard is never missed; struck through when muted.
        let mic_r = spots.mic;
        if listening {
            self.rounded(g, &mic_r, 11.0, theme::working().fade(0.3), None);
        } else if hot == Some(Part::Mic) {
            self.rounded(g, &mic_r, 11.0, theme::hover_fill(), None);
        }
        self.rounded(
            g,
            &mic_r,
            11.0,
            if mic { theme::working() } else { theme::text_dim() },
            Some(1.0),
        );
        let (word, ink_m) = match (mic, listening) {
            (true, true) => ("Mic on", theme::text()),
            (true, false) => ("Mic", theme::text_dim()),
            (false, _) => ("Mic off", theme::text_dim()),
        };
        self.text(g, &gpu.small_centre, word, ink_m, mic_r);
        if !mic {
            g.brush.SetColor(&color(theme::text_dim()));
            rt.DrawLine(
                Vector2 { X: mic_r.x + 10.0, Y: mic_r.y + mic_r.h - 6.0 },
                Vector2 { X: mic_r.x + mic_r.w - 10.0, Y: mic_r.y + 6.0 },
                &g.brush,
                1.2,
                self.round.as_ref(),
            );
        }
        // Show: the Hireling's sessions have no tile, so this is where the
        // human looks at what they do.
        let show_r = spots.show;
        if hot == Some(Part::Show) {
            self.rounded(g, &show_r, 11.0, theme::hover_fill(), None);
        }
        self.rounded(g, &show_r, 11.0, theme::text_dim(), Some(1.0));
        self.text(g, &gpu.small_centre, "Show", theme::text_dim(), show_r);
        let c = spots.close;
        if hot == Some(Part::Close) {
            self.rounded(g, &c, 4.0, theme::hover_fill(), None);
        }
        g.brush.SetColor(&color(theme::text_dim()));
        let (cx, cy, d) = (c.x + c.w / 2.0, c.y + c.h / 2.0, 4.5);
        for (a, b) in [((-d, -d), (d, d)), ((-d, d), (d, -d))] {
            rt.DrawLine(
                Vector2 { X: cx + a.0, Y: cy + a.1 },
                Vector2 { X: cx + b.0, Y: cy + b.1 },
                &g.brush,
                1.4,
                self.round.as_ref(),
            );
        }

        // What it heard, what it says, what it asks.
        let inner = WIDTH - 2.0 * PAD;
        if let Some(r) = spots.heard {
            if let Some(l) = self.layout_in(gpu, |k| &mut k.heard, heard, &gpu.small, inner, true) {
                self.layout(g, &l, theme::text_dim(), r);
            }
        }
        if let Some(r) = spots.line {
            if let Some(l) = self.layout_in(gpu, |k| &mut k.line, line, &gpu.small, inner, false) {
                self.layout(g, &l, theme::text(), r);
            }
        }
        if let (Some(r), Some(q)) = (spots.question, question.as_deref()) {
            if let Some(l) = self.layout_in(gpu, |k| &mut k.question, q, &gpu.small, inner, false) {
                self.layout(g, &l, theme::text(), r);
            }
        }
        for (r, word, part) in [(spots.yes, "Yes", Part::Yes), (spots.no, "No", Part::No)] {
            let Some(r) = r else { continue };
            let fill = if hot == Some(part) {
                theme::press_fill()
            } else {
                theme::hover_fill()
            };
            self.rounded(g, &r, 6.0, fill, None);
            let edge = if part == Part::Yes { theme::waiting() } else { theme::text_dim() };
            self.rounded(g, &r, 6.0, edge, Some(1.0));
            self.text(g, &gpu.small_centre, word, theme::text(), r);
        }

        self.draw_field(gpu, g, shown, spots.field);

        match rt.EndDraw(None, None) {
            Ok(()) => true,
            Err(e) => {
                eprintln!("horadric: orb paint: {e}");
                false
            }
        }
    }

    unsafe fn draw_field(&self, gpu: &Gpu, g: &Gfx, shown: &Shown, r: Rect) {
        let rt: &ID2D1RenderTarget = &g.rt;
        let (field, typing) = (&shown.field, shown.typing);
        self.rounded(g, &r, 6.0, theme::well(), None);
        let edge = if typing { theme::working() } else { theme::engrave_dark() };
        self.rounded(g, &r, 6.0, edge, Some(1.0));
        let text_r = r.inset(8.0);
        if field.text.is_empty() && !typing {
            self.text(g, &gpu.small, "Type a command, Enter sends", theme::text_dim(), text_r);
            return;
        }
        let Ok(l) = render::field_layout(gpu, &field.text, &text_r, false) else {
            return;
        };
        let (content, line_h) = render::text_size(&l);
        let caret = render::caret_at(&l, field::utf16_at(&field.text, field.caret));
        let scroll = field::follow(self.scroll.get(), caret.x, 3.0, text_r.w, content + 3.0);
        self.scroll.set(scroll);
        let top = text_r.y + (text_r.h - line_h.max(caret.h)) / 2.0;
        rt.PushAxisAlignedClip(&d2(&text_r), D2D1_ANTIALIAS_MODE_ALIASED);
        let (a, b) = field.selection();
        if a != b {
            let from = field::utf16_at(&field.text, a);
            let to = field::utf16_at(&field.text, b);
            g.brush.SetColor(&color(theme::palette().term_selection));
            for s in render::range_rects(&l, from, to - from) {
                rt.FillRectangle(
                    &d2(&Rect::new(text_r.x - scroll + s.x, top + s.y, s.w, s.h)),
                    &g.brush,
                );
            }
        }
        g.brush.SetColor(&color(theme::text()));
        rt.DrawTextLayout(
            Vector2 { X: text_r.x - scroll, Y: top },
            &l,
            &g.brush,
            D2D1_DRAW_TEXT_OPTIONS_CLIP,
        );
        if typing && shown.blink_on {
            let (x0, x1) = render::caret_edges(text_r.x - scroll + caret.x);
            rt.FillRectangle(
                &D2D_RECT_F {
                    left: x0,
                    top: top + caret.y,
                    right: x1,
                    bottom: top + caret.y + caret.h,
                },
                &g.brush,
            );
        }
        rt.PopAxisAlignedClip();
    }

    unsafe fn rounded(&self, g: &Gfx, r: &Rect, radius: f32, c: Color, stroke: Option<f32>) {
        g.brush.SetColor(&color(c));
        let rr = D2D1_ROUNDED_RECT {
            rect: d2(r),
            radiusX: radius,
            radiusY: radius,
        };
        match stroke {
            Some(w) => g.rt.DrawRoundedRectangle(&rr, &g.brush, w, None),
            None => g.rt.FillRoundedRectangle(&rr, &g.brush),
        }
    }

    unsafe fn text(&self, g: &Gfx, fmt: &IDWriteTextFormat, s: &str, c: Color, r: Rect) {
        let wide: Vec<u16> = s.encode_utf16().collect();
        g.brush.SetColor(&color(c));
        g.rt.DrawText(
            &wide,
            fmt,
            &d2(&r),
            &g.brush,
            D2D1_DRAW_TEXT_OPTIONS_CLIP,
            windows::Win32::Graphics::DirectWrite::DWRITE_MEASURING_MODE_NATURAL,
        );
    }

    unsafe fn layout(&self, g: &Gfx, l: &IDWriteTextLayout, c: Color, r: Rect) {
        g.rt.PushAxisAlignedClip(&d2(&r), D2D1_ANTIALIAS_MODE_ALIASED);
        g.brush.SetColor(&color(c));
        g.rt.DrawTextLayout(
            Vector2 { X: r.x, Y: r.y },
            l,
            &g.brush,
            D2D1_DRAW_TEXT_OPTIONS_CLIP,
        );
        g.rt.PopAxisAlignedClip();
    }

    /// Rune `which` of [`RUNES`] standing upright, `h` tall and centred on
    /// `at`, `drawn` of its strokes cut in the order a hand cuts them.
    #[allow(clippy::too_many_arguments)]
    unsafe fn rune(&self, g: &Gfx, which: usize, at: (f32, f32), h: f32, ink: Color, width: f32, drawn: f32) {
        if drawn <= 0.0 {
            return;
        }
        let strokes = RUNES[which % RUNES.len()];
        let place = |(u, v): (f32, f32)| Vector2 {
            X: at.0 + u * h,
            Y: at.1 + (v - 0.5) * h,
        };
        let len = |a: (f32, f32), b: (f32, f32)| (b.0 - a.0).hypot(b.1 - a.1);
        let total: f32 = strokes
            .iter()
            .flat_map(|s| s.windows(2))
            .map(|w| len(w[0], w[1]))
            .sum();
        let mut left = total * drawn.clamp(0.0, 1.0);
        g.brush.SetColor(&color(ink));
        for seg in strokes.iter().flat_map(|s| s.windows(2)) {
            if left <= 0.0 {
                break;
            }
            let l = len(seg[0], seg[1]);
            let f = (left / l).min(1.0);
            let end = (
                seg[0].0 + (seg[1].0 - seg[0].0) * f,
                seg[0].1 + (seg[1].1 - seg[0].1) * f,
            );
            g.rt.DrawLine(place(seg[0]), place(end), &g.brush, width, self.round.as_ref());
            left -= l;
        }
    }
}

impl Orb {
    fn point(&self, lparam: LPARAM) -> (f32, f32) {
        let x = (lparam.0 & 0xFFFF) as i16 as f32;
        let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
        let s = self.scale.get();
        (x / s, y / s)
    }

    /// The field takes the keyboard: the orb comes to the front for it,
    /// and the window that was there is kept to give it back to.
    fn take_keys(&self, at: Option<(f32, f32)>) {
        let hwnd = self.hwnd.get();
        if !self.typing.get() {
            let fg = unsafe { GetForegroundWindow() };
            if fg != hwnd {
                self.before.set(fg);
            }
            unsafe {
                let _ = SetForegroundWindow(hwnd);
                let _ = SetFocus(Some(hwnd));
            }
            self.typing.set(true);
        }
        if let Some(p) = at {
            let caret = self.caret_at(p);
            with_model(|m| m.field.set_caret(caret, false));
        }
        self.blink_from.set(Instant::now());
        self.blink_on.set(true);
        self.invalidate();
    }

    /// The keyboard back to the window that had it before the field.
    fn give_back(&self) {
        if !self.typing.replace(false) {
            return;
        }
        let before = self.before.replace(HWND::default());
        unsafe {
            if !before.is_invalid() && IsWindow(Some(before)).as_bool() {
                let _ = SetForegroundWindow(before);
            }
        }
        self.invalidate();
    }

    /// The byte offset in the field nearest `p`.
    fn caret_at(&self, p: (f32, f32)) -> usize {
        let text_r = self.spots.get().field.inset(8.0);
        let text = with_model(|m| m.field.text.clone());
        match render::field_layout(&self.shared.gpu, &text, &text_r, false) {
            Ok(l) => {
                let at = render::offset_at(&l, p.0 - text_r.x + self.painter.scroll.get(), 1.0);
                field::byte_at(&text, at)
            }
            Err(_) => text.len(),
        }
    }

    fn edit(&self, f: impl FnOnce(&mut Field)) {
        with_model(|m| f(&mut m.field));
        self.blink_from.set(Instant::now());
        self.blink_on.set(true);
        self.invalidate();
    }

    fn key(&self, vk: u16) {
        let down = |k: VIRTUAL_KEY| unsafe { GetKeyState(k.0 as i32) } < 0;
        let (ctrl, shift) = (down(VK_CONTROL), down(VK_SHIFT));
        // AltGr is Ctrl and Alt: AltGr+Z types a letter in Polish, and is
        // no undo.
        let shortcut = ctrl && !down(VK_MENU);
        match VIRTUAL_KEY(vk) {
            VK_RETURN => {
                let text = with_model(|m| {
                    let t = m.field.text.trim().to_string();
                    if !t.is_empty() {
                        m.field = Field::new("", false, super::FIELD_MAX);
                    }
                    t
                });
                self.painter.scroll.set(0.0);
                if !text.is_empty() {
                    super::send(Event::Text(text));
                    self.give_back();
                }
            }
            VK_ESCAPE => self.give_back(),
            VK_LEFT => self.edit(|f| f.left(ctrl, shift)),
            VK_RIGHT => self.edit(|f| f.right(ctrl, shift)),
            VK_HOME => self.edit(|f| f.home(true, shift)),
            VK_END => self.edit(|f| f.end(true, shift)),
            VK_BACK => self.edit(|f| f.backspace(ctrl)),
            VK_DELETE if shift => self.edit(|f| clipboard::set_text(&f.cut())),
            VK_DELETE => self.edit(|f| f.delete(ctrl)),
            _ if !shortcut => {}
            k => match char::from_u32(k.0 as u32) {
                Some('A') => self.edit(Field::select_all),
                Some('C') => {
                    let s = with_model(|m| m.field.selected().to_string());
                    if !s.is_empty() {
                        clipboard::set_text(&s);
                    }
                }
                Some('X') => self.edit(|f| {
                    let s = f.cut();
                    if !s.is_empty() {
                        clipboard::set_text(&s);
                    }
                }),
                Some('V') => {
                    if let Some(s) = clipboard::get_text() {
                        self.edit(|f| f.insert(&s));
                    }
                }
                Some('Z') => self.edit(|f| {
                    f.undo();
                }),
                Some('Y') => self.edit(|f| {
                    f.redo();
                }),
                _ => {}
            },
        }
    }

    fn typed(&self, unit: u16) {
        let s = match unit {
            0xD800..=0xDBFF => {
                self.high.set(Some(unit));
                return;
            }
            0xDC00..=0xDFFF => match self.high.take() {
                Some(h) => String::from_utf16_lossy(&[h, unit]),
                None => return,
            },
            u if u < 0x20 || u == 0x7F => return,
            u => String::from_utf16_lossy(&[u]),
        };
        self.edit(|f| f.insert(&s));
    }

    fn click(&self, part: Part) {
        match part {
            Part::Voice => {
                let on = with_model(|m| {
                    m.voice = !m.voice;
                    m.voice
                });
                super::send(Event::Voice(on));
                self.invalidate();
            }
            Part::Mic => {
                let on = with_model(|m| {
                    m.mic = !m.mic;
                    m.mic
                });
                super::send(Event::Mic(on));
                self.invalidate();
            }
            Part::Show => super::send(Event::Show),
            Part::Close => self.gone.set(true),
            // Only the human says yes. A click some program sent, the
            // Hireling's own engine first of all, leaves the question up.
            Part::Yes if sent_input() => {}
            Part::Yes | Part::No => {
                let asked = with_model(|m| m.question.take());
                if let Some(q) = asked {
                    super::send(Event::Answer {
                        id: q.id,
                        yes: part == Part::Yes,
                    });
                }
                self.fit();
                self.invalidate();
            }
            Part::Field => {}
        }
    }

    fn screen_cursor() -> (i32, i32) {
        let mut p = POINT::default();
        unsafe {
            let _ = GetCursorPos(&mut p);
        }
        (p.x, p.y)
    }

    /// Keeps where the human dragged it, for its monitor.
    fn keep_place(&self) {
        let (work, device) = monitor_info(self.monitor());
        if device.is_empty() {
            return;
        }
        let (x, y) = self.pos.get();
        spots::set(&device, (x - work[0], y - work[1]));
    }

    fn handle(&self, msg: u32, wparam: WPARAM, lparam: LPARAM) -> Option<LRESULT> {
        let hwnd = self.hwnd.get();
        match msg {
            WM_PAINT => {
                self.paint();
                unsafe {
                    let _ = ValidateRect(Some(hwnd), None);
                }
                Some(LRESULT(0))
            }
            WM_ERASEBKGND => Some(LRESULT(1)),
            WM_TIMER if wparam.0 == FRAME => {
                self.tick();
                Some(LRESULT(0))
            }
            // A click never brings it forward; only the field asks for the
            // keyboard, by itself.
            WM_MOUSEACTIVATE => Some(LRESULT(MA_NOACTIVATE as isize)),
            WM_SETCURSOR if (lparam.0 & 0xFFFF) as u32 == HTCLIENT => {
                let mut p = POINT::default();
                unsafe {
                    let _ = GetCursorPos(&mut p);
                }
                let s = self.scale.get();
                let (x, y) = self.pos.get();
                let at = ((p.x - x) as f32 / s, (p.y - y) as f32 / s);
                let cursor = match self.spots.get().hit(at) {
                    Some(Part::Field) => IDC_IBEAM,
                    Some(_) => IDC_HAND,
                    None => IDC_ARROW,
                };
                unsafe {
                    if let Ok(c) = LoadCursorW(None, cursor) {
                        SetCursor(Some(c));
                    }
                }
                Some(LRESULT(1))
            }
            WM_MOUSEMOVE => {
                if !self.tracking.replace(true) {
                    let mut t = TRACKMOUSEEVENT {
                        cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: hwnd,
                        dwHoverTime: 0,
                    };
                    unsafe {
                        let _ = TrackMouseEvent(&mut t);
                    }
                }
                let p = self.point(lparam);
                if let Some((from, pos)) = self.press.get() {
                    let now = Self::screen_cursor();
                    let (dx, dy) = (now.0 - from.0, now.1 - from.1);
                    if self.dragged.get() || dx.abs() > DRAG_SLOP || dy.abs() > DRAG_SLOP {
                        self.dragged.set(true);
                        self.move_to((pos.0 + dx, pos.1 + dy), self.size.get());
                    }
                } else if self.selecting.get() {
                    let at = self.caret_at(p);
                    self.edit(|f| f.set_caret(at, true));
                }
                let hot = self.spots.get().hit(p);
                if self.hot.replace(hot) != hot {
                    self.invalidate();
                }
                Some(LRESULT(0))
            }
            WM_MOUSELEAVE => {
                self.tracking.set(false);
                if self.hot.replace(None).is_some() {
                    self.invalidate();
                }
                Some(LRESULT(0))
            }
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
                let p = self.point(lparam);
                match self.spots.get().hit(p) {
                    Some(Part::Field) => {
                        self.take_keys(Some(p));
                        self.selecting.set(true);
                        unsafe {
                            SetCapture(hwnd);
                        }
                    }
                    Some(part) => self.click(part),
                    None => {
                        self.press.set(Some((Self::screen_cursor(), self.pos.get())));
                        self.dragged.set(false);
                        unsafe {
                            SetCapture(hwnd);
                        }
                    }
                }
                Some(LRESULT(0))
            }
            WM_LBUTTONUP => {
                self.selecting.set(false);
                let dragged = self.press.take().is_some() && self.dragged.replace(false);
                unsafe {
                    if GetCapture() == hwnd {
                        let _ = ReleaseCapture();
                    }
                }
                if dragged {
                    self.keep_place();
                }
                Some(LRESULT(0))
            }
            WM_CAPTURECHANGED => {
                if HWND(lparam.0 as *mut c_void) != hwnd {
                    self.selecting.set(false);
                    if self.press.take().is_some() && self.dragged.replace(false) {
                        self.keep_place();
                    }
                }
                None
            }
            WM_KEYDOWN => {
                self.key(wparam.0 as u16);
                Some(LRESULT(0))
            }
            WM_CHAR => {
                self.typed(wparam.0 as u16);
                Some(LRESULT(0))
            }
            WM_SETFOCUS => {
                self.typing.set(true);
                self.invalidate();
                None
            }
            WM_KILLFOCUS => {
                // Clicked away: the keys went with the click, nothing to
                // give back.
                self.typing.set(false);
                self.before.set(HWND::default());
                self.invalidate();
                None
            }
            WM_DPICHANGED => {
                let dpi = (wparam.0 & 0xFFFF) as u32;
                self.scale.set(dpi.max(96) as f32 / 96.0);
                let r = unsafe { &*(lparam.0 as *const RECT) };
                self.pos.set((r.left, r.top));
                if let Some(g) = self.gfx.borrow().as_ref() {
                    unsafe { g.rt.SetDpi(dpi as f32, dpi as f32) };
                }
                // Sized for the new scale from its own layout, not the
                // rectangle Windows suggests, which scales the old size.
                self.size.set((0, 0));
                self.fit();
                self.invalidate();
                Some(LRESULT(0))
            }
            _ => None,
        }
    }
}

impl Drop for Orb {
    fn drop(&mut self) {
        unsafe {
            let _ = KillTimer(Some(self.hwnd.get()), FRAME);
        }
    }
}

/// Whether the input message being handled was sent by a program
/// (`SendInput`), not made by a device. Unknown counts as the device's, as
/// Windows says for input it can not place.
fn sent_input() -> bool {
    let mut source = INPUT_MESSAGE_SOURCE::default();
    // SAFETY: plain call into a struct of ours.
    let known = unsafe { GetCurrentInputMessageSource(&mut source) }.is_ok();
    known && source.originId == IMO_INJECTED
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if msg == WM_NCCREATE {
        let cs = &*(lparam.0 as *const CREATESTRUCTW);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, cs.lpCreateParams as isize);
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Orb;
    if ptr.is_null() {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    if msg == WM_NCDESTROY {
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    let (r, gone) = {
        let orb = &*ptr;
        (orb.handle(msg, wparam, lparam), orb.gone.replace(false))
    };
    // The Box lives in ORB, so it is dropped only here, with no reference
    // to it left.
    if gone {
        super::hide();
    }
    match r {
        Some(r) => r,
        None => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_orb_grows_with_what_it_shows() {
        let bare = lay_out(false, 0.0, None);
        assert_eq!(bare.field.y, HEAD);
        let full = lay_out(true, 36.0, Some(40.0));
        assert!(full.height > bare.height);
        let (yes, no) = (full.yes.unwrap(), full.no.unwrap());
        assert!(yes.right() < no.x);
        assert!(no.bottom() < full.field.y);
    }

    #[test]
    fn a_click_finds_its_part() {
        let s = lay_out(false, 18.0, Some(18.0));
        let mid = |r: Rect| (r.x + r.w / 2.0, r.y + r.h / 2.0);
        assert_eq!(s.hit(mid(s.voice)), Some(Part::Voice));
        assert_eq!(s.hit(mid(s.mic)), Some(Part::Mic));
        assert_eq!(s.hit(mid(s.show)), Some(Part::Show));
        // Clear of the row of runes and of the head's bottom.
        assert!(s.mic.x > ROW_X + 6.0 + RUNE_COUNT as f32 * RUNE_STEP);
        assert!(s.show.x > ROW_X + 6.0 + RUNE_COUNT as f32 * RUNE_STEP);
        assert!(s.show.right() < s.mic.x);
        assert!(s.mic.bottom() <= HEAD);
        assert_eq!(s.hit(mid(s.close)), Some(Part::Close));
        assert_eq!(s.hit(mid(s.yes.unwrap())), Some(Part::Yes));
        assert_eq!(s.hit(mid(s.field)), Some(Part::Field));
        // The stone is for dragging.
        assert_eq!(s.hit((30.0, 30.0)), None);
    }

    #[test]
    fn idle_with_the_microphone_open_is_listening_and_moves_only_at_a_voice() {
        assert_eq!(look(OrbState::Idle, true, false), (OrbState::Listening, false));
        assert_eq!(look(OrbState::Idle, true, true), (OrbState::Listening, true));
        assert_eq!(look(OrbState::Idle, false, false), (OrbState::Idle, false));
        // At work, the work shows, the microphone open or not.
        assert_eq!(look(OrbState::Thinking, true, false), (OrbState::Thinking, true));
        assert_eq!(look(OrbState::Paused, true, true), (OrbState::Paused, false));
    }

    #[test]
    fn the_row_of_runes_rests_unless_it_works() {
        for state in [OrbState::Idle, OrbState::Paused, OrbState::Asking] {
            assert_eq!(rune_look(state, 2, 0.0), rune_look(state, 2, 3.7));
        }
        assert_ne!(
            rune_look(OrbState::Thinking, 2, 0.0),
            rune_look(OrbState::Thinking, 2, 0.5)
        );
    }
}
