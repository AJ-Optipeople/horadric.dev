//! Whether the human has finished speaking, judged by how they sound:
//! Pipecat's Smart Turn v3.2 (BSD 2), Whisper Tiny's encoder with a small
//! head, trained on 23 languages, Danish and English among them. It hears
//! the last 8 s of a turn, a breath after its last word, and answers how
//! likely the turn is over. It runs on Parakeet's ONNX Runtime
//! ([`crate::parakeet`]), on the CPU.
//!
//! Only for the end of a turn. It says next to nothing about whether
//! someone cuts in: Sesame's TurnBench had it find a tenth of those.
//!
//! The features ([`mel`]) must be Whisper's as the model was trained with
//! them, and not nearly them: a wrong one does not fail, it only judges
//! badly. The tests hold them to the reference.

use std::path::{Path, PathBuf};

use ort::environment::Environment;
use ort::session::Session;
use ort::value::Tensor;

use crate::models::{self, File, Pinned};
use crate::parakeet;

pub mod mel;

use mel::{Mel, FRAMES, MELS};

/// Its folder under `models`.
pub const FOLDER: &str = "smart-turn-v3.2";

const MODEL: &str = "smart-turn-v3.2-cpu.onnx";

const PINNED: Pinned = Pinned {
    repo: "pipecat-ai/smart-turn-v3",
    commit: "f766f81d3cfdf7737ac64aad813d91bbfd56bf93",
    files: &[File {
        name: MODEL,
        sha256: "2bb026316b14a660486a75b1733cd3fbab8c2fd0314dc9af7be49f8cca967e4f",
        size: 8_679_182,
    }],
};

/// The most of a turn it hears, in samples: the end of it, 8 s at 16 kHz.
pub const LONGEST: usize = mel::SAMPLES;

/// The folder the model loads from, fetching it if it is missing.
pub fn ensure(
    models: &Path,
    fetch: impl Fn(&str, usize) -> Result<Vec<u8>, String>,
) -> Result<PathBuf, String> {
    let dir = models.join(FOLDER);
    models::fill(&PINNED, &dir, fetch)?;
    Ok(dir)
}

pub struct Judge {
    session: Session,
    mel: Mel,
}

impl Judge {
    /// The model in `dir`, as [`ensure`] gave it.
    pub fn load(dir: &Path) -> Result<Judge, String> {
        Judge::load_with(&parakeet::runtime()?, dir)
    }

    /// [`Judge::load`] with the runtime already loaded, for a test that
    /// has the DLLs somewhere other than beside its binary.
    pub fn load_with(env: &Environment, dir: &Path) -> Result<Judge, String> {
        let session = Session::builder(env)
            .map_err(|e| e.to_string())?
            .with_intra_threads(THREADS)
            .map_err(|e| e.to_string())?
            .commit_from_file(dir.join(MODEL))
            .map_err(|e| format!("{MODEL}: {e}"))?;
        parakeet::check(&session, &["input_features"], &["logits"])?;
        let mut judge = Judge {
            session,
            mel: Mel::new(),
        };
        // The first run plans memory: here, not on the first sentence.
        judge.finished(&[0.0; 1600])?;
        Ok(judge)
    }

    /// How likely the turn in `pcm`, all of it so far with the breath
    /// after its last word, is over, 0 to 1. Mono at 16 kHz, from -1 to 1.
    pub fn finished(&mut self, pcm: &[f32]) -> Result<f32, String> {
        let err = |e: ort::Error| e.to_string();
        let features = self.mel.features(pcm);
        let input = Tensor::from_array(([1usize, MELS, FRAMES], features)).map_err(err)?;
        let out = self
            .session
            .run(ort::inputs!["input_features" => input])
            .map_err(err)?;
        // Named logits, but the export ends in the sigmoid.
        let (_, p) = out["logits"].try_extract_tensor::<f32>().map_err(err)?;
        match p.first() {
            Some(p) if (0.0..=1.0).contains(p) => Ok(*p),
            other => Err(format!("the model answered {other:?}, not a likelihood")),
        }
    }
}

/// Two threads: it runs beside the speech model writing the same words
/// down, which wants the rest.
const THREADS: usize = 2;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_is_pinned() {
        let url = models::url(&PINNED, &PINNED.files[0]);
        assert_eq!(
            url,
            "https://huggingface.co/pipecat-ai/smart-turn-v3/resolve/f766f81d3cfdf7737ac64aad813d91bbfd56bf93/smart-turn-v3.2-cpu.onnx"
        );
        assert_eq!(PINNED.files[0].sha256.len(), 64);
    }

    fn floats(path: &Path) -> Vec<f32> {
        let bytes = std::fs::read(path).unwrap();
        (bytes.as_chunks::<4>().0.iter())
            .map(|b| f32::from_le_bytes(*b))
            .collect()
    }

    /// Real clips against what Pipecat's own Python makes of them. Run by
    /// hand: `HORADRIC_ORT_DIR` holds the two DLLs, `HORADRIC_TURN_DIR` the
    /// model, and `HORADRIC_TURN_REF` for each clip `x.pcm`, `x.mel` and
    /// `x.p`, raw little endian floats: its samples, the features
    /// `inference.py` feeds the model and the answer it gives.
    /// `cargo test -p horadric-memory --release smart_turn -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn smart_turn_matches_the_reference() {
        let var = |k: &str| PathBuf::from(std::env::var(k).expect(k));
        let env = parakeet::runtime_from(&var("HORADRIC_ORT_DIR")).unwrap();
        let mut judge = Judge::load_with(&env, &var("HORADRIC_TURN_DIR")).unwrap();
        let mel = Mel::new();
        let (mut clips, mut worst_mel, mut worst_p) = (0, 0f32, 0f32);
        let (mut mel_ms, mut all_ms) = (Vec::new(), Vec::new());
        for entry in std::fs::read_dir(var("HORADRIC_TURN_REF")).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_none_or(|e| e != "pcm") {
                continue;
            }
            let pcm = floats(&path);
            let began = std::time::Instant::now();
            let ours = mel.features(&pcm);
            mel_ms.push(began.elapsed().as_secs_f32() * 1000.0);
            let theirs = floats(&path.with_extension("mel"));
            assert_eq!(ours.len(), theirs.len());
            let off = (ours.iter().zip(&theirs)).fold(0f32, |w, (a, b)| w.max((a - b).abs()));
            let began = std::time::Instant::now();
            let p = judge.finished(&pcm).unwrap();
            all_ms.push(began.elapsed().as_secs_f32() * 1000.0);
            let want = floats(&path.with_extension("p"))[0];
            worst_mel = worst_mel.max(off);
            worst_p = worst_p.max((p - want).abs());
            clips += 1;
        }
        all_ms.sort_by(f32::total_cmp);
        mel_ms.sort_by(f32::total_cmp);
        eprintln!(
            "{clips} clips: features off by at most {worst_mel}, answers by {worst_p}; \
             median {} ms, slowest {} ms, of which features {} ms",
            all_ms[clips / 2],
            all_ms[clips - 1],
            mel_ms[clips / 2],
        );
        assert!(clips > 0);
        assert!(worst_mel < 1e-3, "{worst_mel}");
        assert!(worst_p < 0.02, "{worst_p}");
    }
}
