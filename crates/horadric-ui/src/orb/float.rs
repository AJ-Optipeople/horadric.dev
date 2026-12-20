//! The window the Hireling's cube floats in: no plate, no border, nothing
//! but the cube, its fog and its one line, over whatever is open.
//!
//! Two windows, one over the other:
//!
//! - The picture: a DirectComposition window with no surface of its own
//!   (`WS_EX_NOREDIRECTIONBITMAP`), its one composition surface drawn by
//!   the graphics card through Direct2D with per pixel alpha. Layered and
//!   transparent, so every click goes through it to whatever is under,
//!   the fog and the line included.
//! - The hand: an invisible window over it, owned by it so it always lies
//!   above it, shaped (`SetWindowRgn`) to the cube's outline. Only it
//!   takes the mouse: a click on the cube is the cube's, a click beside it
//!   is the desktop's. Layered at an alpha of 1 in 255, which takes clicks
//!   where 0 would let them through and shows nothing.
//!
//! Neither is activated by a click. The hand takes the keyboard only when
//! the host asks ([`Float::take_keys`]), for the human typing to it. It
//! draws only while something moves, and no oftener than
//! [`Cube::interval`] says a change shows: the calm turn and the fog at
//! fifteen frames a second, a tumble or a snap at the timer's fastest
//! (about the screen's rate), and nothing at all when still.
//!
//! No input a program sent reaches the host: a click or a key the
//! Hireling's own engine could make is never the human's yes. Both
//! windows have the class the orb always had, `HoradricOrb`, which the
//! Hireling never operates and never takes for the window in front.

use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::time::Instant;

use horadric_core::cube::{
    self, Cube, Frame, Look, Mood, Shader, Treatment, CROP_H, CROP_W, CUBE_Y, HALF, LINE_DY,
};
use windows::core::{w, Interface, Result, PCWSTR};
use windows::Win32::Foundation::{HMODULE, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_PIXEL_FORMAT, D2D_RECT_F,
};
use windows::Win32::Graphics::Direct2D::{
    ID2D1Bitmap, ID2D1Bitmap1, ID2D1DeviceContext, ID2D1Factory1, ID2D1RenderTarget,
    ID2D1SolidColorBrush, D2D1_BITMAP_OPTIONS_CANNOT_DRAW, D2D1_BITMAP_OPTIONS_NONE,
    D2D1_BITMAP_OPTIONS_TARGET, D2D1_BITMAP_PROPERTIES1, D2D1_DEVICE_CONTEXT_OPTIONS_NONE,
};
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP};
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_SDK_VERSION,
};
use windows::Win32::Graphics::DirectComposition::{
    DCompositionCreateDevice, IDCompositionDevice, IDCompositionSurface, IDCompositionTarget,
    IDCompositionVisual,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_ALPHA_MODE_PREMULTIPLIED, DXGI_FORMAT_B8G8R8A8_UNORM,
};
use windows::Win32::Graphics::Dxgi::{IDXGIDevice, IDXGISurface};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, CreatePolygonRgn, DeleteDC, DeleteObject, GetDC,
    GetDeviceCaps, GetStockObject, MonitorFromPoint, ReleaseDC, SelectObject, SetStretchBltMode,
    SetWindowRgn, StretchBlt, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, BLACK_BRUSH, DIB_RGB_COLORS,
    HALFTONE, HBRUSH, MONITOR_DEFAULTTONEAREST, SRCCOPY, VREFRESH, WINDING,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    ReleaseCapture, SetCapture, SetFocus, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT,
};
use windows::Win32::UI::Input::{GetCurrentInputMessageSource, IMO_INJECTED, INPUT_MESSAGE_SOURCE};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetCursorPos, GetWindowLongPtrW, KillTimer,
    LoadCursorW, RegisterClassW, SetCursor, SetForegroundWindow, SetLayeredWindowAttributes,
    SetTimer, SetWindowLongPtrW, SetWindowPos, ShowWindow, CREATESTRUCTW, GWLP_USERDATA,
    HWND_TOPMOST, IDC_HAND, LWA_ALPHA, MA_NOACTIVATE, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER,
    SW_SHOWNOACTIVATE, WM_CAPTURECHANGED, WM_CHAR, WM_CLOSE, WM_KEYDOWN, WM_KILLFOCUS,
    WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEACTIVATE, WM_MOUSEMOVE, WM_NCCREATE, WM_NCDESTROY,
    WM_RBUTTONDOWN, WM_RBUTTONUP, WM_SETCURSOR, WM_TIMER, WNDCLASSW, WS_EX_LAYERED,
    WS_EX_NOACTIVATE, WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_EX_TRANSPARENT, WS_POPUP,
};
use windows_numerics::Matrix3x2;

use super::cube::{Pen, Scene};
use super::stone::{self, Stone};
use crate::render::{little_stone, Gpu, Mini, Stones};
use crate::theme::Color;

/// The orb's class since before the cube: the Hireling's guards, the read
/// of the window in front and the list of Horadric's popups know it.
const CLASS: PCWSTR = w!("HoradricOrb");
/// Not among the `windows` crate's constants in this version.
const WM_MOUSELEAVE: u32 = 0x02A3;

/// The timers on the hand: the next frame, and the look at what is
/// behind the cube.
const FRAME: usize = 1;
const LOOK: usize = 2;
/// How often it looks at what is behind it, for the line's ink and the
/// fog's thickness, and whether the machine saves its battery: a window
/// moved under it is seen within this, and each look costs a little.
const LOOK_MS: u32 = 2000;
/// A press that moves less than this, in pixels, is a click, not a drag.
const DRAG_PX: i32 = 4;
/// The outline the hand is shaped to is brought up to date at most this
/// often: a mouse aims slower than the cube turns.
const SHAPE_S: f32 = 0.1;
/// While the real stone's shader compiles, how often a still cube looks
/// whether it is ready.
const SHADER_POLL_S: f32 = 0.5;

/// While a task is handed over to the doer, little stones circle the cube
/// as a tile's do for its subagents, so the human sees the Hireling still
/// at it though the talker has gone quiet: this many, evenly spaced.
const DOER_STONES: usize = 3;
/// Their ring, across and up and down, in DIPs of the crop at the cube's
/// own scale: over its top and under it, clear of the line.
const DOER_REACH: (f32, f32) = (13.0, 40.0);
/// A little stone's frame, in DIPs.
const DOER_STONE: f32 = 15.0;
/// Once round the ring, and once round about itself, in seconds.
const DOER_ORBIT_S: f64 = 4.8;
const DOER_SPIN_S: f64 = 3.0;
/// Rising out of the cube at the hand over, and falling back in at its
/// end, in seconds.
const DOER_RISE_S: f32 = 0.6;
/// The little stones' frame rate: the baked frames blend, so this glides.
const DOER_FRAME_S: f32 = 1.0 / 30.0;

thread_local! {
    /// A task is with the doer, kept apart from any one window so a cube
    /// shown again mid task picks it up.
    static HANDED: Cell<bool> = const { Cell::new(false) };
}

/// Whether a task is handed over to the doer now: the little stones rise
/// out of the cube, or fall back in. Called every tick; only a change
/// costs a frame, and nothing is drawn for it while no task is out.
pub fn set_handed(on: bool) {
    if HANDED.with(|h| h.replace(on)) != on {
        super::with_float(|f| f.handed_changed(on));
        super::with_edge(|e| e.set_handed(on));
    }
}

/// Whether a task is with the doer now, for a face shown mid task.
pub(super) fn handed() -> bool {
    HANDED.with(Cell::get)
}

/// What the human did on the cube.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    /// Pressed and let go on the cube without moving it.
    Click,
    /// Dragged to here: the picture's top left, in screen pixels.
    Moved((i32, i32)),
    /// The pointer came onto the cube, or left it.
    Hover(bool),
    /// Right-clicked: the host's menu.
    Menu,
    /// A key went down while the hand has the keyboard: its virtual key.
    Key(u16),
    /// A character typed while the hand has the keyboard, a UTF-16 unit.
    Char(u16),
    /// The hand lost the keyboard: the human clicked elsewhere, or the
    /// host gave it back.
    KeysLost,
    /// A frame reached the screen.
    Painted,
}

/// What draws and composes.
struct Gfx {
    comp: IDCompositionDevice,
    dc: ID2D1DeviceContext,
    _target: IDCompositionTarget,
    _root: IDCompositionVisual,
    surface: IDCompositionSurface,
    pen: Pen,
    /// The device Direct2D and the compositor draw with, which the real
    /// stone draws on too, so its picture never leaves the card.
    d3d: ID3D11Device,
    hardware: bool,
    /// The real stone, made when first wanted, and its picture as a
    /// Direct2D bitmap, kept while its size holds.
    stone: Option<Stone>,
    stone_bitmap: Option<(ID2D1Bitmap1, u32)>,
    /// The tile's baked stone frames made on this target, for the little
    /// stones circling while the doer works, and the brush that lights
    /// their runes.
    stones: RefCell<Stones>,
    brush: ID2D1SolidColorBrush,
}

/// The little stones to draw this frame, and what draws them.
struct Littles<'a> {
    stones: &'a RefCell<Stones>,
    brush: &'a ID2D1SolidColorBrush,
    minis: &'a [Mini],
    /// The cube's scale this frame, so the ring grows and shrinks with it.
    scale: f32,
}

unsafe fn d3d(hardware: bool) -> Result<ID3D11Device> {
    let mut d3d = None;
    D3D11CreateDevice(
        None,
        if hardware {
            D3D_DRIVER_TYPE_HARDWARE
        } else {
            D3D_DRIVER_TYPE_WARP
        },
        HMODULE::default(),
        D3D11_CREATE_DEVICE_BGRA_SUPPORT,
        None,
        D3D11_SDK_VERSION,
        Some(&mut d3d),
        None,
        None,
    )?;
    d3d.ok_or_else(windows::core::Error::empty)
}

pub(super) fn premultiplied() -> D2D1_PIXEL_FORMAT {
    D2D1_PIXEL_FORMAT {
        format: DXGI_FORMAT_B8G8R8A8_UNORM,
        alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
    }
}

/// A Direct3D device on the graphics card, for the real stone's shots.
pub unsafe fn hardware_device() -> Result<ID3D11Device> {
    d3d(true)
}

/// A device context on the graphics card (else WARP, on a remote
/// desktop) and the composition device beside it, and the Direct3D device
/// under both.
pub(super) unsafe fn devices(
    gpu: &Gpu,
) -> Result<(ID3D11Device, IDCompositionDevice, ID2D1DeviceContext)> {
    let d3d = d3d(true).or_else(|_| d3d(false))?;
    let dxgi: IDXGIDevice = d3d.cast()?;
    let comp: IDCompositionDevice = DCompositionCreateDevice(&dxgi)?;
    let d2d = gpu.d2d.cast::<ID2D1Factory1>()?.CreateDevice(&dxgi)?;
    let dc = d2d.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?;
    Ok((d3d, comp, dc))
}

impl Gfx {
    unsafe fn new(gpu: &Gpu, hwnd: HWND, px: (u32, u32)) -> Result<Gfx> {
        let (d3d, comp, dc) = devices(gpu)?;
        let target = comp.CreateTargetForHwnd(hwnd, true)?;
        let root = comp.CreateVisual()?;
        let surface = comp.CreateSurface(
            px.0.max(1),
            px.1.max(1),
            DXGI_FORMAT_B8G8R8A8_UNORM,
            DXGI_ALPHA_MODE_PREMULTIPLIED,
        )?;
        root.SetContent(&surface)?;
        target.SetRoot(&root)?;
        let rt: ID2D1RenderTarget = dc.cast()?;
        let pen = Pen::new(&rt, &gpu.dw)?;
        let brush = rt.CreateSolidColorBrush(&D2D1_COLOR_F::default(), None)?;
        let hardware = stone::on_hardware(&d3d);
        Ok(Gfx {
            comp,
            dc,
            _target: target,
            _root: root,
            surface,
            pen,
            d3d,
            hardware,
            stone: None,
            stone_bitmap: None,
            stones: RefCell::new(Stones::new()),
            brush,
        })
    }

    /// The real stone drawn for `frame`, as a bitmap Direct2D can lay in;
    /// None when it can not be, and the flat cube is drawn instead.
    unsafe fn stone(&mut self, frame: &Frame, p: &stone::Params) -> Result<Option<ID2D1Bitmap1>> {
        if self.stone.is_none() {
            let Some(code) = stone::code() else {
                return Ok(None);
            };
            match Stone::new(&self.d3d, &code) {
                Ok(s) => self.stone = Some(s),
                Err(e) => {
                    stone::refuse(e.to_string());
                    return Ok(None);
                }
            }
        }
        let Some(s) = self.stone.as_mut() else {
            return Ok(None);
        };
        s.render(frame, p)?;
        let side = stone::texels(p.density);
        if self.stone_bitmap.as_ref().map(|b| b.1) != Some(side) {
            let Some(tex) = s.texture() else {
                return Ok(None);
            };
            let surface: IDXGISurface = tex.cast()?;
            let bitmap = self.dc.CreateBitmapFromDxgiSurface(
                &surface,
                Some(&D2D1_BITMAP_PROPERTIES1 {
                    pixelFormat: premultiplied(),
                    dpiX: 96.0,
                    dpiY: 96.0,
                    bitmapOptions: D2D1_BITMAP_OPTIONS_NONE,
                    ..Default::default()
                }),
            )?;
            self.stone_bitmap = Some((bitmap, side));
        }
        Ok(self.stone_bitmap.as_ref().map(|b| b.0.clone()))
    }

    /// Draws all of the surface afresh and hands it to the compositor,
    /// the real stone when `look` says and it can be.
    unsafe fn paint(
        &mut self,
        scale: f32,
        frame: &Frame,
        scene: &Scene,
        look: Look,
        p: &stone::Params,
        minis: &[Mini],
    ) -> Result<()> {
        let real = match look {
            Look::Real => self.stone(frame, p)?,
            Look::Flat => None,
        };
        let real: Option<ID2D1Bitmap> = real.map(|b| b.into());
        let mut at = POINT::default();
        let dxgi: IDXGISurface = self.surface.BeginDraw(None, &mut at)?;
        let littles = Littles {
            stones: &self.stones,
            brush: &self.brush,
            minis,
            scale: frame.scale,
        };
        let drawn = paint_on(
            &self.dc,
            &self.pen,
            &dxgi,
            at,
            scale,
            frame,
            scene,
            real.as_ref(),
            (!minis.is_empty()).then_some(&littles),
        );
        self.surface.EndDraw()?;
        drawn?;
        self.comp.Commit()
    }
}

/// One frame onto a surface of the compositor's, which may be a part of a
/// larger one: drawn where `at` says, with the real stone's picture when
/// given, and the little stones when the doer works.
#[allow(clippy::too_many_arguments)]
unsafe fn paint_on(
    dc: &ID2D1DeviceContext,
    pen: &Pen,
    dxgi: &IDXGISurface,
    at: POINT,
    scale: f32,
    frame: &Frame,
    scene: &Scene,
    stone: Option<&ID2D1Bitmap>,
    littles: Option<&Littles>,
) -> Result<()> {
    let dpi = 96.0 * scale;
    let bitmap = dc.CreateBitmapFromDxgiSurface(
        dxgi,
        Some(&D2D1_BITMAP_PROPERTIES1 {
            pixelFormat: premultiplied(),
            dpiX: dpi,
            dpiY: dpi,
            bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
            ..Default::default()
        }),
    )?;
    dc.SetTarget(&bitmap);
    dc.SetDpi(dpi, dpi);
    dc.BeginDraw();
    let origin = Matrix3x2::translation(at.x as f32 / scale, at.y as f32 / scale);
    dc.SetTransform(&origin);
    let rt: ID2D1RenderTarget = dc.cast()?;
    // Only the crop is cleared: a part of a larger surface has neighbours.
    rt.PushAxisAlignedClip(
        &D2D_RECT_F {
            left: 0.0,
            top: 0.0,
            right: CROP_W,
            bottom: CROP_H,
        },
        windows::Win32::Graphics::Direct2D::D2D1_ANTIALIAS_MODE_ALIASED,
    );
    dc.Clear(Some(&D2D1_COLOR_F::default()));
    // The far side of the ring goes behind the cube and its fog, the near
    // side over them.
    let little = |behind: bool| {
        let Some(l) = littles else {
            return;
        };
        let reach = (DOER_REACH.0 * l.scale, DOER_REACH.1 * l.scale);
        let size = DOER_STONE * l.scale;
        for m in l.minis {
            let at = (CROP_W / 2.0, CUBE_Y);
            little_stone(&rt, l.brush, l.stones, at, reach, size, m, 1.0, behind);
        }
    };
    little(true);
    let drawn = pen.draw(
        &rt,
        D2D_RECT_F {
            left: 0.0,
            top: 0.0,
            right: CROP_W,
            bottom: CROP_H,
        },
        scale,
        frame,
        scene,
        stone,
    );
    little(false);
    rt.PopAxisAlignedClip();
    let ended = dc.EndDraw(None, None);
    dc.SetTarget(None);
    drawn?;
    ended
}

/// What the cube shows beside its motion, as the host sets it.
#[derive(Default)]
struct Says {
    line: String,
    own: bool,
    hint: String,
    hovering: bool,
}

/// A press on the cube: where the pointer and the picture were.
#[derive(Clone, Copy)]
struct Press {
    from: POINT,
    pos: (i32, i32),
    dragging: bool,
}

/// The floating cube. Every call is on the UI thread that made it.
pub struct Float {
    picture: HWND,
    hand: Cell<HWND>,
    gpu_gfx: RefCell<Option<Gfx>>,
    /// The app's, which lives as long as the app: [`Float::new`]'s caller
    /// keeps it alive longer than the cube.
    gpu: *const Gpu,
    born: Instant,
    cube: RefCell<Cube>,
    treatment: Cell<Treatment>,
    voice: Cell<f32>,
    fog: Cell<bool>,
    /// The human chose the simple cube: the flat one, never the real.
    simple: Cell<bool>,
    says: RefCell<Says>,
    /// Mean brightness behind the cube and behind the line, 0 to 255.
    luma: Cell<(f32, f32)>,
    saver: Cell<bool>,
    scale: Cell<f32>,
    pos: Cell<(i32, i32)>,
    press: Cell<Option<Press>>,
    /// The outline the hand was last shaped to, and when.
    shaped: RefCell<(Vec<[i32; 2]>, f32)>,
    /// The frame timer is set, and for how long.
    timer: Cell<Option<u32>>,
    /// Whether a task is with the doer, and when that last changed, by
    /// [`Float::now`]: the little stones rise or fall from then.
    handed: Cell<(bool, f64)>,
    /// The timer's shortest wait: a frame of the screen's.
    frame_ms: u32,
    on_event: Box<dyn Fn(Event)>,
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
            hCursor: LoadCursorW(None, IDC_HAND).unwrap_or_default(),
            // The hand shows black at 1 in 255: nothing.
            hbrBackground: HBRUSH(GetStockObject(BLACK_BRUSH).0),
            ..Default::default()
        };
        RegisterClassW(&wc);
    }
}

/// The scale of the monitor at a screen point.
fn scale_at(p: (i32, i32)) -> f32 {
    let (mut dx, mut dy) = (96u32, 96u32);
    unsafe {
        let m = MonitorFromPoint(POINT { x: p.0, y: p.1 }, MONITOR_DEFAULTTONEAREST);
        let _ = GetDpiForMonitor(m, MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
    }
    dx.max(96) as f32 / 96.0
}

/// The main screen's refresh rate, for the shortest wait between frames.
fn refresh_hz() -> u32 {
    unsafe {
        let dc = GetDC(None);
        let hz = GetDeviceCaps(Some(dc), VREFRESH);
        ReleaseDC(None, dc);
        // 0 and 1 mean the hardware's default.
        if hz > 1 {
            hz as u32
        } else {
            60
        }
    }
}

#[repr(C)]
#[derive(Default)]
struct PowerStatus {
    ac: u8,
    battery: u8,
    percent: u8,
    saver: u8,
    life: u32,
    full: u32,
}

#[link(name = "kernel32")]
extern "system" {
    fn GetSystemPowerStatus(status: *mut PowerStatus) -> i32;
    /// Declared here, as the battery's, rather than turning on the
    /// `windows` crate's feature for one call of the bench's.
    fn QueryProcessCycleTime(process: *mut c_void, cycles: *mut u64) -> i32;
}

/// Whether Windows saves its battery now. Declared here rather than
/// turning on the `windows` crate's power feature for one call.
fn battery_saver() -> bool {
    let mut s = PowerStatus::default();
    unsafe { GetSystemPowerStatus(&mut s) != 0 && s.saver == 1 }
}

impl Float {
    /// The cube, up at `pos` (the picture's top left, screen pixels), its
    /// fog on or not. `on_event` hears what the human does on it.
    pub fn new(
        gpu: &Gpu,
        pos: (i32, i32),
        fog: bool,
        on_event: Box<dyn Fn(Event)>,
    ) -> Result<Box<Float>> {
        register_class();
        let scale = scale_at((pos.0 + 1, pos.1 + 1));
        let size = Self::px(scale);
        unsafe {
            let instance = GetModuleHandleW(None)?;
            let picture = CreateWindowExW(
                WS_EX_NOREDIRECTIONBITMAP
                    | WS_EX_LAYERED
                    | WS_EX_TRANSPARENT
                    | WS_EX_TOPMOST
                    | WS_EX_NOACTIVATE
                    | WS_EX_TOOLWINDOW,
                CLASS,
                w!("Hireling"),
                WS_POPUP,
                pos.0,
                pos.1,
                size.0 as i32,
                size.1 as i32,
                None,
                None,
                Some(instance.into()),
                None,
            )?;
            // A layered window shows nothing until it is given its alpha.
            SetLayeredWindowAttributes(picture, Default::default(), 255, LWA_ALPHA)?;
            let gfx = match Gfx::new(gpu, picture, size) {
                Ok(g) => g,
                Err(e) => {
                    let _ = DestroyWindow(picture);
                    return Err(e);
                }
            };
            let now = 0.0;
            let mut c = Cube::new(now);
            c.hold_fog(!fog);
            let float = Box::new(Float {
                picture,
                hand: Cell::new(HWND::default()),
                gpu_gfx: RefCell::new(Some(gfx)),
                gpu: gpu as *const Gpu,
                born: Instant::now(),
                cube: RefCell::new(c),
                treatment: Cell::new(Treatment::Stone),
                voice: Cell::new(0.0),
                fog: Cell::new(fog),
                simple: Cell::new(false),
                says: RefCell::new(Says::default()),
                luma: Cell::new((40.0, 40.0)),
                saver: Cell::new(false),
                scale: Cell::new(scale),
                pos: Cell::new(pos),
                press: Cell::new(None),
                shaped: RefCell::new((Vec::new(), -1.0)),
                timer: Cell::new(None),
                // Already out when shown: the stones are up, not rising.
                handed: Cell::new((HANDED.with(Cell::get), f64::from(-DOER_RISE_S))),
                frame_ms: (1000 / refresh_hz()).max(1),
                on_event,
            });
            // Owned by the picture, so always just above it.
            let hand = CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                CLASS,
                w!(""),
                WS_POPUP,
                pos.0,
                pos.1,
                size.0 as i32,
                size.1 as i32,
                Some(picture),
                None,
                Some(instance.into()),
                Some(&*float as *const Float as *const c_void),
            )?;
            SetLayeredWindowAttributes(hand, Default::default(), 1, LWA_ALPHA)?;
            float.hand.set(hand);
            float.look();
            float.tick();
            let _ = ShowWindow(picture, SW_SHOWNOACTIVATE);
            let _ = ShowWindow(hand, SW_SHOWNOACTIVATE);
            SetTimer(Some(hand), LOOK, LOOK_MS, None);
            Ok(float)
        }
    }

    /// The window's size in pixels at `scale`.
    fn px(scale: f32) -> (u32, u32) {
        (
            (CROP_W * scale).ceil() as u32,
            (CROP_H * scale).ceil() as u32,
        )
    }

    fn now(&self) -> f64 {
        self.born.elapsed().as_secs_f64()
    }

    /// The hand takes the keyboard, the human having asked: the window in
    /// front loses it, and the host gives it back when done. False when
    /// Windows would not.
    pub fn take_keys(&self) -> bool {
        let hand = self.hand.get();
        unsafe {
            let front = SetForegroundWindow(hand).as_bool();
            let _ = SetFocus(Some(hand));
            front
        }
    }

    /// The picture's window, for takeover's covered check to leave out.
    pub fn hwnd(&self) -> HWND {
        self.picture
    }

    /// The window that takes the mouse.
    pub fn hand(&self) -> HWND {
        self.hand.get()
    }

    /// The picture's top left and size, in screen pixels.
    pub fn rect(&self) -> (i32, i32, i32, i32) {
        let (x, y) = self.pos.get();
        let (w, h) = Self::px(self.scale.get());
        (x, y, w as i32, h as i32)
    }

    /// The cube's middle relative to the picture's top left, in pixels:
    /// where a host places it from.
    pub fn middle(&self) -> (i32, i32) {
        let s = self.scale.get();
        (
            (CROP_W / 2.0 * s).round() as i32,
            (CUBE_Y * s).round() as i32,
        )
    }

    pub fn set_mood(&self, mood: Mood) {
        let t = self.now();
        let voice = self.voice.get();
        {
            let mut c = self.cube.borrow_mut();
            c.advance(t, voice);
            c.set_mood(mood, t);
            c.hold_fog(self.fog_held_for(mood));
        }
        self.kick();
    }

    /// An action happened: a quarter turn snaps, while acting.
    pub fn act(&self) {
        let t = self.now();
        {
            let mut c = self.cube.borrow_mut();
            c.advance(t, self.voice.get());
            c.act(t);
        }
        self.kick();
    }

    /// The level heard while hearing, or spoken while speaking, 0 to 1:
    /// fed as it changes, at the microphone's or the voice's pace.
    pub fn set_voice(&self, level: f32) {
        let level = level.clamp(0.0, 1.0);
        if (level - self.voice.get()).abs() < 1e-3 {
            return;
        }
        // The steps up to now ran with the level as it was.
        self.cube.borrow_mut().advance(self.now(), self.voice.get());
        self.voice.set(level);
        self.kick();
    }

    /// The one line under the cube; empty takes it away. `own` is for
    /// what the Hireling does or says, not what it heard.
    pub fn set_line(&self, text: &str, own: bool) {
        let text = text.trim();
        {
            let mut says = self.says.borrow_mut();
            if says.line == text && says.own == own {
                return;
            }
            // A line going away keeps its words while it fades.
            if !text.is_empty() {
                says.line = text.to_string();
            }
            says.own = own;
        }
        let t = self.now();
        {
            let mut c = self.cube.borrow_mut();
            c.advance(t, self.voice.get());
            c.set_line(!text.is_empty(), t);
        }
        self.kick();
    }

    /// The hint shown while the pointer is on the cube, such as what a
    /// click does. Empty for none.
    pub fn set_hint(&self, text: &str) {
        self.says.borrow_mut().hint = text.trim().to_string();
    }

    pub fn set_fog(&self, on: bool) {
        if self.fog.replace(on) != on {
            let held = self.fog_held_for(self.cube.borrow().mood());
            self.cube.borrow_mut().hold_fog(held);
            self.kick();
        }
    }

    /// The simple cube, the flat one, in place of the real stone.
    pub fn set_simple(&self, on: bool) {
        if self.simple.replace(on) != on {
            self.kick();
        }
    }

    /// The look to draw now.
    fn look_now(&self, hardware: bool) -> Look {
        Look::choose(
            self.simple.get(),
            self.saver.get(),
            hardware,
            stone::shader(),
        )
    }

    // The cage and the shards are kept as a choice the human is not
    // offered yet: the stone is the treatment decided.
    #[allow(dead_code)]
    pub fn set_treatment(&self, t: Treatment) {
        if self.treatment.replace(t) != t {
            self.kick();
        }
    }

    /// Whether the fog stands still: off, muted, or saving the battery.
    fn fog_held_for(&self, mood: Mood) -> bool {
        !self.fog.get() || mood == Mood::Muted || self.saver.get()
    }

    /// Moves the picture's top left to `pos`, screen pixels.
    pub fn move_to(&self, pos: (i32, i32)) {
        self.pos.set(pos);
        unsafe {
            for hwnd in [self.picture, self.hand.get()] {
                let _ = SetWindowPos(
                    hwnd,
                    None,
                    pos.0,
                    pos.1,
                    0,
                    0,
                    SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOSIZE,
                );
            }
        }
    }

    /// Back above the other topmost windows.
    pub fn raise(&self) {
        unsafe {
            for hwnd in [self.picture, self.hand.get()] {
                let _ = SetWindowPos(
                    hwnd,
                    Some(HWND_TOPMOST),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOACTIVATE
                        | SWP_NOSIZE
                        | windows::Win32::UI::WindowsAndMessaging::SWP_NOMOVE,
                );
            }
        }
    }

    /// Whether a screen point is on the cube itself.
    pub fn on_cube(&self, at: (i32, i32)) -> bool {
        let (x, y) = self.pos.get();
        let p = [(at.0 - x) as f32, (at.1 - y) as f32];
        let outline = self.outline_px(&self.cube.borrow().frame(self.treatment.get()));
        cube::inside(&outline, p)
    }

    /// The task went to the doer, or came back: the little stones rise or
    /// fall from now.
    fn handed_changed(&self, on: bool) {
        self.handed.set((on, self.now()));
        self.kick();
    }

    /// The little stones circling the cube at `t`, their runes in the
    /// cube's own ink; none once a task is back and they have fallen in.
    fn doer_minis(&self, t: f64, ink: Color) -> Vec<Mini> {
        let (on, since) = self.handed.get();
        let age = ((t - since) as f32 / DOER_RISE_S).max(0.0);
        let gather = match on {
            true => 1.0 - crate::motion::ease_out(age.min(1.0)),
            false if age >= 1.0 => return Vec::new(),
            false => crate::motion::ease_in_out(age),
        };
        let turn = (t / DOER_ORBIT_S).fract() as f32;
        let spin = 360.0 * (t / DOER_SPIN_S).fract() as f32;
        (0..DOER_STONES)
            .map(|k| {
                let part = k as f32 / DOER_STONES as f32;
                Mini {
                    ink,
                    turn: turn + part,
                    gather,
                    spin: spin + 360.0 * part,
                }
            })
            .collect()
    }

    /// Draws soon: something changed.
    fn kick(&self) {
        self.schedule(Some(0.0));
    }

    fn schedule(&self, wait: Option<f32>) {
        let hand = self.hand.get();
        if hand.is_invalid() {
            return;
        }
        unsafe {
            match wait {
                None => {
                    if self.timer.take().is_some() {
                        let _ = KillTimer(Some(hand), FRAME);
                    }
                }
                Some(s) => {
                    // Now is as soon as Windows will; any other wait no
                    // shorter than a frame of the screen's.
                    let ms = if s <= 0.0 {
                        1
                    } else {
                        ((s * 1000.0).round() as u32).max(self.frame_ms)
                    };
                    if self.timer.get() != Some(ms) {
                        SetTimer(Some(hand), FRAME, ms, None);
                        self.timer.set(Some(ms));
                    }
                }
            }
        }
    }

    /// The outline in the picture's pixels.
    fn outline_px(&self, frame: &Frame) -> Vec<[f32; 2]> {
        let s = self.scale.get();
        let h = HALF * frame.scale * s;
        let (cx, cy) = (CROP_W / 2.0 * s, CUBE_Y * s);
        frame
            .outline
            .iter()
            .map(|p| [cx + p[0] * h, cy - p[1] * h])
            .collect()
    }

    /// One frame: the cube run on to now, drawn, the hand shaped to it,
    /// and the next frame asked for when it will show a change.
    fn tick(&self) {
        let t = self.now();
        let frame = {
            let mut c = self.cube.borrow_mut();
            c.advance(t, self.voice.get());
            c.frame(self.treatment.get())
        };
        let scene = {
            let says = self.says.borrow();
            let (luma, line_luma) = self.luma.get();
            let hint = says.hovering && !says.hint.is_empty();
            Scene {
                line: if hint {
                    says.hint.clone()
                } else {
                    says.line.clone()
                },
                own: says.own,
                hint,
                luma,
                line_luma,
                fog: self.fog.get(),
                fog_then: false,
            }
        };
        let scale = self.scale.get();
        let params = stone::Params {
            density: scale,
            luma: scene.luma,
            fog: if scene.fog { frame.fog_alpha } else { 0.0 },
            time: t,
        };
        let ink = Color {
            r: (frame.ink.col[0] / 255.0).clamp(0.0, 1.0),
            g: (frame.ink.col[1] / 255.0).clamp(0.0, 1.0),
            b: (frame.ink.col[2] / 255.0).clamp(0.0, 1.0),
            a: 1.0,
        };
        let minis = self.doer_minis(t, ink);
        let mut waiting = false;
        let painted = match self.gpu_gfx.borrow_mut().as_mut() {
            Some(g) => {
                let look = self.look_now(g.hardware);
                waiting = look == Look::Flat
                    && g.hardware
                    && !self.simple.get()
                    && stone::shader() == Shader::Pending;
                unsafe { g.paint(scale, &frame, &scene, look, &params, &minis) }
            }
            None => Err(windows::core::Error::empty()),
        };
        if painted.is_ok() {
            (self.on_event)(Event::Painted);
        }
        if painted.is_err() {
            // A lost device, or none yet: made anew, drawn next frame.
            let gpu = unsafe { &*self.gpu };
            let made = unsafe { Gfx::new(gpu, self.picture, Self::px(scale)) };
            if let Err(e) = &made {
                eprintln!("horadric: the cube could not draw: {e}");
            }
            *self.gpu_gfx.borrow_mut() = made.ok();
            self.schedule(Some(0.25));
            return;
        }
        let wait = self.cube.borrow().interval(HALF * scale, self.fog.get());
        // Circling stones move every frame; once they have fallen in the
        // cube's own pace holds again.
        let wait = match (wait, minis.is_empty()) {
            (w, true) => w,
            (None, false) => Some(DOER_FRAME_S),
            (Some(w), false) => Some(w.min(DOER_FRAME_S)),
        };
        // The real stone's shader still compiling: looked for again soon,
        // so it takes over from the flat cube even while all is still.
        let wait = match (wait, waiting) {
            (w, false) => w,
            (None, true) => Some(SHADER_POLL_S),
            (Some(w), true) => Some(w.min(SHADER_POLL_S)),
        };
        // An outline not yet shaped to comes back when it may be, even
        // with the cube gone still.
        let wait = match (wait, self.shape(&frame, t as f32)) {
            (w, false) => w,
            (None, true) => Some(SHAPE_S),
            (Some(w), true) => Some(w.min(SHAPE_S)),
        };
        self.schedule(wait);
    }

    /// Shapes the hand to the cube's outline when it moved a pixel, at
    /// most every [`SHAPE_S`], so only the cube takes the mouse. True when
    /// a change waits for its turn.
    fn shape(&self, frame: &Frame, t: f32) -> bool {
        let outline: Vec<[i32; 2]> = self
            .outline_px(frame)
            .iter()
            .map(|p| [p[0].round() as i32, p[1].round() as i32])
            .collect();
        {
            let shaped = self.shaped.borrow();
            if shaped.0 == outline {
                return false;
            }
            if t - shaped.1 < SHAPE_S && !shaped.0.is_empty() {
                return true;
            }
        }
        let pts: Vec<POINT> = outline.iter().map(|p| POINT { x: p[0], y: p[1] }).collect();
        unsafe {
            let rgn = CreatePolygonRgn(&pts, WINDING);
            // The system owns the region from here.
            if SetWindowRgn(self.hand.get(), Some(rgn), false) == 0 {
                let _ = DeleteObject(rgn.into());
            }
        }
        *self.shaped.borrow_mut() = (outline, t);
        false
    }

    /// Looks at what is behind the cube and its line, and whether the
    /// battery is being saved.
    fn look(&self) {
        let (x, y, w, _) = self.rect();
        let s = self.scale.get();
        let line_top = ((CUBE_Y + LINE_DY - 12.0) * s) as i32;
        let line_h = (16.0 * s) as i32;
        let cube_luma = luma_of(x, y, w, (CUBE_Y * 2.0 * s) as i32);
        let line_luma = luma_of(x + w / 6, y + line_top, w * 2 / 3, line_h);
        let changed = match (cube_luma, line_luma) {
            (Some(a), Some(b)) => {
                let was = self.luma.replace((a, b));
                (was.0 - a).abs() > 8.0 || cube::dark_under(was.1) != cube::dark_under(b)
            }
            _ => false,
        };
        let saver = battery_saver();
        let saver_changed = self.saver.replace(saver) != saver;
        if saver_changed {
            let held = self.fog_held_for(self.cube.borrow().mood());
            self.cube.borrow_mut().hold_fog(held);
        }
        if changed || saver_changed {
            self.kick();
        }
    }

    unsafe fn handle(&self, msg: u32, wparam: WPARAM, lparam: LPARAM) -> Option<LRESULT> {
        let hand = self.hand.get();
        match msg {
            WM_TIMER if wparam.0 == FRAME => {
                self.timer.set(None);
                let _ = KillTimer(Some(hand), FRAME);
                self.tick();
                Some(LRESULT(0))
            }
            WM_TIMER if wparam.0 == LOOK => {
                self.look();
                Some(LRESULT(0))
            }
            WM_MOUSEACTIVATE => Some(LRESULT(MA_NOACTIVATE as isize)),
            WM_SETCURSOR => {
                let _ = SetCursor(LoadCursorW(None, IDC_HAND).ok());
                Some(LRESULT(1))
            }
            // A program's click, key or menu is dropped whole: the host
            // never hears it.
            WM_LBUTTONDOWN | WM_LBUTTONUP | WM_RBUTTONDOWN | WM_RBUTTONUP | WM_KEYDOWN
            | WM_CHAR
                if sent_input() =>
            {
                Some(LRESULT(0))
            }
            WM_RBUTTONDOWN => Some(LRESULT(0)),
            WM_RBUTTONUP => {
                (self.on_event)(Event::Menu);
                Some(LRESULT(0))
            }
            WM_KEYDOWN => {
                (self.on_event)(Event::Key(wparam.0 as u16));
                Some(LRESULT(0))
            }
            WM_CHAR => {
                (self.on_event)(Event::Char(wparam.0 as u16));
                Some(LRESULT(0))
            }
            WM_KILLFOCUS => {
                (self.on_event)(Event::KeysLost);
                Some(LRESULT(0))
            }
            // Alt+F4 with the keyboard here would destroy the hand and
            // leave the cube deaf to the mouse; the host hides it.
            WM_CLOSE => Some(LRESULT(0)),
            WM_LBUTTONDOWN => {
                let mut from = POINT::default();
                let _ = GetCursorPos(&mut from);
                self.press.set(Some(Press {
                    from,
                    pos: self.pos.get(),
                    dragging: false,
                }));
                SetCapture(hand);
                Some(LRESULT(0))
            }
            WM_MOUSEMOVE => {
                if let Some(mut p) = self.press.get() {
                    let mut now = POINT::default();
                    let _ = GetCursorPos(&mut now);
                    let (dx, dy) = (now.x - p.from.x, now.y - p.from.y);
                    if p.dragging || dx.abs() > DRAG_PX || dy.abs() > DRAG_PX {
                        p.dragging = true;
                        self.press.set(Some(p));
                        self.move_to((p.pos.0 + dx, p.pos.1 + dy));
                    }
                } else if !self.says.borrow().hovering {
                    self.says.borrow_mut().hovering = true;
                    let mut track = TRACKMOUSEEVENT {
                        cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: hand,
                        dwHoverTime: 0,
                    };
                    let _ = TrackMouseEvent(&mut track);
                    (self.on_event)(Event::Hover(true));
                    self.hint_changed();
                }
                Some(LRESULT(0))
            }
            WM_MOUSELEAVE => {
                if self.says.borrow().hovering && self.press.get().is_none() {
                    self.says.borrow_mut().hovering = false;
                    (self.on_event)(Event::Hover(false));
                    self.hint_changed();
                }
                Some(LRESULT(0))
            }
            WM_LBUTTONUP => {
                let press = self.press.take();
                let _ = ReleaseCapture();
                if let Some(p) = press {
                    if p.dragging {
                        self.moved();
                    } else {
                        (self.on_event)(Event::Click);
                    }
                }
                Some(LRESULT(0))
            }
            WM_CAPTURECHANGED => {
                if let Some(p) = self.press.take() {
                    if p.dragging {
                        self.moved();
                    }
                }
                Some(LRESULT(0))
            }
            _ => {
                let _ = lparam;
                None
            }
        }
    }

    /// The hint came or went: the line shows it, faded like any line.
    fn hint_changed(&self) {
        let says = self.says.borrow();
        if says.hint.is_empty() {
            return;
        }
        let on = says.hovering || !says.line.is_empty();
        drop(says);
        let t = self.now();
        let mut c = self.cube.borrow_mut();
        c.advance(t, self.voice.get());
        c.set_line(on, t);
        drop(c);
        self.kick();
    }

    /// A drag ended: the monitor it is on now may have another scale, and
    /// what is behind it changed.
    fn moved(&self) {
        let pos = self.pos.get();
        let scale = scale_at((pos.0 + 1, pos.1 + 1));
        if (scale - self.scale.get()).abs() > 0.01 {
            self.scale.set(scale);
            let size = Self::px(scale);
            unsafe {
                for hwnd in [self.picture, self.hand.get()] {
                    let _ = SetWindowPos(
                        hwnd,
                        None,
                        0,
                        0,
                        size.0 as i32,
                        size.1 as i32,
                        SWP_NOACTIVATE
                            | SWP_NOZORDER
                            | windows::Win32::UI::WindowsAndMessaging::SWP_NOMOVE,
                    );
                }
                let gpu = &*self.gpu;
                *self.gpu_gfx.borrow_mut() = Gfx::new(gpu, self.picture, size).ok();
            }
            self.shaped.borrow_mut().1 = -1.0;
        }
        self.look();
        self.kick();
        (self.on_event)(Event::Moved(pos));
    }
}

impl Drop for Float {
    fn drop(&mut self) {
        unsafe {
            let hand = self.hand.get();
            if !hand.is_invalid() {
                SetWindowLongPtrW(hand, GWLP_USERDATA, 0);
                let _ = DestroyWindow(hand);
            }
            *self.gpu_gfx.borrow_mut() = None;
            let _ = DestroyWindow(self.picture);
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

/// The mean brightness (Rec. 709, 0 to 255) of a part of the screen, as
/// the windows under the cube show it. Layered windows, the cube's own
/// among them, are left out of a copy of the screen without
/// `CAPTUREBLT`, so the cube never sees itself. Shrunk as it is copied:
/// a mean needs few pixels, and a copy from the screen is the costly part.
fn luma_of(x: i32, y: i32, w: i32, h: i32) -> Option<f32> {
    const N: i32 = 16;
    if w <= 0 || h <= 0 {
        return None;
    }
    unsafe {
        let screen = GetDC(None);
        let mem = CreateCompatibleDC(Some(screen));
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: N,
                biHeight: -N,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        let made = CreateDIBSection(Some(mem), &info, DIB_RGB_COLORS, &mut bits, None, 0);
        let mut out = None;
        if let Ok(bitmap) = made {
            let old = SelectObject(mem, bitmap.into());
            SetStretchBltMode(mem, HALFTONE);
            if StretchBlt(mem, 0, 0, N, N, Some(screen), x, y, w, h, SRCCOPY).as_bool() {
                let px = std::slice::from_raw_parts(bits as *const u8, (N * N * 4) as usize);
                let sum: f32 = px
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|p| 0.0722 * p[0] as f32 + 0.7152 * p[1] as f32 + 0.2126 * p[2] as f32)
                    .sum();
                out = Some(sum / (N * N) as f32);
            }
            SelectObject(mem, old);
            let _ = DeleteObject(bitmap.into());
        }
        let _ = DeleteDC(mem);
        ReleaseDC(None, screen);
        out
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if msg == WM_NCCREATE {
        let cs = &*(lparam.0 as *const CREATESTRUCTW);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, cs.lpCreateParams as isize);
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Float;
    if ptr.is_null() {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    if msg == WM_NCDESTROY {
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    match (*ptr).handle(msg, wparam, lparam) {
        Some(r) => r,
        None => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

/// `horadric hireling cube-shot --bench`: what a frame costs, drawn as
/// the window draws it (on the graphics card, into a composition surface,
/// committed) but with no window, for the real stone and the flat cube,
/// and what a look at the screen behind costs. Prints the processor time
/// a frame, the graphics card's for the real stone by its own clock, and
/// what each comes to at the state's frame rate.
pub fn bench(gpu: &Gpu) -> std::result::Result<(), String> {
    use windows::Win32::System::Threading::GetCurrentProcess;
    let err = |e: windows::core::Error| e.to_string();
    // The process's cycles, not its times: those tick in 15.6 ms steps,
    // coarser than a paced frame's whole cost.
    let cycles = || unsafe {
        let mut c = 0u64;
        QueryProcessCycleTime(GetCurrentProcess().0, &mut c);
        c as f64
    };
    // Cycles a second, by spinning this thread a fifth of a second.
    let hz = {
        let (c0, w0) = (cycles(), Instant::now());
        while w0.elapsed().as_secs_f64() < 0.2 {
            std::hint::spin_loop();
        }
        (cycles() - c0) / w0.elapsed().as_secs_f64()
    };
    let cpu = || cycles() / hz;
    unsafe {
        let (d3d, comp, dc) = devices(gpu).map_err(err)?;
        let rt: ID2D1RenderTarget = dc.cast().map_err(err)?;
        let pen = Pen::new(&rt, &gpu.dw).map_err(err)?;
        if let Ok(adapter) = d3d
            .cast::<IDXGIDevice>()
            .and_then(|d| d.GetAdapter())
            .and_then(|a| a.GetDesc())
        {
            let name = String::from_utf16_lossy(&adapter.Description);
            println!("on {}", name.trim_end_matches(char::from(0)));
        }
        let code = stone::wait();
        let mut real = match &code {
            Ok(c) if stone::on_hardware(&d3d) => {
                println!(
                    "the real stone's shader: {} in {:.0} ms",
                    if c.cached {
                        "read from its cache"
                    } else {
                        "compiled"
                    },
                    c.took.as_secs_f64() * 1000.0
                );
                Some(Stone::new(&d3d, c).map_err(err)?)
            }
            Ok(_) => {
                println!("no graphics card: the flat cube only");
                None
            }
            Err(e) => {
                println!("the real stone's shader failed: {e}");
                None
            }
        };
        println!("one frame of the cube, drawn on the graphics card and committed:");
        for look in [Look::Real, Look::Flat] {
            if look == Look::Real && real.is_none() {
                continue;
            }
            for scale in [1.0f32, 1.5, 2.0] {
                let px = Float::px(scale);
                let surface = comp
                    .CreateSurface(
                        px.0,
                        px.1,
                        DXGI_FORMAT_B8G8R8A8_UNORM,
                        DXGI_ALPHA_MODE_PREMULTIPLIED,
                    )
                    .map_err(err)?;
                let mut bitmap: Option<ID2D1Bitmap> = None;
                for (name, mood, fog) in [
                    ("listening, fog", Mood::Listening, true),
                    ("listening, no fog", Mood::Listening, false),
                    ("thinking, fog", Mood::Thinking, true),
                    ("paused, fog", Mood::Paused, true),
                ] {
                    let mut c = Cube::new(0.0);
                    c.set_mood(mood, 0.0);
                    c.set_line(true, 0.0);
                    c.advance(3.0, 0.0);
                    let wait = c.interval(HALF * scale, fog).unwrap_or(f32::INFINITY);
                    let fps = 1.0 / f64::from(wait.max(1.0 / 64.0));
                    // Paced at the state's own rate, as the window draws:
                    // back to back, the processor would only wait on the
                    // card, which at fifteen frames a second it never does.
                    // The first frames warm caches and the driver: left out.
                    const WARM: usize = 10;
                    const N: usize = 90;
                    let mut drawn = 0usize;
                    let (mut c0, w0) = (cpu(), Instant::now());
                    for i in 0..WARM + N {
                        if i == WARM {
                            c0 = cpu();
                            drawn = 0;
                        }
                        let due = w0 + std::time::Duration::from_secs_f64(i as f64 / fps);
                        if let Some(rest) = due.checked_duration_since(Instant::now()) {
                            std::thread::sleep(rest);
                        }
                        // At the state's own rate, so a stone standing in
                        // drifting fog shows what it saves.
                        let t = 3.0 + i as f64 / fps;
                        c.advance(t, 0.0);
                        let frame = c.frame(Treatment::Stone);
                        let scene = Scene {
                            line: "finding the acme mail".into(),
                            own: true,
                            hint: false,
                            luma: 30.0,
                            line_luma: 30.0,
                            fog,
                            fog_then: false,
                        };
                        let p = stone::Params {
                            density: scale,
                            luma: 30.0,
                            fog: if fog { frame.fog_alpha } else { 0.0 },
                            time: t,
                        };
                        if let (Look::Real, Some(s)) = (look, real.as_mut()) {
                            if s.render(&frame, &p).map_err(err)? {
                                drawn += 1;
                            }
                            if bitmap.is_none() {
                                let tex: IDXGISurface =
                                    s.texture().ok_or("no texture")?.cast().map_err(err)?;
                                let b = dc
                                    .CreateBitmapFromDxgiSurface(
                                        &tex,
                                        Some(&D2D1_BITMAP_PROPERTIES1 {
                                            pixelFormat: premultiplied(),
                                            dpiX: 96.0,
                                            dpiY: 96.0,
                                            bitmapOptions: D2D1_BITMAP_OPTIONS_NONE,
                                            ..Default::default()
                                        }),
                                    )
                                    .map_err(err)?;
                                bitmap = Some(b.into());
                            }
                        }
                        let mut at = POINT::default();
                        let dxgi: IDXGISurface = surface.BeginDraw(None, &mut at).map_err(err)?;
                        let stone = if look == Look::Real {
                            bitmap.as_ref()
                        } else {
                            None
                        };
                        let drawn =
                            paint_on(&dc, &pen, &dxgi, at, scale, &frame, &scene, stone, None);
                        surface.EndDraw().map_err(err)?;
                        drawn.map_err(err)?;
                        comp.Commit().map_err(err)?;
                    }
                    let _ = comp.WaitForCommitCompletion();
                    let per = (cpu() - c0) / N as f64;
                    let mut gpu_note = String::new();
                    if let (Look::Real, Some(s)) = (look, real.as_mut()) {
                        let frame = c.frame(Treatment::Stone);
                        let p = stone::Params {
                            density: scale,
                            luma: 30.0,
                            fog: if fog { 1.0 } else { 0.0 },
                            time: 1.0,
                        };
                        let mut best = f64::INFINITY;
                        for _ in 0..8 {
                            if let Ok(ms) = s.gpu_ms(&frame, &p) {
                                best = best.min(ms);
                            }
                        }
                        let gpu_ms = best;
                        let share = drawn as f64 / N as f64;
                        gpu_note = format!(
                            "; stone drawn {:.0}% of frames, {:.3} ms of the graphics card each, {:.2} ms a second",
                            share * 100.0,
                            gpu_ms,
                            gpu_ms * share * fps
                        );
                    }
                    println!(
                        "  {:4} {name:18} at {:>3}%: {:.3} ms processor a frame; {:>4.1} frames a second, {:.2}% of one core{gpu_note}",
                        if look == Look::Real { "real" } else { "flat" },
                        (scale * 100.0) as u32,
                        per * 1000.0,
                        fps,
                        per * fps * 100.0
                    );
                }
            }
        }
        let (c0, w0) = (cpu(), Instant::now());
        for _ in 0..50 {
            let _ = luma_of(100, 100, 168, 140);
        }
        println!(
            "a look at the screen behind: {:.3} ms processor, {:.3} ms wall; every {} s, {:.3}% of one core",
            (cpu() - c0) / 50.0 * 1000.0,
            w0.elapsed().as_secs_f64() / 50.0 * 1000.0,
            LOOK_MS / 1000,
            (cpu() - c0) / 50.0 / (LOOK_MS as f64 / 1000.0) * 100.0
        );
    }
    Ok(())
}
