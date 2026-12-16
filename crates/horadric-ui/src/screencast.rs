//! Shows this PC's screen on a phone in Town Portal, view only: the
//! primary monitor captured with DXGI Desktop Duplication, drawn to the
//! phone's size as NV12, encoded to H.264 by Media Foundation (a hardware
//! encoder when one starts, Windows' own otherwise) and sent sealed, one
//! access unit a message, to the one phone that watches. What the
//! messages say and the pixel work are `horadric_core::display`; which
//! phone watches is the server's (`horadric_core::serving`).
//!
//! It all runs on a thread of its own, so the UI never waits on the GPU
//! or the encoder. Nothing queues: while a frame waits for the relay the
//! screen is not captured, so what the phone sees is never late.

use std::mem::ManuallyDrop;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use horadric_core::display::{self, Fits, Rate, Turn, FPS};
use serde_json::Value;
use windows::core::{Error, Interface, HRESULT};
use windows::Win32::Foundation::HMODULE;
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_UNKNOWN;
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D, D3D11_CPU_ACCESS_READ,
    D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAPPED_SUBRESOURCE, D3D11_MAP_READ, D3D11_SDK_VERSION,
    D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC;
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, IDXGIAdapter1, IDXGIFactory1, IDXGIOutput, IDXGIOutput1,
    IDXGIOutputDuplication, IDXGIResource, DXGI_ERROR_WAIT_TIMEOUT, DXGI_OUTDUPL_FRAME_INFO,
};
use windows::Win32::Media::MediaFoundation::{
    eAVEncCommonRateControlMode_CBR, eAVEncH264VProfile_Base, eAVEncH264VProfile_ConstrainedBase,
    CODECAPI_AVEncCommonBufferSize, CODECAPI_AVEncCommonMeanBitRate,
    CODECAPI_AVEncCommonRateControlMode, CODECAPI_AVEncMPVDefaultBPictureCount,
    CODECAPI_AVEncMPVGOPSize, CODECAPI_AVEncVideoForceKeyFrame, CODECAPI_AVLowLatencyMode,
    ICodecAPI, IMFActivate, IMFMediaEventGenerator, IMFSample, IMFShutdown, IMFTransform,
    METransformHaveOutput, METransformNeedInput, MFCreateMediaType, MFCreateMemoryBuffer,
    MFCreateSample, MFMediaType_Video, MFShutdown, MFStartup, MFTEnumEx, MFVideoFormat_H264,
    MFVideoFormat_NV12, MFVideoInterlace_Progressive, MFSTARTUP_LITE, MFT_CATEGORY_VIDEO_ENCODER,
    MFT_ENUM_FLAG, MFT_ENUM_FLAG_HARDWARE, MFT_ENUM_FLAG_SORTANDFILTER, MFT_ENUM_FLAG_SYNCMFT,
    MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, MFT_MESSAGE_NOTIFY_END_OF_STREAM,
    MFT_MESSAGE_NOTIFY_START_OF_STREAM, MFT_OUTPUT_DATA_BUFFER,
    MFT_OUTPUT_STREAM_CAN_PROVIDE_SAMPLES, MFT_OUTPUT_STREAM_PROVIDES_SAMPLES,
    MFT_REGISTER_TYPE_INFO, MF_EVENT_FLAG_NO_WAIT, MF_E_NOTACCEPTING, MF_E_NO_EVENTS_AVAILABLE,
    MF_E_TRANSFORM_NEED_MORE_INPUT, MF_E_TRANSFORM_STREAM_CHANGE, MF_MT_AVG_BITRATE,
    MF_MT_DEFAULT_STRIDE, MF_MT_FRAME_RATE, MF_MT_FRAME_SIZE, MF_MT_INTERLACE_MODE,
    MF_MT_MAJOR_TYPE, MF_MT_MPEG2_PROFILE, MF_MT_PIXEL_ASPECT_RATIO, MF_MT_SUBTYPE,
    MF_TRANSFORM_ASYNC_UNLOCK, MF_VERSION,
};
use windows::Win32::System::Com::{
    CoInitializeEx, CoTaskMemFree, CoUninitialize, COINIT_MULTITHREADED,
};
use windows::Win32::System::Variant::VARIANT;

/// Sends one message to the watching phone; a frame comes with the count
/// it holds up until the relay took it.
pub type Sink = Arc<dyn Fn(&Value, Option<&Arc<AtomicUsize>>) + Send + Sync>;

/// The VBV buffer the encoder is held to, in bits: no frame grows much
/// past it, so even a keyframe of a busy 1920 wide screen stays well
/// under [`display::MAX_FRAME`].
const BUFFER_BITS: u32 = (display::MAX_FRAME as u32) * 8 / 2;

/// A keyframe at least this often while the screen changes, so a frame
/// the page could not decode is never wrong for long.
const KEY_EVERY: Duration = Duration::from_secs(10);

/// How long a frame may wait for the relay before the stream gives up:
/// a link that takes nothing will not start taking again by waiting.
const STUCK: Duration = Duration::from_secs(15);

/// How long capture may keep failing to start, as behind a UAC prompt or
/// the lock screen, before the phone is told why.
const NO_CAPTURE: Duration = Duration::from_secs(20);

/// Set once a hardware encoder failed while running, so every stream
/// after uses Windows' own.
static HARDWARE_FAILED: AtomicBool = AtomicBool::new(false);

struct Ctl {
    want: (u32, u32),
    /// Goes up at every watch, so the stream starts over from a keyframe
    /// with seq 0 and `display` on told again.
    gen: u64,
    key: bool,
    stop: bool,
    sink: Sink,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// The screen streaming to a phone. Dropping it stops the stream.
pub struct Cast {
    ctl: Arc<Mutex<Ctl>>,
    done: Arc<AtomicBool>,
}

impl Cast {
    /// Starts streaming, drawn to fit within `max`.
    pub fn start(max: (u32, u32), sink: Sink) -> Cast {
        let ctl = Arc::new(Mutex::new(Ctl {
            want: max,
            gen: 0,
            key: false,
            stop: false,
            sink,
        }));
        let done = Arc::new(AtomicBool::new(false));
        let (c, d) = (ctl.clone(), done.clone());
        let spawned = std::thread::Builder::new()
            .name("portal-screen".into())
            .spawn(move || run(&c, &d));
        if spawned.is_err() {
            done.store(true, Ordering::SeqCst);
        }
        Cast { ctl, done }
    }

    /// Whether the thread still streams: one that stopped on an error
    /// told the phone so, and a new watch starts another.
    pub fn running(&self) -> bool {
        !self.done.load(Ordering::SeqCst)
    }

    /// A new watch: the size, maybe the phone, and the stream starts over.
    pub fn watch(&self, max: (u32, u32), sink: Sink) {
        let mut c = lock(&self.ctl);
        c.want = max;
        c.sink = sink;
        c.gen += 1;
    }

    /// A keyframe as soon as one can go.
    pub fn key(&self) {
        lock(&self.ctl).key = true;
    }
}

impl Drop for Cast {
    fn drop(&mut self) {
        lock(&self.ctl).stop = true;
    }
}

fn run(ctl: &Mutex<Ctl>, done: &AtomicBool) {
    let com = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok();
    let mf = unsafe { MFStartup(MF_VERSION, MFSTARTUP_LITE) }.is_ok();
    let result = if mf {
        cast(ctl)
    } else {
        Err("Media Foundation did not start".to_string())
    };
    if let Err(why) = result {
        let c = lock(ctl);
        if !c.stop {
            (c.sink)(&display::off(&why), None);
        }
        if std::env::var_os("HORADRIC_DEBUG").is_some() {
            eprintln!("portal: the screen stream stopped: {why}");
        }
    }
    done.store(true, Ordering::SeqCst);
    unsafe {
        if mf {
            let _ = MFShutdown();
        }
        if com {
            CoUninitialize();
        }
    }
}

/// The stream as the phone has it.
struct Stream {
    gen: u64,
    seq: u64,
    began: Instant,
    /// What `display` on last said: size and codec.
    told: Option<(u32, u32, String)>,
    /// Nothing but a keyframe may go next: at the start, and after a
    /// frame was dropped, since what follows referred to it.
    need_key: bool,
    last_key: Option<Instant>,
}

fn cast(ctl: &Mutex<Ctl>) -> Result<(), String> {
    let flight = Arc::new(AtomicUsize::new(0));
    let gap = Duration::from_millis(1000 / FPS as u64);
    let mut dup: Option<Dup> = None;
    let mut enc: Option<Encoder> = None;
    let mut st = Stream {
        gen: u64::MAX,
        seq: 0,
        began: Instant::now(),
        told: None,
        need_key: true,
        last_key: None,
    };
    let mut size = (0, 0);
    let mut rate = Rate::new(2, 2);
    let mut sets: Option<Vec<u8>> = None;
    let mut clean: Vec<u8> = Vec::new();
    let mut shown: Vec<u8> = Vec::new();
    let mut pointer: Option<(i32, i32)> = None;
    let mut want_key = true;
    let mut dirty = true;
    let mut last: Option<Instant> = None;
    let mut failing: Option<Instant> = None;
    let mut busy: Option<Instant> = None;
    loop {
        let (want, gen, asked_key, sink) = {
            let mut c = lock(ctl);
            if c.stop {
                return Ok(());
            }
            (c.want, c.gen, std::mem::take(&mut c.key), c.sink.clone())
        };
        if gen != st.gen {
            st = Stream {
                gen,
                seq: 0,
                began: Instant::now(),
                told: None,
                need_key: true,
                last_key: None,
            };
            want_key = true;
            dirty = true;
        }
        if asked_key {
            want_key = true;
            dirty = true;
        }
        let Some(d) = dup.as_mut() else {
            match unsafe { Dup::new() } {
                Ok(d) => {
                    dup = Some(d);
                    failing = None;
                    clean.clear();
                    dirty = true;
                }
                Err(e) => {
                    let since = *failing.get_or_insert_with(Instant::now);
                    if since.elapsed() > NO_CAPTURE {
                        return Err(format!("cannot capture the screen: {}", e.message()));
                    }
                    std::thread::sleep(Duration::from_millis(250));
                }
            }
            continue;
        };
        let target = display::fit(d.size, want).ok_or("the screen has no size")?;
        if target != size {
            size = target;
            enc = None;
            rate = Rate::new(size.0, size.1);
            st.need_key = true;
            want_key = true;
            dirty = true;
            // A still screen sends no new image, so the last one is drawn
            // again at the new size; without one, a new duplication hands
            // over the screen as it is.
            if !unsafe { d.redraw(size, &mut clean) }.unwrap_or(false) {
                clean.clear();
                dup = None;
                continue;
            }
        }
        if flight.load(Ordering::SeqCst) > 0 {
            if busy.get_or_insert_with(Instant::now).elapsed() > STUCK {
                return Err("the relay stopped taking frames".into());
            }
            std::thread::sleep(Duration::from_millis(4));
            continue;
        }
        busy = None;
        if let Some(at) = last {
            if let Some(wait) = gap.checked_sub(at.elapsed()) {
                std::thread::sleep(wait);
            }
        }
        // Not 0 with nothing drawn yet: a still screen answers that with a
        // timeout at once, and the loop would spin.
        let timeout = if dirty && !clean.is_empty() { 0 } else { 100 };
        match unsafe { d.next(timeout, size, &mut clean) } {
            Ok(got) => {
                dirty |= got.image;
                if let Some(p) = got.pointer.filter(|p| *p != pointer) {
                    pointer = p;
                    dirty = true;
                }
            }
            Err(_) => {
                // Lost, as at a mode change or the secure desktop: start
                // the duplication over.
                dup = None;
                continue;
            }
        }
        if !dirty || clean.is_empty() {
            continue;
        }
        dirty = false;
        if st.last_key.is_some_and(|at| at.elapsed() > KEY_EVERY) {
            want_key = true;
        }
        shown.clone_from(&clean);
        if let Some(at) = pointer {
            display::draw_pointer(&mut shown, size, display::pointer_at(at, d.size, size));
        }
        if enc.is_none() {
            enc = Some(unsafe { Encoder::new(size, rate.bitrate) }?);
            want_key = true;
        }
        let Some(e) = enc.as_mut() else {
            continue;
        };
        let ts = st.began.elapsed().as_micros() as u64;
        let units = match unsafe { e.encode(&shown, ts, want_key) } {
            Ok(units) => units,
            Err(why) if e.hardware => {
                if std::env::var_os("HORADRIC_DEBUG").is_some() {
                    eprintln!("portal: the hardware encoder failed, using Windows' own: {why}");
                }
                HARDWARE_FAILED.store(true, Ordering::SeqCst);
                enc = None;
                dirty = true;
                continue;
            }
            Err(why) => return Err(why),
        };
        last = Some(Instant::now());
        let mut rebuild = false;
        for au in units {
            if let Some(s) = display::parameter_sets(&au) {
                sets = Some(s);
            }
            let au = display::with_parameter_sets(au, sets.as_deref());
            let key = display::is_key(&au);
            if key {
                want_key = false;
            }
            match rate.took(au.len()) {
                Fits::Never => {
                    return Err("the screen changes too much to send at any bitrate".into());
                }
                Fits::No => {
                    rebuild = true;
                    st.need_key = true;
                    break;
                }
                Fits::Lowered => rebuild |= !e.set_bitrate(rate.bitrate),
                Fits::Yes => {}
            }
            if st.need_key && !key {
                want_key = true;
                dirty = true;
                continue;
            }
            if key {
                let codec = display::codec(&au)
                    .or_else(|| st.told.as_ref().map(|t| t.2.clone()))
                    .ok_or("the encoder made a keyframe without an SPS")?;
                if st.told.as_ref() != Some(&(size.0, size.1, codec.clone())) {
                    sink(&display::on(size.0, size.1, &codec), None);
                    st.told = Some((size.0, size.1, codec));
                }
                st.need_key = false;
                st.last_key = Some(Instant::now());
            }
            // Only what is sent takes a number: the page reads a gap as
            // a frame lost.
            sink(&display::frame(st.seq, key, ts, &au), Some(&flight));
            st.seq += 1;
        }
        if rebuild {
            enc = None;
            want_key = true;
            dirty = true;
        }
    }
}

/// What one look at the screen found.
#[derive(Default)]
struct Got {
    /// The picture changed, and is redrawn.
    image: bool,
    /// The pointer moved or hid: None when it said nothing of it, then
    /// where its tip is, in the screen's pixels, None while hidden.
    pointer: Option<Option<(i32, i32)>>,
}

/// The primary monitor's duplication.
struct Dup {
    ctx: ID3D11DeviceContext,
    device: ID3D11Device,
    dup: IDXGIOutputDuplication,
    /// The desktop's size as it shows, upright.
    size: (u32, u32),
    /// How the monitor is turned: the image comes as scanned out.
    turn: Turn,
    /// The last image copied off the GPU, kept to draw again at a new
    /// size while the screen stands still.
    staging: Option<ID3D11Texture2D>,
}

impl Dup {
    unsafe fn new() -> Result<Dup, Error> {
        let factory: IDXGIFactory1 = CreateDXGIFactory1()?;
        let (adapter, output) = primary(&factory)?;
        let (mut device, mut ctx) = (None, None);
        D3D11CreateDevice(
            &adapter,
            D3D_DRIVER_TYPE_UNKNOWN,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            None,
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            Some(&mut ctx),
        )?;
        let device = device.ok_or_else(Error::empty)?;
        let ctx = ctx.ok_or_else(Error::empty)?;
        // The desktop's own rect is upright whatever the monitor's turn.
        let r = output.GetDesc()?.DesktopCoordinates;
        let output: IDXGIOutput1 = output.cast()?;
        let dup = output.DuplicateOutput(&device)?;
        let turn = Turn::of_dxgi(dup.GetDesc().Rotation.0);
        Ok(Dup {
            ctx,
            device,
            dup,
            size: (
                (r.right - r.left).max(0) as u32,
                (r.bottom - r.top).max(0) as u32,
            ),
            turn,
            staging: None,
        })
    }

    /// Waits up to `timeout` ms for the screen to change and, when it
    /// did or nothing is drawn yet, draws it into `nv12` at `dst`. An
    /// error means the duplication is lost and must start over.
    unsafe fn next(
        &mut self,
        timeout: u32,
        dst: (u32, u32),
        nv12: &mut Vec<u8>,
    ) -> Result<Got, Error> {
        let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
        let mut res: Option<IDXGIResource> = None;
        match self.dup.AcquireNextFrame(timeout, &mut info, &mut res) {
            Err(e) if e.code() == DXGI_ERROR_WAIT_TIMEOUT => return Ok(Got::default()),
            Err(e) => return Err(e),
            Ok(()) => {}
        }
        let mut got = Got::default();
        if info.LastMouseUpdateTime != 0 {
            let p = info.PointerPosition;
            got.pointer = Some(p.Visible.as_bool().then_some((p.Position.x, p.Position.y)));
        }
        let drawn = if info.LastPresentTime != 0 || nv12.is_empty() {
            got.image = true;
            res.ok_or_else(Error::empty)
                .and_then(|r| r.cast::<ID3D11Texture2D>())
                .and_then(|tex| self.draw(&tex, dst, nv12))
        } else {
            Ok(())
        };
        let _ = self.dup.ReleaseFrame();
        drawn.map(|()| got)
    }

    unsafe fn draw(
        &mut self,
        tex: &ID3D11Texture2D,
        dst: (u32, u32),
        nv12: &mut Vec<u8>,
    ) -> Result<(), Error> {
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        tex.GetDesc(&mut desc);
        let fits = self.staging.as_ref().is_some_and(|s| {
            let mut had = D3D11_TEXTURE2D_DESC::default();
            s.GetDesc(&mut had);
            had.Width == desc.Width && had.Height == desc.Height && had.Format == desc.Format
        });
        if !fits {
            let want = D3D11_TEXTURE2D_DESC {
                MipLevels: 1,
                ArraySize: 1,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: D3D11_USAGE_STAGING,
                BindFlags: 0,
                CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                MiscFlags: 0,
                ..desc
            };
            let mut staging = None;
            self.device
                .CreateTexture2D(&want, None, Some(&mut staging))?;
            self.staging = staging;
        }
        let staging = self.staging.as_ref().ok_or_else(Error::empty)?;
        self.ctx.CopyResource(staging, tex);
        self.redraw(dst, nv12).map(|_| ())
    }

    /// Draws the last image copied off the GPU into `nv12` at `dst`,
    /// false when there is none yet.
    unsafe fn redraw(&self, dst: (u32, u32), nv12: &mut Vec<u8>) -> Result<bool, Error> {
        let Some(staging) = &self.staging else {
            return Ok(false);
        };
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        staging.GetDesc(&mut desc);
        let mut map = D3D11_MAPPED_SUBRESOURCE::default();
        self.ctx
            .Map(staging, 0, D3D11_MAP_READ, 0, Some(&mut map))?;
        let pitch = map.RowPitch as usize;
        let src = std::slice::from_raw_parts(map.pData as *const u8, pitch * desc.Height as usize);
        display::nv12(src, (desc.Width, desc.Height), pitch, self.turn, dst, nv12);
        self.ctx.Unmap(staging, 0);
        Ok(true)
    }
}

/// The output whose desktop starts at 0,0, which is the primary monitor,
/// with the adapter it hangs on, which the device must be made on.
unsafe fn primary(factory: &IDXGIFactory1) -> Result<(IDXGIAdapter1, IDXGIOutput), Error> {
    let mut first = None;
    let mut a = 0;
    while let Ok(adapter) = factory.EnumAdapters1(a) {
        let mut o = 0;
        while let Ok(output) = adapter.EnumOutputs(o) {
            if let Ok(desc) = output.GetDesc() {
                if desc.AttachedToDesktop.as_bool() {
                    let r = desc.DesktopCoordinates;
                    if r.left == 0 && r.top == 0 {
                        return Ok((adapter, output));
                    }
                    if first.is_none() {
                        first = Some((adapter.clone(), output));
                    }
                }
            }
            o += 1;
        }
        a += 1;
    }
    first.ok_or_else(|| Error::new(HRESULT(0x887A0022u32 as i32), "no monitor is attached"))
}

/// An H.264 encoder from Media Foundation, fed NV12 from memory.
struct Encoder {
    mft: IMFTransform,
    /// A hardware encoder's events: it works asynchronously, asking for
    /// input and saying when output is ready.
    events: Option<IMFMediaEventGenerator>,
    api: Option<ICodecAPI>,
    ins: u32,
    outs: u32,
    /// The sample it writes into, when it does not bring its own.
    spare: Option<IMFSample>,
    /// Inputs a hardware encoder asked for and was not given yet.
    inputs: u32,
    /// Frames in a row a hardware encoder gave nothing back for.
    silent: u32,
    hardware: bool,
}

fn pack(hi: u32, lo: u32) -> u64 {
    (hi as u64) << 32 | lo as u64
}

unsafe fn encoders(hardware: bool) -> Vec<IMFActivate> {
    let input = MFT_REGISTER_TYPE_INFO {
        guidMajorType: MFMediaType_Video,
        guidSubtype: MFVideoFormat_NV12,
    };
    let output = MFT_REGISTER_TYPE_INFO {
        guidMajorType: MFMediaType_Video,
        guidSubtype: MFVideoFormat_H264,
    };
    let kind = if hardware {
        MFT_ENUM_FLAG_HARDWARE
    } else {
        MFT_ENUM_FLAG_SYNCMFT
    };
    let flags = MFT_ENUM_FLAG(kind.0 | MFT_ENUM_FLAG_SORTANDFILTER.0);
    let mut list: *mut Option<IMFActivate> = std::ptr::null_mut();
    let mut n = 0u32;
    if MFTEnumEx(
        MFT_CATEGORY_VIDEO_ENCODER,
        flags,
        Some(&input),
        Some(&output),
        &mut list,
        &mut n,
    )
    .is_err()
        || list.is_null()
    {
        return Vec::new();
    }
    let found = std::slice::from_raw_parts_mut(list, n as usize)
        .iter_mut()
        .filter_map(Option::take)
        .collect();
    CoTaskMemFree(Some(list as *const _));
    found
}

impl Encoder {
    /// A hardware encoder when one starts and none failed before, else
    /// Windows' own.
    unsafe fn new(size: (u32, u32), bitrate: u32) -> Result<Encoder, String> {
        let mut why = String::from("no H.264 encoder is installed");
        let hardware = !HARDWARE_FAILED.load(Ordering::SeqCst);
        let tries = hardware
            .then(|| encoders(true))
            .unwrap_or_default()
            .into_iter()
            .map(|a| (a, true))
            .chain(encoders(false).into_iter().map(|a| (a, false)));
        for (activate, hw) in tries {
            match Encoder::with(&activate, size, bitrate, hw) {
                Ok(e) => {
                    if std::env::var_os("HORADRIC_DEBUG").is_some() {
                        let kind = if hw { "a hardware" } else { "Windows' own" };
                        eprintln!(
                            "portal: the screen encodes with {kind} H.264 encoder at {}x{}",
                            size.0, size.1
                        );
                    }
                    return Ok(e);
                }
                Err(e) => {
                    why = format!("the H.264 encoder did not start: {}", e.message());
                    let _ = activate.ShutdownObject();
                }
            }
        }
        Err(why)
    }

    unsafe fn with(
        activate: &IMFActivate,
        (w, h): (u32, u32),
        bitrate: u32,
        hardware: bool,
    ) -> Result<Encoder, Error> {
        let mft: IMFTransform = activate.ActivateObject()?;
        let events = if hardware {
            mft.GetAttributes()?
                .SetUINT32(&MF_TRANSFORM_ASYNC_UNLOCK, 1)?;
            Some(mft.cast::<IMFMediaEventGenerator>()?)
        } else {
            None
        };
        let (mut ins, mut outs) = ([0u32], [0u32]);
        if mft.GetStreamIDs(&mut ins, &mut outs).is_err() {
            (ins, outs) = ([0], [0]);
        }
        let api = mft.cast::<ICodecAPI>().ok();
        if let Some(api) = &api {
            // Each is a wish: an encoder that does not take one still
            // encodes, and the size rule catches what slips through.
            let set = |what, v: VARIANT| {
                let _ = api.SetValue(what, &v);
            };
            set(
                &CODECAPI_AVEncCommonRateControlMode,
                VARIANT::from(eAVEncCommonRateControlMode_CBR.0 as u32),
            );
            set(&CODECAPI_AVEncCommonMeanBitRate, VARIANT::from(bitrate));
            set(&CODECAPI_AVEncCommonBufferSize, VARIANT::from(BUFFER_BITS));
            set(&CODECAPI_AVLowLatencyMode, VARIANT::from(true));
            set(&CODECAPI_AVEncMPVDefaultBPictureCount, VARIANT::from(0u32));
            set(
                &CODECAPI_AVEncMPVGOPSize,
                VARIANT::from(FPS * KEY_EVERY.as_secs() as u32),
            );
        }
        let video = |subtype| -> Result<_, Error> {
            let t = MFCreateMediaType()?;
            t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            t.SetGUID(&MF_MT_SUBTYPE, subtype)?;
            t.SetUINT64(&MF_MT_FRAME_SIZE, pack(w, h))?;
            t.SetUINT64(&MF_MT_FRAME_RATE, pack(FPS, 1))?;
            t.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pack(1, 1))?;
            t.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
            Ok(t)
        };
        let out = video(&MFVideoFormat_H264)?;
        out.SetUINT32(&MF_MT_AVG_BITRATE, bitrate)?;
        // Constrained baseline where it is taken, since every phone
        // decodes it; plain baseline where not.
        out.SetUINT32(
            &MF_MT_MPEG2_PROFILE,
            eAVEncH264VProfile_ConstrainedBase.0 as u32,
        )?;
        if mft.SetOutputType(outs[0], &out, 0).is_err() {
            out.SetUINT32(&MF_MT_MPEG2_PROFILE, eAVEncH264VProfile_Base.0 as u32)?;
            mft.SetOutputType(outs[0], &out, 0)?;
        }
        let input = video(&MFVideoFormat_NV12)?;
        input.SetUINT32(&MF_MT_DEFAULT_STRIDE, w)?;
        mft.SetInputType(ins[0], &input, 0)?;
        let info = mft.GetOutputStreamInfo(outs[0])?;
        let brings =
            (MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0 | MFT_OUTPUT_STREAM_CAN_PROVIDE_SAMPLES.0) as u32;
        let spare = if info.dwFlags & brings == 0 {
            let s = MFCreateSample()?;
            s.AddBuffer(&MFCreateMemoryBuffer(
                info.cbSize.max(w * h * 3 / 2 + 65_536),
            )?)?;
            Some(s)
        } else {
            None
        };
        mft.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)?;
        mft.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0)?;
        Ok(Encoder {
            mft,
            events,
            api,
            ins: ins[0],
            outs: outs[0],
            spare,
            inputs: 0,
            silent: 0,
            hardware,
        })
    }

    /// The bitrate from now on, false when the encoder will not change it
    /// running and must be made anew.
    fn set_bitrate(&self, bitrate: u32) -> bool {
        self.api.as_ref().is_some_and(|api| unsafe {
            api.SetValue(&CODECAPI_AVEncCommonMeanBitRate, &VARIANT::from(bitrate))
                .is_ok()
        })
    }

    /// Encodes one picture taken `ts` microseconds into the stream, and
    /// gives back the access units it made of it, usually one.
    unsafe fn encode(&mut self, nv12: &[u8], ts: u64, key: bool) -> Result<Vec<Vec<u8>>, String> {
        let fail = |what: &str, e: Error| format!("{what}: {}", e.message());
        if key {
            if let Some(api) = &self.api {
                let _ = api.SetValue(&CODECAPI_AVEncVideoForceKeyFrame, &VARIANT::from(1u32));
            }
        }
        let sample = picture(nv12, ts).map_err(|e| fail("cannot hand the encoder a picture", e))?;
        let mut out = Vec::new();
        if self.events.is_some() {
            self.feed_async(&sample, &mut out)
                .map_err(|e| fail("the hardware encoder failed", e))?;
            if out.is_empty() {
                self.silent += 1;
                if self.silent >= 3 {
                    return Err("the hardware encoder gave nothing back".into());
                }
            } else {
                self.silent = 0;
            }
        } else {
            if let Err(e) = self.mft.ProcessInput(self.ins, &sample, 0) {
                if e.code() != MF_E_NOTACCEPTING {
                    return Err(fail("the encoder took no picture", e));
                }
                self.drain(&mut out)
                    .map_err(|e| fail("the encoder failed", e))?;
                self.mft
                    .ProcessInput(self.ins, &sample, 0)
                    .map_err(|e| fail("the encoder took no picture", e))?;
            }
            self.drain(&mut out)
                .map_err(|e| fail("the encoder failed", e))?;
        }
        Ok(out)
    }

    unsafe fn drain(&mut self, out: &mut Vec<Vec<u8>>) -> Result<(), Error> {
        while let Some(au) = self.pull()? {
            if !au.is_empty() {
                out.push(au);
            }
        }
        Ok(())
    }

    /// A hardware encoder's turn: waits for it to want input, gives it
    /// the picture, then waits a little for what it makes of it.
    unsafe fn feed_async(
        &mut self,
        sample: &IMFSample,
        out: &mut Vec<Vec<u8>>,
    ) -> Result<(), Error> {
        let until = Instant::now() + Duration::from_secs(1);
        while self.inputs == 0 {
            self.pump(out)?;
            if self.inputs == 0 {
                if Instant::now() > until {
                    return Err(Error::new(
                        HRESULT(0x80004005u32 as i32),
                        "it asked for no input",
                    ));
                }
                std::thread::sleep(Duration::from_millis(1));
            }
        }
        self.mft.ProcessInput(self.ins, sample, 0)?;
        self.inputs -= 1;
        let until = Instant::now() + Duration::from_millis(500);
        while out.is_empty() && Instant::now() < until {
            self.pump(out)?;
            if out.is_empty() {
                std::thread::sleep(Duration::from_millis(1));
            }
        }
        Ok(())
    }

    unsafe fn pump(&mut self, out: &mut Vec<Vec<u8>>) -> Result<(), Error> {
        let Some(events) = self.events.clone() else {
            return Ok(());
        };
        loop {
            let event = match events.GetEvent(MF_EVENT_FLAG_NO_WAIT) {
                Ok(event) => event,
                Err(e) if e.code() == MF_E_NO_EVENTS_AVAILABLE => return Ok(()),
                Err(e) => return Err(e),
            };
            let kind = event.GetType()? as i32;
            if kind == METransformNeedInput.0 {
                self.inputs += 1;
            } else if kind == METransformHaveOutput.0 {
                if let Some(au) = self.pull()?.filter(|au| !au.is_empty()) {
                    out.push(au);
                }
            }
        }
    }

    /// One output, None when it needs more input first. An empty one is
    /// a format change taken in stride.
    unsafe fn pull(&mut self) -> Result<Option<Vec<u8>>, Error> {
        if let Some(s) = &self.spare {
            s.GetBufferByIndex(0)?.SetCurrentLength(0)?;
        }
        let mut buffers = [MFT_OUTPUT_DATA_BUFFER {
            dwStreamID: self.outs,
            pSample: ManuallyDrop::new(self.spare.clone()),
            dwStatus: 0,
            pEvents: ManuallyDrop::new(None),
        }];
        let mut status = 0;
        let result = self.mft.ProcessOutput(0, &mut buffers, &mut status);
        let sample = ManuallyDrop::take(&mut buffers[0].pSample);
        drop(ManuallyDrop::take(&mut buffers[0].pEvents));
        match result {
            Err(e) if e.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => Ok(None),
            Err(e) if e.code() == MF_E_TRANSFORM_STREAM_CHANGE => {
                let t = self.mft.GetOutputAvailableType(self.outs, 0)?;
                self.mft.SetOutputType(self.outs, &t, 0)?;
                Ok(Some(Vec::new()))
            }
            Err(e) => Err(e),
            Ok(()) => {
                let Some(sample) = sample else {
                    return Ok(Some(Vec::new()));
                };
                let buffer = sample.ConvertToContiguousBuffer()?;
                let (mut p, mut len) = (std::ptr::null_mut(), 0u32);
                buffer.Lock(&mut p, None, Some(&mut len))?;
                let au = std::slice::from_raw_parts(p, len as usize).to_vec();
                buffer.Unlock()?;
                Ok(Some(au))
            }
        }
    }
}

impl Drop for Encoder {
    fn drop(&mut self) {
        unsafe {
            let _ = self.mft.ProcessMessage(MFT_MESSAGE_NOTIFY_END_OF_STREAM, 0);
            // A hardware encoder holds a thread and the GPU until told.
            if let Ok(s) = self.mft.cast::<IMFShutdown>() {
                let _ = s.Shutdown();
            }
        }
    }
}

/// One NV12 picture as a sample, with its time in 100 ns units.
unsafe fn picture(nv12: &[u8], ts: u64) -> Result<IMFSample, Error> {
    let buffer = MFCreateMemoryBuffer(nv12.len() as u32)?;
    let mut p = std::ptr::null_mut();
    buffer.Lock(&mut p, None, None)?;
    std::ptr::copy_nonoverlapping(nv12.as_ptr(), p, nv12.len());
    buffer.Unlock()?;
    buffer.SetCurrentLength(nv12.len() as u32)?;
    let sample = MFCreateSample()?;
    sample.AddBuffer(&buffer)?;
    sample.SetSampleTime((ts * 10) as i64)?;
    sample.SetSampleDuration(10_000_000 / FPS as i64)?;
    Ok(sample)
}

/// Whether this PC can show its screen: the primary monitor duplicates
/// and an H.264 encoder is there. Looked at on a thread, since the GPU
/// can take a moment; false until known, and a no is looked at again
/// after a minute, as when the PC was locked.
pub fn works() -> bool {
    static KNOWN: Mutex<Option<(Instant, bool)>> = Mutex::new(None);
    static LOOKING: AtomicBool = AtomicBool::new(false);
    let known = *lock(&KNOWN);
    match known {
        Some((_, true)) => return true,
        Some((at, false)) if at.elapsed() < Duration::from_secs(60) => return false,
        _ => {}
    }
    if !LOOKING.swap(true, Ordering::SeqCst) {
        let spawned = std::thread::Builder::new()
            .name("portal-screen-probe".into())
            .spawn(|| {
                let ok = unsafe {
                    let com = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
                    let ok =
                        Dup::new().is_ok() && MFStartup(MF_VERSION, MFSTARTUP_LITE).is_ok() && {
                            let any = !encoders(false).is_empty() || !encoders(true).is_empty();
                            let _ = MFShutdown();
                            any
                        };
                    if com {
                        CoUninitialize();
                    }
                    ok
                };
                *lock(&KNOWN) = Some((Instant::now(), ok));
                LOOKING.store(false, Ordering::SeqCst);
            });
        if spawned.is_err() {
            LOOKING.store(false, Ordering::SeqCst);
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Streams this desktop for a few seconds into a list, as a phone
    /// would hear it, with a hardware encoder where there is one and then
    /// with Windows' own. Ignored: it needs a monitor and a GPU, so run it
    /// at the desk with `cargo test -p horadric-ui screencast -- --ignored`.
    /// `HORADRIC_CAST_OUT` names a file to write the H.264 to, for ffprobe.
    #[test]
    #[ignore]
    fn the_desktop_streams_as_h264() {
        streams();
        resizes();
        HARDWARE_FAILED.store(true, Ordering::SeqCst);
        streams();
        resizes();
    }

    /// A new watch at another size, as when the phone turns, is drawn
    /// at once from the last image, still screen or not.
    fn resizes() {
        let list = || -> (Arc<Mutex<Vec<Value>>>, Sink) {
            let heard: Arc<Mutex<Vec<Value>>> = Arc::default();
            let into = heard.clone();
            (
                heard,
                Arc::new(move |msg: &Value, _: Option<&Arc<AtomicUsize>>| {
                    lock(&into).push(msg.clone())
                }),
            )
        };
        let (_, sink) = list();
        let cast = Cast::start((1280, 1280), sink);
        std::thread::sleep(Duration::from_secs(1));
        let (heard, sink) = list();
        cast.watch((640, 640), sink);
        std::thread::sleep(Duration::from_millis(500));
        drop(cast);
        let heard = lock(&heard).clone();
        assert_eq!(heard[0]["state"], "on", "{heard:?}");
        assert_eq!(heard[0]["w"], 640);
        assert_eq!(heard[1]["key"], true);
        assert_eq!(heard[1]["seq"], 0);
        eprintln!("resized: {}", heard[0]);
    }

    fn streams() {
        let heard: Arc<Mutex<Vec<Value>>> = Arc::default();
        let into = heard.clone();
        let sink: Sink = Arc::new(move |msg, _| lock(&into).push(msg.clone()));
        let cast = Cast::start((1280, 1280), sink);
        std::thread::sleep(Duration::from_secs(3));
        cast.key();
        std::thread::sleep(Duration::from_secs(1));
        drop(cast);
        let heard = lock(&heard).clone();
        let first = &heard[0];
        assert_eq!(first["state"], "on", "{first}");
        eprintln!("told: {first}");
        let frames: Vec<&Value> = heard.iter().filter(|m| m["t"] == "display_frame").collect();
        assert!(frames[0]["key"] == true);
        assert!(
            frames.iter().filter(|f| f["key"] == true).count() >= 2,
            "display_key gave no keyframe"
        );
        let mut stream = Vec::new();
        for (n, f) in frames.iter().enumerate() {
            assert_eq!(f["seq"], n as u64);
            let au = horadric_core::portal::unb64url(f["b64"].as_str().unwrap()).unwrap();
            assert!(au.len() <= display::MAX_FRAME);
            if f["key"] == true {
                assert!(display::codec(&au).is_some());
            }
            stream.extend(au);
        }
        let sizes: Vec<usize> = frames
            .iter()
            .map(|f| f["b64"].as_str().unwrap().len() * 3 / 4)
            .collect();
        eprintln!("{} frames, bytes {:?}", frames.len(), sizes);
        if let Some(path) = std::env::var_os("HORADRIC_CAST_OUT") {
            std::fs::write(path, stream).unwrap();
        }
    }
}
