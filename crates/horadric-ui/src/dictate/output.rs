//! What the PC plays while the open microphone listens: where the sound
//! goes, and how loud it is this moment. The thin Win32 side of
//! [`horadric_core::hireling_said`], which judges a sentence by it.
//!
//! Read from Windows' default output device: its form factor says whether
//! the sound stays in a headset or headphones, where the microphone can
//! not hear it, and its peak meter how loud the mix of every program is,
//! the Hireling's own voice with them. The meter needs no stream of ours.
//!
//! Lives on the thread that made it, with COM set up there.

use std::time::{Duration, Instant};

use horadric_core::hireling_said::Sample;
use windows::Win32::Media::Audio::Endpoints::IAudioMeterInformation;
use windows::Win32::Media::Audio::{
    eConsole, eRender, Headphones, Headset, IMMDevice, IMMDeviceEnumerator, MMDeviceEnumerator,
    PKEY_AudioEndpoint_FormFactor,
};
use windows::Win32::System::Com::StructuredStorage::PropVariantToUInt32;
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_ALL, STGM_READ};

/// How often the default output is looked up again, to follow a headset
/// plugged in or a switch in Windows' sound menu. Short, since the answer
/// decides whether the microphone hears the Hireling's own voice.
const RECHECK: Duration = Duration::from_millis(500);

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
}

/// The PC's output, followed as the default device moves.
pub(super) struct Output {
    devices: IMMDeviceEnumerator,
    now: Option<Endpoint>,
    checked: Option<Instant>,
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
        // SAFETY: the meter is a live COM pointer made on this thread.
        match e.meter.as_ref().map(|m| unsafe { m.GetPeakValue() }) {
            Some(Ok(peak)) => Sample::Speakers(peak),
            // Asked again at the next look, should it have gone stale.
            _ => {
                self.checked = None;
                Sample::Unknown
            }
        }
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
        let (kind, meter) = unsafe { (kind(&device), device.Activate(CLSCTX_ALL, None).ok()) };
        self.now = Some(Endpoint { id, kind, meter });
    }
}

/// The form factor Windows knows `device` by. One it does not say is
/// taken for speakers: the microphone stays deaf to the voice there, as
/// it always was.
unsafe fn kind(device: &IMMDevice) -> Kind {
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
