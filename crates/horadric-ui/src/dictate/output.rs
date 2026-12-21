//! What the PC plays while the open microphone listens: where the sound
//! goes, and how loud it is this moment. The thin Win32 side of
//! [`horadric_core::hireling_said`], which judges a sentence by it.
//!
//! Read from Windows' default output device: its form factor says whether
//! the sound stays in a headset or headphones, where the microphone can
//! not hear it, and its peak meter how loud the mix of every program is,
//! the Hireling's own voice with them. The meter needs no stream of ours.
//!
//! While the voice speaks through speakers the open microphone hears
//! through an echo canceller, and what else plays is read off each
//! program's own meter on the device ([`Output::others`]): the Hireling's
//! voice is this process's sound, everything else is another's.
//!
//! Sound on other speakers than the default output reaches the
//! microphone too, and the canceller, which listens to the default output
//! only, can not take it out: that is read off those devices' meters
//! ([`Output::elsewhere`]) and the sentence is marked as heard over it.
//!
//! Lives on the thread that made it, with COM set up there.

use std::time::{Duration, Instant};

use horadric_core::hireling_said::Sample;
use windows::core::Interface;
use windows::Win32::Media::Audio::Endpoints::{IAudioEndpointVolume, IAudioMeterInformation};
use windows::Win32::Media::Audio::{
    eConsole, eRender, AudioSessionStateActive, Headphones, Headset, IAudioSessionControl2,
    IAudioSessionManager2, IMMDevice, IMMDeviceEnumerator, MMDeviceEnumerator,
    PKEY_AudioEndpoint_FormFactor, DEVICE_STATE_ACTIVE,
};
use windows::Win32::System::Com::StructuredStorage::PropVariantToUInt32;
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_ALL, STGM_READ};

/// How often the default output is looked up again, to follow a headset
/// plugged in or a switch in Windows' sound menu. Short, since the answer
/// decides whether the microphone hears the Hireling's own voice.
const RECHECK: Duration = Duration::from_millis(500);

/// How often the other speakers are listed again. Longer: a list of every
/// device costs more than one lookup, and they seldom change.
const RELIST: Duration = Duration::from_secs(2);

/// Where the default output's sound goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    Headphones,
    Headset,
    /// Anything else: speakers, a screen, a line out. The room hears it.
    Speakers,
}

impl Kind {
    /// The word for it in the trace.
    pub(super) fn word(self) -> &'static str {
        match self {
            Kind::Headphones => "headphones",
            Kind::Headset => "headset",
            Kind::Speakers => "speakers",
        }
    }
}

/// The default output as last looked up.
struct Endpoint {
    id: String,
    kind: Kind,
    /// None when Windows would not give its meter.
    meter: Option<IAudioMeterInformation>,
    /// Its volume and mute. None when Windows would not give them.
    volume: Option<IAudioEndpointVolume>,
    /// Its sessions, one per program playing on it. None when Windows
    /// would not give them.
    sessions: Option<IAudioSessionManager2>,
}

impl Endpoint {
    /// Whether it is muted or turned all the way down. The meters read
    /// what the programs play before the device's own volume, so they go
    /// on reading loud while the room hears nothing.
    fn muted(&self) -> bool {
        let Some(v) = &self.volume else { return false };
        // SAFETY: a live COM pointer made on this thread.
        unsafe {
            v.GetMute().is_ok_and(|m| m.as_bool())
                || v.GetMasterVolumeLevelScalar()
                    .is_ok_and(|level| level <= 0.0)
        }
    }
}

/// The PC's output, followed as the default device moves.
pub(super) struct Output {
    devices: IMMDeviceEnumerator,
    now: Option<Endpoint>,
    checked: Option<Instant>,
    /// The meters of the other programs playing, as last listed, and when
    /// that was. None when they could not be listed.
    others: Option<Vec<IAudioMeterInformation>>,
    others_checked: Option<Instant>,
    /// The other speakers than the default output, as last listed, each
    /// with its id.
    away: Vec<(String, IAudioMeterInformation, Option<IAudioEndpointVolume>)>,
    away_checked: Option<Instant>,
}

impl Output {
    /// None when Windows gives no list of sound devices at all.
    pub(super) fn new() -> Option<Self> {
        // SAFETY: COM is set up on this thread by the caller, and the
        // class and interface are Windows' own.
        let devices = unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }.ok()?;
        Some(Output {
            devices,
            now: None,
            checked: None,
            others: None,
            others_checked: None,
            away: Vec::new(),
            away_checked: None,
        })
    }

    /// What the PC plays this moment.
    pub(super) fn sample(&mut self) -> Sample {
        self.follow();
        let Some(e) = &self.now else {
            return Sample::Silent;
        };
        if e.kind != Kind::Speakers {
            return Sample::Private;
        }
        if e.muted() {
            return Sample::Speakers(0.0);
        }
        // SAFETY: the meter is a live COM pointer made on this thread.
        match e.meter.as_ref().map(|m| unsafe { m.GetPeakValue() }) {
            Some(Ok(peak)) => Sample::Speakers(peak),
            // Asked for anew at the next look: a meter gone stale would
            // else be kept for as long as the device is the same.
            _ => {
                self.checked = None;
                if let Some(e) = &mut self.now {
                    e.meter = None;
                }
                Sample::Unknown
            }
        }
    }

    /// The loudest any other program plays on the output this moment, the
    /// Hireling's own voice left out, 0 to 1. None when the programs
    /// could not be told apart.
    pub(super) fn others(&mut self) -> Option<f32> {
        self.follow();
        let due = self.others_checked.is_none_or(|at| at.elapsed() >= RECHECK);
        if due {
            self.others_checked = Some(Instant::now());
            let sessions = self.now.as_ref().and_then(|e| e.sessions.as_ref());
            // SAFETY: a live COM pointer made on this thread.
            self.others = sessions.and_then(|s| unsafe { other_meters(s) });
        }
        if self.now.as_ref().is_some_and(Endpoint::muted) {
            return Some(0.0);
        }
        let meters = self.others.as_ref()?;
        let mut loudest = 0.0f32;
        for m in meters {
            // SAFETY: as above. A session that ended reads as quiet.
            loudest = loudest.max(unsafe { m.GetPeakValue() }.unwrap_or(0.0));
        }
        Some(loudest)
    }

    /// The loudest any speakers other than the default output play this
    /// moment, 0 to 1: a headset as the default and a stream on the
    /// monitor's speakers, say. 0 when there are none or they are muted.
    /// First of those the echo canceller listens to ([`super::echo::referenced`]),
    /// then of the rest, whose sound it can not take out.
    pub(super) fn elsewhere(&mut self) -> (f32, f32) {
        self.follow();
        if self.away_checked.is_none_or(|at| at.elapsed() >= RELIST) {
            self.away_checked = Some(Instant::now());
            let default = self.now.as_ref().map(|e| e.id.clone()).unwrap_or_default();
            // SAFETY: a live COM pointer made on this thread.
            self.away = unsafe { other_speakers(&self.devices, &default) };
        }
        let referenced = super::echo::referenced();
        let (mut covered, mut loudest) = (0.0f32, 0.0f32);
        for (id, meter, volume) in &self.away {
            // SAFETY: as above. Muted or all the way down, the room hears
            // nothing of it whatever the meter reads.
            let heard = unsafe {
                volume.as_ref().is_none_or(|v| {
                    !v.GetMute().is_ok_and(|m| m.as_bool())
                        && v.GetMasterVolumeLevelScalar().is_ok_and(|l| l > 0.0)
                })
            };
            if heard {
                let peak = unsafe { meter.GetPeakValue() }.unwrap_or(0.0);
                match referenced.as_deref() == Some(id.as_str()) {
                    true => covered = covered.max(peak),
                    false => loudest = loudest.max(peak),
                }
            }
        }
        (covered, loudest)
    }

    /// Where the sound goes now, None with no output device.
    pub(super) fn kind(&self) -> Option<Kind> {
        self.now.as_ref().map(|e| e.kind)
    }

    /// Looks the default output up again when that is due, and reads a
    /// new one's kind and meter.
    fn follow(&mut self) {
        if self.checked.is_some_and(|at| at.elapsed() < RECHECK) {
            return;
        }
        self.checked = Some(Instant::now());
        // SAFETY: `devices` is a live COM pointer made on this thread.
        let device = unsafe { self.devices.GetDefaultAudioEndpoint(eRender, eConsole) }.ok();
        let Some(device) = device else {
            self.now = None;
            return;
        };
        // SAFETY: `device` is the live endpoint just handed over.
        let id = unsafe { super::device_id(&device) }.unwrap_or_default();
        let same = (self.now.as_ref()).is_some_and(|e| e.id == id && e.meter.is_some());
        if same {
            return;
        }
        // SAFETY: as above.
        let (kind, meter, volume, sessions) = unsafe {
            (
                kind(&device),
                device.Activate(CLSCTX_ALL, None).ok(),
                device.Activate(CLSCTX_ALL, None).ok(),
                device.Activate(CLSCTX_ALL, None).ok(),
            )
        };
        self.now = Some(Endpoint {
            id,
            kind,
            meter,
            volume,
            sessions,
        });
        // The other programs are listed again on the new device.
        self.others_checked = None;
    }
}

/// The meters of the sessions playing on the device of `sessions` that
/// are not this process's own: the voice plays in this process, a video
/// in a browser's, a call in its program's.
unsafe fn other_meters(sessions: &IAudioSessionManager2) -> Option<Vec<IAudioMeterInformation>> {
    let all = sessions.GetSessionEnumerator().ok()?;
    let me = std::process::id();
    let mut meters = Vec::new();
    for i in 0..all.GetCount().ok()? {
        let Ok(session) = all.GetSession(i) else {
            continue;
        };
        if session.GetState().ok() != Some(AudioSessionStateActive) {
            continue;
        }
        let pid = session
            .cast::<IAudioSessionControl2>()
            .ok()
            .and_then(|s| s.GetProcessId().ok());
        if pid == Some(me) {
            continue;
        }
        // Each session's own meter is had from its control.
        if let Ok(m) = session.cast::<IAudioMeterInformation>() {
            meters.push(m);
        }
    }
    Some(meters)
}

/// The meter and volume of every output device that is speakers, not
/// `default`: a headset or headphones elsewhere keep their sound from the
/// microphone too.
unsafe fn other_speakers(
    devices: &IMMDeviceEnumerator,
    default: &str,
) -> Vec<(String, IAudioMeterInformation, Option<IAudioEndpointVolume>)> {
    let Ok(all) = devices.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for i in 0..all.GetCount().unwrap_or(0) {
        let Ok(device) = all.Item(i) else { continue };
        let Some(id) = super::device_id(&device).filter(|id| id != default) else {
            continue;
        };
        if kind(&device) != Kind::Speakers {
            continue;
        }
        if let Ok(meter) = device.Activate(CLSCTX_ALL, None) {
            out.push((id, meter, device.Activate(CLSCTX_ALL, None).ok()));
        }
    }
    out
}

/// The form factor Windows knows `device` by. One it does not say is
/// taken for speakers: the microphone stays deaf to the voice there, as
/// it always was.
pub(super) unsafe fn kind(device: &IMMDevice) -> Kind {
    let form = device
        .OpenPropertyStore(STGM_READ)
        .and_then(|store| store.GetValue(&PKEY_AudioEndpoint_FormFactor))
        .and_then(|value| PropVariantToUInt32(&value));
    match form {
        Ok(f) if f == Headphones.0 as u32 => Kind::Headphones,
        Ok(f) if f == Headset.0 as u32 => Kind::Headset,
        _ => Kind::Speakers,
    }
}
