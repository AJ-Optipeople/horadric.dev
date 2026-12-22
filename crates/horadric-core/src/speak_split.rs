//! The pure side of the Hireling's voice (docs/plan/skydive.md step 9):
//! streamed reply text cut into sentences the moment each is complete,
//! cleaned for the ear, the voice for each picked by its language, and
//! the WAV Windows' speech synthesis hands back read. The speaking itself
//! is `voice` in `horadric-ui`.

use serde::{Deserialize, Serialize};

/// How many words of one reply are spoken, in whole sentences: some forty
/// seconds, room for real talk, while a wall of text nobody asked to hear
/// is left on screen. A reply marked [`ALOUD`] is spoken to its end.
pub const MOST: usize = 100;

/// Begins a sentence of a text the human asked to have read out, which has
/// no [`MOST`]. In the text itself, since that is all that passes from the
/// talker to the voice, and a character with no shape and no sound, since
/// the orb shows the same text.
pub const ALOUD: char = '\u{2063}';

/// A sentence with no end in sight is cut at a comma once this long, so a
/// run-on first sentence does not hold the voice back.
const LONG: usize = 200;

/// Inline code longer than this is not read out at all.
const CODE_LONGEST: usize = 24;

/// Words that end in a full stop without ending the sentence, when the
/// next word starts with a capital ("Dr. Smith"). Lower case next words
/// are never a new sentence, so most abbreviations need no entry.
const ABBREVIATIONS: &[&str] = &[
    "mr", "mrs", "ms", "dr", "prof", "st", "vs", "e.g", "i.e", "cf", "fig", "nr", "ca", "f.eks",
    "bl.a", "dvs", "jf", "kl", "evt", "mht", "pkt", "hr",
];

/// Streamed reply text in, whole sentences out as soon as each is known
/// to have ended.
#[derive(Debug)]
pub struct Feed {
    /// Text not spoken or dropped yet.
    rest: String,
    /// `rest` begins a line, so list marks and fences are looked for.
    line_start: bool,
    /// Inside a fenced code block, which is never read out.
    fence: bool,
    /// Words given out so far, up to [`MOST`].
    said: usize,
    /// A sentence went past [`MOST`]: none after it is spoken either, so
    /// no short one is heard out of its place.
    full: bool,
    /// The human asked to hear this one whole, see [`ALOUD`].
    aloud: bool,
    /// Stopped by the human: the rest of this reply is dropped.
    hushed: bool,
}

impl Default for Feed {
    fn default() -> Self {
        Self {
            rest: String::new(),
            line_start: true,
            fence: false,
            said: 0,
            full: false,
            aloud: false,
            hushed: false,
        }
    }
}

impl Feed {
    pub fn new() -> Self {
        Self::default()
    }

    /// Takes the next piece of the reply, and gives the sentences it
    /// completed, cleaned for speech.
    pub fn push(&mut self, chunk: &str) -> Vec<String> {
        if self.hushed {
            return Vec::new();
        }
        self.aloud |= chunk.contains(ALOUD);
        self.rest.extend(chunk.chars().filter(|&c| c != ALOUD));
        self.cut(false)
    }

    /// The reply is over: what is left is spoken as a last sentence, and
    /// the next push begins a new reply.
    pub fn finish(&mut self) -> Vec<String> {
        let out = if self.hushed {
            Vec::new()
        } else {
            self.cut(true)
        };
        *self = Self::new();
        out
    }

    /// What is held is taken as complete, the reply's count kept: for a
    /// stream paused just after a full stop, whose next word may be long
    /// in coming.
    pub fn flush(&mut self) -> Vec<String> {
        if self.hushed || self.fence {
            return Vec::new();
        }
        self.cut(true)
    }

    /// Drops the rest of this reply, so a voice the human cut off does not
    /// pick up again at the next sentence that streams in.
    pub fn hush(&mut self) {
        self.hushed = true;
        self.rest.clear();
    }

    /// Whether the text held ends as a sentence would, so a pause in the
    /// stream likely means the reply is over rather than held mid thought.
    pub fn ends_sentence(&self) -> bool {
        let t = self.rest.trim_end();
        !self.fence && t.ends_with(['.', '!', '?', '…', ':'])
    }

    /// Nothing held and nothing said: no reply is under way.
    pub fn is_idle(&self) -> bool {
        self.rest.trim().is_empty() && self.said == 0 && !self.hushed
    }

    fn cut(&mut self, done: bool) -> Vec<String> {
        let mut out = Vec::new();
        while let Some((text, used, line_end)) = self.next(done) {
            self.rest.drain(..used);
            self.line_start = line_end;
            if self.full && !self.aloud {
                continue;
            }
            if let Some(s) = text.as_deref().and_then(clean) {
                let words = s.split_whitespace().count();
                // The first is always heard: silence is no answer.
                self.full = self.said > 0 && self.said + words > MOST;
                if self.full && !self.aloud {
                    // So little said that this one is overlong by itself:
                    // "Sure." and then silence is no answer either.
                    if self.said < MOST / 2 {
                        out.push(shortened(&s, MOST - self.said));
                        self.said = MOST;
                    }
                    continue;
                }
                self.said += words;
                out.push(s);
            }
        }
        if self.full && !self.aloud && !done {
            // Nothing more of this reply is spoken; holding it is waste.
            self.rest.clear();
        }
        out
    }

    /// The next piece to take off the front of `rest`: its text to speak
    /// (None to drop it), how many bytes it uses, and whether it ends a
    /// line. None while too little has arrived to know.
    fn next(&mut self, done: bool) -> Option<(Option<String>, usize, bool)> {
        let rest = &self.rest;
        if rest.is_empty() {
            return None;
        }
        let nl = rest.find('\n');
        let line_len = nl.unwrap_or(rest.len());
        let whole_line = nl.is_some() || done;
        let used_line = nl.map_or(rest.len(), |i| i + 1);
        let line = &rest[..line_len];
        if self.fence {
            if !whole_line {
                return None;
            }
            if fence_mark(line.trim_start()) {
                self.fence = false;
            }
            return Some((None, used_line, true));
        }
        let mut skip = 0;
        if self.line_start {
            let t = line.trim_start();
            if !whole_line && undecided(t) {
                return None;
            }
            if fence_mark(t) {
                if !whole_line {
                    return None;
                }
                self.fence = true;
                return Some((None, used_line, true));
            }
            if t.starts_with('|') || t.starts_with('#') {
                // A table row or a heading: a label for the eye, not speech.
                if !whole_line {
                    return None;
                }
                return Some((None, used_line, true));
            }
            skip = line_len - t.len() + list_mark(t);
        }
        let body = &line[skip..];
        match sentence_end(body, whole_line) {
            Some(end) => {
                let after = &body[end..];
                let spaces = after.len() - after.trim_start_matches([' ', '\t']).len();
                let mut used = skip + end + spaces;
                let line_end = used == line_len && whole_line;
                if line_end {
                    used = used_line;
                }
                Some((Some(body[..end].to_string()), used, line_end))
            }
            None if whole_line => Some((Some(body.to_string()), used_line, true)),
            None => {
                let comma = long_cut(body)?;
                Some((Some(body[..comma].to_string()), skip + comma + 1, false))
            }
        }
    }
}

/// Whether a line opens or closes a fenced code block.
fn fence_mark(t: &str) -> bool {
    t.starts_with("```") || t.starts_with("~~~")
}

/// Whether the start of a line is too short to tell a list mark, a fence
/// or a heading from text.
fn undecided(t: &str) -> bool {
    t.is_empty()
        || (t.len() < 3 && t.chars().all(|c| c == '`' || c == '~'))
        || t.chars().all(|c| c.is_ascii_digit())
        || matches!(t, "-" | "*" | "+" | ">")
}

/// The bytes a list mark or quote mark takes at the start of `t`.
fn list_mark(t: &str) -> usize {
    for mark in ["- ", "* ", "+ ", "> "] {
        if let Some(rest) = t.strip_prefix(mark) {
            // "- [ ] task" and "- [x] task".
            let box_len = if rest.starts_with("[ ] ") || rest.starts_with("[x] ") {
                4
            } else {
                0
            };
            return mark.len() + box_len;
        }
    }
    let digits = t.len() - t.trim_start_matches(|c: char| c.is_ascii_digit()).len();
    if digits > 0 && digits < 4 {
        let after = &t[digits..];
        if after.starts_with(". ") || after.starts_with(") ") {
            return digits + 2;
        }
    }
    0
}

/// Where the first sentence in `body` ends, in bytes, just after its
/// closing punctuation. None when there is none yet, or when what follows
/// the last full stop has not arrived to tell.
fn sentence_end(body: &str, whole_line: bool) -> Option<usize> {
    let b: Vec<(usize, char)> = body.char_indices().collect();
    let at = |j: usize| b.get(j).map_or(body.len(), |&(i, _)| i);
    let mut code = false;
    let mut i = 0;
    while i < b.len() {
        let c = b[i].1;
        if c == '`' {
            code = !code;
            i += 1;
            continue;
        }
        if code || !matches!(c, '.' | '!' | '?' | '…') {
            i += 1;
            continue;
        }
        let mut j = i + 1;
        while j < b.len()
            && matches!(
                b[j].1,
                '.' | '!' | '?' | '…' | '"' | '\'' | '”' | '’' | ')' | ']' | '*' | '_'
            )
        {
            j += 1;
        }
        let mut k = j;
        while k < b.len() && matches!(b[k].1, ' ' | '\t') {
            k += 1;
        }
        if k == b.len() {
            // Nothing seen after it yet: the end only if the line is whole.
            return whole_line.then(|| at(j));
        }
        if k == j {
            // "3.5", "voice.rs", "v1.2": no space, no end.
            i = j;
            continue;
        }
        let next = b[k].1;
        let word = body[..b[i].0]
            .rsplit([' ', '\t', '(', '"'])
            .next()
            .unwrap_or_default();
        if next.is_lowercase() || (c == '.' && j == i + 1 && abbreviation(word)) {
            i = j;
            continue;
        }
        return Some(at(j));
    }
    None
}

fn abbreviation(word: &str) -> bool {
    let w = word.to_lowercase();
    ABBREVIATIONS.contains(&w.as_str())
        || (word.chars().count() == 1 && word.chars().all(|c| c.is_uppercase()))
}

/// Words a clause begins with, so a sentence can stop before one.
const CLAUSES: &[&str] = &[
    "and", "but", "or", "because", "so", "which", "while", "og", "men", "eller", "fordi", "så",
    "mens",
];

/// `s` cut to at most `most` words, at the last comma or clause that
/// leaves at least half of them, else at the last word there is room for.
/// Ended with a full stop, so the voice lands rather than hangs.
fn shortened(s: &str, most: usize) -> String {
    let words: Vec<&str> = s.split_whitespace().collect();
    let most = most.min(words.len());
    let at = (most.div_ceil(2).max(1)..=most)
        .rev()
        .find(|&n| {
            words[n - 1].ends_with([',', ';', ':'])
                || (words.get(n)).is_some_and(|w| CLAUSES.contains(&w.to_lowercase().as_str()))
        })
        .unwrap_or(most);
    let cut = words[..at].join(" ");
    format!("{}.", cut.trim_end_matches([',', ';', ':', '.']))
}

/// Where to cut a sentence that runs on past [`LONG`]: its last comma
/// outside code. None while it is shorter or has none.
fn long_cut(body: &str) -> Option<usize> {
    if body.len() < LONG {
        return None;
    }
    let mut code = false;
    let mut last = None;
    for (i, c) in body.char_indices() {
        match c {
            '`' => code = !code,
            ',' | ';' if !code && body[i + 1..].starts_with(' ') => last = Some(i + 1),
            _ => {}
        }
    }
    last
}

/// A sentence as it should be heard: markdown marks gone, links read as
/// their text, URLs as their host, paths as their last part, long code
/// dropped. None when nothing is left worth saying.
pub fn clean(raw: &str) -> Option<String> {
    let mut out = String::new();
    let mut rest = raw;
    while !rest.is_empty() {
        if let Some(after) = rest.strip_prefix('`') {
            let ticks = 1 + after.len() - after.trim_start_matches('`').len();
            let inner = &rest[ticks..];
            let close = "`".repeat(ticks);
            match inner.find(&close) {
                Some(end) => {
                    out.push_str(&say_code(inner[..end].trim()));
                    rest = &inner[end + ticks..];
                }
                None => rest = inner,
            }
            continue;
        }
        if let Some(after) = rest.strip_prefix('[') {
            if let Some(close) = after.find("](") {
                if let Some(paren) = after[close + 2..].find(')') {
                    out.push_str(&after[..close]);
                    rest = &after[close + 2 + paren + 1..];
                    continue;
                }
            }
        }
        let c = rest.chars().next().unwrap_or(' ');
        if c.is_whitespace() {
            out.push(' ');
            rest = &rest[c.len_utf8()..];
            continue;
        }
        let word_len = rest
            .find(|c: char| c.is_whitespace() || c == '`' || c == '[')
            .unwrap_or(rest.len())
            .max(c.len_utf8());
        out.push_str(&say_word(&rest[..word_len]));
        rest = &rest[word_len..];
    }
    let spoken: String = out
        .chars()
        .filter(|&c| c.is_alphanumeric() || (c as u32) < 0x2190)
        .map(|c| match c {
            '*' | '_' | '~' | '#' => ' ',
            c => c,
        })
        .collect();
    let spoken = spoken.split_whitespace().collect::<Vec<_>>().join(" ");
    spoken.chars().any(char::is_alphanumeric).then_some(spoken)
}

/// Inline code as heard: a path as its file, `a::b::c` as `c`, a call as
/// its name, and anything still long as nothing.
fn say_code(code: &str) -> String {
    if let Some(short) = short_path(code) {
        return short.to_string();
    }
    let name = code.rsplit("::").next().unwrap_or(code);
    let name = name.split('(').next().unwrap_or(name);
    if name.len() > CODE_LONGEST || name.contains([' ', '=', '{', ';', '<']) {
        String::new()
    } else {
        name.to_string()
    }
}

/// A word as heard: a URL as its host, a path as its last part.
fn say_word(word: &str) -> String {
    let core = word.trim_end_matches(['.', ',', ';', ':', '!', '?', ')', '"']);
    let tail = &word[core.len()..];
    let lead = core.len() - core.trim_start_matches(['(', '"']).len();
    let (open, core) = core.split_at(lead);
    for scheme in ["https://", "http://"] {
        if let Some(rest) = core.strip_prefix(scheme) {
            let host = rest.split(['/', '?', '#']).next().unwrap_or(rest);
            let host = host.strip_prefix("www.").unwrap_or(host);
            return format!("{open}{host}{tail}");
        }
    }
    match short_path(core) {
        Some(short) => format!("{open}{short}{tail}"),
        None => word.to_string(),
    }
}

/// The last part of a path, None for text that is not one. "and/or" is
/// not a path: two parts, neither with a dot, are taken as words.
fn short_path(s: &str) -> Option<&str> {
    if s.contains(' ') || !s.contains(['/', '\\']) {
        return None;
    }
    let parts: Vec<&str> = s.split(['/', '\\']).filter(|p| !p.is_empty()).collect();
    let last = *parts.last()?;
    let rooted = s.starts_with(['/', '\\', '.', '~']) || s.get(1..3) == Some(":\\");
    (parts.len() >= 3 || last.contains('.') || rooted).then_some(last)
}

/// The language a sentence is in, of the two the Hireling speaks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lang {
    English,
    Danish,
}

impl Lang {
    /// The start of a BCP 47 tag in this language, as Windows names a
    /// voice's ("en-US", "da-DK").
    pub fn code(self) -> &'static str {
        match self {
            Lang::English => "en",
            Lang::Danish => "da",
        }
    }
}

const DANISH: &[&str] = &[
    "og", "jeg", "det", "er", "ikke", "på", "til", "med", "har", "kan", "du", "vi", "den", "som",
    "af", "skal", "var", "blev", "nu", "her", "så", "hvad", "hvor", "gjort", "klar", "en", "et",
    "mig", "dig", "der", "også", "lige", "færdig", "lukket", "åbnet", "fejl",
];

const ENGLISH: &[&str] = &[
    "the", "is", "and", "to", "of", "it", "you", "on", "done", "was", "for", "this", "that",
    "with", "a", "i", "are", "have", "can", "not", "in", "be", "has", "what", "where", "now",
    "here", "opened", "closed", "ready",
];

/// Danish if it has æ, ø or å, or more Danish small words than English
/// ones. English otherwise, which is also what a tie gets. A Danish name
/// in an English sentence ("Søren asked for it") stays English: its
/// letters lose to two more English small words than Danish ones.
pub fn language(text: &str) -> Lang {
    let letters = text.contains(['æ', 'ø', 'å', 'Æ', 'Ø', 'Å']);
    let (mut da, mut en) = (0, 0);
    for w in text.split(|c: char| !c.is_alphabetic()) {
        let w = w.to_lowercase();
        da += DANISH.contains(&w.as_str()) as usize;
        en += ENGLISH.contains(&w.as_str()) as usize;
    }
    let danish = if letters { en < da + 2 } else { da > en };
    if danish {
        Lang::Danish
    } else {
        Lang::English
    }
}

/// An installed voice as the choice needs it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VoiceInfo {
    pub id: String,
    /// Its BCP 47 tag, "en-US".
    pub language: String,
}

impl VoiceInfo {
    fn speaks(&self, lang: Lang) -> bool {
        self.language.to_lowercase().starts_with(lang.code())
    }
}

/// The voice for text in `lang`: the one picked in Settings if it speaks
/// it, else Windows' default if it does, else any that does. With none
/// that does, the picked one, then the default, so something is heard.
pub fn choose<'a>(
    voices: &'a [VoiceInfo],
    default: Option<&str>,
    picked: Option<&str>,
    lang: Lang,
) -> Option<&'a VoiceInfo> {
    let by_id = |id: Option<&str>| id.and_then(|id| voices.iter().find(|v| v.id == id));
    let picked = by_id(picked);
    let default = by_id(default);
    picked
        .filter(|v| v.speaks(lang))
        .or(default.filter(|v| v.speaks(lang)))
        .or_else(|| voices.iter().find(|v| v.speaks(lang)))
        .or(picked)
        .or(default)
        .or(voices.first())
}

/// What makes the voice: Phonon, the neural model run here, or Windows'
/// own speech synthesis.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Engine {
    /// Phonon once its model is here and it keeps up on this machine,
    /// Windows until then and for what Phonon cannot say.
    #[default]
    Auto,
    /// Phonon whenever its model is here, however slow.
    Phonon,
    Windows,
}

impl Engine {
    pub const ALL: [Engine; 3] = [Engine::Auto, Engine::Phonon, Engine::Windows];

    pub fn is_auto(&self) -> bool {
        *self == Engine::Auto
    }

    pub fn label(self) -> &'static str {
        match self {
            Engine::Auto => "Automatic",
            Engine::Phonon => "Phonon",
            Engine::Windows => "Windows",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Engine::Auto => "auto",
            Engine::Phonon => "phonon",
            Engine::Windows => "windows",
        }
    }

    pub fn from_name(name: &str) -> Option<Engine> {
        Engine::ALL.into_iter().find(|e| e.name() == name)
    }
}

/// Phonon renders slower than this many times real time on this machine,
/// "Automatic" speaks with Windows: a voice that has to wait on itself
/// stutters, and one that barely keeps up takes the CPU from the rest.
pub const KEEPS_UP: f64 = 1.5;

/// Whether Phonon says a sentence in `lang`: it speaks English only, so
/// Danish goes to Windows, and nothing goes to it before it is `ready`
/// (fetched and loaded). `speed` is how many times real time it renders
/// here, once measured.
pub fn natural(engine: Engine, lang: Lang, ready: bool, speed: Option<f64>) -> bool {
    lang == Lang::English
        && ready
        && match engine {
            Engine::Auto => speed.is_none_or(|s| s >= KEEPS_UP),
            Engine::Phonon => true,
            Engine::Windows => false,
        }
}

/// The voice settings, kept with the rest in the saved state.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct VoiceSetting {
    /// Replies are spoken. Off by the switch on the orb.
    pub on: bool,
    /// The voice picked, by Windows' id for it. None follows Windows'
    /// default, and the language of each sentence either way.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub voice: Option<String>,
    /// Windows' speaking rate: 1 is normal, from 0.5 to 6. Phonon's
    /// speech is stretched to the same rate.
    pub rate: f64,
    #[serde(skip_serializing_if = "Engine::is_auto")]
    pub engine: Engine,
    /// Phonon's voice, by its id. None is its default.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub natural: Option<String>,
}

impl Default for VoiceSetting {
    fn default() -> Self {
        Self {
            on: true,
            voice: None,
            rate: 1.0,
            engine: Engine::Auto,
            natural: None,
        }
    }
}

impl VoiceSetting {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// The rate Windows accepts.
    pub fn rate(&self) -> f64 {
        if self.rate.is_finite() {
            self.rate.clamp(0.5, 6.0)
        } else {
            1.0
        }
    }
}

/// A PCM format.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pcm {
    pub channels: u16,
    pub rate: u32,
    pub bits: u16,
}

impl Pcm {
    /// Bytes per frame, a sample for every channel.
    pub fn frame(self) -> usize {
        self.channels as usize * (self.bits as usize / 8)
    }
}

/// The format and samples of a RIFF WAV, as the speech synthesizer's
/// stream holds them. None for anything but integer PCM.
pub fn wav(bytes: &[u8]) -> Option<(Pcm, &[u8])> {
    if bytes.len() < 12 || &bytes[..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return None;
    }
    let u16_at = |b: &[u8], i: usize| Some(u16::from_le_bytes(b.get(i..i + 2)?.try_into().ok()?));
    let u32_at = |b: &[u8], i: usize| Some(u32::from_le_bytes(b.get(i..i + 4)?.try_into().ok()?));
    let mut pcm = None;
    let mut at = 12;
    while at + 8 <= bytes.len() {
        let id = &bytes[at..at + 4];
        let size = u32_at(bytes, at + 4)? as usize;
        let body = &bytes[at + 8..(at + 8).saturating_add(size).min(bytes.len())];
        match id {
            b"fmt " => {
                let tag = u16_at(body, 0)?;
                // 1 is PCM, 0xFFFE the extensible header PCM may come in.
                if tag != 1 && tag != 0xFFFE {
                    return None;
                }
                let p = Pcm {
                    channels: u16_at(body, 2)?,
                    rate: u32_at(body, 4)?,
                    bits: u16_at(body, 14)?,
                };
                if p.channels == 0 || p.rate == 0 || !matches!(p.bits, 8 | 16 | 24 | 32) {
                    return None;
                }
                pcm = Some(p);
            }
            b"data" => {
                let p = pcm?;
                let whole = body.len() - body.len() % p.frame();
                return Some((p, &body[..whole]));
            }
            _ => {}
        }
        at += 8 + size + size % 2;
    }
    None
}

/// `data` in `pcm`'s format as a WAV file, as [`wav`] reads it.
pub fn riff(pcm: Pcm, data: &[u8]) -> Vec<u8> {
    let frame = pcm.frame() as u32;
    let mut b = Vec::with_capacity(44 + data.len());
    b.extend(b"RIFF");
    b.extend((36 + data.len() as u32).to_le_bytes());
    b.extend(b"WAVEfmt ");
    b.extend(16u32.to_le_bytes());
    b.extend(1u16.to_le_bytes());
    b.extend(pcm.channels.to_le_bytes());
    b.extend(pcm.rate.to_le_bytes());
    b.extend((pcm.rate * frame).to_le_bytes());
    b.extend((frame as u16).to_le_bytes());
    b.extend(pcm.bits.to_le_bytes());
    b.extend(b"data");
    b.extend((data.len() as u32).to_le_bytes());
    b.extend(data);
    b
}

/// The frame where the voice starts in 16 bit `samples`, less a little
/// lead in, so the synthesizer's own silence before a sentence is not
/// waited through.
pub fn onset(samples: &[i16], channels: usize, rate: u32) -> usize {
    let channels = channels.max(1);
    let lead = rate as usize / 100;
    let first = samples
        .iter()
        .position(|s| s.unsigned_abs() > i16::MAX as u16 / 100)
        .map_or(samples.len(), |i| i / channels);
    first.saturating_sub(lead)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn whole(text: &str) -> Vec<String> {
        let mut f = Feed::new();
        let mut out = f.push(text);
        out.extend(f.finish());
        out
    }

    fn by_char(text: &str) -> Vec<String> {
        let mut f = Feed::new();
        let mut out = Vec::new();
        for c in text.chars() {
            out.extend(f.push(&c.to_string()));
        }
        out.extend(f.finish());
        out
    }

    #[test]
    fn first_sentence_comes_out_as_soon_as_the_next_begins() {
        let mut f = Feed::new();
        assert!(f.push("Opened the mail").is_empty());
        assert!(f.push(". ").is_empty());
        assert_eq!(f.push("I"), vec!["Opened the mail."]);
        assert!(f.push(" clicked Reply.").is_empty());
        assert_eq!(f.finish(), vec!["I clicked Reply."]);
    }

    #[test]
    fn streamed_a_character_at_a_time_it_splits_as_whole() {
        let text = "Done. The file is `crates/horadric-ui/src/voice.rs` now!\n\n\
                    - It runs off the UI thread.\n- Stop cuts it.\n";
        assert_eq!(by_char(text), whole(text));
        assert_eq!(
            whole(text),
            vec![
                "Done.",
                "The file is voice.rs now!",
                "It runs off the UI thread.",
                "Stop cuts it."
            ]
        );
    }

    #[test]
    fn numbers_abbreviations_and_names_do_not_end_a_sentence() {
        assert_eq!(
            whole("Version 3.5 is out, e.g. today. Dr. Smith said so."),
            vec!["Version 3.5 is out, e.g. today.", "Dr. Smith said so."]
        );
        assert_eq!(
            whole("Mødet er den 15. december kl. 10. Det passer."),
            vec!["Mødet er den 15. december kl. 10.", "Det passer."]
        );
    }

    #[test]
    fn talk_is_spoken_whole_and_a_wall_of_text_is_not() {
        let talk = "I'd keep it. It's dull. Dull is what you want there. What broke? ";
        assert_eq!(whole(talk).len(), 4);
        let ten = "Word word word word word word word word word word. ";
        assert_eq!(whole(&ten.repeat(30)).len(), MOST / 10);
        assert_eq!(by_char(&ten.repeat(30)), whole(&ten.repeat(30)));
        // Nothing short slips out after the sentence that was too long.
        let nine = ten.repeat(9);
        let late = format!("{nine}Word{} end. Bye.", " word".repeat(20));
        assert_eq!(whole(&late).len(), 9);
        // One endless first sentence is still an answer.
        assert_eq!(whole(&format!("Go{}.", " on".repeat(150))).len(), 1);
    }

    #[test]
    fn an_overlong_sentence_after_a_short_one_is_cut_not_dropped() {
        let on = |n: usize| "on ".repeat(n);
        // At the last comma there is room for, and nothing after it.
        let text = format!("Sure. Go {}far, then {}more. Bye.\n", on(68), on(60));
        let out = whole(&text);
        assert_eq!(out.len(), 2, "{out:?}");
        assert!(out[1].ends_with("on far."), "{}", out[1]);
        // Before a clause when there is no comma.
        let out = whole(&format!(
            "Sure. Go {}far and {}more. Bye.\n",
            on(68),
            on(60)
        ));
        assert_eq!(out.len(), 2);
        assert!(out[1].ends_with("on far."));
        // An early comma alone would leave next to nothing: at the limit.
        let out = whole(&format!("Sure. Well, {}more. Bye.\n", on(150)));
        assert_eq!(out.len(), 2);
        assert_eq!(out[1].split_whitespace().count(), MOST - 1);
    }

    #[test]
    fn what_the_human_asked_to_hear_is_read_to_its_end() {
        let ten = "Word word word word word word word word word word. ";
        let mut f = Feed::new();
        let mut out = f.push(&format!("{ALOUD}{}", ten.repeat(30)));
        out.extend(f.finish());
        assert_eq!(out.len(), 30);
        assert!(!out.concat().contains(ALOUD));
        // The next reply is ordinary talk again.
        assert_eq!(f.push(&ten.repeat(30)).len(), MOST / 10);
        // Asked for after a long lead, it is still read.
        assert_eq!(f.push(&format!("{ALOUD}{ten}\n")).len(), 1);
        // And the human's stop ends it like any other.
        f.hush();
        assert!(f.push(&format!("{ALOUD}{ten}\n")).is_empty());
    }

    #[test]
    fn code_blocks_tables_and_headings_are_not_read() {
        let text = "## Result\nRun this:\n```rust\nfn main() { println!(\"hi\"); }\n```\n\
                    | a | b |\nThat is all.";
        assert_eq!(by_char(text), vec!["Run this:", "That is all."]);
    }

    #[test]
    fn links_urls_and_long_code_are_shortened() {
        assert_eq!(
            clean("See [the docs](https://example.com/x) at https://www.example.com/a/b."),
            Some("See the docs at example.com.".into())
        );
        assert_eq!(
            clean("Call `horadric_core::speak_split::clean(raw)` then `let x = { a; b };` too"),
            Some("Call clean then too".into())
        );
        assert_eq!(clean("Yes and/or no"), Some("Yes and/or no".into()));
        assert_eq!(
            clean("**Bold** and _soft_ 🎉"),
            Some("Bold and soft".into())
        );
        assert_eq!(clean("```"), None);
    }

    #[test]
    fn a_run_on_sentence_is_cut_at_a_comma() {
        let long = format!("{}last, and then more", "word ".repeat(45));
        let mut f = Feed::new();
        let out = f.push(&long);
        assert_eq!(out.len(), 1);
        assert!(out[0].ends_with("last,"));
    }

    #[test]
    fn a_hushed_reply_says_no_more() {
        let mut f = Feed::new();
        assert_eq!(f.push("First. Sec"), vec!["First."]);
        f.hush();
        assert!(f.push("ond. Third. ").is_empty());
        assert!(f.finish().is_empty());
        assert_eq!(f.push("New reply. "), Vec::<String>::new());
        assert_eq!(f.finish(), vec!["New reply."]);
    }

    #[test]
    fn language_is_told_by_letters_and_small_words() {
        assert_eq!(language("Det er gjort."), Lang::Danish);
        assert_eq!(language("Jeg åbnede mailen"), Lang::Danish);
        assert_eq!(language("The mail is open."), Lang::English);
        assert_eq!(language("On it"), Lang::English);
        assert_eq!(language("Teams"), Lang::English);
    }

    #[test]
    fn danish_text_is_told_cheaply() {
        assert_eq!(language("Jeg har åbnet Outlook."), Lang::Danish);
        assert_eq!(language("Det er færdigt nu."), Lang::Danish);
        assert_eq!(language("Skal jeg sende den?"), Lang::Danish);
        assert_eq!(language("Jeg kan ikke se den"), Lang::Danish);
        assert_eq!(language("I opened Outlook and sent it."), Lang::English);
        assert_eq!(language("Søren asked for the file."), Lang::English);
        assert_eq!(language("Søren"), Lang::Danish);
        assert_eq!(language("Done."), Lang::English);
    }

    #[test]
    fn phonon_speaks_english_once_it_is_ready() {
        use Engine::*;
        assert!(natural(Auto, Lang::English, true, None));
        assert!(natural(Auto, Lang::English, true, Some(6.0)));
        assert!(
            !natural(Auto, Lang::English, true, Some(1.2)),
            "too slow here"
        );
        assert!(
            natural(Phonon, Lang::English, true, Some(1.2)),
            "asked for anyway"
        );
        assert!(
            !natural(Auto, Lang::English, false, None),
            "not fetched yet"
        );
        assert!(!natural(Phonon, Lang::English, false, None));
        assert!(
            !natural(Auto, Lang::Danish, true, None),
            "Danish goes to Windows"
        );
        assert!(!natural(Phonon, Lang::Danish, true, None));
        assert!(!natural(Windows, Lang::English, true, None));
    }

    #[test]
    fn the_engine_is_saved_by_name_and_left_out_when_automatic() {
        let s = VoiceSetting::default();
        assert!(!serde_json::to_string(&s).unwrap().contains("engine"));
        let s = VoiceSetting {
            engine: Engine::Windows,
            natural: Some("bXwrkHhURL1VFJdG".into()),
            ..Default::default()
        };
        let json = serde_json::to_string(&s).unwrap();
        assert!(json.contains("\"engine\":\"windows\""), "{json}");
        let back: VoiceSetting = serde_json::from_str(&json).unwrap();
        assert_eq!(back, s);
        let old: VoiceSetting = serde_json::from_str(r#"{"on":true,"rate":1.25}"#).unwrap();
        assert_eq!(old.engine, Engine::Auto);
        assert_eq!(Engine::from_name("phonon"), Some(Engine::Phonon));
    }

    #[test]
    fn a_voice_is_chosen_for_the_language() {
        let v = |id: &str, l: &str| VoiceInfo {
            id: id.into(),
            language: l.into(),
        };
        let voices = [
            v("aria", "en-US"),
            v("helle", "da-DK"),
            v("george", "en-GB"),
        ];
        let pick = |d, p, l| choose(&voices, d, p, l).map(|v| v.id.as_str());
        assert_eq!(pick(Some("aria"), None, Lang::English), Some("aria"));
        assert_eq!(pick(Some("aria"), None, Lang::Danish), Some("helle"));
        assert_eq!(
            pick(Some("aria"), Some("george"), Lang::English),
            Some("george")
        );
        assert_eq!(pick(Some("helle"), None, Lang::English), Some("aria"));
        let english = [v("aria", "en-US")];
        assert_eq!(
            choose(&english, Some("aria"), None, Lang::Danish).map(|v| v.id.as_str()),
            Some("aria")
        );
    }

    fn riff(rate: u32, samples: &[i16]) -> Vec<u8> {
        let data: Vec<u8> = samples.iter().flat_map(|s| s.to_le_bytes()).collect();
        let mut b = Vec::new();
        b.extend(b"RIFF");
        b.extend((36 + data.len() as u32).to_le_bytes());
        b.extend(b"WAVEfmt ");
        b.extend(16u32.to_le_bytes());
        b.extend(1u16.to_le_bytes());
        b.extend(1u16.to_le_bytes());
        b.extend(rate.to_le_bytes());
        b.extend((rate * 2).to_le_bytes());
        b.extend(2u16.to_le_bytes());
        b.extend(16u16.to_le_bytes());
        b.extend(b"data");
        b.extend((data.len() as u32).to_le_bytes());
        b.extend(data);
        b
    }

    #[test]
    fn wav_is_read_and_its_lead_in_silence_found() {
        let mut samples = vec![0i16; 1000];
        samples.extend([9000i16; 100]);
        let bytes = riff(16000, &samples);
        let (pcm, data) = wav(&bytes).unwrap();
        assert_eq!(
            pcm,
            Pcm {
                channels: 1,
                rate: 16000,
                bits: 16
            }
        );
        assert_eq!(data.len(), 2200);
        assert_eq!(onset(&samples, 1, 16000), 1000 - 160);
        assert!(wav(b"RIFF....WAVX").is_none());
        let written = super::riff(pcm, data);
        assert_eq!(written, bytes);
    }
}
