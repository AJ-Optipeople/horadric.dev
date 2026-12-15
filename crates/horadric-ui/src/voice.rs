//! The Hireling's voice (docs/plan/skydive.md step 9): Windows' own
//! speech synthesis, the OneCore voices, through
//! `Windows.Media.SpeechSynthesis`. Each sentence is made into a WAV on
//! one thread and played on another, so the next is made while this one
//! is heard. What is said and how it is cut into sentences is the pure
//! `horadric_core::speak_split`.
//!
//! Played through WASAPI, not `PlaySound` as the loot sounds and the
//! microphone's ticks are. `PlaySound` has one sound per process, so a
//! tick would cut a sentence off; it cannot say when its first sample
//! went out (the latency the plan measures) or when the last was heard
//! (the microphone must not take the voice for a command); and it cannot
//! be cut mid sentence from another thread. The microphone already reads
//! through the same `IAudioClient`.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{LazyLock, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use horadric_core::hireling_trace::mark_here;
use horadric_core::speak_split::{self, Feed, Pcm, VoiceInfo, VoiceSetting};
use windows::core::HSTRING;
use windows::Media::SpeechSynthesis::{
    SpeechAppendedSilence, SpeechPunctuationSilence, SpeechSynthesizer, VoiceInformation,
};
use windows::Storage::Streams::{Buffer, DataReader, InputStreamOptions};
use windows::Win32::Media::Audio::{
    eConsole, eRender, IAudioClient, IAudioRenderClient, IMMDeviceEnumerator, MMDeviceEnumerator,
    AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM,
    AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY, WAVEFORMATEX,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CLSCTX_ALL, COINIT_MULTITHREADED,
};

/// How long after the last sample the voice still counts as speaking:
/// the room's echo and the microphone's own buffering.
const ECHO: Duration = Duration::from_millis(250);

/// A stream paused this long after a full stop has likely ended its reply,
/// so the last sentence is spoken without waiting for more.
const PAUSE: Duration = Duration::from_millis(300);

/// A stream silent this long is over: the next text begins a new reply,
/// with its own count of sentences, and a hush from [`stop`] is lifted.
const IDLE: Duration = Duration::from_millis(1500);

/// The device's buffer, in 100 ns units. Short so a stop is heard at once.
const BUFFER: i64 = 1_500_000;

static ON: AtomicBool = AtomicBool::new(true);

/// Moved on by [`stop`]: what was queued or made before it is dropped.
static ROUND: AtomicU64 = AtomicU64::new(0);

/// Sentences queued, being made or being heard.
static PENDING: AtomicUsize = AtomicUsize::new(0);

/// Of [`PENDING`], the warm ups, which make no sound: the microphone must
/// not go deaf while the voice loads at the orb's summons, which is when
/// the human starts to speak.
static WARMING: AtomicUsize = AtomicUsize::new(0);

/// How loud what is heard now is, 0 to 1, as `f32` bits: the orb's cube
/// moves with the voice.
static LEVEL: AtomicU32 = AtomicU32::new(0);

/// When the last sentence stopped sounding.
static QUIET_SINCE: Mutex<Option<Instant>> = Mutex::new(None);

static SETTING: LazyLock<Mutex<VoiceSetting>> = LazyLock::new(Default::default);

/// The reply being streamed in, and when its last text came.
static FEED: LazyLock<Mutex<(Feed, Option<Instant>)>> = LazyLock::new(Default::default);

/// The first sentence's timing since [`measure`] last cleared it.
static HEARD: Mutex<Option<Timing>> = Mutex::new(None);

/// Why the voice could not speak, the last time it could not.
static FAULT: Mutex<Option<String>> = Mutex::new(None);

static WORK: OnceLock<Sender<Job>> = OnceLock::new();

/// How long a sentence took, from the call that asked for it.
#[derive(Debug, Clone, Copy)]
pub struct Timing {
    /// Until its WAV was made.
    pub made: Duration,
    /// Until its first sample was handed to the sound device.
    pub heard: Duration,
}

enum Job {
    Say {
        text: String,
        round: u64,
        asked: Instant,
    },
    /// Loads the synthesizer's voice and opens the device, unheard, so
    /// the first real sentence does not pay for either.
    Warm,
}

struct Clip {
    pcm: Pcm,
    data: Vec<u8>,
    round: u64,
    asked: Instant,
    made: Duration,
    warm: bool,
}

/// Speaks `text` as one sentence, after any queued before it.
pub fn speak(text: &str) {
    if !ON.load(Ordering::Relaxed) {
        return;
    }
    if let Some(s) = speak_split::clean(text) {
        queue(s);
    }
}

/// Takes the next piece of a streamed reply, and speaks each sentence the
/// moment it is complete. Only the first [`speak_split::MOST`] of a reply
/// are spoken. A pause in the stream ends the reply on its own; call
/// [`feed_end`] when the caller knows sooner.
pub fn feed(chunk: &str) {
    if !ON.load(Ordering::Relaxed) {
        return;
    }
    let sentences = {
        let Ok(mut f) = FEED.lock() else { return };
        f.1 = Some(Instant::now());
        f.0.push(chunk)
    };
    for s in sentences {
        queue(s);
    }
}

/// The streamed reply is over: its last sentence is spoken even without
/// a full stop, and the next [`feed`] begins a new reply.
pub fn feed_end() {
    let sentences = match FEED.lock() {
        Ok(mut f) => {
            f.1 = None;
            f.0.finish()
        }
        Err(_) => return,
    };
    if ON.load(Ordering::Relaxed) {
        for s in sentences {
            queue(s);
        }
    }
}

/// Cuts speech off at once, and the rest of the reply being streamed. A
/// [`speak`] after it is heard: "On it" after the talk key.
pub fn stop() {
    ROUND.fetch_add(1, Ordering::AcqRel);
    if let Ok(mut f) = FEED.lock() {
        // Only a reply being streamed is hushed: a hush with none would
        // last into the next reply, whose end is what lifts it.
        if f.1.is_some() {
            f.0.hush();
        }
    }
}

/// The switch on the orb. Off stops what is being said.
pub fn set_on(on: bool) {
    ON.store(on, Ordering::Relaxed);
    if !on {
        stop();
    }
}

pub fn is_on() -> bool {
    ON.load(Ordering::Relaxed)
}

/// Whether the voice is speaking or about to, or was a moment ago: the
/// microphone takes nothing it hears then as a command.
pub fn speaking() -> bool {
    PENDING.load(Ordering::Acquire) > WARMING.load(Ordering::Acquire)
        || QUIET_SINCE
            .lock()
            .ok()
            .and_then(|q| *q)
            .is_some_and(|t| t.elapsed() < ECHO)
}

/// How loud the voice is this moment, 0 to 1: silent when it says
/// nothing.
pub fn level() -> f32 {
    f32::from_bits(LEVEL.load(Ordering::Relaxed))
}

/// The loudness of 20 ms of `clip` from frame `from`, 0 to 1. Only 16 bit
/// samples, the synthesizer's; its first channel is enough.
fn loudness(clip: &Clip, from: usize) -> f32 {
    let pcm = clip.pcm;
    if pcm.bits != 16 {
        return 0.0;
    }
    let frame = pcm.frame();
    let n = (pcm.rate as usize / 50).max(1);
    let (mut sum, mut count) = (0.0f32, 0usize);
    for i in from..from + n {
        let Some(b) = clip.data.get(i * frame..i * frame + 2) else {
            break;
        };
        let x = i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.0;
        sum += x * x;
        count += 1;
    }
    if count == 0 {
        return 0.0;
    }
    // Speech sits near a tenth of full scale: lifted so a voice moves the
    // cube well and a shout does not leave the scale.
    ((sum / count as f32).sqrt() * 5.0).sqrt().min(1.0)
}

/// The settings as saved, read at start.
pub fn use_setting(setting: VoiceSetting) {
    ON.store(setting.on, Ordering::Relaxed);
    if let Ok(mut s) = SETTING.lock() {
        *s = setting;
    }
}

/// The settings to save.
pub fn setting() -> VoiceSetting {
    let mut s = SETTING.lock().map(|s| s.clone()).unwrap_or_default();
    s.on = ON.load(Ordering::Relaxed);
    s
}

/// Speaks with voice `id` from the next sentence on, None for Windows'
/// default. Either way a sentence in another language gets a voice for it.
pub fn set_voice(id: Option<String>) {
    if let Ok(mut s) = SETTING.lock() {
        s.voice = id;
    }
}

/// The speaking rate, 1 for normal, from the next sentence on.
pub fn set_rate(rate: f64) {
    if let Ok(mut s) = SETTING.lock() {
        s.rate = rate;
    }
}

/// An installed voice, for the Settings row.
#[derive(Debug, Clone)]
pub struct Voice {
    pub id: String,
    pub name: String,
    pub language: String,
}

/// The speeds the Settings window offers, by name.
pub const SPEEDS: [(&str, f64); 5] = [
    ("Slow", 0.8),
    ("Normal", 1.0),
    ("Quick", 1.25),
    ("Quicker", 1.5),
    ("Fast", 2.0),
];

/// The place in [`SPEEDS`] nearest `rate`.
pub fn speed_at(rate: f64) -> usize {
    let off = |i: usize| (SPEEDS[i].1 - rate).abs();
    (0..SPEEDS.len())
        .min_by(|a, b| off(*a).total_cmp(&off(*b)))
        .unwrap_or(1)
}

/// The voices last listed, for the Settings row's name without asking
/// Windows at every redraw.
static KNOWN: Mutex<Option<Vec<Voice>>> = Mutex::new(None);

/// The name of the voice it speaks with, as the Settings row shows it.
pub fn voice_label() -> String {
    let Some(id) = setting().voice else {
        return "Windows default".into();
    };
    let known = KNOWN.lock().ok().and_then(|k| k.clone());
    let known = known.unwrap_or_else(|| voices().0);
    (known.iter())
        .find(|v| v.id == id)
        .map_or("A voice no longer installed".into(), |v| v.name.clone())
}

/// The voices installed, and Windows' default by its id. On a thread of
/// its own, since COM there is ours to set up whatever the caller's
/// thread has done with it.
pub fn voices() -> (Vec<Voice>, Option<String>) {
    thread::spawn(|| unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let mut out = Vec::new();
        if let Ok(all) = SpeechSynthesizer::AllVoices() {
            for v in &all {
                out.push(Voice {
                    id: v.Id().map(|h| h.to_string()).unwrap_or_default(),
                    name: v.DisplayName().map(|h| h.to_string()).unwrap_or_default(),
                    language: v.Language().map(|h| h.to_string()).unwrap_or_default(),
                });
            }
        }
        let default = SpeechSynthesizer::DefaultVoice()
            .and_then(|v| v.Id())
            .ok()
            .map(|h| h.to_string());
        (out, default)
    })
    .join()
    .map(|(out, default)| {
        if let Ok(mut k) = KNOWN.lock() {
            *k = Some(out.clone());
        }
        (out, default)
    })
    .unwrap_or_default()
}

/// Starts the voice's threads and loads what the first sentence needs,
/// so it is heard as soon as it can be. Worth calling when the orb shows.
pub fn warm() {
    WARMING.fetch_add(1, Ordering::AcqRel);
    PENDING.fetch_add(1, Ordering::AcqRel);
    if work().send(Job::Warm).is_err() {
        done(true);
    }
}

/// A job is over, made or dropped: heard, or a warm up.
fn done(warm: bool) {
    // PENDING first: between the two, more warming than pending reads as
    // quiet, which it is, where the other order would read as speaking.
    PENDING.fetch_sub(1, Ordering::AcqRel);
    if warm {
        WARMING.fetch_sub(1, Ordering::AcqRel);
    }
}

/// Speaks `text` after warming up and waits for it to end: how long it
/// took to be made and to be heard. For `horadric hireling say`.
pub fn measure(text: &str) -> Result<Timing, String> {
    warm();
    settle(Duration::from_secs(20))?;
    if let Ok(mut h) = HEARD.lock() {
        *h = None;
    }
    speak(text);
    settle(Duration::from_secs(60))?;
    HEARD.lock().ok().and_then(|h| *h).ok_or_else(|| {
        FAULT
            .lock()
            .ok()
            .and_then(|f| f.clone())
            .unwrap_or_else(|| "nothing was heard".into())
    })
}

/// Waits until nothing is queued or sounding.
fn settle(longest: Duration) -> Result<(), String> {
    let began = Instant::now();
    while PENDING.load(Ordering::Acquire) > 0 {
        if began.elapsed() > longest {
            return Err("the voice did not finish".into());
        }
        thread::sleep(Duration::from_millis(5));
    }
    Ok(())
}

fn queue(text: String) {
    mark_here("voice.text", Some(text.len() as u64), "");
    PENDING.fetch_add(1, Ordering::AcqRel);
    let job = Job::Say {
        text,
        round: ROUND.load(Ordering::Acquire),
        asked: Instant::now(),
    };
    if work().send(job).is_err() {
        PENDING.fetch_sub(1, Ordering::AcqRel);
    }
}

fn work() -> &'static Sender<Job> {
    WORK.get_or_init(|| {
        let (jobs, job_rx) = mpsc::channel();
        let (clips, clip_rx) = mpsc::channel();
        let _ = thread::Builder::new()
            .name("voice-make".into())
            .spawn(move || make_loop(job_rx, clips));
        let _ = thread::Builder::new()
            .name("voice-play".into())
            .spawn(move || play_loop(clip_rx));
        jobs
    })
}

fn fault(what: String) {
    if std::env::var_os("HORADRIC_DEBUG").is_some() {
        eprintln!("horadric: voice: {what}");
    }
    if let Ok(mut f) = FAULT.lock() {
        *f = Some(what);
    }
}

/// Ends a streamed reply that has gone quiet: see [`PAUSE`] and [`IDLE`].
fn tend_feed() {
    let sentences = {
        let Ok(mut f) = FEED.lock() else { return };
        let Some(at) = f.1 else { return };
        let quiet = at.elapsed();
        if quiet >= IDLE {
            f.1 = None;
            f.0.finish()
        } else if quiet >= PAUSE && f.0.ends_sentence() {
            f.0.flush()
        } else {
            Vec::new()
        }
    };
    if ON.load(Ordering::Relaxed) {
        for s in sentences {
            queue(s);
        }
    }
}

fn make_loop(jobs: Receiver<Job>, clips: Sender<Clip>) {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
    let mut maker = None;
    loop {
        let job = match jobs.recv_timeout(Duration::from_millis(50)) {
            Ok(job) => job,
            Err(RecvTimeoutError::Timeout) => {
                tend_feed();
                continue;
            }
            Err(RecvTimeoutError::Disconnected) => return,
        };
        if maker.is_none() {
            maker = Maker::new()
                .map_err(|e| fault(format!("no speech synthesis: {e}")))
                .ok();
        }
        let (text, round, asked, warm) = match job {
            Job::Say {
                text,
                round,
                asked,
            } => (text, round, asked, false),
            // A word is made so the voice's data is loaded, never played.
            Job::Warm => (
                "Ready.".to_string(),
                ROUND.load(Ordering::Acquire),
                Instant::now(),
                true,
            ),
        };
        let stale = round != ROUND.load(Ordering::Acquire);
        let made = match maker.as_mut() {
            Some(m) if !stale => m
                .make(&text)
                .map_err(|e| fault(format!("could not speak: {e}")))
                .ok(),
            _ => None,
        };
        let Some((pcm, mut data)) = made else {
            done(warm);
            continue;
        };
        if warm {
            data.clear();
        }
        let clip = Clip {
            pcm,
            data,
            round,
            asked,
            made: asked.elapsed(),
            warm,
        };
        if clips.send(clip).is_err() {
            done(warm);
        }
    }
}

/// Makes WAVs of sentences, in a voice for each one's language.
struct Maker {
    synth: SpeechSynthesizer,
    infos: Vec<VoiceInfo>,
    voices: Vec<VoiceInformation>,
    default: Option<String>,
    current: Option<String>,
}

impl Maker {
    fn new() -> windows::core::Result<Self> {
        let synth = SpeechSynthesizer::new()?;
        if let Ok(o) = synth.Options() {
            // The voice's own pauses between sentences, which are already
            // apart, and after commas, which a spoken reply has few of.
            let _ = o.SetAppendedSilence(SpeechAppendedSilence::Min);
            let _ = o.SetPunctuationSilence(SpeechPunctuationSilence::Min);
        }
        let mut infos = Vec::new();
        let mut voices = Vec::new();
        for v in &SpeechSynthesizer::AllVoices()? {
            infos.push(VoiceInfo {
                id: v.Id()?.to_string(),
                language: v.Language()?.to_string(),
            });
            voices.push(v);
        }
        let id = |v: windows::core::Result<VoiceInformation>| {
            v.and_then(|v| v.Id()).ok().map(|h| h.to_string())
        };
        Ok(Self {
            default: id(SpeechSynthesizer::DefaultVoice()),
            current: id(synth.Voice()),
            synth,
            infos,
            voices,
        })
    }

    /// `text` as PCM, its leading silence cut.
    fn make(&mut self, text: &str) -> windows::core::Result<(Pcm, Vec<u8>)> {
        let setting = SETTING.lock().map(|s| s.clone()).unwrap_or_default();
        let lang = speak_split::language(text);
        let chosen = speak_split::choose(
            &self.infos,
            self.default.as_deref(),
            setting.voice.as_deref(),
            lang,
        )
        .and_then(|v| self.infos.iter().position(|i| i.id == v.id));
        if let Some(i) = chosen {
            if self.current.as_deref() != Some(self.infos[i].id.as_str()) {
                self.synth.SetVoice(&self.voices[i])?;
                self.current = Some(self.infos[i].id.clone());
            }
        }
        self.synth.Options()?.SetSpeakingRate(setting.rate())?;
        let stream = self
            .synth
            .SynthesizeTextToStreamAsync(&HSTRING::from(text))?
            .join()?;
        let size = stream.Size()? as u32;
        let buffer = Buffer::Create(size)?;
        let read = stream
            .ReadAsync(&buffer, size, InputStreamOptions::None)?
            .join()?;
        let reader = DataReader::FromBuffer(&read)?;
        let mut bytes = vec![0u8; reader.UnconsumedBufferLength()? as usize];
        reader.ReadBytes(&mut bytes)?;
        let bad = || windows::core::Error::new(windows::core::HRESULT(-1), "not a PCM WAV");
        let (pcm, data) = speak_split::wav(&bytes).ok_or_else(bad)?;
        let skip = if pcm.bits == 16 {
            let samples: Vec<i16> = data
                .chunks_exact(2)
                .map(|b| i16::from_le_bytes([b[0], b[1]]))
                .collect();
            speak_split::onset(&samples, pcm.channels as usize, pcm.rate) * pcm.frame()
        } else {
            0
        };
        Ok((pcm, data[skip.min(data.len())..].to_vec()))
    }
}

/// The sound device open for one format.
struct Out {
    device: String,
    pcm: Pcm,
    client: IAudioClient,
    render: IAudioRenderClient,
    /// The buffer's size in frames.
    size: u32,
}

fn play_loop(clips: Receiver<Clip>) {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
    let devices: Option<IMMDeviceEnumerator> =
        unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }.ok();
    let mut out: Option<Out> = None;
    for clip in clips {
        if clip.round == ROUND.load(Ordering::Acquire) {
            if let Some(devices) = &devices {
                // Once more on a fresh device when it fails: one unplugged
                // or switched since the last sentence.
                let played = unsafe { play(devices, &mut out, &clip) }.or_else(|_| {
                    out = None;
                    unsafe { play(devices, &mut out, &clip) }
                });
                if let Err(e) = played {
                    out = None;
                    fault(format!("could not play: {e}"));
                }
            } else {
                fault("no sound devices".into());
            }
            if !clip.data.is_empty() {
                if let Ok(mut q) = QUIET_SINCE.lock() {
                    *q = Some(Instant::now());
                }
            }
        }
        done(clip.warm);
    }
}

/// Plays `clip` on the default speakers, opening them for its format
/// when `out` is not already. An empty clip only opens them.
unsafe fn play(
    devices: &IMMDeviceEnumerator,
    out: &mut Option<Out>,
    clip: &Clip,
) -> windows::core::Result<()> {
    let device = devices.GetDefaultAudioEndpoint(eRender, eConsole)?;
    let raw = device.GetId()?;
    let id = raw.to_string().unwrap_or_default();
    CoTaskMemFree(Some(raw.0 as *const _));
    let fits = out
        .as_ref()
        .is_some_and(|o| o.device == id && o.pcm == clip.pcm);
    if !fits {
        *out = None;
        let client: IAudioClient = device.Activate(CLSCTX_ALL, None)?;
        let frame = clip.pcm.frame() as u16;
        let format = WAVEFORMATEX {
            // WAVE_FORMAT_PCM.
            wFormatTag: 1,
            nChannels: clip.pcm.channels,
            nSamplesPerSec: clip.pcm.rate,
            nAvgBytesPerSec: clip.pcm.rate * frame as u32,
            nBlockAlign: frame,
            wBitsPerSample: clip.pcm.bits,
            cbSize: 0,
        };
        // Windows converts the voice's rate to the device's in shared mode.
        client.Initialize(
            AUDCLNT_SHAREMODE_SHARED,
            AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY,
            BUFFER,
            0,
            &format,
            None,
        )?;
        *out = Some(Out {
            device: id,
            pcm: clip.pcm,
            size: client.GetBufferSize()?,
            render: client.GetService()?,
            client,
        });
    }
    let Some(o) = out.as_ref() else {
        return Ok(());
    };
    let frame = clip.pcm.frame();
    let frames = clip.data.len() / frame;
    let mut at = 0;
    let mut started = false;
    let mut last_write = Instant::now();
    let budget = Duration::from_micros(BUFFER as u64 / 10) + Duration::from_millis(200);
    let played = loop {
        if ROUND.load(Ordering::Acquire) != clip.round {
            break Ok(());
        }
        let padding = match o.client.GetCurrentPadding() {
            Ok(p) => p,
            Err(e) => break Err(e),
        };
        if at == frames {
            if padding == 0 || last_write.elapsed() > budget {
                break Ok(());
            }
        } else {
            let n = (o.size - padding).min((frames - at) as u32);
            if n > 0 {
                let buf = match o.render.GetBuffer(n) {
                    Ok(b) => b,
                    Err(e) => break Err(e),
                };
                std::ptr::copy_nonoverlapping(
                    clip.data.as_ptr().add(at * frame),
                    buf,
                    n as usize * frame,
                );
                if let Err(e) = o.render.ReleaseBuffer(n, 0) {
                    break Err(e);
                }
                at += n as usize;
                last_write = Instant::now();
                if !started {
                    if let Err(e) = o.client.Start() {
                        break Err(e);
                    }
                    started = true;
                    heard(clip);
                }
            }
        }
        let playing = at.saturating_sub(padding as usize);
        LEVEL.store(loudness(clip, playing).to_bits(), Ordering::Relaxed);
        thread::sleep(Duration::from_millis(5));
    };
    LEVEL.store(0, Ordering::Relaxed);
    let _ = o.client.Stop();
    let _ = o.client.Reset();
    played
}

/// The first sample of `clip` went out.
fn heard(clip: &Clip) {
    let heard = clip.asked.elapsed();
    mark_here(
        "voice.first_audio",
        Some(heard.as_millis() as u64),
        "ms after its text",
    );
    if let Ok(mut h) = HEARD.lock() {
        if h.is_none() {
            *h = Some(Timing {
                made: clip.made,
                heard,
            });
        }
    }
}
