//! `horadric hireling orb-shot`: the orb drawn offscreen to PNG files, one
//! per state, and a contact sheet of them all on a dark and a light desktop.
//!
//! An agent redesigning the orb can not open it to look: the real one opens
//! the microphone and starts a `claude` session, and nobody watches an agent's
//! test. So this draws the face with the window's own [`Painter::draw`], into a
//! WIC bitmap, from a plain terminal, with no window, microphone, session or
//! hooks, and exits.

use std::path::{Path, PathBuf};

use windows::core::{Interface, HSTRING};
use windows::Win32::Foundation::GENERIC_WRITE;
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_IGNORE, D2D1_COLOR_F, D2D1_GRADIENT_STOP, D2D1_PIXEL_FORMAT, D2D_RECT_F,
};
use windows::Win32::Graphics::Direct2D::{
    ID2D1RenderTarget, D2D1_BITMAP_PROPERTIES, D2D1_DRAW_TEXT_OPTIONS_NONE,
    D2D1_EXTEND_MODE_CLAMP, D2D1_FEATURE_LEVEL_DEFAULT, D2D1_GAMMA_2_2,
    D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES, D2D1_RENDER_TARGET_PROPERTIES,
    D2D1_RENDER_TARGET_TYPE_DEFAULT, D2D1_RENDER_TARGET_USAGE_NONE, D2D1_ROUNDED_RECT,
};
use windows::Win32::Graphics::DirectWrite::DWRITE_MEASURING_MODE_NATURAL;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_ContainerFormatPng, GUID_WICPixelFormat32bppBGR, IWICBitmap,
    IWICImagingFactory, WICBitmapCacheOnLoad, WICBitmapEncoderNoCache,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED,
};
use windows_numerics::{Matrix3x2, Vector2};

use super::window::{spins, Gfx, Painter, Shown, TURN_SPEED, WIDTH};
use super::{OrbState, FIELD_MAX};
use crate::field::Field;
use crate::render::Gpu;
use crate::theme::{self, Theme};

type Res<T> = std::result::Result<T, String>;

const USAGE: &str =
    "usage: horadric hireling orb-shot [--out <dir>] [--scale 1|1.5|2] [--theme <name>]";

/// The times an animated state is drawn at, in seconds: picked so the row
/// of runes stands differently in each for every state that moves.
const TIMES: [f32; 3] = [0.3, 0.7, 1.1];

/// One state to draw: its file name, its label, what it shows, and
/// whether it moves (then it is drawn at each of [`TIMES`]).
struct Case {
    name: &'static str,
    label: &'static str,
    shown: Shown,
    moves: bool,
}

fn bare() -> Shown {
    Shown {
        state: OrbState::Idle,
        voice: true,
        mic: true,
        listening: false,
        hearing: false,
        limit: false,
        heard: String::new(),
        line: String::new(),
        question: None,
        field: Field::new("", false, FIELD_MAX),
        typing: false,
        blink_on: true,
        hot: None,
        turn: 0.0,
    }
}

fn cases() -> Vec<Case> {
    let with = |f: &dyn Fn(&mut Shown)| {
        let mut s = bare();
        f(&mut s);
        s
    };
    let case = |name, label, moves, shown| Case {
        name,
        label,
        shown,
        moves,
    };
    vec![
        case("idle", "Idle", false, bare()),
        case(
            "listening",
            "Listening, no voice",
            false,
            with(&|s| s.listening = true),
        ),
        case(
            "listening-voice",
            "Listening, a voice heard",
            true,
            with(&|s| {
                s.listening = true;
                s.hearing = true;
                s.heard = "open the quarterly report for Acme and".into();
            }),
        ),
        case(
            "thinking",
            "Thinking",
            true,
            with(&|s| s.state = OrbState::Thinking),
        ),
        case(
            "acting",
            "Acting, a line",
            true,
            with(&|s| {
                s.state = OrbState::Acting;
                s.line = "Opening the Acme folder in Explorer and sorting it by date".into();
            }),
        ),
        case(
            "speaking",
            "Speaking, a line",
            true,
            with(&|s| {
                s.state = OrbState::Speaking;
                s.line = "The report is saved in Documents. Shall I mail it to Globex?".into();
            }),
        ),
        case(
            "paused",
            "Paused",
            false,
            with(&|s| s.state = OrbState::Paused),
        ),
        case(
            "asking",
            "Asking, a question",
            false,
            with(&|s| {
                s.state = OrbState::Asking;
                s.question = Some("Delete the 14 files in Downloads older than a year?".into());
            }),
        ),
        case(
            "muted",
            "Muted, voice and mic off",
            false,
            with(&|s| {
                s.voice = false;
                s.mic = false;
            }),
        ),
        case(
            "typing",
            "Typing in the field",
            false,
            with(&|s| {
                s.typing = true;
                s.field = Field::new("open the acme invoice fr", false, FIELD_MAX);
                // New puts the anchor at the start, which would draw the
                // whole text selected.
                s.field.end(true, false);
            }),
        ),
    ]
}

struct Args {
    out: PathBuf,
    scale: f32,
    theme: Theme,
}

fn parse(args: &[String]) -> Res<Args> {
    let mut out = std::env::temp_dir().join("horadric-orb-shot");
    let mut scale = 1.0;
    let mut theme = Theme::ALL[0];
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let mut value = || it.next().ok_or_else(|| USAGE.to_string());
        match a.as_str() {
            "--out" => out = PathBuf::from(value()?),
            "--scale" => {
                scale = match value()?.as_str() {
                    "1" => 1.0,
                    "1.5" => 1.5,
                    "2" => 2.0,
                    _ => return Err(USAGE.into()),
                }
            }
            "--theme" => {
                let name = value()?.to_lowercase();
                theme = Theme::ALL
                    .into_iter()
                    .find(|t| t.key() == name || t.label().to_lowercase() == name)
                    .ok_or_else(|| {
                        let keys: Vec<_> = Theme::ALL.iter().map(|t| t.key()).collect();
                        format!("no theme {name}; there are {}", keys.join(", "))
                    })?;
            }
            _ => return Err(USAGE.into()),
        }
    }
    Ok(Args { out, scale, theme })
}

/// One face drawn: its label and its pixels, `w` by `h` in DIPs.
struct Shot {
    label: String,
    bitmap: IWICBitmap,
    w: f32,
    h: f32,
}

pub fn run(args: &[String]) -> Res<()> {
    let args = parse(args)?;
    theme::set(args.theme);
    std::fs::create_dir_all(&args.out).map_err(|e| format!("{}: {e}", args.out.display()))?;
    let err = |e: windows::core::Error| e.to_string();
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let wic: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).map_err(err)?;
        let gpu = Gpu::new().map_err(err)?;
        let s = args.scale;
        let mut shots = Vec::new();
        for (n, case) in cases().into_iter().enumerate() {
            let times: &[f32] = if case.moves { &TIMES } else { &[0.0] };
            for &t in times {
                let mut shown = case.shown.clone();
                if spins(shown.state) {
                    shown.turn = (t * TURN_SPEED).rem_euclid(360.0);
                }
                let (bitmap, w, h) = face(&wic, &gpu, &shown, s, t).map_err(err)?;
                let (file, label) = if case.moves {
                    (
                        format!("{:02}-{}-t{t:.1}.png", n + 1, case.name),
                        format!("{}, t {t:.1} s", case.label),
                    )
                } else {
                    (format!("{:02}-{}.png", n + 1, case.name), case.label.to_string())
                };
                let path = args.out.join(file);
                save_png(&wic, &bitmap, &path).map_err(err)?;
                println!("{}", path.display());
                shots.push(Shot { label, bitmap, w, h });
            }
        }
        let sheet = sheet(&wic, &gpu, &shots, s, args.theme).map_err(err)?;
        let path = args.out.join("contact-sheet.png");
        save_png(&wic, &sheet, &path).map_err(err)?;
        println!("{}", path.display());
    }
    Ok(())
}

/// A WIC bitmap `w` by `h` pixels and a render target on it at scale `s`,
/// opaque like the window's so text gets the same ClearType.
unsafe fn target(
    wic: &IWICImagingFactory,
    gpu: &Gpu,
    w: u32,
    h: u32,
    s: f32,
) -> windows::core::Result<(IWICBitmap, ID2D1RenderTarget)> {
    let bitmap = wic.CreateBitmap(w.max(1), h.max(1), &GUID_WICPixelFormat32bppBGR, WICBitmapCacheOnLoad)?;
    let props = D2D1_RENDER_TARGET_PROPERTIES {
        r#type: D2D1_RENDER_TARGET_TYPE_DEFAULT,
        pixelFormat: D2D1_PIXEL_FORMAT {
            format: DXGI_FORMAT_B8G8R8A8_UNORM,
            alphaMode: D2D1_ALPHA_MODE_IGNORE,
        },
        dpiX: 96.0 * s,
        dpiY: 96.0 * s,
        usage: D2D1_RENDER_TARGET_USAGE_NONE,
        minLevel: D2D1_FEATURE_LEVEL_DEFAULT,
    };
    let rt = gpu.d2d.CreateWicBitmapRenderTarget(&bitmap, &props)?;
    rt.SetTextRenderingParams(&gpu.text_params);
    Ok((bitmap, rt))
}

/// The face for `shown` at `t`, sized as the window would size itself.
unsafe fn face(
    wic: &IWICImagingFactory,
    gpu: &Gpu,
    shown: &Shown,
    s: f32,
    t: f32,
) -> windows::core::Result<(IWICBitmap, f32, f32)> {
    // A painter each, so no field scroll or laid out text carries over.
    let painter = Painter::new(gpu);
    let spots = painter.measure(gpu, shown);
    let (w, h) = ((WIDTH * s).round() as u32, (spots.height * s).round() as u32);
    let (bitmap, rt) = target(wic, gpu, w, h, s)?;
    let mut g = Gfx::new(rt)?;
    if !painter.draw(gpu, &mut g, shown, &spots, t) {
        return Err(windows::core::Error::from(windows::Win32::Foundation::E_FAIL));
    }
    Ok((bitmap, WIDTH, spots.height))
}

fn rgb(r: u8, g: u8, b: u8, a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: r as f32 / 255.0,
        g: g as f32 / 255.0,
        b: b as f32 / 255.0,
        a,
    }
}

fn rect(x: f32, y: f32, w: f32, h: f32) -> D2D_RECT_F {
    D2D_RECT_F {
        left: x,
        top: y,
        right: x + w,
        bottom: y + h,
    }
}

const COLS: usize = 4;
const MARGIN: f32 = 32.0;
const GAP: f32 = 28.0;
const TITLE_H: f32 = 36.0;
const LABEL_H: f32 = 22.0;
/// Windows 11 rounds a DWMWCP_ROUND window's corners by this, in DIPs.
const CORNER: f32 = 8.0;

/// A desktop's look behind the faces: its wallpaper's two ends, and the
/// ink its labels are written in.
struct Desk {
    name: &'static str,
    top: D2D1_COLOR_F,
    bottom: D2D1_COLOR_F,
    ink: D2D1_COLOR_F,
    shadow: f32,
}

/// Every face labelled on a dark desktop and again on a light one.
unsafe fn sheet(
    wic: &IWICImagingFactory,
    gpu: &Gpu,
    shots: &[Shot],
    s: f32,
    theme: Theme,
) -> windows::core::Result<IWICBitmap> {
    let rows: Vec<f32> = shots
        .chunks(COLS)
        .map(|row| row.iter().map(|x| x.h).fold(0.0, f32::max) + LABEL_H + GAP)
        .collect();
    let panel_h = MARGIN + TITLE_H + rows.iter().sum::<f32>() + MARGIN - GAP;
    let width = 2.0 * MARGIN + COLS as f32 * WIDTH + (COLS - 1) as f32 * GAP;
    let height = 2.0 * panel_h;
    let (bitmap, rt) = target(
        wic,
        gpu,
        (width * s).ceil() as u32,
        (height * s).ceil() as u32,
        s,
    )?;
    let desks = [
        Desk {
            name: "dark desktop",
            top: rgb(0x1f, 0x2a, 0x3d, 1.0),
            bottom: rgb(0x0c, 0x10, 0x18, 1.0),
            ink: rgb(0xe8, 0xec, 0xf2, 1.0),
            shadow: 0.10,
        },
        Desk {
            name: "light desktop",
            top: rgb(0xe9, 0xef, 0xf7, 1.0),
            bottom: rgb(0xc4, 0xd2, 0xe4, 1.0),
            ink: rgb(0x1a, 0x1f, 0x29, 1.0),
            shadow: 0.06,
        },
    ];
    let brush = rt.CreateSolidColorBrush(&rgb(0, 0, 0, 1.0), None)?;
    let faces = shots
        .iter()
        .map(|shot| {
            let props = D2D1_BITMAP_PROPERTIES {
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_IGNORE,
                },
                dpiX: 96.0 * s,
                dpiY: 96.0 * s,
            };
            let b = rt.CreateBitmapFromWicBitmap(&shot.bitmap, Some(&props))?;
            rt.CreateBitmapBrush(&b, None, None)
        })
        .collect::<windows::core::Result<Vec<_>>>()?;
    rt.BeginDraw();
    for (p, desk) in desks.iter().enumerate() {
        let top = p as f32 * panel_h;
        let stops = [
            D2D1_GRADIENT_STOP {
                position: 0.0,
                color: desk.top,
            },
            D2D1_GRADIENT_STOP {
                position: 1.0,
                color: desk.bottom,
            },
        ];
        let stops = rt.CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)?;
        let wall = rt.CreateLinearGradientBrush(
            &D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                startPoint: Vector2 { X: 0.0, Y: top },
                endPoint: Vector2 {
                    X: width,
                    Y: top + panel_h,
                },
            },
            None,
            &stops,
        )?;
        rt.FillRectangle(&rect(0.0, top, width, panel_h), &wall);
        brush.SetColor(&desk.ink);
        let title = format!(
            "The Hireling's orb, theme {}, scale {s}, on a {}",
            theme.label(),
            desk.name
        );
        text(&rt, gpu, &brush, &title, rect(MARGIN, top + MARGIN - 8.0, width, TITLE_H), true);
        let mut y = top + MARGIN + TITLE_H;
        for (r, (row, h)) in shots.chunks(COLS).zip(&rows).enumerate() {
            for (i, shot) in row.iter().enumerate() {
                let n = r * COLS + i;
                let x = MARGIN + i as f32 * (WIDTH + GAP);
                brush.SetColor(&desk.ink);
                text(&rt, gpu, &brush, &shot.label, rect(x, y, WIDTH, LABEL_H), false);
                let fy = y + LABEL_H;
                // A soft shadow, as Windows gives a rounded window.
                for k in 1..=8 {
                    let k = k as f32;
                    brush.SetColor(&rgb(0, 0, 0, desk.shadow / k));
                    rt.FillRoundedRectangle(
                        &D2D1_ROUNDED_RECT {
                            rect: rect(x - k, fy - k + 3.0, shot.w + 2.0 * k, shot.h + 2.0 * k),
                            radiusX: CORNER + k,
                            radiusY: CORNER + k,
                        },
                        &brush,
                    );
                }
                let face = &faces[n];
                face.SetTransform(&Matrix3x2::translation(x, fy));
                rt.FillRoundedRectangle(
                    &D2D1_ROUNDED_RECT {
                        rect: rect(x, fy, shot.w, shot.h),
                        radiusX: CORNER,
                        radiusY: CORNER,
                    },
                    &face.cast::<windows::Win32::Graphics::Direct2D::ID2D1Brush>()?,
                );
            }
            y += h;
        }
    }
    rt.EndDraw(None, None)?;
    Ok(bitmap)
}

unsafe fn text(
    rt: &ID2D1RenderTarget,
    gpu: &Gpu,
    brush: &windows::Win32::Graphics::Direct2D::ID2D1SolidColorBrush,
    s: &str,
    r: D2D_RECT_F,
    bold: bool,
) {
    let wide: Vec<u16> = s.encode_utf16().collect();
    let fmt = if bold { &gpu.title } else { &gpu.small };
    rt.DrawText(
        &wide,
        fmt,
        &r,
        brush,
        D2D1_DRAW_TEXT_OPTIONS_NONE,
        DWRITE_MEASURING_MODE_NATURAL,
    );
}

unsafe fn save_png(wic: &IWICImagingFactory, bitmap: &IWICBitmap, path: &Path) -> windows::core::Result<()> {
    let stream = wic.CreateStream()?;
    stream.InitializeFromFilename(&HSTRING::from(path.as_os_str()), GENERIC_WRITE.0)?;
    let encoder = wic.CreateEncoder(&GUID_ContainerFormatPng, std::ptr::null())?;
    encoder.Initialize(&stream, WICBitmapEncoderNoCache)?;
    let mut frame = None;
    encoder.CreateNewFrame(&mut frame, std::ptr::null_mut())?;
    let frame = frame.ok_or_else(|| windows::core::Error::from(windows::Win32::Foundation::E_FAIL))?;
    frame.Initialize(None)?;
    frame.WriteSource(bitmap, std::ptr::null())?;
    frame.Commit()?;
    encoder.Commit()
}
