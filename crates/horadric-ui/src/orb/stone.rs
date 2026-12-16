//! The real stone: the website's ray marched rune stone (`stone.hlsl`)
//! drawn live on the graphics card for the Hireling's cube, into a
//! texture of its own that the cube's Direct2D drawing lays between the
//! fog behind and the fog in front.
//!
//! The shader is compiled once a machine, in the background, by the
//! system's `d3dcompiler_47.dll` (loaded by hand from System32, so a
//! machine without it starts as well and draws the flat cube), and the
//! compiled code kept in `%LOCALAPPDATA%\Horadric\cache` under the
//! source's hash. Until it is ready, or when it fails, the cube is the
//! flat one ([`horadric_core::cube::Look`]).
//!
//! The picture is drawn at [`ss`] times the screen's pixels and shrunk as
//! it is laid down, which with the shader's own edge coverage gives clean
//! edges and premultiplied alpha at any scale.

use std::ffi::c_void;
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex, OnceLock};

use horadric_core::cube::{stone_side, Frame, Shader, HALF, STONE_HALF};
use windows::core::{s, w, Interface, Result, HRESULT, PCSTR};
use windows::Win32::Graphics::Direct3D::{ID3DBlob, D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST};
use windows::Win32::Graphics::Direct3D11::{
    ID3D11Buffer, ID3D11Device, ID3D11DeviceContext, ID3D11PixelShader, ID3D11Query,
    ID3D11RenderTargetView, ID3D11Texture2D, ID3D11VertexShader, D3D11_BIND_CONSTANT_BUFFER,
    D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE, D3D11_BUFFER_DESC, D3D11_CPU_ACCESS_READ,
    D3D11_MAPPED_SUBRESOURCE, D3D11_MAP_READ, D3D11_QUERY_DATA_TIMESTAMP_DISJOINT,
    D3D11_QUERY_DESC, D3D11_QUERY_TIMESTAMP, D3D11_QUERY_TIMESTAMP_DISJOINT, D3D11_TEXTURE2D_DESC,
    D3D11_USAGE_DEFAULT, D3D11_USAGE_STAGING, D3D11_VIEWPORT,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::Win32::System::LibraryLoader::{
    GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32,
};

const SOURCE: &str = include_str!("stone.hlsl");

/// How many times the screen's pixels each way the picture is drawn at,
/// at `density` device pixels to a DIP: twice below 175 percent, four
/// rays a pixel, so the finest grain kept and the runes' cuts stay steady
/// as the stone turns; once above, where a DIP is two pixels already and
/// the shader's own edge coverage is enough, at a quarter of the cost.
pub fn ss(density: f32) -> u32 {
    if density < 1.75 {
        2
    } else {
        1
    }
}

/// How much more light the stone takes than the website's: small, its
/// dark sides would vanish into a dark window and leave only the runes,
/// as the icon found (bake.py's `bright`).
const BRIGHT: f32 = 2.0;

/// The rune cut's half width in the stone's units: the website's .042
/// made bolder, as the website's own strokes look bolder through its lens
/// and glow, so a rune reads at 70 pixels.
const CUT: f32 = 0.06;

/// Shader model 4: every Direct3D 10 card and later.
const VS_TARGET: PCSTR = s!("vs_4_0");
const PS_TARGET: PCSTR = s!("ps_4_0");
const D3DCOMPILE_OPTIMIZATION_LEVEL3: u32 = 1 << 15;

/// The compiled shaders.
pub struct Code {
    pub vs: Vec<u8>,
    pub ps: Vec<u8>,
    /// How long it took: compiled, or read from the cache.
    pub took: std::time::Duration,
    pub cached: bool,
}

enum State {
    Idle,
    Pending,
    Ready(Arc<Code>),
    Failed(String),
}

fn state() -> &'static (Mutex<State>, Condvar) {
    static S: OnceLock<(Mutex<State>, Condvar)> = OnceLock::new();
    S.get_or_init(|| (Mutex::new(State::Idle), Condvar::new()))
}

/// Where the shader stands, starting its compile the first time asked.
pub fn shader() -> Shader {
    let (m, _) = state();
    let mut st = m.lock().unwrap_or_else(|e| e.into_inner());
    match &*st {
        State::Idle => {
            *st = State::Pending;
            std::thread::Builder::new()
                .name("stone shader".into())
                .spawn(|| {
                    let done = match build() {
                        Ok(c) => State::Ready(Arc::new(c)),
                        Err(e) => {
                            eprintln!(
                                "horadric: the real cube's shader failed, the flat one stays: {e}"
                            );
                            State::Failed(e)
                        }
                    };
                    let (m, cv) = state();
                    *m.lock().unwrap_or_else(|e| e.into_inner()) = done;
                    cv.notify_all();
                })
                .map(|_| ())
                .unwrap_or_else(|e| *st = State::Failed(e.to_string()));
            if matches!(*st, State::Failed(_)) {
                Shader::Failed
            } else {
                Shader::Pending
            }
        }
        State::Pending => Shader::Pending,
        State::Ready(_) => Shader::Ready,
        State::Failed(_) => Shader::Failed,
    }
}

/// The compiled shaders once ready.
pub fn code() -> Option<Arc<Code>> {
    match &*state().0.lock().unwrap_or_else(|e| e.into_inner()) {
        State::Ready(c) => Some(c.clone()),
        _ => None,
    }
}

/// The compiled shaders, waiting for them: for an offscreen shot.
pub fn wait() -> std::result::Result<Arc<Code>, String> {
    shader();
    let (m, cv) = state();
    let mut st = m.lock().unwrap_or_else(|e| e.into_inner());
    loop {
        match &*st {
            State::Ready(c) => return Ok(c.clone()),
            State::Failed(e) => return Err(e.clone()),
            _ => st = cv.wait(st).unwrap_or_else(|e| e.into_inner()),
        }
    }
}

/// The device would not take the shaders: the flat cube from now on.
pub fn refuse(why: String) {
    eprintln!("horadric: the real cube was refused, the flat one stays: {why}");
    *state().0.lock().unwrap_or_else(|e| e.into_inner()) = State::Failed(why);
}

/// FNV-1a, for the cache's name: a changed source or compiler setting is
/// another file, so a stale one is never loaded.
fn hash(parts: &[&[u8]]) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for p in parts {
        for b in *p {
            h ^= u64::from(*b);
            h = h.wrapping_mul(0x100000001b3);
        }
        h ^= 0xff;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

fn cache_path() -> Option<PathBuf> {
    let key = hash(&[
        SOURCE.as_bytes(),
        b"vs_4_0 ps_4_0",
        &D3DCOMPILE_OPTIMIZATION_LEVEL3.to_le_bytes(),
    ]);
    Some(
        crate::store::local_dir()?
            .join("cache")
            .join(format!("stone-{key:016x}.cso")),
    )
}

/// The cache file: the vertex shader's length, it, then the pixel shader.
fn unpack(bytes: &[u8]) -> Option<(Vec<u8>, Vec<u8>)> {
    let n = u32::from_le_bytes(bytes.get(..4)?.try_into().ok()?) as usize;
    let vs = bytes.get(4..4 + n)?.to_vec();
    let ps = bytes.get(4 + n..)?.to_vec();
    (!vs.is_empty() && !ps.is_empty()).then_some((vs, ps))
}

fn pack(vs: &[u8], ps: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(4 + vs.len() + ps.len());
    out.extend_from_slice(&(vs.len() as u32).to_le_bytes());
    out.extend_from_slice(vs);
    out.extend_from_slice(ps);
    out
}

fn build() -> std::result::Result<Code, String> {
    let start = std::time::Instant::now();
    let path = cache_path();
    if let Some((vs, ps)) = path
        .as_ref()
        .and_then(|p| std::fs::read(p).ok())
        .and_then(|b| unpack(&b))
    {
        return Ok(Code {
            vs,
            ps,
            took: start.elapsed(),
            cached: true,
        });
    }
    let vs = compile(s!("vs"), VS_TARGET)?;
    let ps = compile(s!("ps"), PS_TARGET)?;
    if let Some(p) = &path {
        if let Some(dir) = p.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        // Written aside and moved, so a second Horadric never reads half.
        let tmp = p.with_extension(format!("{}.tmp", std::process::id()));
        if std::fs::write(&tmp, pack(&vs, &ps)).is_ok() && std::fs::rename(&tmp, p).is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
    }
    Ok(Code {
        vs,
        ps,
        took: start.elapsed(),
        cached: false,
    })
}

type D3DCompileFn = unsafe extern "system" fn(
    src: *const c_void,
    len: usize,
    name: PCSTR,
    defines: *const c_void,
    include: *const c_void,
    entry: PCSTR,
    target: PCSTR,
    flags1: u32,
    flags2: u32,
    code: *mut Option<ID3DBlob>,
    errors: *mut Option<ID3DBlob>,
) -> HRESULT;

fn compiler() -> std::result::Result<D3DCompileFn, String> {
    unsafe {
        let lib = LoadLibraryExW(w!("d3dcompiler_47.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32)
            .map_err(|e| format!("d3dcompiler_47.dll: {e}"))?;
        let f = GetProcAddress(lib, s!("D3DCompile")).ok_or("no D3DCompile")?;
        // SAFETY: D3DCompile's documented signature.
        Ok(std::mem::transmute::<
            unsafe extern "system" fn() -> isize,
            D3DCompileFn,
        >(f))
    }
}

unsafe fn blob(b: &ID3DBlob) -> Vec<u8> {
    std::slice::from_raw_parts(b.GetBufferPointer() as *const u8, b.GetBufferSize()).to_vec()
}

fn compile(entry: PCSTR, target: PCSTR) -> std::result::Result<Vec<u8>, String> {
    let f = compiler()?;
    unsafe {
        let (mut code, mut errors) = (None, None);
        let hr = f(
            SOURCE.as_ptr() as *const c_void,
            SOURCE.len(),
            s!("stone.hlsl"),
            std::ptr::null(),
            std::ptr::null(),
            entry,
            target,
            D3DCOMPILE_OPTIMIZATION_LEVEL3,
            0,
            &mut code,
            &mut errors,
        );
        let said = errors
            .as_ref()
            .map(|e| String::from_utf8_lossy(&blob(e)).into_owned());
        match (hr.ok(), code) {
            (Ok(()), Some(c)) => Ok(blob(&c)),
            (r, _) => Err(format!(
                "{} {}: {}",
                entry.to_string().unwrap_or_default(),
                r.err().map(|e| e.to_string()).unwrap_or_default(),
                said.unwrap_or_default().trim()
            )),
        }
    }
}

/// Whether a Direct3D device is a real graphics card, not Windows' own
/// software one (the Basic Render Driver or WARP, Microsoft's vendor id),
/// where a ray marched stone would cost the processor dearly.
pub unsafe fn on_hardware(device: &ID3D11Device) -> bool {
    let Ok(dxgi) = device.cast::<IDXGIDevice>() else {
        return false;
    };
    let Ok(adapter) = dxgi.GetAdapter() else {
        return false;
    };
    adapter
        .GetDesc()
        .map(|d| d.VendorId != 0x1414)
        .unwrap_or(false)
}

/// The shader's constants, as `stone.hlsl`'s `Stone` lays them out.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Consts {
    rot: [[f32; 4]; 3],
    light: [f32; 4],
    view: [f32; 4],
    look: [f32; 4],
    strokes: [[f32; 4]; 8],
}

/// What the stone is drawn with beside its frame.
#[derive(Debug, Clone, Copy)]
pub struct Params {
    /// Device pixels to a DIP where it is shown.
    pub density: f32,
    /// The backdrop's mean brightness, 0 to 255.
    pub luma: f32,
    /// How much fog lies at its foot, 0 to 1: none with the fog off.
    pub fog: f32,
    /// The cube's clock, for the heat crawling along the cuts.
    pub time: f64,
}

/// The picture's side in texels at `density`.
pub fn texels(density: f32) -> u32 {
    stone_side(density) * ss(density)
}

fn linear(c: f32) -> f32 {
    (c / 255.0).clamp(0.0, 1.0).powf(2.2)
}

impl Consts {
    pub fn of(frame: &Frame, p: &Params) -> Consts {
        let side = texels(p.density);
        let half = HALF * p.density * ss(p.density) as f32 * frame.scale;
        let row = |r: [f32; 3]| [r[0], r[1], r[2], 0.0];
        let mut strokes = [[0.0; 4]; 8];
        for (g, row) in frame.ink.strokes().iter().enumerate() {
            for (i, b) in row.iter().enumerate() {
                let k = g * row.len() + i;
                strokes[k / 4][k % 4] = *b;
            }
        }
        let c = frame.ink.col;
        Consts {
            rot: [row(frame.rot[0]), row(frame.rot[1]), row(frame.rot[2])],
            light: [linear(c[0]), linear(c[1]), linear(c[2]), 0.0],
            // Times kept small: a float's grain at a day's seconds would
            // show as the crawl stepping.
            view: [
                STONE_HALF / half,
                side as f32,
                (p.time % 600.0) as f32,
                BRIGHT,
            ],
            look: [
                p.fog.clamp(0.0, 1.0),
                (p.luma / 255.0).clamp(0.0, 1.0),
                (frame.fog_t % 1000.0) as f32,
                CUT,
            ],
            strokes,
        }
    }

    /// Whether `self` and `other` show the same stone, leaving out what
    /// only crawls (the heat in the cuts, the haze at its foot): a stone
    /// standing still in drifting fog is not drawn again.
    pub fn same_stone(&self, other: &Consts) -> bool {
        let still = |c: &Consts| {
            let mut c = *c;
            c.view[2] = 0.0;
            c.look[2] = 0.0;
            c
        };
        still(self) == still(other)
    }
}

struct Target {
    tex: ID3D11Texture2D,
    rtv: ID3D11RenderTargetView,
    side: u32,
}

/// The real stone on one Direct3D device.
pub struct Stone {
    device: ID3D11Device,
    ctx: ID3D11DeviceContext,
    vs: ID3D11VertexShader,
    ps: ID3D11PixelShader,
    cb: ID3D11Buffer,
    target: Option<Target>,
    /// What the target holds now.
    drawn: Option<Consts>,
}

impl Stone {
    pub unsafe fn new(device: &ID3D11Device, code: &Code) -> Result<Stone> {
        let mut vs = None;
        device.CreateVertexShader(&code.vs, None, Some(&mut vs))?;
        let mut ps = None;
        device.CreatePixelShader(&code.ps, None, Some(&mut ps))?;
        let mut cb = None;
        device.CreateBuffer(
            &D3D11_BUFFER_DESC {
                ByteWidth: std::mem::size_of::<Consts>() as u32,
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
                ..Default::default()
            },
            None,
            Some(&mut cb),
        )?;
        let none = || windows::core::Error::from(windows::Win32::Foundation::E_FAIL);
        Ok(Stone {
            device: device.clone(),
            ctx: device.GetImmediateContext()?,
            vs: vs.ok_or_else(none)?,
            ps: ps.ok_or_else(none)?,
            cb: cb.ok_or_else(none)?,
            target: None,
            drawn: None,
        })
    }

    /// The texture the stone is drawn in, once it has been.
    pub fn texture(&self) -> Option<&ID3D11Texture2D> {
        self.target.as_ref().map(|t| &t.tex)
    }

    unsafe fn target(&mut self, side: u32) -> Result<&Target> {
        if self.target.as_ref().map(|t| t.side) != Some(side) {
            self.target = None;
            self.drawn = None;
            let mut tex = None;
            self.device.CreateTexture2D(
                &D3D11_TEXTURE2D_DESC {
                    Width: side,
                    Height: side,
                    MipLevels: 1,
                    ArraySize: 1,
                    Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    SampleDesc: DXGI_SAMPLE_DESC {
                        Count: 1,
                        Quality: 0,
                    },
                    Usage: D3D11_USAGE_DEFAULT,
                    BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
                    CPUAccessFlags: 0,
                    MiscFlags: 0,
                },
                None,
                Some(&mut tex),
            )?;
            let tex: ID3D11Texture2D = tex.ok_or_else(windows::core::Error::empty)?;
            let mut rtv = None;
            self.device
                .CreateRenderTargetView(&tex, None, Some(&mut rtv))?;
            self.target = Some(Target {
                tex,
                rtv: rtv.ok_or_else(windows::core::Error::empty)?,
                side,
            });
        }
        Ok(self.target.as_ref().expect("made above"))
    }

    /// Draws the stone of `frame` into its texture, unless the texture
    /// already holds that stone. True when it drew.
    pub unsafe fn render(&mut self, frame: &Frame, p: &Params) -> Result<bool> {
        let k = Consts::of(frame, p);
        let side = texels(p.density);
        let fresh = self.target.as_ref().map(|t| t.side) == Some(side);
        if fresh && self.drawn.as_ref().is_some_and(|d| d.same_stone(&k)) {
            return Ok(false);
        }
        let rtv = self.target(side)?.rtv.clone();
        let ctx = &self.ctx;
        ctx.UpdateSubresource(
            &self.cb,
            0,
            None,
            &k as *const Consts as *const c_void,
            0,
            0,
        );
        ctx.OMSetRenderTargets(Some(&[Some(rtv)]), None);
        ctx.OMSetBlendState(None, None, 0xffff_ffff);
        ctx.RSSetState(None);
        ctx.RSSetViewports(Some(&[D3D11_VIEWPORT {
            TopLeftX: 0.0,
            TopLeftY: 0.0,
            Width: side as f32,
            Height: side as f32,
            MinDepth: 0.0,
            MaxDepth: 1.0,
        }]));
        ctx.IASetInputLayout(None);
        ctx.IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
        ctx.VSSetShader(&self.vs, None);
        ctx.PSSetShader(&self.ps, None);
        ctx.PSSetConstantBuffers(0, Some(&[Some(self.cb.clone())]));
        ctx.Draw(3, 0);
        // Unbound, so Direct2D may read it.
        ctx.OMSetRenderTargets(None, None);
        self.drawn = Some(k);
        Ok(true)
    }

    /// The texture's pixels, premultiplied BGRA rows with no gap, for an
    /// offscreen shot.
    pub unsafe fn read(&self) -> Result<(u32, Vec<u8>)> {
        let t = self
            .target
            .as_ref()
            .ok_or_else(windows::core::Error::empty)?;
        let mut staging = None;
        self.device.CreateTexture2D(
            &D3D11_TEXTURE2D_DESC {
                Width: t.side,
                Height: t.side,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: D3D11_USAGE_STAGING,
                BindFlags: 0,
                CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                MiscFlags: 0,
            },
            None,
            Some(&mut staging),
        )?;
        let staging: ID3D11Texture2D = staging.ok_or_else(windows::core::Error::empty)?;
        self.ctx.CopyResource(&staging, &t.tex);
        let mut m = D3D11_MAPPED_SUBRESOURCE::default();
        self.ctx.Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut m))?;
        let row = t.side as usize * 4;
        let mut out = Vec::with_capacity(row * t.side as usize);
        for y in 0..t.side as usize {
            let src = (m.pData as *const u8).add(y * m.RowPitch as usize);
            out.extend_from_slice(std::slice::from_raw_parts(src, row));
        }
        self.ctx.Unmap(&staging, 0);
        Ok((t.side, out))
    }

    /// The graphics card's time for one fresh draw of `frame`, in
    /// milliseconds, by its own clock.
    pub unsafe fn gpu_ms(&mut self, frame: &Frame, p: &Params) -> Result<f64> {
        let query = |kind| -> Result<ID3D11Query> {
            let mut q = None;
            self.device.CreateQuery(
                &D3D11_QUERY_DESC {
                    Query: kind,
                    MiscFlags: 0,
                },
                Some(&mut q),
            )?;
            q.ok_or_else(windows::core::Error::empty)
        };
        let (disjoint, a, b) = (
            query(D3D11_QUERY_TIMESTAMP_DISJOINT)?,
            query(D3D11_QUERY_TIMESTAMP)?,
            query(D3D11_QUERY_TIMESTAMP)?,
        );
        self.drawn = None;
        self.ctx.Begin(&disjoint);
        self.ctx.End(&a);
        self.render(frame, p)?;
        self.ctx.End(&b);
        self.ctx.End(&disjoint);
        let mut dj = D3D11_QUERY_DATA_TIMESTAMP_DISJOINT::default();
        // GetData says S_FALSE, a success, until it is ready: a frequency
        // of 0 is how not ready shows.
        while dj.Frequency == 0 {
            self.ctx.GetData(
                &disjoint,
                Some(&mut dj as *mut _ as *mut c_void),
                std::mem::size_of_val(&dj) as u32,
                0,
            )?;
        }
        let read = |q: &ID3D11Query| -> Result<u64> {
            let mut v = u64::MAX;
            while v == u64::MAX {
                self.ctx
                    .GetData(q, Some(&mut v as *mut u64 as *mut c_void), 8, 0)?;
            }
            Ok(v)
        };
        let (t0, t1) = (read(&a)?, read(&b)?);
        if dj.Disjoint.as_bool() {
            return Err(windows::core::Error::empty());
        }
        Ok(t1.saturating_sub(t0) as f64 / dj.Frequency as f64 * 1000.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use horadric_core::cube::{Cube, Mood, Treatment};

    #[test]
    fn the_constants_are_laid_out_as_the_shader_reads_them() {
        // 14 rows of four floats, as `Stone` in stone.hlsl: three of the
        // view, the light, `View`, `Look` and eight of strokes.
        assert_eq!(std::mem::size_of::<Consts>(), 14 * 16);
    }

    #[test]
    fn a_stone_standing_still_in_drifting_fog_is_not_drawn_again() {
        let mut c = Cube::new(0.0);
        c.set_mood(Mood::Paused, 0.0);
        c.advance(5.0, 0.0);
        let p = |t| Params {
            density: 1.0,
            luma: 20.0,
            fog: 1.0,
            time: t,
        };
        let f = c.frame(Treatment::Stone);
        let a = Consts::of(&f, &p(5.0));
        let mut drifted = f.clone();
        drifted.fog_t += 0.3;
        let b = Consts::of(&drifted, &p(5.2));
        assert!(a.same_stone(&b));
        let mut l = Cube::new(0.0);
        l.advance(1.0, 0.0);
        let x = Consts::of(&l.frame(Treatment::Stone), &p(1.0));
        l.advance(1.1, 0.0);
        let y = Consts::of(&l.frame(Treatment::Stone), &p(1.1));
        assert!(!x.same_stone(&y));
    }

    #[test]
    fn the_cache_file_holds_both_shaders() {
        let packed = pack(&[1, 2, 3], &[4, 5]);
        assert_eq!(unpack(&packed), Some((vec![1, 2, 3], vec![4, 5])));
        assert_eq!(unpack(&packed[..5]), None);
    }
}
