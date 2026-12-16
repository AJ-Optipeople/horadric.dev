//! Drawing the Hireling's cube (`horadric_core::cube`) with Direct2D: the
//! fog behind it, the cube, the fog's front wisps, and its one quiet line.
//!
//! The cube is the real stone, ray marched on the graphics card
//! (`orb/stone.rs`) and laid in here as a picture, or, as its fallback and
//! by the human's choice, flat fills and crisp strokes: either way no glow
//! round it, no blur, by the standing rule that activity shows as crisp
//! runes and lines. The fog is the one soft thing, the human's
//! exception of 2026-12-15: one small alpha bitmap made once, drawn as a
//! handful of large turning sprites, that never says what the Hireling is
//! doing.
//!
//! Everything is laid out in the prototype's crop ([`CROP_W`] by
//! [`CROP_H`] DIPs, the cube's middle [`CUBE_Y`] down), scaled to the rect
//! it is drawn in, so an offscreen shot can draw it large and the window
//! at its size.

use horadric_core::cube::{
    self, apply, line_ink, place, place_with, FaceView, Facet, Frame, Rgb, Treatment, CORE_W,
    CROP_W, CUBE_Y, CUT_W, FOG_PX, FOG_RGB, GLYPHS, HALF, LINE_DY, RIM, SPRITES,
};
use windows::core::{w, Interface, Result, BOOL, PCWSTR};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_END_CLOSED,
    D2D1_PIXEL_FORMAT, D2D_RECT_F, D2D_SIZE_U,
};
use windows::Win32::Graphics::Direct2D::{
    ID2D1Bitmap, ID2D1Factory, ID2D1PathGeometry, ID2D1RenderTarget, ID2D1SolidColorBrush,
    ID2D1StrokeStyle, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
    D2D1_BITMAP_PROPERTIES, D2D1_CAP_STYLE_ROUND, D2D1_DASH_STYLE_SOLID,
    D2D1_DRAW_TEXT_OPTIONS_NONE, D2D1_LINE_JOIN_ROUND, D2D1_STROKE_STYLE_PROPERTIES,
    D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE,
};
use windows::Win32::Graphics::DirectWrite::{
    IDWriteFactory, IDWriteFontCollection, IDWriteTextFormat, IDWriteTextLayout1,
    DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT_NORMAL,
    DWRITE_LINE_METRICS, DWRITE_TEXT_METRICS, DWRITE_TEXT_RANGE, DWRITE_WORD_WRAPPING_NO_WRAP,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows_numerics::{Matrix3x2, Vector2};

/// What the cube is drawn over and with, beside its frame.
#[derive(Debug, Clone, Default)]
pub struct Scene {
    /// The line under the cube; empty for none.
    pub line: String,
    /// The line is the Hireling's own (what it does or says), which takes
    /// a little of the runes' colour; what it heard does not.
    pub own: bool,
    /// The line is a hint, quieter still.
    pub hint: bool,
    /// The mean brightness of what is behind the cube, 0 to 255: the back
    /// fog thins over light.
    pub luma: f32,
    /// The same behind the line: it is light over dark, dark over light.
    pub line_luma: f32,
    pub fog: bool,
    /// The fog as it was before it was made thicker, for a shot that
    /// shows the two side by side.
    pub fog_then: bool,
}

/// What drawing the cube needs on a target, made once per target.
pub struct Pen {
    brush: ID2D1SolidColorBrush,
    round: ID2D1StrokeStyle,
    sprite: ID2D1Bitmap,
    /// The fog as it was before 2026-12-15's thicker one, for the shot
    /// that shows the two side by side.
    sprite_then: ID2D1Bitmap,
    factory: ID2D1Factory,
    dw: IDWriteFactory,
    /// The line's face, at 10 DIPs; scaled for a larger crop.
    font: PCWSTR,
    formats: std::cell::RefCell<Vec<(u32, IDWriteTextFormat)>>,
}

/// The line's face: Cascadia Mono, as the prototype's, else Consolas,
/// which every Windows has.
const FONTS: [PCWSTR; 2] = [w!("Cascadia Mono"), w!("Consolas")];
const FONT_SIZE: f32 = 10.0;
const LETTER_SPACING: f32 = 0.5;

unsafe fn font(dw: &IDWriteFactory) -> PCWSTR {
    let mut collection: Option<IDWriteFontCollection> = None;
    if dw.GetSystemFontCollection(&mut collection, false).is_err() {
        return FONTS[1];
    }
    let Some(collection) = collection else {
        return FONTS[1];
    };
    for name in FONTS {
        let (mut index, mut exists) = (0u32, BOOL(0));
        if collection
            .FindFamilyName(name, &mut index, &mut exists)
            .is_ok()
            && exists.as_bool()
        {
            return name;
        }
    }
    FONTS[1]
}

fn rgb(c: Rgb, a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: (c[0] / 255.0).clamp(0.0, 1.0),
        g: (c[1] / 255.0).clamp(0.0, 1.0),
        b: (c[2] / 255.0).clamp(0.0, 1.0),
        a,
    }
}

impl Pen {
    pub fn new(rt: &ID2D1RenderTarget, dw: &IDWriteFactory) -> Result<Pen> {
        unsafe {
            let factory = rt.GetFactory()?;
            let brush = rt.CreateSolidColorBrush(&rgb([0.0; 3], 1.0), None)?;
            // The runes' strokes end round, as a chisel's cut does.
            let round = factory.CreateStrokeStyle(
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
            )?;
            let (sprite, sprite_then) = (sprite(rt, FOG_RGB)?, sprite(rt, FOG_RGB_THEN)?);
            Ok(Pen {
                brush,
                round,
                sprite,
                sprite_then,
                factory,
                dw: dw.clone(),
                font: font(dw),
                formats: Default::default(),
            })
        }
    }

    /// The line's format at `size` DIPs, kept by size.
    unsafe fn format(&self, size: f32) -> Result<IDWriteTextFormat> {
        let key = (size * 100.0).round() as u32;
        if let Some((_, f)) = self.formats.borrow().iter().find(|(k, _)| *k == key) {
            return Ok(f.clone());
        }
        let f = self.dw.CreateTextFormat(
            self.font,
            None,
            DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_FONT_STYLE_NORMAL,
            DWRITE_FONT_STRETCH_NORMAL,
            size,
            w!("en-us"),
        )?;
        f.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
        self.formats.borrow_mut().push((key, f.clone()));
        Ok(f)
    }

    /// One frame: the fog behind, the cube, the fog in front, the line,
    /// laid out in `rect` (DIPs), `scale` the target's pixels per DIP.
    pub unsafe fn draw(
        &self,
        rt: &ID2D1RenderTarget,
        rect: D2D_RECT_F,
        scale: f32,
        frame: &Frame,
        scene: &Scene,
        stone: Option<&ID2D1Bitmap>,
    ) -> Result<()> {
        let k = (rect.right - rect.left) / CROP_W;
        let cx = (rect.left + rect.right) / 2.0;
        let cy = rect.top + CUBE_Y * k;
        rt.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
        // Text over a window that is not ours: ClearType would need to
        // know what is behind it.
        rt.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
        let was = {
            let mut m = Matrix3x2::default();
            rt.GetTransform(&mut m);
            m
        };
        if scene.fog {
            self.fog(rt, &was, (cx, cy), k, frame, scene, true);
        }
        let h = HALF * frame.scale * k;
        let x = |p: [f32; 2]| Vector2 {
            X: cx + p[0] * h,
            Y: cy - p[1] * h,
        };
        // Lines no thinner than a device pixel, so nothing breaks up at
        // 100 percent.
        let px = 1.0 / scale.max(0.5);
        let wide = |w: f32| (w * k).max(px);
        match frame.treatment {
            Treatment::Stone if stone.is_some() => {
                if let Some(b) = stone {
                    self.stone(rt, b, cx, cy, scale);
                }
            }
            Treatment::Stone => {
                for f in &frame.facets {
                    self.facet(rt, f, &x, wide(0.5))?;
                }
                let g = self.polygon(frame.outline.iter().map(|p| x(*p)))?;
                self.brush.SetColor(&rgb(RIM, 1.0));
                rt.DrawGeometry(&g, &self.brush, wide(1.0), &self.round);
                self.runes(rt, frame, cx, cy, h, 1.0, Cut::Stone, &wide)?;
            }
            Treatment::Cage => {
                let tint = cube::mixc(
                    [125.0, 130.0, 141.0],
                    frame.ink.col,
                    0.25 * frame.ink.bright,
                );
                let seen: Vec<_> = cube::edges()
                    .into_iter()
                    .filter(|e| frame.faces[e.2].z > 0.0 || frame.faces[e.3].z > 0.0)
                    .collect();
                // A dark bed under every edge first, then the light lines,
                // so a near edge never darkens a far one's light.
                for (c, a, w) in [([0.0; 3], 0.5, 2.6), (tint, 1.0, 1.1)] {
                    self.brush.SetColor(&rgb(c, a));
                    for e in &seen {
                        let (p, q) = (frame.corners[e.0], frame.corners[e.1]);
                        rt.DrawLine(
                            x([p[0], p[1]]),
                            x([q[0], q[1]]),
                            &self.brush,
                            wide(w),
                            &self.round,
                        );
                    }
                }
                self.runes(rt, frame, cx, cy, h, 1.0, Cut::Float, &wide)?;
            }
            Treatment::Shards => {
                let push = 1.0 + frame.part;
                let mut plates: Vec<&FaceView> =
                    frame.faces.iter().filter(|f| f.z > 1e-4).collect();
                plates.sort_by(|a, b| a.z.total_cmp(&b.z));
                for f in plates {
                    let c = [f.n[0] * push, f.n[1] * push];
                    let pts =
                        [[1.0, 1.0], [1.0, -1.0], [-1.0, -1.0], [-1.0, 1.0]].map(|s: [f32; 2]| {
                            x([
                                c[0] + (f.u[0] * s[0] + f.v[0] * s[1]) * 0.84,
                                c[1] + (f.u[1] * s[0] + f.v[1] * s[1]) * 0.84,
                            ])
                        });
                    let g = self.polygon(pts.into_iter())?;
                    self.brush.SetColor(&rgb(f.col, 1.0));
                    rt.FillGeometry(&g, &self.brush, None);
                    self.brush
                        .SetColor(&rgb(cube::mixc(f.col, [120.0, 124.0, 136.0], 0.35), 1.0));
                    rt.DrawGeometry(&g, &self.brush, wide(0.8), &self.round);
                }
                self.runes(rt, frame, cx, cy, h, push, Cut::Stone, &wide)?;
            }
        }
        if scene.fog {
            self.fog(rt, &was, (cx, cy), k, frame, scene, false);
        }
        self.line(rt, scene, frame, cx, cy + LINE_DY * k, k)?;
        rt.SetTransform(&was);
        Ok(())
    }

    /// The real stone's picture (`orb/stone.rs`), drawn at
    /// [`super::stone::ss`] times the pixels and shrunk here: its middle on
    /// the cube's, its texels laid on whole device pixels so halving is an
    /// even average of four. `density` is device pixels to a DIP of the crop.
    unsafe fn stone(
        &self,
        rt: &ID2D1RenderTarget,
        b: &ID2D1Bitmap,
        cx: f32,
        cy: f32,
        density: f32,
    ) {
        let (mut dx, mut dy) = (96.0, 96.0);
        rt.GetDpi(&mut dx, &mut dy);
        let px = dx / 96.0;
        let side = cube::stone_side(density) as f32;
        let left = ((cx * px).round() - side / 2.0) / px;
        let top = ((cy * px).round() - side / 2.0) / px;
        rt.DrawBitmap(
            b,
            Some(&D2D_RECT_F {
                left,
                top,
                right: left + side / px,
                bottom: top + side / px,
            }),
            1.0,
            D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
            None,
        );
    }

    unsafe fn polygon(&self, pts: impl Iterator<Item = Vector2>) -> Result<ID2D1PathGeometry> {
        let g = self.factory.CreatePathGeometry()?;
        let sink = g.Open()?;
        let mut first = true;
        for p in pts {
            if first {
                sink.BeginFigure(p, D2D1_FIGURE_BEGIN_FILLED);
                first = false;
            } else {
                sink.AddLine(p);
            }
        }
        if !first {
            sink.EndFigure(D2D1_FIGURE_END_CLOSED);
        }
        sink.Close()?;
        Ok(g)
    }

    /// A facet filled, and stroked in its own colour so no hairline of
    /// the window behind shows between two facets.
    unsafe fn facet(
        &self,
        rt: &ID2D1RenderTarget,
        f: &Facet,
        x: &dyn Fn([f32; 2]) -> Vector2,
        seam: f32,
    ) -> Result<()> {
        let g = self.polygon(f.pts.iter().map(|p| x(*p)))?;
        self.brush.SetColor(&rgb(f.col, 1.0));
        rt.FillGeometry(&g, &self.brush, None);
        rt.DrawGeometry(&g, &self.brush, seam, &self.round);
        Ok(())
    }

    /// The visible faces' runes, each stroke a dark cut and a bright core
    /// (or, for the cage, a dark bed and a light line), stroke by stroke.
    #[allow(clippy::too_many_arguments)]
    unsafe fn runes(
        &self,
        rt: &ID2D1RenderTarget,
        frame: &Frame,
        cx: f32,
        cy: f32,
        h: f32,
        push: f32,
        style: Cut,
        wide: &dyn Fn(f32) -> f32,
    ) -> Result<()> {
        let ink = frame.ink;
        for f in frame.faces.iter().filter(|f| f.z >= 0.06) {
            let vis = f.rune_vis();
            let m = f.glyph_matrix(push);
            let strokes = GLYPHS[f.g];
            for (i, s) in strokes.iter().enumerate() {
                let at = |p: [f32; 2]| {
                    let q = apply(&m, p);
                    Vector2 {
                        X: cx + q[0] * h,
                        Y: cy + q[1] * h,
                    }
                };
                let (a, b) = (at([s[0], s[1]]), at([s[2], s[3]]));
                let br = ink.stroke(i, strokes.len()) * vis;
                match style {
                    Cut::Stone => {
                        let (cut, core) = ink.cut(f.col, vis, br);
                        self.brush.SetColor(&rgb(cut, 1.0));
                        rt.DrawLine(a, b, &self.brush, wide(CUT_W), &self.round);
                        self.brush.SetColor(&rgb(core, 1.0));
                        rt.DrawLine(a, b, &self.brush, wide(CORE_W), &self.round);
                    }
                    Cut::Float => {
                        self.brush.SetColor(&rgb([0.0; 3], 0.55 * vis));
                        rt.DrawLine(a, b, &self.brush, wide(2.9), &self.round);
                        self.brush
                            .SetColor(&rgb(cube::mixc([58.0, 61.0, 68.0], ink.col, br), vis));
                        rt.DrawLine(a, b, &self.brush, wide(1.3), &self.round);
                    }
                }
            }
        }
        Ok(())
    }

    /// The back sprites or the front ones, each the one fog bitmap turned,
    /// sized and faded where the frame's fog time puts it.
    #[allow(clippy::too_many_arguments)]
    unsafe fn fog(
        &self,
        rt: &ID2D1RenderTarget,
        base: &Matrix3x2,
        (cx, cy): (f32, f32),
        k: f32,
        frame: &Frame,
        scene: &Scene,
        back: bool,
    ) {
        let half = HALF * k;
        for s in SPRITES.iter().filter(|s| s.back == back) {
            let p = if scene.fog_then {
                place_with(s, frame.fog_t, frame.fog_alpha, scene.luma, 1.0, 1.0)
            } else {
                place(s, frame.fog_t, frame.fog_alpha, scene.luma)
            };
            if p.alpha <= 0.002 {
                continue;
            }
            let w = p.width * half;
            let m = Matrix3x2::rotation(p.angle.to_degrees())
                * Matrix3x2::translation(cx + p.at[0] * half, cy - p.at[1] * half)
                * *base;
            rt.SetTransform(&m);
            rt.DrawBitmap(
                if scene.fog_then {
                    &self.sprite_then
                } else {
                    &self.sprite
                },
                Some(&D2D_RECT_F {
                    left: -w / 2.0,
                    top: -w / 2.0,
                    right: w / 2.0,
                    bottom: w / 2.0,
                }),
                p.alpha,
                D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                None,
            );
        }
        rt.SetTransform(base);
    }

    /// The one line, centred under the cube, its baseline at `base_y`.
    unsafe fn line(
        &self,
        rt: &ID2D1RenderTarget,
        scene: &Scene,
        frame: &Frame,
        cx: f32,
        base_y: f32,
        k: f32,
    ) -> Result<()> {
        if scene.line.is_empty() || frame.line <= 0.01 {
            return Ok(());
        }
        let dark = cube::dark_under(scene.line_luma);
        let ink = if scene.hint {
            cube::hint_ink(dark)
        } else {
            line_ink(dark, scene.own, frame.ink.col)
        };
        let wide: Vec<u16> = scene.line.encode_utf16().collect();
        let fmt = self.format(FONT_SIZE * k)?;
        let layout = self
            .dw
            .CreateTextLayout(&wide, &fmt, CROP_W * k * 2.0, 40.0 * k)?;
        if let Ok(l1) = layout.cast::<IDWriteTextLayout1>() {
            let _ = l1.SetCharacterSpacing(
                0.0,
                LETTER_SPACING * k,
                0.0,
                DWRITE_TEXT_RANGE {
                    startPosition: 0,
                    length: wide.len() as u32,
                },
            );
        }
        let mut metrics = DWRITE_TEXT_METRICS::default();
        layout.GetMetrics(&mut metrics)?;
        let mut lines = [DWRITE_LINE_METRICS::default(); 1];
        let mut count = 0;
        let _ = layout.GetLineMetrics(Some(&mut lines), &mut count);
        let baseline = lines[0].baseline;
        self.brush.SetColor(&rgb(ink, frame.line));
        rt.DrawTextLayout(
            Vector2 {
                X: cx - metrics.widthIncludingTrailingWhitespace / 2.0,
                Y: base_y - baseline,
            },
            &layout,
            &self.brush,
            D2D1_DRAW_TEXT_OPTIONS_NONE,
        );
        Ok(())
    }
}

#[derive(Clone, Copy)]
enum Cut {
    /// A dark cut with a bright core, as the stone's runes are.
    Stone,
    /// A dark bed and a light line, floating on a face with no body.
    Float,
}

/// The fog's colour before it was lifted with its strength.
const FOG_RGB_THEN: Rgb = [58.0, 61.0, 70.0];

/// The fog bitmap on `rt`: the core's sprite in `rgb`, premultiplied as
/// Direct2D wants it.
unsafe fn sprite(rt: &ID2D1RenderTarget, rgb: Rgb) -> Result<ID2D1Bitmap> {
    let alpha = cube::fog_sprite();
    let mut bgra = Vec::with_capacity(alpha.len() * 4);
    for a in alpha {
        let c = |v: f32| (v * a).round().clamp(0.0, 255.0) as u8;
        bgra.extend_from_slice(&[
            c(rgb[2]),
            c(rgb[1]),
            c(rgb[0]),
            (a * 255.0).round().clamp(0.0, 255.0) as u8,
        ]);
    }
    let size = FOG_PX as u32;
    rt.CreateBitmap(
        D2D_SIZE_U {
            width: size,
            height: size,
        },
        Some(bgra.as_ptr() as *const std::ffi::c_void),
        size * 4,
        &D2D1_BITMAP_PROPERTIES {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.0,
            dpiY: 96.0,
        },
    )
}
