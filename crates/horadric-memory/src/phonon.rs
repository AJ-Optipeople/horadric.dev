//! Text to speech with Gradium's Phonon 31M (English, Apache 2.0, built
//! on Kyutai's Pocket TTS), on ONNX Runtime: the Hireling's natural voice
//! (docs/plan/skydive.md step 9). Windows' own voices stay for Danish and
//! for whenever this cannot speak.
//!
//! Two graphs from the ONNX export at onnx-community/phonon-31m-en-ONNX,
//! taken at a commit whose graphs keep all their state as inputs and
//! outputs: `flow_lm` makes one 32 number latent per 80 ms frame,
//! `mimi_decoder` turns each into 1920 samples at 24 kHz. Each frame is
//! one small call of each, so the first sound is out after the first
//! frame and a stop is heard within one. The later export there (and the
//! other at rasa/phonon-31m-en-onnx) decodes without state and must
//! decode 32 frames of context again for each block, which ran at under
//! four times real time on this desktop's CPU against six and more here.
//!
//! The voice prompt runs once per voice and its state is kept, so a
//! sentence costs only its own text. Both run on the CPU: a call per
//! frame is too small for a GPU round trip to pay, and the GPU stays free
//! for the rest. The ONNX Runtime is Parakeet's, loaded once
//! ([`crate::parakeet`]).

use std::borrow::Cow;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use ort::environment::Environment;
use ort::session::{Session, SessionInputValue};
use ort::value::{DynValue, Tensor};
use tokenizers::Tokenizer;

use crate::models::{self, File, Pinned};
use crate::parakeet;

pub mod noise;
pub mod stretch;
pub mod trim;

use noise::Noise;
use stretch::Stretch;
use trim::Trim;

/// Its folder under `models`.
pub const FOLDER: &str = "phonon-31m-en";

/// Samples a second, mono.
pub const RATE: u32 = 24_000;

const LATENT: usize = 32;
const VOICE_DIM: usize = 512;
/// Frames of 80 ms a second.
const FRAME_RATE: f64 = 12.5;
/// Gradium's sampling temperature: the noise is scaled by its root.
pub const TEMPERATURE: f32 = 0.3;
/// The end of speech logit above which speech ends a frame or three on.
const EOS: f32 = 4.0;
/// A text of this many words or fewer gets three frames after its end,
/// a longer one one: a short word cut at its end sounds clipped.
const SHORT_WORDS: usize = 4;
/// The most tokens Phonon is given at once, as its processor splits.
const MOST_TOKENS: usize = 50;
const LAYERS: usize = 6;
const MIMI_LAYERS: usize = 2;
const HEADS: usize = 8;
const HEAD_DIM: usize = 64;
/// The decoder's convolutions' state: name and shape.
const CONV: [(&str, [usize; 3]); 9] = [
    ("past_conv.upsample", [1, 512, 16]),
    ("past_conv.init_conv", [1, 512, 6]),
    ("past_conv.up0", [1, 256, 6]),
    ("past_conv.up0.res0.conv1", [1, 256, 2]),
    ("past_conv.up1", [1, 128, 5]),
    ("past_conv.up1.res0.conv1", [1, 128, 2]),
    ("past_conv.up2", [1, 64, 4]),
    ("past_conv.up2.res0.conv1", [1, 64, 2]),
    ("past_conv.final_conv", [1, 64, 2]),
];

/// One of the voices offered, from gradium/phonon-voices (Apache 2.0).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Voice {
    pub id: &'static str,
    pub name: &'static str,
    /// How it sounds, for Settings.
    pub about: &'static str,
}

/// Calm, clear and plain ones only: the catalogue's others are made for
/// adverts and cartoons. The first two, character voices, are the
/// exceptions the human picked by ear.
pub const VOICES: [Voice; 8] = [
    Voice {
        id: "GXaSqMEmOg12OIYb",
        name: "The Thing Under the Stairs",
        about: "gravelly, breathy and low",
    },
    Voice {
        id: "xO8xQo3BrB8FuI6J",
        name: "Vyrmathrax the Ancient",
        about: "very low, slow and unhurried",
    },
    Voice {
        id: "bXwrkHhURL1VFJdG",
        name: "Hadley",
        about: "settled and even, American",
    },
    Voice {
        id: "vjFyp2BcCyTlUmYb",
        name: "Everly",
        about: "soft and relaxed, American",
    },
    Voice {
        id: "nGzMHMPAWGaJFHOo",
        name: "Delia",
        about: "low and grounded, American",
    },
    Voice {
        id: "qIxlZ7Ei8KvWlyQH",
        name: "Preston",
        about: "steady and low, American",
    },
    Voice {
        id: "zUCxzrOrugTSis03",
        name: "Edwin",
        about: "firm and tidy, British",
    },
    Voice {
        id: "YyKcxPG7iIgS3jsK",
        name: "Hugh",
        about: "soft and attentive, British",
    },
];

/// The Thing Under the Stairs, picked by the human on 2026-12-16 after
/// hearing the catalogue's male and unlabelled voices. First in
/// [`VOICES`], as [`voice`] falls back to the first.
pub const DEFAULT_VOICE: &str = "GXaSqMEmOg12OIYb";

/// The voice `id` names, the default for one not offered.
pub fn voice(id: Option<&str>) -> &'static Voice {
    VOICES
        .iter()
        .find(|v| Some(v.id) == id)
        .unwrap_or(&VOICES[0])
}

const GRAPHS: Pinned = Pinned {
    repo: "onnx-community/phonon-31m-en-ONNX",
    commit: "4f0cda7c60dddb4862d0e68ff9ff60c32ffdc9f4",
    files: &[
        File {
            name: "onnx/flow_lm.onnx",
            sha256: "27f933db151b81d30606b27f9a490dc9d73d93a4ee302c4f5ac29401fa858974",
            size: 120_089_751,
        },
        File {
            name: "onnx/mimi_decoder.onnx",
            sha256: "842ba85dc849f9ed19d2a34dfaed2985fde729de75c7647f6033707454ec1d3d",
            size: 41_267_821,
        },
        File {
            name: "voices/GXaSqMEmOg12OIYb.bin",
            sha256: "dec73768fcc4d11c6d41b4abe59eb297e0c033c9b7a039ae26729e049a069387",
            size: 256_000,
        },
        File {
            name: "voices/xO8xQo3BrB8FuI6J.bin",
            sha256: "83a6971ff65e789a539f06fe6e70b65a0376ceb89bfb4c5c45b5f776a2c47556",
            size: 256_000,
        },
        File {
            name: "voices/bXwrkHhURL1VFJdG.bin",
            sha256: "6c0812d2a2da1659202b46b8e08c68708a6ba30cf684ffc05737a1e7eda01383",
            size: 256_000,
        },
        File {
            name: "voices/vjFyp2BcCyTlUmYb.bin",
            sha256: "a2bbd50a8587c0236c0d84ed81e10d91bce89ff92bb6604f830c4dcc0fc294e2",
            size: 256_000,
        },
        File {
            name: "voices/nGzMHMPAWGaJFHOo.bin",
            sha256: "a5e6eadb0436a229373833fe0cb790d3317e04ab227d4c8fbd2e3e68411dd329",
            size: 256_000,
        },
        File {
            name: "voices/qIxlZ7Ei8KvWlyQH.bin",
            sha256: "1b81d1228569972a7abeb81a854d34f18f37c1f6f7243a02b31c184308ebbae7",
            size: 256_000,
        },
        File {
            name: "voices/zUCxzrOrugTSis03.bin",
            sha256: "4c24cb5301e5a0412d4db3161f76b710f6674b25226c9ea6851c900873c7c0fb",
            size: 256_000,
        },
        File {
            name: "voices/YyKcxPG7iIgS3jsK.bin",
            sha256: "f73e14157996adc0b4269acbe3d5b6d7d069e814452edd811686aaa913090af4",
            size: 256_000,
        },
    ],
};

/// Gradium's own tokenizer, which also readies the text (quotes, dashes,
/// accents, a capital first and a full stop last) as the model was
/// trained on. In a folder of its own: each pinned set marks its folder
/// verified by its commit.
const TOKENIZER: Pinned = Pinned {
    repo: "gradium/phonon-31m-en",
    commit: "0a1604157a6c659480e779361a61f809451d0d49",
    files: &[File {
        name: "tokenizer.5.0.0.json",
        sha256: "28161547feed30fa70e9ce6da0b791835db9c9720683d87f17e0327f01687cc5",
        size: 302_879,
    }],
};

const TOKENIZER_FOLDER: &str = "tokenizer";

fn sets(dir: &Path) -> [(&'static Pinned, PathBuf); 2] {
    [
        (&GRAPHS, dir.to_path_buf()),
        (&TOKENIZER, dir.join(TOKENIZER_FOLDER)),
    ]
}

pub fn download_size() -> usize {
    GRAPHS
        .files
        .iter()
        .chain(TOKENIZER.files)
        .map(|f| f.size)
        .sum()
}

/// How much of [`download_size`] is on disk already.
pub fn fetched_bytes(models: &Path) -> usize {
    sets(&models.join(FOLDER))
        .iter()
        .flat_map(|(p, dir)| p.files.iter().map(move |f| (f, dir.join(f.name))))
        .filter(|(f, path)| std::fs::metadata(path).is_ok_and(|m| m.len() == f.size as u64))
        .map(|(f, _)| f.size)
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
    for (pinned, at) in sets(&dir) {
        models::fill(pinned, &at, &fetch)?;
    }
    Ok(dir)
}

/// How a sentence is made.
#[derive(Debug, Clone, Copy)]
pub struct Options {
    /// The noise's seed, for the same take every time; None draws one.
    pub seed: Option<u64>,
    /// How fast it is said: 1 as made, 1.25 a quarter quicker.
    pub rate: f32,
    /// Gradium's is [`TEMPERATURE`]; 0 makes the one take without noise.
    pub temperature: f32,
    /// The silence before and after cut and the level lifted
    /// ([`trim`]); off, the model's own output, as a test compares.
    pub tidy: bool,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            seed: None,
            rate: 1.0,
            temperature: TEMPERATURE,
            tidy: true,
        }
    }
}

/// What making a sentence came to.
#[derive(Debug, Clone, Copy, Default)]
pub struct Said {
    pub frames: usize,
    /// Samples handed out, at [`RATE`].
    pub samples: usize,
    /// From the call to the first samples handed out.
    pub first: Option<Duration>,
    /// The whole call.
    pub took: Duration,
    /// Cut off by the stop asked for.
    pub stopped: bool,
}

impl Said {
    /// How many times faster than real time it was made.
    pub fn speed(&self) -> f64 {
        let heard = self.samples as f64 / RATE as f64;
        heard / self.took.as_secs_f64().max(1e-6)
    }
}

/// A state the graphs hand back and take again, by the input name it
/// goes back in under.
type State = Vec<(String, DynValue)>;

pub struct Speaker {
    flow: Session,
    mimi: Session,
    tokenizer: Tokenizer,
    dir: PathBuf,
    /// The voice prompted, and the flow model's state after it.
    voice: Option<(String, State)>,
}

impl Speaker {
    /// The model in `dir`, on the ONNX Runtime beside Horadric.
    pub fn load(dir: &Path) -> Result<Speaker, String> {
        let env = parakeet::runtime()?;
        Speaker::load_with(&env, dir)
    }

    /// [`Speaker::load`] with the runtime already loaded, for a test that
    /// has the DLLs somewhere other than beside its binary.
    pub fn load_with(env: &Environment, dir: &Path) -> Result<Speaker, String> {
        let session = |file: &str| -> Result<Session, String> {
            // Two threads: a frame's operators are too small for more to
            // help (measured), and the rest of Horadric keeps its cores.
            Session::builder(env)
                .map_err(|e| e.to_string())?
                .with_intra_threads(2)
                .map_err(|e| e.to_string())?
                .with_inter_threads(1)
                .map_err(|e| e.to_string())?
                .commit_from_file(dir.join(file))
                .map_err(|e| format!("{file}: {e}"))
        };
        let flow = session("onnx/flow_lm.onnx")?;
        let mimi = session("onnx/mimi_decoder.onnx")?;
        let mut flow_in = vec![
            "text_ids",
            "voice_latents",
            "latent",
            "noise",
            "num_speakers",
            "duration_delta",
        ];
        let pasts = past_names("past_key_values", LAYERS);
        flow_in.extend(pasts.iter().map(String::as_str));
        parakeet::check(
            &flow,
            &flow_in,
            &["latent_out", "eos_logit", "present.0.key"],
        )?;
        let mut mimi_in = vec!["latent", "past_offset"];
        let mimi_pasts = past_names("past_key_values", MIMI_LAYERS);
        mimi_in.extend(mimi_pasts.iter().map(String::as_str));
        mimi_in.extend(CONV.iter().map(|(n, _)| *n));
        parakeet::check(&mimi, &mimi_in, &["audio", "present_offset"])?;
        let path = dir.join(TOKENIZER_FOLDER).join(TOKENIZER.files[0].name);
        let tokenizer =
            Tokenizer::from_file(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        Ok(Speaker {
            flow,
            mimi,
            tokenizer,
            dir: dir.to_path_buf(),
            voice: None,
        })
    }

    /// The voice spoken with from now on, prompted once (about 20 ms) and
    /// kept. An id not offered is the default.
    pub fn use_voice(&mut self, id: &str) -> Result<(), String> {
        let id = voice(Some(id)).id;
        if self.voice.as_ref().is_some_and(|(v, _)| v == id) {
            return Ok(());
        }
        let path = self.dir.join(format!("voices/{id}.bin"));
        self.use_voice_file(id, &path)
    }

    /// A voice from a file of its own, `[1, 512, frames]` float32 as the
    /// fetched ones are: for hearing a catalogue voice not offered yet.
    pub fn use_voice_file(&mut self, id: &str, path: &Path) -> Result<(), String> {
        let bytes = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        let frames: Vec<f32> = bytes
            .as_chunks::<4>()
            .0
            .iter()
            .map(|b| f32::from_le_bytes(*b))
            .collect();
        let length = frames.len() / VOICE_DIM;
        if length == 0 {
            return Err(format!("{} holds no voice", path.display()));
        }
        let mut inputs = Inputs::new();
        inputs.tensor("text_ids", [1, 0], Vec::<i64>::new())?;
        // The voice file is `[1, 512, frames]`, as the graph takes it.
        inputs.tensor(
            "voice_latents",
            [1, VOICE_DIM, length],
            frames[..length * VOICE_DIM].to_vec(),
        )?;
        inputs.tensor("latent", [1, 0, LATENT], Vec::<f32>::new())?;
        inputs.tensor("noise", [1, LATENT], vec![0f32; LATENT])?;
        inputs.conditions()?;
        inputs.empty_cache(LAYERS)?;
        let state = run(&mut self.flow, inputs.list, |_| Ok(()))?;
        self.voice = Some((id.to_string(), state));
        Ok(())
    }

    /// Plans the graphs' memory with a sentence nobody hears, so the
    /// first real one does not pay for it.
    pub fn warm(&mut self) -> Result<(), String> {
        let frames = std::cell::Cell::new(0);
        self.say(
            "Ready.",
            &Options::default(),
            &|| frames.get() >= 2,
            &mut |_| frames.set(frames.get() + 1),
        )
        .map(|_| ())
    }

    /// Makes `text` with the voice set by [`Speaker::use_voice`] (the
    /// default before one is), handing each piece of sound to `out` as it
    /// is made: mono at [`RATE`], -1 to 1. `stop` is asked before each
    /// frame.
    pub fn say(
        &mut self,
        text: &str,
        options: &Options,
        stop: &dyn Fn() -> bool,
        out: &mut dyn FnMut(&[f32]),
    ) -> Result<Said, String> {
        if self.voice.is_none() {
            self.use_voice(DEFAULT_VOICE)?;
        }
        let began = Instant::now();
        let mut said = Said::default();
        let mut noise = Noise::new(options.seed);
        let mut stretch = Stretch::new(options.rate);
        let mut trim = options.tidy.then(Trim::new);
        let mut give = |pcm: &[f32], said: &mut Said| {
            if pcm.is_empty() {
                return;
            }
            said.first.get_or_insert_with(|| began.elapsed());
            said.samples += pcm.len();
            out(pcm);
        };
        for chunk in self.chunks(text)? {
            if said.stopped {
                break;
            }
            self.say_chunk(
                &chunk,
                options,
                &mut noise,
                stop,
                &mut |pcm, said| {
                    let s = stretch.push(pcm);
                    match trim.as_mut() {
                        Some(t) => give(&t.push(&s), said),
                        None => give(&s, said),
                    }
                },
                &mut said,
            )?;
        }
        let mut rest = stretch.finish();
        if let Some(t) = trim.as_mut() {
            rest = t.push(&rest);
            rest.extend(t.finish());
        }
        give(&rest, &mut said);
        said.took = began.elapsed();
        Ok(said)
    }

    /// The ids of `text`, as the tokenizer readies and cuts it.
    pub fn ids(&self, text: &str) -> Result<Vec<u32>, String> {
        let e = self
            .tokenizer
            .encode(text, false)
            .map_err(|e| e.to_string())?;
        Ok(e.get_ids().to_vec())
    }

    /// `text` in pieces of at most [`MOST_TOKENS`], cut after a clause's
    /// end, else after a word: what Phonon is trained to say at once.
    fn chunks(&self, text: &str) -> Result<Vec<String>, String> {
        let text = text.trim();
        let e = self
            .tokenizer
            .encode(text, false)
            .map_err(|e| e.to_string())?;
        if e.get_ids().len() <= MOST_TOKENS {
            return Ok(vec![text.to_string()]);
        }
        let tokens = e.get_tokens();
        let offsets = e.get_offsets();
        let mut out = Vec::new();
        let mut from = 0usize;
        let mut first = 0usize;
        while first < tokens.len() {
            let last = (first + MOST_TOKENS).min(tokens.len());
            let cut = if last == tokens.len() {
                last
            } else {
                let clause = (first + 1..last).rev().find(|&i| {
                    tokens[i - 1].ends_with(['.', ',', ';', ':', '!', '?'])
                        && tokens[i].starts_with('▁')
                });
                let word = (first + 1..last)
                    .rev()
                    .find(|&i| tokens[i].starts_with('▁'));
                clause.or(word).unwrap_or(last)
            };
            let to = if cut == tokens.len() {
                text.len()
            } else {
                offsets[cut].0.min(text.len())
            };
            let piece = text.get(from..to).unwrap_or_default().trim();
            if !piece.is_empty() {
                out.push(piece.to_string());
            }
            from = to;
            first = cut;
        }
        Ok(out)
    }

    fn say_chunk(
        &mut self,
        text: &str,
        options: &Options,
        noise: &mut Noise,
        stop: &dyn Fn() -> bool,
        out: &mut dyn FnMut(&[f32], &mut Said),
        said: &mut Said,
    ) -> Result<(), String> {
        let ids: Vec<i64> = self.ids(text)?.into_iter().map(i64::from).collect();
        if ids.is_empty() {
            return Ok(());
        }
        let Some((_, voice)) = self.voice.as_ref() else {
            return Err("no voice".into());
        };
        let longest = ((ids.len() as f64 / 3.0 + 2.0) * FRAME_RATE).ceil() as usize;
        let after_end = if text.split_whitespace().count() <= SHORT_WORDS {
            3
        } else {
            1
        };

        let mut inputs = Inputs::new();
        inputs.tensor("text_ids", [1, ids.len()], ids)?;
        inputs.tensor("voice_latents", [1, VOICE_DIM, 0], Vec::<f32>::new())?;
        inputs.tensor("latent", [1, 0, LATENT], Vec::<f32>::new())?;
        inputs.tensor("noise", [1, LATENT], vec![0f32; LATENT])?;
        inputs.conditions()?;
        for (name, value) in voice {
            inputs
                .list
                .push((Cow::Owned(name.clone()), SessionInputValue::from(value)));
        }
        let mut state = run(&mut self.flow, inputs.list, |_| Ok(()))?;

        let mut codec: State = vec![("past_offset".to_string(), tensor([1], vec![0i64])?)];
        for name in past_names("past_key_values", MIMI_LAYERS) {
            codec.push((name, tensor([1, HEADS, 0, HEAD_DIM], Vec::<f32>::new())?));
        }
        for (name, shape) in CONV {
            codec.push((
                name.to_string(),
                tensor(shape, vec![0f32; shape.iter().product()])?,
            ));
        }

        // NaN is the graph's sign for the first frame, which has no latent
        // before it.
        let mut latent: DynValue = tensor([1, 1, LATENT], vec![f32::NAN; LATENT])?;
        let none_text: DynValue = tensor([1, 0], Vec::<i64>::new())?;
        let none_voice: DynValue = tensor([1, VOICE_DIM, 0], Vec::<f32>::new())?;
        let speakers: DynValue = tensor([1], vec![1i64])?;
        let delta: DynValue = tensor([1], vec![0f32])?;
        let scale = options.temperature.max(0.0).sqrt();
        let mut countdown: Option<usize> = None;
        for _ in 0..longest {
            if stop() {
                said.stopped = true;
                break;
            }
            let mut inputs: Vec<(Cow<str>, SessionInputValue)> = vec![
                (Cow::Borrowed("text_ids"), (&none_text).into()),
                (Cow::Borrowed("voice_latents"), (&none_voice).into()),
                (Cow::Borrowed("latent"), latent.into()),
                (
                    Cow::Borrowed("noise"),
                    tensor([1, LATENT], noise.take(LATENT, scale))?.into(),
                ),
                (Cow::Borrowed("num_speakers"), (&speakers).into()),
                (Cow::Borrowed("duration_delta"), (&delta).into()),
            ];
            inputs.extend(state.into_iter().map(|(n, v)| (Cow::Owned(n), v.into())));
            let mut eos = 0f32;
            let mut next = None;
            state = run(&mut self.flow, inputs, |o| {
                let (_, e) = o["eos_logit"]
                    .try_extract_tensor::<f32>()
                    .map_err(|e| e.to_string())?;
                eos = e.first().copied().unwrap_or(0.0);
                next = o.remove("latent_out");
                Ok(())
            })?;
            latent = next.ok_or("the flow model made no latent")?;

            let mut inputs: Vec<(Cow<str>, SessionInputValue)> =
                vec![(Cow::Borrowed("latent"), (&latent).into())];
            inputs.extend(codec.into_iter().map(|(n, v)| (Cow::Owned(n), v.into())));
            let mut pcm = Vec::new();
            codec = run(&mut self.mimi, inputs, |o| {
                let (_, a) = o["audio"]
                    .try_extract_tensor::<f32>()
                    .map_err(|e| e.to_string())?;
                pcm.extend_from_slice(a);
                Ok(())
            })?;
            said.frames += 1;
            out(&pcm, said);

            if countdown.is_none() && eos > EOS {
                countdown = Some(after_end);
            }
            if let Some(c) = countdown.as_mut() {
                if *c == 0 {
                    break;
                }
                *c -= 1;
            }
        }
        Ok(())
    }
}

/// Inputs being gathered for a run.
struct Inputs<'v> {
    list: Vec<(Cow<'static, str>, SessionInputValue<'v>)>,
}

impl<'v> Inputs<'v> {
    fn new() -> Self {
        Inputs { list: Vec::new() }
    }

    fn tensor<T, const N: usize>(
        &mut self,
        name: &'static str,
        shape: [usize; N],
        data: Vec<T>,
    ) -> Result<(), String>
    where
        T: ort::value::PrimitiveTensorElementType + std::fmt::Debug + Clone + 'static,
    {
        self.list
            .push((Cow::Borrowed(name), tensor(shape, data)?.into()));
        Ok(())
    }

    /// The two conditions the checkpoint takes, at the values Gradium's
    /// runtime uses.
    fn conditions(&mut self) -> Result<(), String> {
        self.tensor("num_speakers", [1], vec![1i64])?;
        self.tensor("duration_delta", [1], vec![0f32])
    }

    fn empty_cache(&mut self, layers: usize) -> Result<(), String> {
        for name in past_names("past_key_values", layers) {
            self.list.push((
                Cow::Owned(name),
                tensor([1, HEADS, 0, HEAD_DIM], Vec::<f32>::new())?.into(),
            ));
        }
        Ok(())
    }
}

fn tensor<T, const N: usize>(shape: [usize; N], data: Vec<T>) -> Result<DynValue, String>
where
    T: ort::value::PrimitiveTensorElementType + std::fmt::Debug + Clone + 'static,
{
    Tensor::from_array((shape, data))
        .map(|t| t.into_dyn())
        .map_err(|e| e.to_string())
}

fn past_names(prefix: &str, layers: usize) -> Vec<String> {
    (0..layers)
        .flat_map(|i| ["key", "value"].map(|k| format!("{prefix}.{i}.{k}")))
        .collect()
}

/// The input name an output goes back in under: `present.0.key` as
/// `past_key_values.0.key`, `present_conv.up0` as `past_conv.up0`.
fn fed_back(output: &str) -> Option<String> {
    if let Some(rest) = output.strip_prefix("present.") {
        Some(format!("past_key_values.{rest}"))
    } else {
        output
            .strip_prefix("present_")
            .map(|rest| format!("past_{rest}"))
    }
}

/// Runs `session` and gives back the state it hands on, renamed to go
/// back in, after `read` has taken what else it needs.
fn run(
    session: &mut Session,
    inputs: Vec<(Cow<str>, SessionInputValue)>,
    read: impl FnOnce(&mut ort::session::SessionOutputs) -> Result<(), String>,
) -> Result<State, String> {
    let mut out = session.run(inputs).map_err(|e| e.to_string())?;
    read(&mut out)?;
    let names: Vec<String> = out.keys().map(|k| k.to_string()).collect();
    let mut state = Vec::new();
    for name in names {
        if let Some(back) = fed_back(&name) {
            if let Some(v) = out.remove(&name) {
                state.push((back, v));
            }
        }
    }
    Ok(state)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn outputs_go_back_in_under_their_input_names() {
        assert_eq!(
            fed_back("present.3.value").as_deref(),
            Some("past_key_values.3.value")
        );
        assert_eq!(
            fed_back("present_conv.up0.res0.conv1").as_deref(),
            Some("past_conv.up0.res0.conv1")
        );
        assert_eq!(fed_back("present_offset").as_deref(), Some("past_offset"));
        assert_eq!(fed_back("audio"), None);
        assert_eq!(fed_back("latent_out"), None);
    }

    #[test]
    fn the_download_is_pinned_and_about_160_mb() {
        assert!((150_000_000..175_000_000).contains(&download_size()));
        for f in GRAPHS.files.iter().chain(TOKENIZER.files) {
            assert_eq!(f.sha256.len(), 64, "{}", f.name);
        }
        for v in VOICES {
            assert!(
                GRAPHS
                    .files
                    .iter()
                    .any(|f| f.name == format!("voices/{}.bin", v.id)),
                "{} is offered but not fetched",
                v.name
            );
        }
        assert_eq!(voice(None).id, DEFAULT_VOICE);
        assert_eq!(voice(Some("nope")).id, DEFAULT_VOICE);
        assert_eq!(voice(Some("YyKcxPG7iIgS3jsK")).name, "Hugh");
        assert_eq!(VOICES[0].id, DEFAULT_VOICE);
    }

    /// Where a test finds the model and the runtime, or None to skip.
    fn here() -> Option<(Environment, PathBuf)> {
        let var = |k: &str| std::env::var(k).ok().map(PathBuf::from);
        let ort_dir = var("HORADRIC_ORT_DIR")
            .or_else(|| parakeet::runtime_dir().and_then(|d| d.parent().map(Path::to_path_buf)))?;
        let model = var("HORADRIC_PHONON_DIR").unwrap_or_else(|| {
            PathBuf::from(std::env::var("APPDATA").unwrap_or_default())
                .join("Horadric-dev\\models")
                .join(FOLDER)
        });
        if !model.join("onnx/flow_lm.onnx").is_file() {
            eprintln!("no model at {}", model.display());
            return None;
        }
        Some((parakeet::runtime_from(&ort_dir).ok()?, model))
    }

    /// The token ids Gradium's tokenizer gives in Python (`tokenizers`
    /// 0.23.3 on tokenizer.5.0.0.json), which the model was trained on.
    /// Run by hand with the model fetched: `HORADRIC_ORT_DIR`,
    /// `HORADRIC_PHONON_DIR`, then
    /// `cargo test -p horadric-memory --lib phonon -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn the_tokenizer_matches_the_reference() {
        let Some((env, dir)) = here() else { return };
        let s = Speaker::load_with(&env, &dir).unwrap();
        assert_eq!(
            s.ids("Hello! How can I help you today?").unwrap(),
            [3248, 1367, 1061, 708, 666, 894, 669, 976, 691]
        );
        assert_eq!(
            s.ids("Your balance is $1,234.56 as of 3 PM.").unwrap(),
            [
                2081, 959, 3149, 677, 1403, 748, 661, 769, 873, 924, 663, 856, 978, 736, 672, 660,
                873, 949, 1283, 663
            ]
        );
        // A capital first and a full stop last, as the normalizer adds.
        assert_eq!(s.ids("on it").unwrap(), [1839, 675, 663]);
        assert_eq!(
            s.ids(
                "I opened linkedin dot com \u{2014} and \u{201c}quoted\u{201d} words\u{2026} done"
            )
            .unwrap(),
            [
                666, 1145, 678, 1959, 678, 765, 699, 674, 865, 670, 660, 3915, 2182, 1537, 678,
                3915, 1678, 663, 1004, 663
            ]
        );
        assert_eq!(s.ids("Okay.").unwrap(), [1039, 663]);
    }

    /// Without noise the take is fixed, and matches the one the Python
    /// reference made from the same graphs: 38 frames, the same loudness
    /// and the same first samples of the second frame.
    #[test]
    #[ignore]
    fn a_take_without_noise_matches_the_reference() {
        let Some((env, dir)) = here() else { return };
        let mut s = Speaker::load_with(&env, &dir).unwrap();
        // The reference was made in Hadley's voice, the default then.
        s.use_voice("bXwrkHhURL1VFJdG").unwrap();
        let mut pcm = Vec::new();
        let options = Options {
            temperature: 0.0,
            tidy: false,
            ..Options::default()
        };
        let said = s
            .say(
                "Hello! How can I help you today?",
                &options,
                &|| false,
                &mut |p| pcm.extend_from_slice(p),
            )
            .unwrap();
        assert_eq!(said.frames, 38);
        assert_eq!(pcm.len(), 38 * 1920);
        let rms = (pcm.iter().map(|x| x * x).sum::<f32>() / pcm.len() as f32).sqrt();
        assert!((rms - 0.055_992).abs() < 0.001, "{rms}");
        let reference = [
            -9.3678e-05f32,
            -9.3128e-05,
            -9.3546e-05,
            -9.3274e-05,
            -9.1175e-05,
        ];
        for (a, b) in pcm[1920..1925].iter().zip(reference) {
            assert!((a - b).abs() < 1e-6, "{a} against {b}");
        }
        eprintln!(
            "first audio {:?}, {:.1} times real time",
            said.first,
            said.speed()
        );
    }

    #[test]
    #[ignore]
    fn the_same_seed_makes_the_same_take_and_a_stop_cuts_it() {
        let Some((env, dir)) = here() else { return };
        let mut s = Speaker::load_with(&env, &dir).unwrap();
        let options = Options {
            seed: Some(7),
            tidy: false,
            ..Options::default()
        };
        let take = |s: &mut Speaker| {
            let mut pcm = Vec::new();
            s.say(
                "The same seed, the same take.",
                &options,
                &|| false,
                &mut |p| pcm.extend_from_slice(p),
            )
            .unwrap();
            pcm
        };
        let (a, b) = (take(&mut s), take(&mut s));
        assert_eq!(a, b);
        let frames = std::cell::Cell::new(0);
        let said = s
            .say(
                "This is cut off after three frames.",
                &options,
                &|| frames.get() >= 3,
                &mut |_| frames.set(frames.get() + 1),
            )
            .unwrap();
        assert!(said.stopped);
        assert_eq!(said.frames, 3);
    }
}
