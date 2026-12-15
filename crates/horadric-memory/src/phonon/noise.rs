//! The Gaussian noise Phonon samples each frame from, from a seed so a
//! test gets the same take every time. SplitMix64 and Box-Muller, written
//! out: thirty lines, and no crate for them.

use std::time::{SystemTime, UNIX_EPOCH};

pub struct Noise {
    state: u64,
    /// The second of the pair Box-Muller makes.
    spare: Option<f32>,
}

impl Noise {
    /// From `seed`, or from the clock for a take of its own.
    pub fn new(seed: Option<u64>) -> Noise {
        let state = seed.unwrap_or_else(|| {
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0x9E37_79B9, |d| d.as_nanos() as u64)
        });
        Noise { state, spare: None }
    }

    fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// Uniform in (0, 1], never 0, which the logarithm below cannot take.
    fn uniform(&mut self) -> f64 {
        ((self.next_u64() >> 11) as f64 + 1.0) / (1u64 << 53) as f64
    }

    /// One draw from the standard normal.
    pub fn normal(&mut self) -> f32 {
        if let Some(s) = self.spare.take() {
            return s;
        }
        let r = (-2.0 * self.uniform().ln()).sqrt();
        let a = std::f64::consts::TAU * self.uniform();
        self.spare = Some((r * a.sin()) as f32);
        (r * a.cos()) as f32
    }

    /// `n` draws, each times `scale`.
    pub fn take(&mut self, n: usize, scale: f32) -> Vec<f32> {
        (0..n).map(|_| self.normal() * scale).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_seed_gives_the_same_draws() {
        let a = Noise::new(Some(3)).take(64, 1.0);
        let b = Noise::new(Some(3)).take(64, 1.0);
        let c = Noise::new(Some(4)).take(64, 1.0);
        assert_eq!(a, b);
        assert_ne!(a, c);
    }

    #[test]
    fn the_draws_are_standard_normal() {
        let mut n = Noise::new(Some(11));
        let xs = n.take(100_000, 1.0);
        let mean = xs.iter().sum::<f32>() / xs.len() as f32;
        let var = xs.iter().map(|x| (x - mean) * (x - mean)).sum::<f32>() / xs.len() as f32;
        assert!(mean.abs() < 0.02, "{mean}");
        assert!((var - 1.0).abs() < 0.03, "{var}");
        assert!(xs.iter().all(|x| x.is_finite()));
        assert!(n.take(4, 0.0).iter().all(|x| *x == 0.0));
    }
}
