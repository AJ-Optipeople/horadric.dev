//! Where a sentence the Hireling heard came from: the human, or maybe the
//! PC itself.
//!
//! The open microphone hears the room, and the room holds the PC's own
//! speakers: a video, a call or a web page that says "send it" would be a
//! command. So while a phrase is heard, the sound the PC plays is measured
//! beside it ([`Sample`], from the default output's peak meter), and the
//! phrase is judged when it ends ([`Over::said`]): spoken while the PC was
//! quiet, or spoken over its output. Output that goes to a headset or to
//! headphones never reaches the microphone and counts as quiet.
//!
//! A sentence over output still runs, since the human may well talk over
//! music. Where it came from is kept for the trace.
//!
//! A sentence heard through the echo canceller is not over output
//! ([`heard`], decided 2026-12-21: the human's voice must be heard and
//! acted on while a stream plays on the side). The canceller takes the PC's sound out before anything
//! is written down, and the open ear takes speech through it only where
//! it stands clear of what the canceller leaves, so what is left is the
//! room, which is the human. Over output is then kept for a microphone
//! that heard the speakers as they are: no canceller, or one that stalled.
//!
//! The Hireling's own voice is output like any other: it goes through the
//! same device, so the same meter sees it. Through speakers the
//! microphone hears it only through an echo canceller, and a sentence
//! heard over it is then judged on what the PC plays besides the voice
//! ([`apart`]): the human talking over the Hireling is still the human, a
//! video talking over it is still the video.

/// Where the human's sentence came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Said {
    Typed,
    SpokenQuiet,
    /// Said with the talk key held while the speakers played and nothing
    /// took their sound out: the human's, since a video can not hold the
    /// key, but a word of the video may be in it.
    KeyedOverOutput,
    /// Heard while the machine itself was sounding: it may be a video's
    /// or a call's and not the human's.
    SpokenOverOutput,
}

/// A peak at or above this, of full scale, is sound a microphone can
/// hear. Minus 40 dB: under it are a silent stream's dither and the
/// quietest passages, which no ear writes down as words.
pub const LOUD: f32 = 0.01;

/// Of a phrase's speech, the share that must have sounded for it to count
/// as over output, as one in this many. A notification's ding under a
/// sentence is less; a video's voice sounds for all of its own words.
pub const SHARE: u64 = 4;

/// And at least this much of it, in ms, so two loud chunks under a one
/// word command do not decide it.
pub const LEAST_MS: u64 = 200;

/// What the PC played at one moment of a phrase.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Sample {
    /// Nothing can sound: there is no output device.
    Silent,
    /// The output goes to a headset or headphones, where the microphone
    /// does not hear it, however loud.
    Private,
    /// The output's peak through speakers, 0 to 1.
    Speakers(f32),
    /// Speakers whose loudness could not be read: nothing vouches for the
    /// quiet, so it counts as sounding.
    Unknown,
}

impl Sample {
    /// Whether the microphone may have heard the PC at this moment.
    pub fn sounds(self) -> bool {
        match self {
            Sample::Silent | Sample::Private => false,
            Sample::Speakers(peak) => peak >= LOUD,
            Sample::Unknown => true,
        }
    }

    /// Whether the PC's sound can not reach the microphone at all, so the
    /// Hireling's own voice is no echo and the microphone may stay open
    /// while it speaks.
    pub fn echo_free(self) -> bool {
        matches!(self, Sample::Silent | Sample::Private)
    }
}

/// What the PC plays besides the Hireling's own voice, from `mix`, the
/// whole of the output, and `others`, the loudest of every other program's
/// sound on it. None when the programs could not be told apart: then
/// nothing vouches that only the voice plays, and it counts as sounding.
pub fn apart(mix: Sample, others: Option<f32>) -> Sample {
    match (mix, others) {
        (Sample::Silent | Sample::Private, _) => mix,
        (_, Some(peak)) => Sample::Speakers(peak),
        (_, None) => Sample::Unknown,
    }
}

/// What the PC played at one moment of a phrase, as the microphone heard
/// it: `through` the echo canceller its sound was taken out, and it
/// counts as quiet. Refusing every command while anything plays left the
/// human unheard under a stream on the side; a video's words that slip
/// past the canceller would have to stand clear of its leftover too.
pub fn heard(sample: Sample, through: bool) -> Sample {
    match through {
        true => Sample::Silent,
        false => sample,
    }
}

/// What the PC plays through speakers, `mix` the default output and
/// `covered` the loudest of the other speakers the echo canceller listens
/// to: with a headset as the default and a stream on the monitor's
/// speakers, the canceller is pointed at those, and they are what the
/// microphone hears.
pub fn with_covered(mix: Sample, covered: f32) -> Sample {
    if covered < LOUD {
        return mix;
    }
    match mix {
        Sample::Speakers(peak) => Sample::Speakers(peak.max(covered)),
        Sample::Unknown => Sample::Unknown,
        Sample::Silent | Sample::Private => Sample::Speakers(covered),
    }
}

/// What the PC plays as the microphone heard it, `away` the loudest any
/// speakers other than the default output play: the canceller listens to
/// the default output only, so sound elsewhere reaches the microphone
/// whole, through the canceller or not, and is said so.
pub fn heard_with(sample: Sample, through: bool, away: f32) -> Sample {
    if away < LOUD {
        return heard(sample, through);
    }
    match sample {
        Sample::Speakers(peak) => Sample::Speakers(peak.max(away)),
        _ => Sample::Speakers(away),
    }
}

/// The speech of one phrase, set against what the PC played meanwhile.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Over {
    /// Speech heard, in ms.
    speech: u64,
    /// Of it, the part the PC sounded under.
    over: u64,
    /// Of it, the part heard through the echo canceller, for the trace.
    through: u64,
    /// The loudest the output played under it, in thousandths, and the
    /// loudest sound on other speakers, for the trace.
    loudest: u16,
    away: u16,
    /// The highest the open ear's bar over the canceller's leftover stood
    /// under it, in millionths of full scale, for the trace.
    bar: u32,
}

/// `x` of full scale in `per` parts, for the trace.
fn parts(x: f32, per: f32) -> u32 {
    (x.clamp(0.0, 1.0) * per) as u32
}

impl Over {
    /// `ms` of speech were heard while the PC played `sample`.
    pub fn add(&mut self, sample: Sample, ms: u64) {
        self.speech += ms;
        if sample.sounds() {
            self.over += ms;
        }
    }

    /// `ms` of speech were heard while the default output played
    /// `sample` and other speakers `away`, `through` the canceller or not
    /// ([`heard_with`]).
    pub fn add_heard(&mut self, sample: Sample, through: bool, away: f32, ms: u64) {
        if through {
            self.through += ms;
        }
        if let Sample::Speakers(peak) = sample {
            self.loudest = self.loudest.max(parts(peak, 1000.0) as u16);
        }
        self.away = self.away.max(parts(away, 1000.0) as u16);
        self.add(heard_with(sample, through, away), ms);
    }

    /// The open ear's bar over the leftover stood at `least` meanwhile.
    pub fn bar(&mut self, least: f32) {
        if least.is_finite() {
            self.bar = self.bar.max(parts(least, 1_000_000.0));
        }
    }

    /// How the phrase was heard, for the trace: which stream, how loud the
    /// speakers played, and the bar over the leftover.
    pub fn path(&self) -> String {
        let share = |part: u64| match self.speech {
            0 => 0,
            all => part * 100 / all,
        };
        let mut note = format!(
            "canceller {}% of speech, speakers up to {:.3}",
            share(self.through),
            f32::from(self.loudest) / 1000.0
        );
        if self.away > 0 {
            note += &format!(
                ", other speakers up to {:.3}",
                f32::from(self.away) / 1000.0
            );
        }
        if self.bar > 0 {
            note += &format!(", leftover bar {:.4}", self.bar as f32 / 1_000_000.0);
        }
        note
    }

    /// The share of the speech the PC sounded under, in percent, for the
    /// trace.
    pub fn percent(&self) -> u64 {
        match self.speech {
            0 => 0,
            speech => self.over * 100 / speech,
        }
    }

    /// Where the phrase came from.
    pub fn said(&self) -> Said {
        match self.over >= LEAST_MS && self.over * SHARE >= self.speech {
            true => Said::SpokenOverOutput,
            false => Said::SpokenQuiet,
        }
    }
}

/// The verdict of a phrase whose speech came in pieces of `ms` each, one
/// sample a piece.
pub fn said(samples: &[Sample], ms: u64) -> Said {
    let mut over = Over::default();
    for s in samples {
        over.add(*s, ms);
    }
    over.said()
}

/// Two sentences became one command: it is vouched for only as far as the
/// less sure of them. Typed is surest, spoken over output least.
pub fn joined(a: Said, b: Said) -> Said {
    let rank = |s: Said| match s {
        Said::Typed => 0,
        Said::SpokenQuiet => 1,
        Said::KeyedOverOutput => 2,
        Said::SpokenOverOutput => 3,
    };
    match rank(a) >= rank(b) {
        true => a,
        false => b,
    }
}

/// Where a sentence said with the talk key held came from, `over` what
/// the PC played under its speech as the microphone heard it ([`heard`]).
/// The key proves the human meant to speak to the Hireling, so in a quiet
/// room, or through the echo canceller, it is as sure as typing. Over
/// speakers nothing took out it is still the human's, since a video can
/// not hold the key, and is not refused (decided 2026-12-21). But a word
/// of the video may be in it, so it waives nothing on its own words: what
/// it asks for is put back to the human first, and their yes goes.
pub fn keyed(over: &Over) -> Said {
    match over.said() {
        Said::SpokenOverOutput => Said::KeyedOverOutput,
        _ => Said::Typed,
    }
}

/// The word for `said` in the trace.
pub fn word(said: Said) -> &'static str {
    match said {
        Said::Typed => "typed",
        Said::SpokenQuiet => "spoken quiet",
        Said::KeyedOverOutput => "keyed over output",
        Said::SpokenOverOutput => "spoken over output",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A phrase of `quiet` then `loud` chunks of 20 ms.
    fn phrase(quiet: usize, loud: usize, peak: f32) -> Vec<Sample> {
        let mut all = vec![Sample::Speakers(0.0); quiet];
        all.extend(vec![Sample::Speakers(peak); loud]);
        all
    }

    #[test]
    fn said_a_sentence_in_a_quiet_room_is_spoken_quiet() {
        assert_eq!(said(&phrase(100, 0, 0.0), 20), Said::SpokenQuiet);
        // A stream open and silent dithers far under what can be heard.
        assert_eq!(said(&phrase(0, 100, 0.001), 20), Said::SpokenQuiet);
        assert_eq!(said(&[], 20), Said::SpokenQuiet);
    }

    #[test]
    fn said_a_videos_voice_is_spoken_over_output() {
        // The video sounds for all of the words the microphone hears.
        assert_eq!(said(&phrase(0, 60, 0.2), 20), Said::SpokenOverOutput);
        // The human over music with quiet bars in it.
        assert_eq!(said(&phrase(60, 40, 0.05), 20), Said::SpokenOverOutput);
    }

    #[test]
    fn said_a_ding_under_a_sentence_does_not_decide_it() {
        // 300 ms of a notification under two seconds of speech.
        assert_eq!(said(&phrase(85, 15, 0.5), 20), Said::SpokenQuiet);
        // A one word command with two loud chunks: a large share, far too
        // little sound.
        assert_eq!(said(&phrase(15, 5, 0.5), 20), Said::SpokenQuiet);
        // And the same word with the PC sounding all through it.
        assert_eq!(said(&phrase(0, 20, 0.5), 20), Said::SpokenOverOutput);
    }

    #[test]
    fn said_into_a_headset_is_quiet_however_loud_it_plays() {
        assert_eq!(said(&[Sample::Private; 100], 20), Said::SpokenQuiet);
        assert_eq!(said(&[Sample::Silent; 100], 20), Said::SpokenQuiet);
        assert!(Sample::Private.echo_free() && Sample::Silent.echo_free());
        assert!(!Sample::Speakers(0.0).echo_free() && !Sample::Unknown.echo_free());
    }

    #[test]
    fn said_beside_speakers_nobody_could_measure_is_over_output() {
        assert_eq!(said(&[Sample::Unknown; 100], 20), Said::SpokenOverOutput);
    }

    #[test]
    fn said_over_the_voice_is_judged_on_the_rest_of_the_output() {
        // The voice alone, loud through speakers: the human's own words.
        let voice_only = apart(Sample::Speakers(0.4), Some(0.0));
        assert_eq!(said(&[voice_only; 50], 20), Said::SpokenQuiet);
        // A video under the voice keeps the sentence over output.
        let video = apart(Sample::Speakers(0.4), Some(0.2));
        assert_eq!(said(&[video; 50], 20), Said::SpokenOverOutput);
        // Programs nobody could tell apart vouch for nothing.
        let unknown = apart(Sample::Speakers(0.4), None);
        assert_eq!(said(&[unknown; 50], 20), Said::SpokenOverOutput);
        assert_eq!(apart(Sample::Private, None), Sample::Private);
    }

    #[test]
    fn said_with_the_key_held_is_typed_unless_raw_speakers_sounded() {
        let mut quiet = Over::default();
        quiet.add(Sample::Speakers(0.0), 2000);
        assert_eq!(keyed(&quiet), Said::Typed);
        let mut headset = Over::default();
        headset.add(Sample::Private, 2000);
        assert_eq!(keyed(&headset), Said::Typed);
        let mut video = Over::default();
        video.add(Sample::Speakers(0.3), 2000);
        // A stream on the side the canceller took out is no doubt at all.
        let mut cancelled = Over::default();
        cancelled.add(heard(Sample::Speakers(0.3), true), 2000);
        assert_eq!(keyed(&cancelled), Said::Typed);
        // Heard raw it is the human's, but a word of the video may be in it.
        assert_eq!(keyed(&video), Said::KeyedOverOutput);
    }

    #[test]
    fn said_through_the_canceller_is_the_humans_over_any_output() {
        // A stream on the side, the human speaking over it.
        let twitch = heard(Sample::Speakers(0.3), true);
        assert_eq!(said(&[twitch; 100], 20), Said::SpokenQuiet);
        // Speakers nobody could measure, but the canceller took them out.
        let unknown = heard(Sample::Unknown, true);
        assert_eq!(said(&[unknown; 100], 20), Said::SpokenQuiet);
        // Without the canceller the microphone heard the speakers as they are.
        let plain = heard(Sample::Speakers(0.3), false);
        assert_eq!(said(&[plain; 100], 20), Said::SpokenOverOutput);
    }

    #[test]
    fn said_over_sound_on_other_speakers_is_over_output_through_the_canceller_too() {
        // A headset is the default, Twitch plays on the monitor's speakers.
        assert_eq!(
            heard_with(Sample::Private, false, 0.3),
            Sample::Speakers(0.3)
        );
        // The canceller listens to the default output only.
        assert_eq!(
            heard_with(Sample::Speakers(0.1), true, 0.3),
            Sample::Speakers(0.3)
        );
        assert_eq!(heard_with(Sample::Speakers(0.1), true, 0.0), Sample::Silent);
        let mut over = Over::default();
        over.add_heard(Sample::Private, false, 0.3, 2000);
        assert_eq!(over.said(), Said::SpokenOverOutput);
    }

    #[test]
    fn speakers_the_canceller_listens_to_count_as_what_plays() {
        assert_eq!(with_covered(Sample::Private, 0.3), Sample::Speakers(0.3));
        assert_eq!(
            with_covered(Sample::Speakers(0.5), 0.3),
            Sample::Speakers(0.5)
        );
        assert_eq!(with_covered(Sample::Private, 0.0), Sample::Private);
        // And heard through the canceller, that sound is taken out.
        let mix = with_covered(Sample::Private, 0.3);
        assert_eq!(heard_with(mix, true, 0.0), Sample::Silent);
        assert!(!mix.echo_free());
    }

    #[test]
    fn the_trace_says_which_stream_heard_a_phrase() {
        let mut over = Over::default();
        over.add_heard(Sample::Speakers(0.25), true, 0.0, 1500);
        over.add_heard(Sample::Speakers(0.0), false, 0.0, 500);
        over.bar(0.004);
        over.bar(f32::INFINITY);
        assert_eq!(
            over.path(),
            "canceller 75% of speech, speakers up to 0.250, leftover bar 0.0040"
        );
        assert_eq!(over.said(), Said::SpokenQuiet);
    }

    #[test]
    fn said_twice_is_as_sure_as_the_less_sure_half() {
        use Said::*;
        assert_eq!(joined(Typed, SpokenQuiet), SpokenQuiet);
        assert_eq!(joined(SpokenOverOutput, Typed), SpokenOverOutput);
        assert_eq!(joined(SpokenQuiet, SpokenOverOutput), SpokenOverOutput);
        assert_eq!(joined(Typed, Typed), Typed);
        assert_eq!(joined(KeyedOverOutput, SpokenQuiet), KeyedOverOutput);
        assert_eq!(joined(KeyedOverOutput, SpokenOverOutput), SpokenOverOutput);
    }
}
