//! Speech to text with NVIDIA's Parakeet TDT 0.6B v3, on ONNX Runtime:
//! about as good as Whisper large on English and many times faster, so
//! the words are there the moment the key is let go.
//!
//! The model is the ONNX export at
//! huggingface.co/istupakov/parakeet-tdt-0.6b-v3-onnx, eight bit, fetched
//! on first use and checked by hash like Whisper's ([`crate::models`]).
//! The features ([`mel`]) and the decoding ([`tdt`]) are written here;
//! only the encoder and the decoder's one step run in ONNX Runtime.
//!
//! ONNX Runtime and DirectML are two DLLs beside `horadric.exe`, loaded by
//! their full path: System32 may hold an older `onnxruntime.dll` or
//! `DirectML.dll`, and the default search would take it. The encoder runs
//! on the CPU, or on the GPU through DirectML ([`PREFERRED`] says which is
//! tried first). Where the DLLs are missing, dictation stays on Whisper
//! ([`crate::ears`]).

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use ort::environment::Environment;
use ort::session::Session;
use ort::value::{Tensor, TensorElementType, ValueType};

use crate::models::{self, File, Pinned};

pub mod mel;
pub mod tdt;

use mel::{Mel, MELS};
use tdt::{Joint, Vocab};

/// Its folder under `models`.
pub const FOLDER: &str = "parakeet-tdt-0.6b-v3";

const PINNED: Pinned = Pinned {
    repo: "istupakov/parakeet-tdt-0.6b-v3-onnx",
    commit: "36f28a2de19134f6ff12d6fe9da639041b92ae7f",
    files: &[
        File {
            name: "vocab.txt",
            sha256: "d58544679ea4bc6ac563d1f545eb7d474bd6cfa467f0a6e2c1dc1c7d37e3c35d",
            size: 93_939,
        },
        File {
            name: "decoder_joint-model.int8.onnx",
            sha256: "eea7483ee3d1a30375daedc8ed83e3960c91b098812127a0d99d1c8977667a70",
            size: 18_202_004,
        },
        File {
            name: "encoder-model.int8.onnx",
            sha256: "6139d2fa7e1b086097b277c7149725edbab89cc7c7ae64b23c741be4055aff09",
            size: 652_183_999,
        },
    ],
};

const ENCODER: &str = "encoder-model.int8.onnx";
const JOINT: &str = "decoder_joint-model.int8.onnx";

/// The two DLLs, in the order they are loaded: ONNX Runtime imports
/// DirectML by name, and a module already loaded answers that name.
pub const RUNTIME: [&str; 2] = ["DirectML.dll", "onnxruntime.dll"];

/// The ONNX Runtime the DLLs are built for, as `ort`'s `api-24` wants.
pub const RUNTIME_VERSION: &str = "1.24.4";

pub fn pinned() -> &'static Pinned {
    &PINNED
}

pub fn download_size() -> usize {
    PINNED.files.iter().map(|f| f.size).sum()
}

/// How much of [`download_size`] is on disk already.
pub fn fetched_bytes(models: &Path) -> usize {
    let dir = models.join(FOLDER);
    PINNED
        .files
        .iter()
        .filter(|f| std::fs::metadata(dir.join(f.name)).is_ok_and(|m| m.len() == f.size as u64))
        .map(|f| f.size)
        .sum()
}

pub fn is_fetched(models: &Path) -> bool {
    fetched_bytes(models) == download_size()
}

/// The folder the model loads from, fetching whatever is missing.
pub fn ensure(
    models: &Path,
    fetch: impl Fn(&str, usize) -> Result<Vec<u8>, String>,
) -> Result<PathBuf, String> {
    let dir = models.join(FOLDER);
    models::fill(&PINNED, &dir, fetch)?;
    Ok(dir)
}

/// Where the DLLs are looked for: beside the running program.
pub fn runtime_dir() -> Option<PathBuf> {
    Some(std::env::current_exe().ok()?.parent()?.to_path_buf())
}

/// Whether Parakeet can run here: the DLLs are beside Horadric and did
/// not already fail to load.
pub fn has_runtime() -> bool {
    match RUNTIME_LOADED.get() {
        Some(loaded) => loaded.is_ok(),
        None => runtime_dir().is_some_and(|d| RUNTIME.iter().all(|f| d.join(f).is_file())),
    }
}

static RUNTIME_LOADED: OnceLock<Result<Environment, String>> = OnceLock::new();

/// ONNX Runtime, loaded once from `dir` (the first caller's), or why not.
pub fn runtime_from(dir: &Path) -> Result<Environment, String> {
    RUNTIME_LOADED.get_or_init(|| load_runtime(dir)).clone()
}

pub(crate) fn runtime() -> Result<Environment, String> {
    let dir = runtime_dir().ok_or("cannot tell where Horadric is")?;
    runtime_from(&dir)
}

fn load_runtime(dir: &Path) -> Result<Environment, String> {
    for name in RUNTIME {
        if !dir.join(name).is_file() {
            return Err(format!("{name} is not in {}", dir.display()));
        }
    }
    #[cfg(windows)]
    {
        use windows::core::HSTRING;
        use windows::Win32::System::LibraryLoader::LoadLibraryW;
        let path = dir.join(RUNTIME[0]);
        // SAFETY: loading a library runs its DllMain; DirectML's does
        // nothing but set up, and it stays loaded for the process.
        unsafe { LoadLibraryW(&HSTRING::from(path.as_os_str())) }
            .map_err(|e| format!("cannot load {}: {e}", path.display()))?;
    }
    ort::init_from(dir.join(RUNTIME[1]))
        .map_err(|e| e.to_string())?
        .with_name("horadric-parakeet")
        .with_telemetry(false)
        .build()
        .map_err(|e| e.to_string())
}

/// Where the encoder runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Device {
    /// DirectML, on the GPU Windows calls the fastest.
    Gpu,
    Cpu,
}

pub struct Listener {
    encoder: Session,
    joint: Session,
    mel: Mel,
    vocab: Vocab,
    /// The decoder's LSTM state, `[layers, 1, width]`.
    state_shape: [usize; 3],
    /// Whether the joint takes its token as 64 bits rather than 32.
    wide_targets: bool,
    pub device: Device,
}

/// Where the encoder is tried first. The CPU, measured 2026-12-15 on an
/// i7-11700K and an RTX 4070 Ti with the eight bit export: 1 s of speech
/// in 80 ms on the CPU against 390 ms through DirectML, 8.6 s in 390 ms
/// against 590 ms. DirectML costs about 250 ms a run whatever the length
/// (the full precision export too), and its eight bit operators are no
/// faster. Fixed to one length it ran the encoder in 31 ms, but heard
/// nothing, so that waits on finding out why.
pub const PREFERRED: Device = Device::Cpu;

/// Shorter speech is padded with silence to this: the encoder cuts time
/// by eight and a sliver gives it nothing to attend to.
const SHORTEST: usize = 8_000;

impl Listener {
    /// The model in `dir`, its encoder on [`PREFERRED`], else the other.
    pub fn load(dir: &Path) -> Result<Listener, String> {
        let other = match PREFERRED {
            Device::Cpu => Device::Gpu,
            Device::Gpu => Device::Cpu,
        };
        Listener::load_on(dir, PREFERRED).or_else(|first| {
            Listener::load_on(dir, other).map_err(|second| {
                format!("Parakeet would not load: {first}; on the {other:?}: {second}")
            })
        })
    }

    pub fn load_on(dir: &Path, device: Device) -> Result<Listener, String> {
        let env = runtime()?;
        Listener::load_with(&env, dir, device)
    }

    /// [`Listener::load_on`] with the runtime already loaded, for a test
    /// that has the DLLs somewhere other than beside its binary.
    pub fn load_with(env: &Environment, dir: &Path, device: Device) -> Result<Listener, String> {
        let err = |e: ort::Error| e.to_string();
        let mut builder = Session::builder(env).map_err(err)?;
        if device == Device::Gpu {
            // DirectML wants one op at a time and no memory planned ahead
            // across runs of different lengths.
            builder = builder
                .with_execution_providers([ort::ep::DirectML::default()
                    .with_performance_preference(
                        ort::ep::directml::PerformancePreference::HighPerformance,
                    )
                    .build()
                    .error_on_failure()])
                .map_err(|e| e.to_string())?
                .with_memory_pattern(false)
                .map_err(|e| e.to_string())?
                .with_parallel_execution(false)
                .map_err(|e| e.to_string())?;
        }
        let encoder = builder
            .commit_from_file(dir.join(ENCODER))
            .map_err(|e| format!("{ENCODER}: {e}"))?;
        // The decoder runs once per token on a few kilobytes: a round trip
        // to the GPU each time would cost more than the step.
        let joint = Session::builder(env)
            .map_err(err)?
            .with_intra_threads(1)
            .map_err(|e| e.to_string())?
            .commit_from_file(dir.join(JOINT))
            .map_err(|e| format!("{JOINT}: {e}"))?;
        let vocab = Vocab::load(&dir.join("vocab.txt"))?;
        check(
            &encoder,
            &["audio_signal", "length"],
            &["outputs", "encoded_lengths"],
        )?;
        check(
            &joint,
            &[
                "encoder_outputs",
                "targets",
                "target_length",
                "input_states_1",
                "input_states_2",
            ],
            &["outputs", "output_states_1", "output_states_2"],
        )?;
        let state_shape = shape_of(&joint, "input_states_1")
            .map(|s| [s[0].max(1) as usize, 1, s[2].max(1) as usize])
            .unwrap_or([2, 1, 640]);
        let wide_targets = elements_of(&joint, "targets") == Some(TensorElementType::Int64);
        let mut listener = Listener {
            encoder,
            joint,
            mel: Mel::new(),
            vocab,
            state_shape,
            wide_targets,
            device,
        };
        // The first run plans memory, and on a GPU builds its shaders;
        // better here, while the key is not yet held, than on the first
        // words.
        listener.hear(&vec![0.0; SHORTEST])?;
        Ok(listener)
    }

    /// What was said in `pcm`: mono samples at 16 kHz, from -1 to 1.
    pub fn transcribe(&mut self, pcm: &[f32]) -> Result<String, String> {
        self.transcribe_from(pcm, "")
    }

    /// [`Listener::transcribe`], with the words a live draft has settled on
    /// kept as `start` though the model heard them otherwise this time.
    /// Parakeet takes no prompt, so this is all it can do with them.
    pub fn transcribe_from(&mut self, pcm: &[f32], start: &str) -> Result<String, String> {
        if crate::speech::is_silent(pcm) {
            return Ok(String::new());
        }
        let heard = self.hear(pcm)?;
        Ok(keep_start(start, &heard))
    }

    fn hear(&mut self, pcm: &[f32]) -> Result<String, String> {
        let padded;
        let pcm = if pcm.len() < SHORTEST {
            padded = [pcm, &vec![0.0; SHORTEST - pcm.len()]].concat();
            &padded[..]
        } else {
            pcm
        };
        let err = |e: ort::Error| e.to_string();
        let f = self.mel.features(pcm);
        let audio = Tensor::from_array(([1usize, MELS, f.frames], f.data)).map_err(err)?;
        let length = Tensor::from_array(([1usize], vec![f.length as i64])).map_err(err)?;
        let out = self
            .encoder
            .run(ort::inputs!["audio_signal" => audio, "length" => length])
            .map_err(err)?;
        let (shape, encoded) = out["outputs"].try_extract_tensor::<f32>().map_err(err)?;
        let (width, time) = (shape[1] as usize, shape[2] as usize);
        let (_, lengths) = out["encoded_lengths"]
            .try_extract_tensor::<i64>()
            .map_err(err)?;
        let frames = (lengths.first().copied().unwrap_or(time as i64).max(0) as usize).min(time);
        let encoded = encoded.to_vec();
        drop(out);
        let states = self.state_shape.iter().product();
        let mut joint = OrtJoint {
            session: &mut self.joint,
            encoded: &encoded,
            width,
            time,
            shape: self.state_shape,
            state: (vec![0.0; states], vec![0.0; states]),
            next: None,
            wide_targets: self.wide_targets,
        };
        let tokens = tdt::greedy(&mut joint, frames, self.vocab.len(), self.vocab.blank)?;
        Ok(self.vocab.text(&tokens))
    }
}

/// The decoder and joint as ONNX Runtime runs them, over one encoding.
struct OrtJoint<'a> {
    session: &'a mut Session,
    /// `[1, width, time]`.
    encoded: &'a [f32],
    width: usize,
    time: usize,
    shape: [usize; 3],
    state: (Vec<f32>, Vec<f32>),
    /// The state the last step left, kept if its token was.
    next: Option<(Vec<f32>, Vec<f32>)>,
    wide_targets: bool,
}

impl Joint for OrtJoint<'_> {
    fn step(&mut self, frame: usize, last: u32) -> Result<Vec<f32>, String> {
        let err = |e: ort::Error| e.to_string();
        let column: Vec<f32> = (0..self.width)
            .map(|d| self.encoded[d * self.time + frame])
            .collect();
        let frame = Tensor::from_array(([1usize, self.width, 1], column)).map_err(err)?;
        let h = Tensor::from_array((self.shape, self.state.0.clone())).map_err(err)?;
        let c = Tensor::from_array((self.shape, self.state.1.clone())).map_err(err)?;
        let out = if self.wide_targets {
            let targets = Tensor::from_array(([1usize, 1], vec![last as i64])).map_err(err)?;
            let length = Tensor::from_array(([1usize], vec![1i64])).map_err(err)?;
            self.session.run(ort::inputs![
                "encoder_outputs" => frame,
                "targets" => targets,
                "target_length" => length,
                "input_states_1" => h,
                "input_states_2" => c,
            ])
        } else {
            let targets = Tensor::from_array(([1usize, 1], vec![last as i32])).map_err(err)?;
            let length = Tensor::from_array(([1usize], vec![1i32])).map_err(err)?;
            self.session.run(ort::inputs![
                "encoder_outputs" => frame,
                "targets" => targets,
                "target_length" => length,
                "input_states_1" => h,
                "input_states_2" => c,
            ])
        }
        .map_err(err)?;
        let (_, logits) = out["outputs"].try_extract_tensor::<f32>().map_err(err)?;
        let (_, h) = out["output_states_1"]
            .try_extract_tensor::<f32>()
            .map_err(err)?;
        let (_, c) = out["output_states_2"]
            .try_extract_tensor::<f32>()
            .map_err(err)?;
        self.next = Some((h.to_vec(), c.to_vec()));
        Ok(logits.to_vec())
    }

    fn keep(&mut self) {
        if let Some(next) = self.next.take() {
            self.state = next;
        }
    }
}

/// Whether `session` has the inputs and outputs this code feeds and reads,
/// so a changed export says so instead of failing mid sentence.
pub(crate) fn check(session: &Session, inputs: &[&str], outputs: &[&str]) -> Result<(), String> {
    let has = |list: &[ort::value::Outlet], name: &str| list.iter().any(|o| o.name() == name);
    for name in inputs {
        if !has(session.inputs(), name) {
            return Err(format!("the model has no input {name}"));
        }
    }
    for name in outputs {
        if !has(session.outputs(), name) {
            return Err(format!("the model has no output {name}"));
        }
    }
    Ok(())
}

fn shape_of(session: &Session, input: &str) -> Option<Vec<i64>> {
    let outlet = session.inputs().iter().find(|o| o.name() == input)?;
    match outlet.dtype() {
        ValueType::Tensor { shape, .. } if shape.len() == 3 => Some(shape.to_vec()),
        _ => None,
    }
}

fn elements_of(session: &Session, input: &str) -> Option<TensorElementType> {
    let outlet = session.inputs().iter().find(|o| o.name() == input)?;
    match outlet.dtype() {
        ValueType::Tensor { ty, .. } => Some(*ty),
        _ => None,
    }
}

/// `heard`, begun with the words of `start` in place of as many of its
/// own: settled words stay as they were shown while the rest is heard
/// again.
pub fn keep_start(start: &str, heard: &str) -> String {
    let start: Vec<&str> = start.split_whitespace().collect();
    if start.is_empty() {
        return heard.trim().to_string();
    }
    let rest: Vec<&str> = heard.split_whitespace().skip(start.len()).collect();
    let mut out = start.join(" ");
    for w in rest {
        out.push(' ');
        out.push_str(w);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settled_words_are_kept() {
        assert_eq!(keep_start("", " Hello there. "), "Hello there.");
        assert_eq!(
            keep_start("Hello there", "Hello their friend."),
            "Hello there friend."
        );
        assert_eq!(
            keep_start("Hello there friend", "Hello."),
            "Hello there friend"
        );
    }

    #[test]
    fn the_download_is_about_two_thirds_of_a_gigabyte() {
        assert!((600_000_000..700_000_000).contains(&download_size()));
        assert!(PINNED.files.iter().all(|f| f.sha256.len() == 64));
    }

    /// Run by hand, with the DLLs and the model where it can find them:
    /// `HORADRIC_ORT_DIR` holds `onnxruntime.dll` and `DirectML.dll`
    /// (`tools/onnxruntime/fetch.ps1` puts them in `target\debug`), and
    /// `HORADRIC_PARAKEET_DIR` the model's files, by default the dev
    /// instance's. `HORADRIC_WAV` is a 16 kHz mono 16 bit WAV to hear.
    /// Prints what it heard and how long it took on the GPU and the CPU.
    /// `cargo test -p horadric-memory --release parakeet_hears -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn parakeet_hears() {
        let var = |k: &str| std::env::var(k).ok().map(PathBuf::from);
        let ort_dir = var("HORADRIC_ORT_DIR")
            .or_else(|| runtime_dir().and_then(|d| d.parent().map(Path::to_path_buf)))
            .unwrap();
        let model = var("HORADRIC_PARAKEET_DIR").unwrap_or_else(|| {
            PathBuf::from(std::env::var("APPDATA").unwrap())
                .join("Horadric-dev\\models")
                .join(FOLDER)
        });
        let env = runtime_from(&ort_dir).unwrap();
        let pcm = match var("HORADRIC_WAV") {
            Some(p) => read_wav(&p),
            None => {
                eprintln!("no HORADRIC_WAV: hearing five seconds of a tone");
                (0..80_000).map(|i| (i as f32 * 0.07).sin() * 0.2).collect()
            }
        };
        let seconds = pcm.len() as f32 / 16_000.0;
        // The export's own preprocessor, when it was fetched beside the
        // model by hand: the features here should match it.
        if model.join("nemo128.onnx").is_file() {
            let mut nemo = Session::builder(&env)
                .unwrap()
                .commit_from_file(model.join("nemo128.onnx"))
                .unwrap();
            let wave = Tensor::from_array(([1usize, pcm.len()], pcm.clone())).unwrap();
            let lens = Tensor::from_array(([1usize], vec![pcm.len() as i64])).unwrap();
            let out = nemo
                .run(ort::inputs!["waveforms" => wave, "waveforms_lens" => lens])
                .unwrap();
            let (shape, theirs) = out["features"].try_extract_tensor::<f32>().unwrap();
            let ours = Mel::new().features(&pcm);
            let frames = shape[2] as usize;
            let mut worst = 0f32;
            for m in 0..MELS {
                for t in 0..ours.length.min(frames) {
                    let d = (theirs[m * frames + t] - ours.data[m * ours.frames + t]).abs();
                    worst = worst.max(d);
                }
            }
            eprintln!(
                "features: {frames} frames theirs, {} ours, largest difference {worst}",
                ours.frames
            );
            assert!(worst < 1e-2, "{worst}");
        }
        for device in [Device::Gpu, Device::Cpu] {
            let t = std::time::Instant::now();
            let mut l = match Listener::load_with(&env, &model, device) {
                Ok(l) => l,
                Err(e) => {
                    eprintln!("{device:?}: {e}");
                    continue;
                }
            };
            eprintln!("{device:?}: loaded in {:?}", t.elapsed());
            for run in 0..3 {
                let t = std::time::Instant::now();
                let text = l.transcribe(&pcm).unwrap();
                eprintln!(
                    "{device:?} run {run}: {seconds:.1} s of speech in {:?}: {text}",
                    t.elapsed()
                );
            }
            for cut in [1.0, 2.0, 3.0] {
                let n = ((cut * 16_000.0) as usize).min(pcm.len());
                let t = std::time::Instant::now();
                let text = l.transcribe(&pcm[..n]).unwrap();
                eprintln!("{device:?} first {cut} s in {:?}: {text}", t.elapsed());
            }
        }
    }

    fn read_wav(path: &Path) -> Vec<f32> {
        let bytes = std::fs::read(path).unwrap();
        let data = bytes.windows(4).position(|w| w == b"data").unwrap() + 8;
        bytes[data..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&b| i16::from_le_bytes(b) as f32 / 32_768.0)
            .collect()
    }
}
