//! The log mel features Parakeet was trained on, NeMo's
//! `AudioToMelSpectrogramPreprocessor` as the ONNX export's `nemo128`
//! computes them: pre-emphasis, a 25 ms Hann window every 10 ms in a 512
//! point FFT, 128 Slaney mel bands, the log, then each band brought to
//! mean 0 and spread 1 over the speech. Written here so the features cost
//! no ONNX session and can be tested without the runtime.

use std::f64::consts::PI;

/// Samples between frames, 10 ms at 16 kHz.
pub const HOP: usize = 160;
pub const MELS: usize = 128;
const N_FFT: usize = 512;
const BINS: usize = N_FFT / 2 + 1;
/// The Hann window's width, 25 ms, centred in the FFT's 512.
const WINDOW: usize = 400;
const PREEMPHASIS: f32 = 0.97;
/// Added before the log, NeMo's `log_zero_guard_value`, 2^-24.
const LOG_GUARD: f32 = 5.960_464_5e-8;
/// Added to the spread before dividing, as NeMo does.
const SPREAD_GUARD: f32 = 1e-5;

/// Features for the encoder, `MELS` rows of `frames` each.
pub struct Features {
    pub data: Vec<f32>,
    pub frames: usize,
    /// The frames that hold speech, what the encoder is told as `length`.
    /// One short of `frames`: the centred window makes a last frame NeMo
    /// masks.
    pub length: usize,
}

pub struct Mel {
    /// Each band's first bin and its weights from there: a band covers a
    /// few bins of the 257, and a dense product is most of the time an
    /// unoptimised dev build spends here.
    bands: Vec<(usize, Vec<f32>)>,
    window: [f64; N_FFT],
    fft: Fft,
}

impl Default for Mel {
    fn default() -> Self {
        Mel::new()
    }
}

impl Mel {
    pub fn new() -> Mel {
        let mut window = [0.0; N_FFT];
        let pad = (N_FFT - WINDOW) / 2;
        for (n, w) in window[pad..pad + WINDOW].iter_mut().enumerate() {
            // Symmetric, as torch.hann_window(periodic=False) and
            // numpy.hanning make it.
            *w = 0.5 - 0.5 * (2.0 * PI * n as f64 / (WINDOW - 1) as f64).cos();
        }
        let dense = crate::speech::mel_filters(MELS, N_FFT, 16_000);
        let bands = dense
            .chunks(BINS)
            .map(|row| {
                let first = row.iter().position(|&w| w > 0.0).unwrap_or(0);
                let last = row.iter().rposition(|&w| w > 0.0).unwrap_or(0);
                (first, row[first..=last.max(first)].to_vec())
            })
            .collect();
        Mel {
            bands,
            window,
            fft: Fft::new(N_FFT),
        }
    }

    /// The features of `pcm`, mono at 16 kHz from -1 to 1.
    pub fn features(&self, pcm: &[f32]) -> Features {
        let mut x = Vec::with_capacity(pcm.len() + N_FFT);
        x.resize(N_FFT / 2, 0.0);
        let mut prev = 0.0;
        for (i, &s) in pcm.iter().enumerate() {
            x.push(if i == 0 { s } else { s - PREEMPHASIS * prev });
            prev = s;
        }
        x.resize(x.len() + N_FFT / 2, 0.0);

        let frames = pcm.len() / HOP + 1;
        let length = (pcm.len() / HOP).min(frames);
        let mut data = vec![0f32; MELS * frames];
        let mut re = vec![0.0; N_FFT];
        let mut im = vec![0.0; N_FFT];
        let mut power = [0f32; BINS];
        for t in 0..frames {
            let start = t * HOP;
            for k in 0..N_FFT {
                re[k] = x[start + k] as f64 * self.window[k];
                im[k] = 0.0;
            }
            self.fft.run(&mut re, &mut im);
            for (k, p) in power.iter_mut().enumerate() {
                *p = (re[k] * re[k] + im[k] * im[k]) as f32;
            }
            for m in 0..MELS {
                data[m * frames + t] = (self.energy(m, &power) + LOG_GUARD).ln();
            }
        }
        normalize(&mut data, frames, length);
        Features {
            data,
            frames,
            length,
        }
    }

    /// Band `m`'s share of a frame's power spectrum.
    fn energy(&self, m: usize, power: &[f32; BINS]) -> f32 {
        let (first, weights) = &self.bands[m];
        weights
            .iter()
            .zip(&power[*first..])
            .map(|(w, p)| w * p)
            .sum()
    }
}

/// Each band to mean 0 and spread 1 over its first `length` frames, the
/// spread with Bessel's correction as NeMo's `normalize_batch`; the frames
/// past them to 0.
fn normalize(data: &mut [f32], frames: usize, length: usize) {
    for row in data.chunks_mut(frames) {
        let (speech, rest) = row.split_at_mut(length);
        rest.fill(0.0);
        if speech.is_empty() {
            continue;
        }
        let n = speech.len() as f32;
        let mean = speech.iter().sum::<f32>() / n;
        let var = speech.iter().map(|v| (v - mean) * (v - mean)).sum::<f32>() / (n - 1.0).max(1.0);
        let spread = var.sqrt() + SPREAD_GUARD;
        for v in speech {
            *v = (*v - mean) / spread;
        }
    }
}

/// A radix 2 FFT of one size, its twiddles made once.
pub(crate) struct Fft {
    n: usize,
    cos: Vec<f64>,
    sin: Vec<f64>,
}

impl Fft {
    pub(crate) fn new(n: usize) -> Fft {
        assert!(n.is_power_of_two());
        let (cos, sin) = (0..n / 2)
            .map(|k| {
                let a = -2.0 * PI * k as f64 / n as f64;
                (a.cos(), a.sin())
            })
            .unzip();
        Fft { n, cos, sin }
    }

    /// In place, forward, unscaled.
    pub(crate) fn run(&self, re: &mut [f64], im: &mut [f64]) {
        let n = self.n;
        let bits = n.trailing_zeros();
        for i in 0..n {
            let j = i.reverse_bits() >> (usize::BITS - bits);
            if j > i {
                re.swap(i, j);
                im.swap(i, j);
            }
        }
        let mut size = 2;
        while size <= n {
            let half = size / 2;
            let step = n / size;
            for start in (0..n).step_by(size) {
                for k in 0..half {
                    let (c, s) = (self.cos[k * step], self.sin[k * step]);
                    let (a, b) = (start + k, start + k + half);
                    let tr = re[b] * c - im[b] * s;
                    let ti = re[b] * s + im[b] * c;
                    re[b] = re[a] - tr;
                    im[b] = im[a] - ti;
                    re[a] += tr;
                    im[a] += ti;
                }
            }
            size *= 2;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_fft_matches_a_plain_dft() {
        let n = 64;
        let x: Vec<f64> = (0..n).map(|i| ((i * 7 % 13) as f64 - 6.0) / 3.0).collect();
        let (mut re, mut im) = (x.clone(), vec![0.0; n]);
        Fft::new(n).run(&mut re, &mut im);
        for k in 0..n {
            let (mut r, mut i) = (0.0, 0.0);
            for (t, v) in x.iter().enumerate() {
                let a = -2.0 * PI * (k * t) as f64 / n as f64;
                r += v * a.cos();
                i += v * a.sin();
            }
            assert!((re[k] - r).abs() < 1e-9 && (im[k] - i).abs() < 1e-9, "{k}");
        }
    }

    #[test]
    fn frames_and_length_follow_nemo() {
        let mel = Mel::new();
        let f = mel.features(&vec![0.1; 16_000]);
        assert_eq!((f.frames, f.length), (101, 100));
        assert_eq!(f.data.len(), MELS * 101);
        let f = mel.features(&vec![0.1; 16_100]);
        assert_eq!((f.frames, f.length), (101, 100));
    }

    #[test]
    fn each_band_is_normalized_over_the_speech_and_the_rest_is_zero() {
        let pcm: Vec<f32> = (0..24_000)
            .map(|i| {
                let t = i as f32 / 16_000.0;
                0.3 * (2.0 * std::f32::consts::PI * 440.0 * t).sin() * (1.0 + (3.0 * t).sin())
            })
            .collect();
        let f = Mel::new().features(&pcm);
        for row in f.data.chunks(f.frames) {
            let speech = &row[..f.length];
            let n = speech.len() as f32;
            let mean = speech.iter().sum::<f32>() / n;
            let var = speech.iter().map(|v| (v - mean).powi(2)).sum::<f32>() / (n - 1.0);
            assert!(mean.abs() < 1e-4, "{mean}");
            assert!((var.sqrt() - 1.0).abs() < 1e-2 || var < 1e-6, "{var}");
            assert!(row[f.length..].iter().all(|&v| v == 0.0));
        }
    }

    #[test]
    fn a_tone_lights_the_band_it_is_in() {
        // Without normalization's help: one frame in the middle, its band
        // energies before the log compared directly.
        let mel = Mel::new();
        let pcm: Vec<f32> = (0..4_000)
            .map(|i| (2.0 * std::f32::consts::PI * 1000.0 * i as f32 / 16_000.0).sin() * 0.5)
            .collect();
        let mut x = vec![0.0f64; N_FFT];
        let mut im = vec![0.0; N_FFT];
        for k in 0..N_FFT {
            x[k] = pcm[2000 + k] as f64 * mel.window[k];
        }
        mel.fft.run(&mut x, &mut im);
        let mut power = [0f32; BINS];
        for (k, p) in power.iter_mut().enumerate() {
            *p = (x[k] * x[k] + im[k] * im[k]) as f32;
        }
        let energy = |m: usize| mel.energy(m, &power);
        let loudest = (0..MELS)
            .max_by(|&a, &b| energy(a).total_cmp(&energy(b)))
            .unwrap();
        // 1 kHz is 15 on the Slaney scale, whose top at 8 kHz is about
        // 45.25: band 15 / 45.25 * 129 - 1, about 42.
        assert!((41..=43).contains(&loudest), "{loudest}");
    }
}
