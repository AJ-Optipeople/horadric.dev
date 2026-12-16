//! The silence Phonon makes before and after a sentence, cut as it
//! streams: about 0.1 s before, which is heard as waiting, and 0.6 to
//! 0.8 s after, which holds the next sentence back and keeps the
//! microphone deaf for nothing. Gradium's own processor ends a take on
//! its pause the same way (`end_on_pause`, 80 ms). The level is lifted to
//! about Windows' voice's, so a Danish sentence between two English ones
//! is not louder.

/// Louder than this is sound, at 24 kHz: about -40 dB.
const FLOOR: f32 = 0.01;
/// Kept before the first sound, so its attack is not cut.
const LEAD: usize = 240;
/// Kept after the last sound: the sentence's own pause.
const PAUSE: usize = 1920;
/// The pause fades out over its last this many samples.
const FADE: usize = 480;
/// Phonon speaks at about two thirds of Windows' voice's loudness.
const GAIN: f32 = 1.4;

#[derive(Default)]
pub struct Trim {
    started: bool,
    /// Quiet held back: before the first sound, the last [`LEAD`] of it;
    /// after, all since the last sound, until sound follows or the end.
    held: Vec<f32>,
}

impl Trim {
    pub fn new() -> Trim {
        Trim::default()
    }

    /// Takes more sound, gives what is sure to be kept.
    pub fn push(&mut self, pcm: &[f32]) -> Vec<f32> {
        self.held
            .extend(pcm.iter().map(|x| (x * GAIN).clamp(-1.0, 1.0)));
        if !self.started {
            match self.held.iter().position(|x| x.abs() > FLOOR) {
                Some(i) => {
                    self.started = true;
                    self.held.drain(..i.saturating_sub(LEAD));
                }
                None => {
                    let keep = self.held.len().saturating_sub(LEAD);
                    self.held.drain(..keep);
                    return Vec::new();
                }
            }
        }
        match self.held.iter().rposition(|x| x.abs() > FLOOR) {
            Some(last) => self.held.drain(..=last).collect(),
            None => Vec::new(),
        }
    }

    /// The sound is over: its pause, faded out, and nothing of the
    /// silence after.
    pub fn finish(&mut self) -> Vec<f32> {
        if !self.started {
            self.held.clear();
            return Vec::new();
        }
        let mut out: Vec<f32> = self.held.drain(..).take(PAUSE).collect();
        let n = out.len();
        let fade = FADE.min(n);
        for (i, x) in out[n - fade..].iter_mut().enumerate() {
            *x *= 1.0 - (i + 1) as f32 / fade as f32;
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn trimmed(input: &[f32], piece: usize) -> Vec<f32> {
        let mut t = Trim::new();
        let mut out = Vec::new();
        for chunk in input.chunks(piece) {
            out.extend(t.push(chunk));
        }
        out.extend(t.finish());
        out
    }

    fn take(lead: usize, sound: usize, gap: usize, tail: usize) -> Vec<f32> {
        let mut v = vec![0.0005; lead];
        v.extend((0..sound).map(|i| (i as f32 * 0.1).sin() * 0.3));
        v.extend(vec![0.0; gap]);
        v.extend((0..sound).map(|i| (i as f32 * 0.1).sin() * 0.3));
        v.extend(vec![0.0005; tail]);
        v
    }

    #[test]
    fn silence_before_and_after_is_cut_and_a_pause_within_kept() {
        let input = take(3000, 4800, 2400, 18_000);
        let out = trimmed(&input, 1920);
        // The lead in less a little, the gap whole, the tail down to its
        // pause.
        assert!(
            out.len() < input.len() - 3000 - 18_000 + LEAD + PAUSE + 50,
            "{}",
            out.len()
        );
        assert!(out.len() >= 4800 * 2 + 2400 + PAUSE - 30, "{}", out.len());
        assert!(out[..LEAD].iter().all(|x| x.abs() <= FLOOR));
        assert!(out[LEAD + 20].abs() > 0.0);
        assert_eq!(*out.last().unwrap(), 0.0, "the pause fades to nothing");
    }

    #[test]
    fn pieces_of_any_size_cut_the_same() {
        let input = take(2000, 3000, 1500, 9000);
        assert_eq!(trimmed(&input, input.len()), trimmed(&input, 333));
    }

    #[test]
    fn the_level_is_lifted_and_silence_says_nothing() {
        let out = trimmed(&[0.0, 0.5, -0.5, 0.9], 4);
        assert!((out[1] - 0.7).abs() < 1e-6);
        assert_eq!(out[3], 1.0, "never past full scale");
        assert!(trimmed(&vec![0.0; 10_000], 1920).is_empty());
    }
}
