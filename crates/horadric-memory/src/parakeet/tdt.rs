//! Greedy decoding of a Token and Duration Transducer, as NeMo's
//! `GreedyTDTInfer` and parakeet-rs do it: at each encoder frame the joint
//! names a token and how many frames to skip, so silence costs one step
//! per stretch instead of one per frame.

use std::path::Path;

/// The most tokens one frame may give before the decoder moves on anyway,
/// NeMo's `max_symbols`: a joint stuck on one frame would loop forever.
const MOST_A_FRAME: usize = 10;

/// One step of the decoder and joint network.
pub trait Joint {
    /// The joint's output at encoder frame `frame` with `last` the token
    /// before: the vocabulary's scores then the durations'.
    fn step(&mut self, frame: usize, last: u32) -> Result<Vec<f32>, String>;
    /// The last step's token was kept: its decoder state goes on.
    fn keep(&mut self);
}

/// The tokens heard in `frames` encoder frames. `vocab` scores come
/// first in each output, `blank` among them.
pub fn greedy(
    joint: &mut impl Joint,
    frames: usize,
    vocab: usize,
    blank: u32,
) -> Result<Vec<u32>, String> {
    let mut tokens = Vec::new();
    let mut t = 0;
    let mut here = 0;
    while t < frames {
        let last = tokens.last().copied().unwrap_or(blank);
        let out = joint.step(t, last)?;
        let (token, skip) = pick(&out, vocab);
        if token != blank {
            joint.keep();
            tokens.push(token);
            here += 1;
        }
        if skip > 0 {
            t += skip;
            here = 0;
        } else if token == blank || here >= MOST_A_FRAME {
            t += 1;
            here = 0;
        }
    }
    Ok(tokens)
}

/// The best token and the best duration in one joint output. The
/// durations Parakeet was trained with are 0 to 4, so the index is the
/// duration.
fn pick(out: &[f32], vocab: usize) -> (u32, usize) {
    let argmax = |v: &[f32]| {
        v.iter()
            .enumerate()
            .fold((0, f32::NEG_INFINITY), |best, (i, &x)| {
                if x > best.1 {
                    (i, x)
                } else {
                    best
                }
            })
            .0
    };
    let (tokens, durations) = out.split_at(vocab.min(out.len()));
    let skip = if durations.is_empty() {
        0
    } else {
        argmax(durations)
    };
    (argmax(tokens) as u32, skip)
}

/// The model's word pieces, by id.
pub struct Vocab {
    pieces: Vec<String>,
    pub blank: u32,
}

impl Vocab {
    /// `vocab.txt` as the export writes it: a piece and its id a line,
    /// `▁` where a word starts.
    pub fn load(path: &Path) -> Result<Vocab, String> {
        let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        Vocab::parse(&text)
    }

    pub fn parse(text: &str) -> Result<Vocab, String> {
        let mut pieces = Vec::new();
        for line in text.lines().filter(|l| !l.is_empty()) {
            let (piece, id) = line
                .rsplit_once(' ')
                .ok_or_else(|| format!("a vocabulary line without an id: {line}"))?;
            let id: usize = id.parse().map_err(|_| format!("a bad id in: {line}"))?;
            if pieces.len() <= id {
                pieces.resize(id + 1, String::new());
            }
            pieces[id] = piece.replace('\u{2581}', " ");
        }
        let blank = pieces
            .iter()
            .position(|p| p == "<blk>")
            .unwrap_or(pieces.len().saturating_sub(1)) as u32;
        Ok(Vocab { pieces, blank })
    }

    pub fn len(&self) -> usize {
        self.pieces.len()
    }

    pub fn is_empty(&self) -> bool {
        self.pieces.is_empty()
    }

    /// The text of `tokens`, special tokens left out.
    pub fn text(&self, tokens: &[u32]) -> String {
        let mut out = String::new();
        for &t in tokens {
            let Some(p) = self.pieces.get(t as usize) else {
                continue;
            };
            if p.starts_with("<|") || matches!(p.as_str(), "<unk>" | "<pad>" | "<blk>") {
                continue;
            }
            out.push_str(p);
        }
        out.trim().to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A joint that answers from a script: each call gives the next
    /// output, and says which frame and token it was asked with.
    struct Script {
        outputs: Vec<Vec<f32>>,
        asked: Vec<(usize, u32)>,
        kept: usize,
    }

    impl Joint for Script {
        fn step(&mut self, frame: usize, last: u32) -> Result<Vec<f32>, String> {
            self.asked.push((frame, last));
            Ok(self.outputs.remove(0))
        }
        fn keep(&mut self) {
            self.kept += 1;
        }
    }

    /// An output for a vocabulary of four with blank 3, scoring `token`
    /// and duration `skip` highest of five.
    fn out(token: usize, skip: usize) -> Vec<f32> {
        let mut v = vec![0.0; 4 + 5];
        v[token] = 5.0;
        v[4 + skip] = 5.0;
        v
    }

    #[test]
    fn tokens_and_durations_walk_the_frames() {
        let mut joint = Script {
            outputs: vec![
                out(3, 2), // blank, skip two frames
                out(0, 0), // a token, stay on frame 2
                out(1, 1), // another, move on one
                out(3, 0), // blank at frame 3: move on one
                out(2, 4), // frame 4: a token, skip past the end
            ],
            asked: Vec::new(),
            kept: 0,
        };
        let tokens = greedy(&mut joint, 6, 4, 3).unwrap();
        assert_eq!(tokens, vec![0, 1, 2]);
        assert_eq!(joint.asked, vec![(0, 3), (2, 3), (2, 0), (3, 1), (4, 1)]);
        assert_eq!(joint.kept, 3);
        assert!(joint.outputs.is_empty());
    }

    #[test]
    fn a_frame_gives_at_most_ten_tokens() {
        let mut joint = Script {
            outputs: (0..11).map(|_| out(1, 0)).chain([out(3, 0)]).collect(),
            asked: Vec::new(),
            kept: 0,
        };
        let tokens = greedy(&mut joint, 2, 4, 3).unwrap();
        assert_eq!(tokens.len(), 11);
        assert!(joint.asked[..10].iter().all(|a| a.0 == 0));
        assert_eq!(joint.asked[10].0, 1);
    }

    #[test]
    fn the_vocabulary_spells_words() {
        let v = Vocab::parse(
            "<unk> 0\n\u{2581}Hel 1\nlo 2\n\u{2581}world 3\n. 4\n<|endoftext|> 5\n<blk> 6\n",
        )
        .unwrap();
        assert_eq!(v.blank, 6);
        assert_eq!(v.len(), 7);
        assert_eq!(v.text(&[1, 2, 3, 4, 5]), "Hello world.");
    }
}
