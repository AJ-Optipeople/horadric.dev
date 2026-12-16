//! Speech made quicker or slower without its pitch moving, for the speed
//! in Settings: Phonon has no rate of its own. WSOLA, streamed: windows of
//! 30 ms are taken from the input a little faster (or slower) than they
//! are laid down, each one shifted by up to 7.5 ms to where it lines up
//! best with the one before, so the voice's waves join without a click.

/// Window and hop at 24 kHz.
const WINDOW: usize = 720;
const HOP: usize = WINDOW / 2;
/// How far a window may move to line up.
const SLACK: usize = 180;
/// Candidates are tried every this many samples, then the best refined:
/// a quarter of the work for the same join.
const COARSE: usize = 4;

pub struct Stretch {
    rate: f64,
    /// Input not yet past, from sample `dropped` on.
    input: Vec<f32>,
    dropped: usize,
    /// Windows laid down so far.
    made: usize,
    /// Where in the input the last window was taken from.
    last: Option<usize>,
    /// The overlap still being added to.
    pending: Vec<f32>,
    window: Vec<f32>,
}

impl Stretch {
    /// `rate` 1.25 says it a quarter quicker. Near 1 nothing is changed.
    pub fn new(rate: f32) -> Stretch {
        let rate = if rate.is_finite() {
            rate.clamp(0.5, 2.5) as f64
        } else {
            1.0
        };
        // Periodic Hann: windows half a window apart add up to one.
        let window = (0..WINDOW)
            .map(|i| 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / WINDOW as f32).cos())
            .collect();
        Stretch {
            rate,
            input: Vec::new(),
            dropped: 0,
            made: 0,
            last: None,
            pending: vec![0.0; WINDOW],
            window,
        }
    }

    fn off(&self) -> bool {
        (self.rate - 1.0).abs() < 0.02
    }

    /// Takes more input, gives what output is final.
    pub fn push(&mut self, pcm: &[f32]) -> Vec<f32> {
        if self.off() {
            return pcm.to_vec();
        }
        self.input.extend_from_slice(pcm);
        let mut out = Vec::new();
        loop {
            let ideal = (self.made as f64 * HOP as f64 * self.rate) as usize;
            let end = self.dropped + self.input.len();
            if ideal + SLACK + WINDOW > end {
                break;
            }
            let start = match self.last {
                None => ideal,
                Some(last) => self.best(ideal, last + HOP),
            };
            let at = start - self.dropped;
            for i in 0..WINDOW {
                self.pending[i] += self.window[i] * self.input[at + i];
            }
            out.extend_from_slice(&self.pending[..HOP]);
            self.pending.copy_within(HOP.., 0);
            self.pending[WINDOW - HOP..].fill(0.0);
            self.last = Some(start);
            self.made += 1;
            // Nothing before the next window's earliest start, or the
            // stretch the last one would have run on to, is needed again.
            let next = (self.made as f64 * HOP as f64 * self.rate) as usize;
            let keep = next.saturating_sub(SLACK).min(start + HOP);
            if keep > self.dropped {
                self.input.drain(..keep - self.dropped);
                self.dropped = keep;
            }
        }
        out
    }

    /// The input is over: the last window's fading half, joined by the
    /// rising half of the input it would have gone on with, then the rest
    /// of the input as it is. The end of a sentence is its pause, so the
    /// little not stretched there is not heard.
    pub fn finish(&mut self) -> Vec<f32> {
        if self.off() {
            return Vec::new();
        }
        let out = match self.last {
            None => self.input.clone(),
            Some(last) => {
                let from = (last + HOP).saturating_sub(self.dropped);
                let rest = self.input.get(from..).unwrap_or_default();
                let mut out: Vec<f32> = self.pending[..HOP].to_vec();
                for (i, o) in out.iter_mut().enumerate() {
                    *o += self.window[i] * rest.get(i).copied().unwrap_or(0.0);
                }
                out.extend(rest.iter().skip(HOP));
                out
            }
        };
        self.input.clear();
        self.pending.fill(0.0);
        out
    }

    /// The start within `ideal` ± [`SLACK`] whose window best continues
    /// the input at `follow`, where the last window would have gone on.
    fn best(&self, ideal: usize, follow: usize) -> usize {
        let lo = ideal.saturating_sub(SLACK).max(self.dropped);
        let hi = ideal + SLACK;
        let len = HOP;
        let at = |p: usize| &self.input[p - self.dropped..p - self.dropped + len];
        let Some(target) = self
            .input
            .get(follow.saturating_sub(self.dropped)..follow.saturating_sub(self.dropped) + len)
        else {
            return ideal;
        };
        let score = |p: usize| -> f32 {
            let c = at(p);
            let (mut dot, mut energy) = (0f32, 1e-9f32);
            for (a, b) in c.iter().zip(target) {
                dot += a * b;
                energy += a * a;
            }
            dot / energy.sqrt()
        };
        let mut best = (ideal, f32::MIN);
        let mut p = lo;
        while p <= hi {
            let s = score(p);
            if s > best.1 {
                best = (p, s);
            }
            p += COARSE;
        }
        let (around, _) = best;
        for p in around.saturating_sub(COARSE).max(lo)..=(around + COARSE).min(hi) {
            let s = score(p);
            if s > best.1 {
                best = (p, s);
            }
        }
        best.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(n: usize) -> Vec<f32> {
        (0..n).map(|i| (i as f32 * 0.05).sin() * 0.5).collect()
    }

    fn stretched(rate: f32, input: &[f32], piece: usize) -> Vec<f32> {
        let mut s = Stretch::new(rate);
        let mut out = Vec::new();
        for chunk in input.chunks(piece) {
            out.extend(s.push(chunk));
        }
        out.extend(s.finish());
        out
    }

    #[test]
    fn normal_speed_is_left_alone() {
        let input = tone(5000);
        assert_eq!(stretched(1.0, &input, 1920), input);
    }

    #[test]
    fn quicker_is_shorter_and_slower_longer() {
        let input = tone(48_000);
        for rate in [0.8f32, 1.25, 1.5, 2.0] {
            let out = stretched(rate, &input, 1920);
            let want = input.len() as f32 / rate;
            let off = (out.len() as f32 - want).abs();
            assert!(
                off < 3.0 * WINDOW as f32,
                "rate {rate}: {} against {want}",
                out.len()
            );
        }
    }

    #[test]
    fn pieces_of_any_size_give_the_same_sound() {
        let input = tone(30_000);
        let whole = stretched(1.25, &input, input.len());
        let small = stretched(1.25, &input, 333);
        assert_eq!(whole.len(), small.len());
        for (a, b) in whole.iter().zip(&small) {
            assert!((a - b).abs() < 1e-5);
        }
    }

    #[test]
    fn a_tone_keeps_its_level_and_has_no_clicks() {
        let input = tone(48_000);
        let out = stretched(1.5, &input, 1920);
        let middle = &out[WINDOW..out.len() - 2 * WINDOW];
        let rms = (middle.iter().map(|x| x * x).sum::<f32>() / middle.len() as f32).sqrt();
        assert!((rms - 0.5 / 2f32.sqrt()).abs() < 0.03, "{rms}");
        // A sine of this pitch never steps more than 0.025 a sample.
        let jump = middle
            .windows(2)
            .map(|w| (w[1] - w[0]).abs())
            .fold(0f32, f32::max);
        assert!(jump < 0.04, "{jump}");
    }
}
