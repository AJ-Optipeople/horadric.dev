//! `horadric hireling cube-shot`: the Hireling's cube drawn offscreen to
//! PNG files, every state at several moments, and contact sheets over a
//! dark and a light window, fog on and off, at each scale and in each
//! treatment.
//!
//! The cube is drawn by [`super::cube::Pen`], the window's own drawing,
//! with the real stone (`orb/stone.rs`) drawn on the graphics card and
//! read back, and the flat one in sheets of their own (`flat-*.png`);
//! from a story told to [`horadric_core::cube::Cube`] at fixed times, so
//! what is drawn here is what the window would show at those moments. No
//! window, microphone or session is opened.

use std::path::{Path, PathBuf};

use horadric_core::cube::{Cube, Frame, Mood, Treatment, CROP_H, CROP_W};
use windows::core::HSTRING;
use windows::Win32::Foundation::GENERIC_WRITE;
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_PIXEL_FORMAT, D2D_RECT_F, D2D_SIZE_U,
};
use windows::Win32::Graphics::Direct2D::{
    ID2D1Bitmap, ID2D1RenderTarget, D2D1_BITMAP_PROPERTIES, D2D1_DRAW_TEXT_OPTIONS_NONE,
    D2D1_FEATURE_LEVEL_DEFAULT, D2D1_RENDER_TARGET_PROPERTIES, D2D1_RENDER_TARGET_TYPE_DEFAULT,
    D2D1_RENDER_TARGET_USAGE_NONE,
};
use windows::Win32::Graphics::DirectWrite::DWRITE_MEASURING_MODE_NATURAL;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_ContainerFormatPng, GUID_WICPixelFormat32bppPBGRA, IWICBitmap,
    IWICImagingFactory, WICBitmapCacheOnLoad, WICBitmapEncoderNoCache,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED,
};
use windows_numerics::Matrix3x2;

use super::cube::{Pen, Scene};
use super::stone::{self, Stone};
use crate::render::Gpu;

type Res<T> = std::result::Result<T, String>;

const USAGE: &str = "usage: horadric hireling cube-shot [--out <dir>] [--bench]";

/// The moments each state is drawn at, in seconds after it began: early in
/// its ease, mid motion, and settled.
const TIMES: [f64; 3] = [0.35, 1.2, 2.6];

/// When the shot's actions happen, as the prototype's acting runs them:
/// the first a fifth of a second in, then every 1.15 seconds.
const SNAPS: [f64; 3] = [0.2, 1.35, 2.5];

/// The prototype's fake voice: syllables a third of a second apart, so
/// hearing and speaking are drawn with a voice that comes and goes.
fn voice(t: f64, seed: f64) -> f32 {
    let hash = |n: f64| {
        let x = (n * 127.1 + 311.7).sin() * 43758.5453;
        x - x.floor()
    };
    if t < 0.0 {
        return 0.0;
    }
    let slot = (t / 0.3).floor();
    let local = t - slot * 0.3;
    let on = 0.16 + 0.12 * hash(slot + seed);
    if local > on {
        return (0.05 * hash((t * 40.0).floor() + seed)) as f32;
    }
    let env = (std::f64::consts::PI * local / on).sin().powf(0.6);
    let amp = 0.4 + 0.6 * hash(slot * 3.1 + seed * 7.0);
    (env * amp * (0.8 + 0.2 * (t * 41.0 + seed).sin().abs())).min(1.0) as f32
}

/// What a state says under the cube, and whether it is its own: lines the
/// Hireling really says, fitted as the orb fits them, so a line too long
/// for the crop shows here first.
fn line(mood: Mood) -> (String, bool) {
    use horadric_core::cube::{heard_line, said_line, tail, LINE_CHARS};
    let said = |s: &str| (said_line(s), true);
    match mood {
        Mood::Listening | Mood::Muted => (String::new(), false),
        Mood::Hearing => (
            heard_line("please move the meeting with acme to friday at ten"),
            false,
        ),
        Mood::Thinking => said("On it."),
        Mood::Acting => said("click reply button"),
        Mood::Speaking => said("Drafted the reply for Thursday at ten. Shall I send it?"),
        Mood::Asking => said("click Send?"),
        Mood::Typing => (
            format!("{}\u{258F}", tail("move it to fri", LINE_CHARS - 1)),
            false,
        ),
        Mood::Paused => said("Paused, since you took the mouse or keys."),
        Mood::Error => said("That did not finish: Outlook is not answering"),
    }
}

/// The cube told `mood` at 0 and run to `t`, as the window would run it.
fn told(mood: Mood, t: f64) -> Cube {
    let mut c = Cube::new(-3.0);
    // Three seconds of listening first, so every state starts from the
    // cube at rest, as it would on screen.
    c.advance(0.0, 0.0);
    c.set_mood(mood, 0.0);
    c.set_line(!line(mood).0.is_empty(), 0.0);
    let seed = if mood == Mood::Speaking { 9.0 } else { 1.0 };
    let level = |at: f64| match mood {
        Mood::Hearing | Mood::Speaking => voice(at, seed),
        _ => 0.0,
    };
    let mut now = 0.0;
    let mut snaps = SNAPS.iter().filter(|s| **s <= t).peekable();
    while now < t {
        let next = (now + 1.0 / 120.0).min(t);
        if let Some(&&s) = snaps.peek() {
            if s <= next {
                c.advance(s, level(s));
                c.act(s);
                snaps.next();
            }
        }
        c.advance(next, level(next));
        now = next;
    }
    c
}

/// A backdrop: its name, colour and mean brightness.
struct Desk {
    name: &'static str,
    color: D2D1_COLOR_F,
    luma: f32,
}

fn desks() -> [Desk; 2] {
    [
        // A terminal, as in the prototype's desktop.
        Desk {
            name: "dark",
            color: D2D1_COLOR_F {
                r: 0x0c as f32 / 255.0,
                g: 0x0c as f32 / 255.0,
                b: 0x0c as f32 / 255.0,
                a: 1.0,
            },
            luma: 12.0,
        },
        // A mail window.
        Desk {
            name: "light",
            color: D2D1_COLOR_F {
                r: 1.0,
                g: 1.0,
                b: 1.0,
                a: 1.0,
            },
            luma: 255.0,
        },
    ]
}

struct Args {
    out: PathBuf,
    bench: bool,
}

fn parse(args: &[String]) -> Res<Args> {
    let mut out = std::env::temp_dir().join("horadric-cube-shot");
    let mut bench = false;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--out" => out = PathBuf::from(it.next().ok_or(USAGE)?),
            "--bench" => bench = true,
            _ => return Err(USAGE.into()),
        }
    }
    Ok(Args { out, bench })
}

pub fn run(args: &[String]) -> Res<()> {
    let args = parse(args)?;
    std::fs::create_dir_all(&args.out).map_err(|e| format!("{}: {e}", args.out.display()))?;
    let err = |e: windows::core::Error| e.to_string();
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let wic: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).map_err(err)?;
        let gpu = Gpu::new().map_err(err)?;
        if args.bench {
            return super::float::bench(&gpu);
        }
        let mut real = Real::new();
        // One file a state and moment, over nothing, fog on, at 200
        // percent: what the window's surface holds.
        for mood in Mood::ALL {
            for t in TIMES {
                let (bitmap, rt) = target(&wic, &gpu, CROP_W, CROP_H, 2.0).map_err(err)?;
                let pen = Pen::new(&rt, &gpu.dw).map_err(err)?;
                rt.BeginDraw();
                rt.Clear(Some(&D2D1_COLOR_F::default()));
                let col = Column::new(0, t, true);
                cell(&rt, &pen, &mut real, mood, &col, 0.0, 0.0, 1.0, 2.0, 12.0).map_err(err)?;
                rt.EndDraw(None, None).map_err(err)?;
                let path = args.out.join(format!("{}-t{t:.2}.png", mood.name()));
                save_png(&wic, &bitmap, &path).map_err(err)?;
            }
        }
        let mut sheet =
            |name: &str, scale: f32, zoom: f32, cols: &[Column], rows: &[Mood]| -> Res<()> {
                let path = args.out.join(name);
                contact(&wic, &gpu, &mut real, &path, scale, zoom, cols, rows).map_err(err)?;
                println!("{}", path.display());
                Ok(())
            };
        // Every state at three moments over a dark and a light window with
        // fog, then once more without.
        let mut cols = Vec::new();
        for d in 0..desks().len() {
            for t in TIMES {
                cols.push(Column::new(d, t, true));
            }
        }
        for d in 0..desks().len() {
            cols.push(Column::new(d, TIMES[1], false));
        }
        let flat: Vec<Column> = cols.iter().map(|c| Column { real: false, ..*c }).collect();
        sheet("contact-sheet.png", 1.0, 1.0, &cols, &Mood::ALL)?;
        sheet("contact-sheet-150.png", 1.5, 1.0, &cols, &Mood::ALL)?;
        sheet("contact-sheet-200.png", 2.0, 1.0, &cols, &Mood::ALL)?;
        sheet("flat-contact-sheet.png", 1.0, 1.0, &flat, &Mood::ALL)?;
        sheet("flat-contact-sheet-200.png", 2.0, 1.0, &flat, &Mood::ALL)?;
        // Three times the size, as the prototype's zoom, to look closely.
        let zoom: Vec<Column> = (0..desks().len())
            .map(|d| Column::new(d, TIMES[1], true))
            .collect();
        sheet(
            "zoom.png",
            1.0,
            3.0,
            &zoom,
            &[
                Mood::Listening,
                Mood::Hearing,
                Mood::Thinking,
                Mood::Acting,
                Mood::Asking,
                Mood::Muted,
                Mood::Error,
            ],
        )?;
        // The fog as it was and as it is now, side by side, the real stone
        // and the flat one, so its amount can be judged.
        let mut fogs = Vec::new();
        for real in [true, false] {
            for d in 0..desks().len() {
                for then in [true, false] {
                    fogs.push(Column {
                        fog_then: then,
                        real,
                        ..Column::new(d, TIMES[1], true)
                    });
                }
            }
        }
        sheet(
            "fog-before-after.png",
            1.5,
            1.0,
            &fogs,
            &[
                Mood::Listening,
                Mood::Thinking,
                Mood::Speaking,
                Mood::Paused,
            ],
        )?;
        let mut treatments = Vec::new();
        for tr in Treatment::ALL {
            for d in 0..desks().len() {
                treatments.push(Column {
                    treatment: tr,
                    real: false,
                    ..Column::new(d, TIMES[1], true)
                });
            }
        }
        sheet(
            "treatments.png",
            1.5,
            1.0,
            &treatments,
            &[Mood::Listening, Mood::Hearing, Mood::Acting, Mood::Muted],
        )?;
        if let Some(e) = &real.failed {
            println!("the real stone could not be drawn, its cells are flat: {e}");
        }
    }
    Ok(())
}

/// The real stone for the shots: its own Direct3D device on the graphics
/// card, or why there is none, in which case its cells are drawn flat.
struct Real {
    stone: Option<Stone>,
    failed: Option<String>,
}

impl Real {
    unsafe fn new() -> Real {
        let made = (|| -> Res<Stone> {
            let code = stone::wait()?;
            println!(
                "the real stone's shader: {} in {:.0} ms",
                if code.cached {
                    "read from its cache"
                } else {
                    "compiled"
                },
                code.took.as_secs_f64() * 1000.0
            );
            let device = super::float::hardware_device().map_err(|e| e.to_string())?;
            if !stone::on_hardware(&device) {
                return Err("no graphics card, only Windows' software one".into());
            }
            Stone::new(&device, &code).map_err(|e| e.to_string())
        })();
        match made {
            Ok(s) => Real {
                stone: Some(s),
                failed: None,
            },
            Err(e) => Real {
                stone: None,
                failed: Some(e),
            },
        }
    }

    /// The stone of `frame` as a bitmap on `rt`.
    unsafe fn bitmap(
        &mut self,
        rt: &ID2D1RenderTarget,
        frame: &Frame,
        p: &stone::Params,
    ) -> Option<ID2D1Bitmap> {
        let s = self.stone.as_mut()?;
        let drawn = s.render(frame, p).and_then(|_| s.read());
        let (side, px) = match drawn {
            Ok(d) => d,
            Err(e) => {
                self.failed = Some(e.to_string());
                self.stone = None;
                return None;
            }
        };
        rt.CreateBitmap(
            D2D_SIZE_U {
                width: side,
                height: side,
            },
            Some(px.as_ptr() as *const std::ffi::c_void),
            side * 4,
            &D2D1_BITMAP_PROPERTIES {
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: 96.0,
                dpiY: 96.0,
            },
        )
        .ok()
    }
}

/// One column of a sheet: the backdrop, the moment, fog or not, the
/// treatment, the real stone or the flat one, and the fog as it was.
#[derive(Clone, Copy)]
struct Column {
    desk: usize,
    t: f64,
    fog: bool,
    treatment: Treatment,
    real: bool,
    fog_then: bool,
}

impl Column {
    fn new(desk: usize, t: f64, fog: bool) -> Column {
        Column {
            desk,
            t,
            fog,
            treatment: Treatment::Stone,
            real: true,
            fog_then: false,
        }
    }
}

const LABEL_H: f32 = 16.0;
const GAP: f32 = 6.0;
const MARGIN: f32 = 10.0;

/// A sheet: a row a state, a column each of `cols`, at `scale` pixels per
/// DIP, each crop `zoom` times its size.
#[allow(clippy::too_many_arguments)]
unsafe fn contact(
    wic: &IWICImagingFactory,
    gpu: &Gpu,
    real: &mut Real,
    path: &Path,
    scale: f32,
    zoom: f32,
    cols: &[Column],
    rows: &[Mood],
) -> windows::core::Result<()> {
    let (cw, ch) = (CROP_W * zoom, CROP_H * zoom);
    let w = MARGIN * 2.0 + cols.len() as f32 * (cw + GAP) - GAP;
    let h = MARGIN * 2.0 + rows.len() as f32 * (ch + LABEL_H + GAP) - GAP;
    let (bitmap, rt) = target(wic, gpu, w, h, scale)?;
    let pen = Pen::new(&rt, &gpu.dw)?;
    let ink = rt.CreateSolidColorBrush(
        &D2D1_COLOR_F {
            r: 0.55,
            g: 0.57,
            b: 0.62,
            a: 1.0,
        },
        None,
    )?;
    rt.BeginDraw();
    rt.Clear(Some(&D2D1_COLOR_F {
        r: 0.16,
        g: 0.17,
        b: 0.19,
        a: 1.0,
    }));
    let desks = desks();
    for (r, mood) in rows.iter().enumerate() {
        let y = MARGIN + r as f32 * (ch + LABEL_H + GAP);
        for (i, col) in cols.iter().enumerate() {
            let x = MARGIN + i as f32 * (cw + GAP);
            let desk = &desks[col.desk];
            let label = format!(
                "{} {} t{:.2} {}{}{}",
                mood.name(),
                desk.name,
                col.t,
                match (col.fog, col.fog_then) {
                    (false, _) => "no fog",
                    (true, true) => "fog before",
                    (true, false) => "fog",
                },
                if col.treatment == Treatment::Stone {
                    String::new()
                } else {
                    format!(" {}", col.treatment.name())
                },
                if col.real || col.treatment != Treatment::Stone {
                    ""
                } else {
                    " flat"
                }
            );
            let wide: Vec<u16> = label.encode_utf16().collect();
            rt.DrawText(
                &wide,
                &gpu.small,
                &D2D_RECT_F {
                    left: x,
                    top: y,
                    right: x + cw,
                    bottom: y + LABEL_H,
                },
                &ink,
                D2D1_DRAW_TEXT_OPTIONS_NONE,
                DWRITE_MEASURING_MODE_NATURAL,
            );
            let back = rt.CreateSolidColorBrush(&desk.color, None)?;
            let top = y + LABEL_H;
            rt.FillRectangle(
                &D2D_RECT_F {
                    left: x,
                    top,
                    right: x + cw,
                    bottom: top + ch,
                },
                &back,
            );
            cell(&rt, &pen, real, *mood, col, x, top, zoom, scale, desk.luma)?;
        }
    }
    rt.EndDraw(None, None)?;
    save_png(wic, &bitmap, path)
}

/// One crop of `mood` as `col` says, its top left at (`x`, `y`) DIPs.
#[allow(clippy::too_many_arguments)]
unsafe fn cell(
    rt: &ID2D1RenderTarget,
    pen: &Pen,
    real: &mut Real,
    mood: Mood,
    col: &Column,
    x: f32,
    y: f32,
    zoom: f32,
    scale: f32,
    luma: f32,
) -> windows::core::Result<()> {
    let cube = told(mood, col.t);
    let frame = cube.frame(col.treatment);
    let (text, own) = line(mood);
    let scene = Scene {
        line: text,
        own,
        hint: false,
        luma,
        line_luma: luma,
        fog: col.fog,
        fog_then: col.fog_then,
    };
    let stone = if col.real && col.treatment == Treatment::Stone {
        let p = stone::Params {
            density: scale * zoom,
            luma,
            fog: if col.fog { frame.fog_alpha } else { 0.0 },
            time: col.t,
        };
        real.bitmap(rt, &frame, &p)
    } else {
        None
    };
    let rect = D2D_RECT_F {
        left: x,
        top: y,
        right: x + CROP_W * zoom,
        bottom: y + CROP_H * zoom,
    };
    rt.PushAxisAlignedClip(
        &rect,
        windows::Win32::Graphics::Direct2D::D2D1_ANTIALIAS_MODE_ALIASED,
    );
    let drawn = pen.draw(rt, rect, scale * zoom, &frame, &scene, stone.as_ref());
    rt.PopAxisAlignedClip();
    rt.SetTransform(&Matrix3x2::identity());
    drawn
}

/// A WIC bitmap `w` by `h` DIPs at `scale`, with premultiplied alpha so a
/// lone cube's PNG keeps its transparency.
unsafe fn target(
    wic: &IWICImagingFactory,
    gpu: &Gpu,
    w: f32,
    h: f32,
    scale: f32,
) -> windows::core::Result<(IWICBitmap, ID2D1RenderTarget)> {
    let bitmap = wic.CreateBitmap(
        ((w * scale).ceil() as u32).max(1),
        ((h * scale).ceil() as u32).max(1),
        &GUID_WICPixelFormat32bppPBGRA,
        WICBitmapCacheOnLoad,
    )?;
    let props = D2D1_RENDER_TARGET_PROPERTIES {
        r#type: D2D1_RENDER_TARGET_TYPE_DEFAULT,
        pixelFormat: D2D1_PIXEL_FORMAT {
            format: DXGI_FORMAT_B8G8R8A8_UNORM,
            alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
        },
        dpiX: 96.0 * scale,
        dpiY: 96.0 * scale,
        usage: D2D1_RENDER_TARGET_USAGE_NONE,
        minLevel: D2D1_FEATURE_LEVEL_DEFAULT,
    };
    let rt = gpu.d2d.CreateWicBitmapRenderTarget(&bitmap, &props)?;
    Ok((bitmap, rt))
}

unsafe fn save_png(
    wic: &IWICImagingFactory,
    bitmap: &IWICBitmap,
    path: &Path,
) -> windows::core::Result<()> {
    let stream = wic.CreateStream()?;
    stream.InitializeFromFilename(&HSTRING::from(path.as_os_str()), GENERIC_WRITE.0)?;
    let encoder = wic.CreateEncoder(&GUID_ContainerFormatPng, std::ptr::null())?;
    encoder.Initialize(&stream, WICBitmapEncoderNoCache)?;
    let mut frame = None;
    encoder.CreateNewFrame(&mut frame, std::ptr::null_mut())?;
    let frame =
        frame.ok_or_else(|| windows::core::Error::from(windows::Win32::Foundation::E_FAIL))?;
    frame.Initialize(None)?;
    frame.WriteSource(bitmap, std::ptr::null())?;
    frame.Commit()?;
    encoder.Commit()
}
