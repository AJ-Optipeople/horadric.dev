//! The log mel features Smart Turn was trained on: what Hugging Face's
//! `WhisperFeatureExtractor(chunk_length=8)` makes with `do_normalize`.
//! The sound is brought to 8 s with silence before it, then to mean 0 and
//! spread 1, silence included; a 25 ms periodic Hann window every 10 ms,
//! centred, the ends mirrored; 80 Slaney mel bands; the log to base ten,
//! cut 8 below its loudest and scaled. Not [`crate::parakeet::mel`]'s, nor
//! what candle's Whisper computes, which neither centres nor mirrors.

use std::f64::consts::PI;

use crate::parakeet::mel::Fft;

pub const MELS: usize = 80;
/// 8 s at 16 kHz.
pub const SAMPLES: usize = 128_000;
const HOP: usize = 160;
pub const FRAMES: usize = SAMPLES / HOP;
const N_FFT: usize = 400;
const BINS: usize = N_FFT / 2 + 1;
/// 400 is no power of two: the frame is taken apart into this many
/// interleaved parts of 16, each of which is.
const PARTS: usize = 25;
const PART: usize = N_FFT / PARTS;

pub struct Mel {
    /// Each band's first bin and its weights from there.
    bands: Vec<(usize, Vec<f32>)>,
    window: Vec<f64>,
    fft: Fft,
    /// The turns of a circle in 400 steps, clockwise.
    cos: Vec<f64>,
    sin: Vec<f64>,
}

impl Default for Mel {
    fn default() -> Self {
        Mel::new()
    }
}

impl Mel {
    pub fn new() -> Mel {
        let bands = crate::speech::mel_filters(MELS, N_FFT, 16_000)
            .chunks(BINS)
            .map(|row| {
                let first = row.iter().position(|&w| w > 0.0).unwrap_or(0);
                let last = row.iter().rposition(|&w| w > 0.0).unwrap_or(0);
                (first, row[first..=last].to_vec())
            })
            .collect();
        let turn = |k: usize| 2.0 * PI * k as f64 / N_FFT as f64;
        Mel {
            bands,
            window: (0..N_FFT).map(|k| 0.5 - 0.5 * turn(k).cos()).collect(),
            fft: Fft::new(PART),
            cos: (0..N_FFT).map(|k| turn(k).cos()).collect(),
            sin: (0..N_FFT).map(|k| -turn(k).sin()).collect(),
        }
    }

    /// The features of the end of `pcm`, [`MELS`] rows of [`FRAMES`].
    pub fn features(&self, pcm: &[f32]) -> Vec<f32> {
        let pcm = &pcm[pcm.len().saturating_sub(SAMPLES)..];
        let n = SAMPLES as f64;
        let mean = pcm.iter().map(|&v| f64::from(v)).sum::<f64>() / n;
        let square = pcm.iter().map(|&v| f64::from(v).powi(2)).sum::<f64>() / n;
        let spread = (square - mean * mean + 1e-7).sqrt();
        // Mirrored at both ends by half a window.
        let half = N_FFT / 2;
        let silence = SAMPLES - pcm.len();
        let mut x = vec![-mean / spread; SAMPLES + N_FFT];
        for (at, &v) in x[half + silence..].iter_mut().zip(pcm) {
            *at = (f64::from(v) - mean) / spread;
        }
        for i in 1..=half {
            x[half - i] = x[half + i];
            x[half + SAMPLES - 1 + i] = x[half + SAMPLES - 1 - i];
        }

        let mut out = vec![0f32; MELS * FRAMES];
        let mut power = [0f32; BINS];
        for t in 0..FRAMES {
            self.power(&x[t * HOP..t * HOP + N_FFT], &mut power);
            for (m, (first, weights)) in self.bands.iter().enumerate() {
                let energy: f32 = (weights.iter().zip(&power[*first..]))
                    .map(|(w, p)| w * p)
                    .sum();
                out[m * FRAMES + t] = energy.max(1e-10).log10();
            }
        }
        let least = out.iter().copied().fold(f32::MIN, f32::max) - 8.0;
        for v in &mut out {
            *v = (v.max(least) + 4.0) / 4.0;
        }
        out
    }

    /// The power in each of a frame's bins.
    fn power(&self, frame: &[f64], power: &mut [f32; BINS]) {
        let mut re = [0.0; N_FFT];
        let mut im = [0.0; N_FFT];
        for p in 0..PARTS {
            let at = p * PART..(p + 1) * PART;
            for (i, v) in re[at.clone()].iter_mut().enumerate() {
                let k = i * PARTS + p;
                *v = frame[k] * self.window[k];
            }
            self.fft.run(&mut re[at.clone()], &mut im[at]);
        }
        for (k, out) in power.iter_mut().enumerate() {
            let (mut r, mut i) = (0.0, 0.0);
            // Part `p` turned by `p * k` steps, never past two rounds.
            let mut step = 0;
            for p in 0..PARTS {
                let at = p * PART + k % PART;
                let (c, s) = (self.cos[step], self.sin[step]);
                r += re[at] * c - im[at] * s;
                i += re[at] * s + im[at] * c;
                step = (step + k) % N_FFT;
            }
            *out = (r * r + i * i) as f32;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 2.5 s of a rising tone that swells and fades, with a high one and
    /// an offset, so every step of the features shows in them.
    fn sound() -> Vec<f32> {
        (0..40_000)
            .map(|i| {
                let t = f64::from(i) / 16_000.0;
                let low = (2.0 * PI * (180.0 + 40.0 * t) * t).sin();
                let swell = 0.6 + 0.4 * (2.0 * PI * 3.0 * t).sin();
                let high = (2.0 * PI * 2500.0 * t).sin();
                (0.2 * low * swell + 0.05 * high + 0.01) as f32
            })
            .collect()
    }

    /// What transformers 4.48.2 makes of the same sound with
    /// `WhisperFeatureExtractor(chunk_length=8)`, as Smart Turn's own
    /// `inference.py` asks it: band, frame, value. The silence before the
    /// sound, the frames where it begins, its middle and its mirrored end.
    #[test]
    fn the_features_are_the_reference_implementations() {
        let f = Mel::new().features(&sound());
        for (band, frame, want) in [
            (0, 0, 0.96751),
            (5, 549, 0.67363),
            (5, 550, 1.55114),
            (3, 600, 1.34771),
            (6, 650, 1.72372),
            (20, 700, -0.08655),
            (56, 720, -0.15755),
            (79, 799, -0.09115),
            (40, 798, -0.15755),
            (10, 799, 1.72144),
            (0, 799, 1.17744),
        ] {
            let got: f32 = f[band * FRAMES + frame];
            assert!(
                (got - want).abs() < 1e-3,
                "{band} {frame}: {got}, not {want}"
            );
        }
    }

    #[test]
    fn only_the_last_eight_seconds_count() {
        let long: Vec<f32> = sound().into_iter().cycle().take(200_000).collect();
        let mel = Mel::new();
        assert!(mel.features(&long) == mel.features(&long[200_000 - SAMPLES..]));
    }
}
