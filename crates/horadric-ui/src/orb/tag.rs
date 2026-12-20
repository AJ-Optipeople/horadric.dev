//! The edge's tag: a small black plate hanging from the middle of the
//! band while the Hireling asks for the talk keys, the asking's line and,
//! under it, its hint (decided 2026-12-20, docs/plan/skydive.md, Push to
//! talk). The band itself takes no input and has no line; the tag is the
//! one thing on the edge that does, and only while it is up.
//!
//! Its own small window rather than a part of the band's: the band must
//! let every click through to the title bars under it, which a layered
//! window does only as a whole. A click on the tag is what a click on the
//! cube is while it asks, and it takes the keyboard while the capture
//! waits, since a key is captured only while a window of Horadric's is in
//! front. Black like the band, plain ink, no glow.

use std::cell::{Cell, RefCell};
use std::ffi::c_void;

use windows::core::{w, Result, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F;
use windows::Win32::Graphics::Direct2D::{
    ID2D1HwndRenderTarget, ID2D1SolidColorBrush, D2D1_DRAW_TEXT_OPTIONS_NONE,
};
use windows::Win32::Graphics::DirectWrite::{
    IDWriteTextFormat, IDWriteTextLayout, DWRITE_TEXT_METRICS,
};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreateRoundRectRgn, EndPaint, GetStockObject, SetWindowRgn, BLACK_BRUSH, HBRUSH,
    PAINTSTRUCT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::SetFocus;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetWindowLongPtrW, LoadCursorW, RegisterClassW,
    SetForegroundWindow, SetWindowLongPtrW, SetWindowPos, ShowWindow, CREATESTRUCTW, GWLP_USERDATA,
    HWND_TOPMOST, IDC_HAND, MA_NOACTIVATE, SWP_NOACTIVATE, SW_SHOWNOACTIVATE, WM_CLOSE,
    WM_KILLFOCUS, WM_LBUTTONDOWN, WM_MOUSEACTIVATE, WM_NCCREATE, WM_NCDESTROY, WM_PAINT, WNDCLASSW,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};
use windows_numerics::Vector2;

use crate::render::{hwnd_target, Gpu};

/// Known to the Hireling's guards as the orb's, as the band is.
const CLASS: PCWSTR = w!("HoradricEdgeTag");

/// Room round the words, and between the two lines, in DIPs.
const PAD_X: f32 = 18.0;
const PAD_TOP: f32 = 8.0;
const GAP: f32 = 2.0;
const PAD_BOTTOM: f32 = 9.0;
/// The bottom corners' radius, in DIPs.
const ROUND: f32 = 8.0;

/// What the human did on the tag.
pub enum TagEvent {
    Click,
    /// It had the keyboard and the human clicked elsewhere.
    KeysLost,
}

pub struct Tag {
    hwnd: Cell<HWND>,
    /// The app's, which lives as long as the app.
    gpu: *const Gpu,
    scale: f32,
    /// The middle of the monitor's top edge, in screen pixels.
    anchor: (i32, i32),
    text: RefCell<(String, String)>,
    rt: RefCell<Option<(ID2D1HwndRenderTarget, ID2D1SolidColorBrush)>>,
    on: fn(TagEvent),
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
            // Black from the first frame, before Direct2D has drawn.
            hbrBackground: HBRUSH(GetStockObject(BLACK_BRUSH).0),
            hCursor: LoadCursorW(None, IDC_HAND).unwrap_or_default(),
            ..Default::default()
        };
        RegisterClassW(&wc);
    }
}

impl Tag {
    /// The tag, hanging from `anchor`, the middle of a monitor's top edge
    /// in screen pixels, at `scale`.
    pub fn new(
        gpu: &Gpu,
        anchor: (i32, i32),
        scale: f32,
        line: &str,
        hint: &str,
        on: fn(TagEvent),
    ) -> Result<Box<Tag>> {
        register_class();
        let tag = Box::new(Tag {
            hwnd: Cell::new(HWND::default()),
            gpu: gpu as *const Gpu,
            scale,
            anchor,
            text: RefCell::new((line.to_string(), hint.to_string())),
            rt: RefCell::new(None),
            on,
        });
        unsafe {
            let instance = GetModuleHandleW(None)?;
            let hwnd = CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                CLASS,
                w!("Hireling"),
                WS_POPUP,
                anchor.0,
                anchor.1,
                1,
                1,
                None,
                None,
                Some(instance.into()),
                Some(&*tag as *const Tag as *const c_void),
            )?;
            tag.hwnd.set(hwnd);
            tag.fit();
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        }
        Ok(tag)
    }

    /// New words; the same ones change nothing.
    pub fn set_text(&self, line: &str, hint: &str) {
        {
            let mut t = self.text.borrow_mut();
            if t.0 == line && t.1 == hint {
                return;
            }
            *t = (line.to_string(), hint.to_string());
        }
        self.fit();
    }

    /// The tag takes the keyboard, so a key pressed reaches the capture.
    pub fn take_keys(&self) {
        unsafe {
            let _ = SetForegroundWindow(self.hwnd.get());
            let _ = SetFocus(Some(self.hwnd.get()));
        }
    }

    pub fn hwnd(&self) -> HWND {
        self.hwnd.get()
    }

    fn gpu(&self) -> &Gpu {
        unsafe { &*self.gpu }
    }

    unsafe fn layout(
        &self,
        text: &str,
        format: &IDWriteTextFormat,
    ) -> Result<(IDWriteTextLayout, f32, f32)> {
        let wide: Vec<u16> = text.encode_utf16().collect();
        let layout = self
            .gpu()
            .dw
            .CreateTextLayout(&wide, format, 2000.0, 100.0)?;
        let mut m = DWRITE_TEXT_METRICS::default();
        layout.GetMetrics(&mut m)?;
        Ok((layout, m.widthIncludingTrailingWhitespace, m.height))
    }

    /// The size the words want, in DIPs.
    fn size(&self) -> (f32, f32) {
        let t = self.text.borrow();
        unsafe {
            let line = self.layout(&t.0, &self.gpu().body).map(|l| (l.1, l.2));
            let hint = self.layout(&t.1, &self.gpu().small).map(|l| (l.1, l.2));
            let (lw, lh) = line.unwrap_or((120.0, 18.0));
            let (hw, hh) = hint.unwrap_or((120.0, 16.0));
            (
                lw.max(hw) + 2.0 * PAD_X,
                PAD_TOP + lh + GAP + hh + PAD_BOTTOM,
            )
        }
    }

    /// Sized to its words and hung, centred, from the anchor, its bottom
    /// corners rounded.
    fn fit(&self) {
        let (w, h) = self.size();
        let s = self.scale;
        let (pw, ph) = ((w * s).ceil() as i32, (h * s).ceil() as i32);
        let r = (ROUND * s).round() as i32;
        let hwnd = self.hwnd.get();
        unsafe {
            let _ = SetWindowPos(
                hwnd,
                Some(HWND_TOPMOST),
                self.anchor.0 - pw / 2,
                self.anchor.1,
                pw,
                ph,
                SWP_NOACTIVATE,
            );
            // Rounded above the top as well, where nothing shows: only the
            // bottom corners are round.
            let rgn = CreateRoundRectRgn(0, -2 * r, pw + 1, ph + 1, 2 * r, 2 * r);
            let _ = SetWindowRgn(hwnd, Some(rgn), true);
        }
        *self.rt.borrow_mut() = None;
    }

    unsafe fn paint(&self) -> Result<()> {
        if self.rt.borrow().is_none() {
            let (w, h) = self.size();
            let s = self.scale;
            let rt = hwnd_target(
                self.gpu(),
                self.hwnd.get(),
                (w * s).ceil() as u32,
                (h * s).ceil() as u32,
                (96.0 * s).round() as u32,
                false,
            )?;
            let brush = rt.CreateSolidColorBrush(&ink(1.0), None)?;
            *self.rt.borrow_mut() = Some((rt, brush));
        }
        let held = self.rt.borrow();
        let Some((rt, brush)) = held.as_ref() else {
            return Ok(());
        };
        let (w, _) = self.size();
        let t = self.text.borrow();
        let (line, lw, lh) = self.layout(&t.0, &self.gpu().body)?;
        let (hint, hw, _) = self.layout(&t.1, &self.gpu().small)?;
        rt.BeginDraw();
        rt.Clear(Some(&D2D1_COLOR_F {
            r: 0.0,
            g: 0.0,
            b: 0.0,
            a: 1.0,
        }));
        brush.SetColor(&ink(0.88));
        rt.DrawTextLayout(
            Vector2 {
                X: (w - lw) / 2.0,
                Y: PAD_TOP,
            },
            &line,
            brush,
            D2D1_DRAW_TEXT_OPTIONS_NONE,
        );
        brush.SetColor(&ink(0.55));
        rt.DrawTextLayout(
            Vector2 {
                X: (w - hw) / 2.0,
                Y: PAD_TOP + lh + GAP,
            },
            &hint,
            brush,
            D2D1_DRAW_TEXT_OPTIONS_NONE,
        );
        let ended = rt.EndDraw(None, None);
        drop(held);
        if ended.is_err() {
            // A lost device: made anew at the next paint.
            *self.rt.borrow_mut() = None;
        }
        ended
    }

    unsafe fn handle(&self, msg: u32) -> Option<LRESULT> {
        match msg {
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                BeginPaint(self.hwnd.get(), &mut ps);
                let _ = self.paint();
                let _ = EndPaint(self.hwnd.get(), &ps);
                Some(LRESULT(0))
            }
            WM_MOUSEACTIVATE => Some(LRESULT(MA_NOACTIVATE as isize)),
            WM_LBUTTONDOWN => {
                (self.on)(TagEvent::Click);
                Some(LRESULT(0))
            }
            WM_KILLFOCUS => {
                (self.on)(TagEvent::KeysLost);
                None
            }
            // Only the band puts it away.
            WM_CLOSE => Some(LRESULT(0)),
            _ => None,
        }
    }
}

/// A grey of `v`, the band's plain ink.
fn ink(v: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: v,
        g: v,
        b: v,
        a: 1.0,
    }
}

impl Drop for Tag {
    fn drop(&mut self) {
        unsafe {
            let hwnd = self.hwnd.get();
            *self.rt.borrow_mut() = None;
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
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Tag;
    if ptr.is_null() || msg == WM_NCDESTROY {
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    match (*ptr).handle(msg) {
        Some(r) => r,
        None => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}
