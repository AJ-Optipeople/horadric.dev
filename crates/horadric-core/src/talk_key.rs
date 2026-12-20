//! The Hireling's talk key: held, the microphone is open and what is said
//! goes to the Hireling the moment it is let go (decided 2026-12-20, "I'd
//! like Hireling to be always on and just be able to press a button to
//! speak to it always, no matter what program or game I'm in").
//!
//! What a key is and its name ([`TalkKey`]), which keys may be one
//! ([`TalkKey::refused`]), the two ways of talking ([`Mode`]), and what a
//! press comes to: a hold that sends, or a tap ([`Presses`], [`tap_does`]).
//! No Win32 here: keys are virtual key codes and mouse buttons as numbers,
//! as a low level hook reports them.

use serde::{Deserialize, Serialize};

/// Held shorter than this, a press is a tap: too short to hold a word, so
/// nothing is sent, and it does what [`tap_does`] says.
pub const TAP_MS: u64 = 250;

/// How the Hireling hears the human.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    /// Only while the talk key is held, and the sentence ends as it is let
    /// go. The default: nothing is heard unasked, and no pause has to be
    /// waited out.
    #[default]
    PushToTalk,
    /// While the cube is up, every sentence, ended by its pause.
    OpenMic,
}

impl Mode {
    /// In the order the Settings list shows them.
    pub const ALL: [Mode; 2] = [Mode::PushToTalk, Mode::OpenMic];

    pub fn label(self) -> &'static str {
        match self {
            Mode::PushToTalk => "Push to talk",
            Mode::OpenMic => "Open mic",
        }
    }

    pub fn is_push(&self) -> bool {
        *self == Mode::PushToTalk
    }
}

/// A mouse button a talk key may be. The left and right buttons never
/// are: every program needs them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Button {
    Middle,
    /// The first side button, XBUTTON1, Back in a browser.
    Back,
    /// The second side button, XBUTTON2, Forward in a browser.
    Forward,
}

/// A talk key: a key by its virtual key code, left and right told apart
/// as a low level hook tells them (Right Ctrl is 0xA3), or a mouse button.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TalkKey {
    Key(u16),
    Mouse(Button),
}

/// Key names, as Settings shows them and state.json keeps them.
const NAMES: &[(u16, &str)] = &[
    (0x08, "Backspace"),
    (0x09, "Tab"),
    (0x0D, "Enter"),
    (0x13, "Pause"),
    (0x14, "Caps Lock"),
    (0x1B, "Esc"),
    (0x20, "Space"),
    (0x21, "Page Up"),
    (0x22, "Page Down"),
    (0x23, "End"),
    (0x24, "Home"),
    (0x25, "Left"),
    (0x26, "Up"),
    (0x27, "Right"),
    (0x28, "Down"),
    (0x2C, "Print Screen"),
    (0x2D, "Insert"),
    (0x2E, "Delete"),
    (0x5B, "Left Win"),
    (0x5C, "Right Win"),
    (0x5D, "Menu"),
    (0x6A, "Num *"),
    (0x6B, "Num +"),
    (0x6D, "Num -"),
    (0x6E, "Num ."),
    (0x6F, "Num /"),
    (0x90, "Num Lock"),
    (0x91, "Scroll Lock"),
    (0xA0, "Left Shift"),
    (0xA1, "Right Shift"),
    (0xA2, "Left Ctrl"),
    (0xA3, "Right Ctrl"),
    (0xA4, "Left Alt"),
    (0xA5, "Right Alt"),
];

impl TalkKey {
    /// The default: the forward side button, the one a browser misses
    /// least, and free in most games. A dev instance takes the back button,
    /// so it never fights the installed Horadric for one: the hook put in
    /// last would swallow it from the other.
    pub fn default_mouse(dev: bool) -> TalkKey {
        TalkKey::Mouse(if dev { Button::Back } else { Button::Forward })
    }

    /// The second default, for a mouse without side buttons: Right Ctrl,
    /// on nearly every keyboard, laptops too, bound by few games, and
    /// typing nothing. Right Alt would be nearer, but it is AltGr on the
    /// Danish and German layouts, which types @ and the braces. A dev
    /// instance takes Scroll Lock, for the same reason as the mouse.
    pub fn default_key(dev: bool) -> TalkKey {
        TalkKey::Key(if dev { 0x91 } else { 0xA3 })
    }

    /// "Mouse 5", "Right Ctrl", "F13".
    pub fn name(self) -> String {
        match self {
            TalkKey::Mouse(Button::Middle) => "Middle mouse".to_string(),
            TalkKey::Mouse(Button::Back) => "Mouse 4".to_string(),
            TalkKey::Mouse(Button::Forward) => "Mouse 5".to_string(),
            TalkKey::Key(vk) => key_name(vk),
        }
    }

    /// A key as [`TalkKey::name`] writes it, any case. None for a name it
    /// never writes.
    pub fn parse(s: &str) -> Option<TalkKey> {
        let s = s.trim();
        let lower = s.to_ascii_lowercase();
        match lower.as_str() {
            "middle mouse" => return Some(TalkKey::Mouse(Button::Middle)),
            "mouse 4" => return Some(TalkKey::Mouse(Button::Back)),
            "mouse 5" => return Some(TalkKey::Mouse(Button::Forward)),
            _ => {}
        }
        if let Some((vk, _)) = NAMES.iter().find(|(_, n)| n.eq_ignore_ascii_case(s)) {
            return Some(TalkKey::Key(*vk));
        }
        if let Some(n) = lower.strip_prefix('f').and_then(|n| n.parse::<u16>().ok()) {
            return (1..=24).contains(&n).then_some(TalkKey::Key(0x6F + n));
        }
        if let Some(n) = lower.strip_prefix("num ").and_then(|n| n.parse::<u16>().ok()) {
            return (n <= 9).then_some(TalkKey::Key(0x60 + n));
        }
        if let Some(hex) = lower.strip_prefix("key 0x") {
            return u16::from_str_radix(hex, 16)
                .ok()
                .filter(|vk| (1..=0xFE).contains(vk))
                .map(TalkKey::Key);
        }
        let mut chars = s.chars();
        match (chars.next(), chars.next()) {
            (Some(c), None) if c.is_ascii_alphanumeric() => {
                Some(TalkKey::Key(c.to_ascii_uppercase() as u16))
            }
            _ => None,
        }
    }

    /// Why this can not be a talk key, None when it can. The key is
    /// swallowed while it is the talk key, so nothing else sees it: a key
    /// that types, Esc (the Hireling's stop), a modifier shortcuts are
    /// made with or Windows' own key would be lost to every program.
    pub fn refused(self) -> Option<&'static str> {
        let TalkKey::Key(vk) = self else {
            return None;
        };
        match vk {
            0x1B => Some("Esc stops the Hireling, so it can not be the talk key"),
            0x08 | 0x09 | 0x0D | 0x20 => Some("That key types, so it can not be the talk key"),
            0x30..=0x39 | 0x41..=0x5A => {
                Some("That key types, so it can not be the talk key")
            }
            0x5B | 0x5C => Some("The Windows key is Windows' own"),
            0xA0 | 0xA2 | 0xA4 | 0x10..=0x12 => {
                Some("Shortcuts are made with that key; try a right hand one, or F13 to F24")
            }
            _ => None,
        }
    }

    /// Whether a low level keyboard event of `vk` is this key.
    pub fn is_key(self, vk: u32) -> bool {
        matches!(self, TalkKey::Key(k) if u32::from(k) == vk)
    }

    /// Whether a low level mouse event of the middle button (`middle`) or
    /// of side button `x` (1 or 2, the high word of its mouse data) is
    /// this button.
    pub fn is_button(self, middle: bool, x: u16) -> bool {
        match self {
            TalkKey::Mouse(Button::Middle) => middle,
            TalkKey::Mouse(Button::Back) => !middle && x == 1,
            TalkKey::Mouse(Button::Forward) => !middle && x == 2,
            TalkKey::Key(_) => false,
        }
    }

    /// Packed into one number, for a hook to read without a lock: 0 is
    /// none, a key is its code, a button 0x1_0000 and up.
    pub fn pack(key: Option<TalkKey>) -> u32 {
        match key {
            None => 0,
            Some(TalkKey::Key(vk)) => u32::from(vk),
            Some(TalkKey::Mouse(Button::Middle)) => 0x1_0000,
            Some(TalkKey::Mouse(Button::Back)) => 0x1_0001,
            Some(TalkKey::Mouse(Button::Forward)) => 0x1_0002,
        }
    }

    pub fn unpack(n: u32) -> Option<TalkKey> {
        match n {
            0 => None,
            0x1_0000 => Some(TalkKey::Mouse(Button::Middle)),
            0x1_0001 => Some(TalkKey::Mouse(Button::Back)),
            0x1_0002 => Some(TalkKey::Mouse(Button::Forward)),
            n if n <= 0xFF => Some(TalkKey::Key(n as u16)),
            _ => None,
        }
    }
}

fn key_name(vk: u16) -> String {
    if let Some((_, n)) = NAMES.iter().find(|(k, _)| *k == vk) {
        return n.to_string();
    }
    match vk {
        0x30..=0x39 | 0x41..=0x5A => char::from(vk as u8).to_string(),
        0x60..=0x69 => format!("Num {}", vk - 0x60),
        0x70..=0x87 => format!("F{}", vk - 0x6F),
        _ => format!("Key 0x{vk:02X}"),
    }
}

/// A talk key slot as state.json keeps it: None is the default, an empty
/// name is none at all, else the key. A name no longer understood is the
/// default.
pub fn saved(slot: Option<&str>, default: TalkKey) -> Option<TalkKey> {
    match slot {
        None => Some(default),
        Some("") => None,
        Some(name) => Some(TalkKey::parse(name).unwrap_or(default)),
    }
}

/// What state.json keeps of a slot holding `key`: nothing when it is the
/// default.
pub fn to_save(key: Option<TalkKey>, default: TalkKey) -> Option<String> {
    match key {
        Some(k) if k == default => None,
        Some(k) => Some(k.name()),
        None => Some(String::new()),
    }
}

/// What a press came to when it was let go.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Release {
    /// Held long enough to hold words: what was said is sent.
    Send,
    /// A tap: nothing is sent.
    Tap,
}

/// The talk keys' presses, from the hook: which key holds the
/// microphone, and since when. The other key going down meanwhile, and a
/// held key's repeats, change nothing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Presses {
    held: Option<(usize, u64)>,
}

impl Presses {
    /// Key `slot` went down at `now_ms`: true when this begins a press.
    pub fn down(&mut self, slot: usize, now_ms: u64) -> bool {
        if self.held.is_some() {
            return false;
        }
        self.held = Some((slot, now_ms));
        true
    }

    /// Key `slot` went up at `now_ms`: what the press came to, None when it
    /// was not the key holding.
    pub fn up(&mut self, slot: usize, now_ms: u64) -> Option<(Release, u64)> {
        let (_, since) = self.held.filter(|(s, _)| *s == slot)?;
        self.held = None;
        let long = now_ms.saturating_sub(since);
        Some((release(long), long))
    }

    pub fn holding(&self) -> bool {
        self.held.is_some()
    }

    /// Let go of without an up: the hook was taken out, or a key's up was
    /// never seen (a secure desktop came between).
    pub fn forget(&mut self) {
        self.held = None;
    }
}

/// What a press held `held_ms` comes to.
pub fn release(held_ms: u64) -> Release {
    match held_ms < TAP_MS {
        true => Release::Tap,
        false => Release::Send,
    }
}

/// What a tap does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TapDoes {
    /// Its voice is cut and the rest of its reply dropped; what it does
    /// goes on. The press itself cut the voice already.
    Hush,
    /// What it does stops, as Esc twice or a click on the cube at work.
    Stop,
    /// Nothing: at rest, a tap is a slip of the finger in a game, and
    /// waking a microphone or a model for it would be worse than nothing.
    Nothing,
}

/// What a tap does, given whether the Hireling's voice was heard and
/// whether it was at work (thinking, acting, a task handed over) as the
/// key went down. The voice first: a word cut short is the gentlest
/// stop, and a second tap stops the work, as a second Esc does.
pub fn tap_does(speaking: bool, working: bool) -> TapDoes {
    match (speaking, working) {
        (true, _) => TapDoes::Hush,
        (false, true) => TapDoes::Stop,
        (false, false) => TapDoes::Nothing,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_name_reads_back_as_its_key() {
        let mut keys: Vec<TalkKey> = (1..=0xFEu16).map(TalkKey::Key).collect();
        keys.extend([Button::Middle, Button::Back, Button::Forward].map(TalkKey::Mouse));
        for k in keys {
            assert_eq!(TalkKey::parse(&k.name()), Some(k), "{}", k.name());
            assert_eq!(TalkKey::unpack(TalkKey::pack(Some(k))), Some(k));
        }
        assert_eq!(TalkKey::parse("f13"), Some(TalkKey::Key(0x7C)));
        assert_eq!(TalkKey::parse("RIGHT CTRL"), Some(TalkKey::Key(0xA3)));
        assert_eq!(TalkKey::parse("F25"), None);
        assert_eq!(TalkKey::parse("Mouse 9"), None);
        assert_eq!(TalkKey::unpack(TalkKey::pack(None)), None);
    }

    #[test]
    fn the_defaults_are_free_and_differ_from_a_dev_instances() {
        for dev in [false, true] {
            assert_eq!(TalkKey::default_mouse(dev).refused(), None);
            assert_eq!(TalkKey::default_key(dev).refused(), None);
        }
        assert_eq!(TalkKey::default_mouse(false).name(), "Mouse 5");
        assert_eq!(TalkKey::default_key(false).name(), "Right Ctrl");
        assert_ne!(TalkKey::default_mouse(true), TalkKey::default_mouse(false));
        assert_ne!(TalkKey::default_key(true), TalkKey::default_key(false));
    }

    #[test]
    fn keys_that_type_or_stop_are_refused() {
        for name in ["Esc", "A", "7", "Space", "Enter", "Tab", "Left Ctrl", "Left Alt", "Left Win"] {
            let k = TalkKey::parse(name).unwrap();
            assert!(k.refused().is_some(), "{name}");
        }
        for name in ["F13", "Caps Lock", "Right Ctrl", "Right Alt", "Scroll Lock", "Mouse 4"] {
            let k = TalkKey::parse(name).unwrap();
            assert_eq!(k.refused(), None, "{name}");
        }
    }

    #[test]
    fn a_slot_keeps_its_default_unwritten_and_none_as_empty() {
        let d = TalkKey::default_mouse(false);
        assert_eq!(saved(None, d), Some(d));
        assert_eq!(saved(Some(""), d), None);
        assert_eq!(saved(Some("F13"), d), Some(TalkKey::Key(0x7C)));
        assert_eq!(saved(Some("nonsense"), d), Some(d));
        assert_eq!(to_save(Some(d), d), None);
        assert_eq!(to_save(None, d), Some(String::new()));
        assert_eq!(to_save(Some(TalkKey::Key(0x7C)), d).as_deref(), Some("F13"));
    }

    #[test]
    fn buttons_match_by_side_and_middle() {
        let back = TalkKey::Mouse(Button::Back);
        assert!(back.is_button(false, 1));
        assert!(!back.is_button(false, 2));
        assert!(!back.is_button(true, 0));
        assert!(TalkKey::Mouse(Button::Middle).is_button(true, 0));
        assert!(TalkKey::Key(0xA3).is_key(0xA3));
        assert!(!TalkKey::Key(0xA3).is_key(0xA2));
    }

    #[test]
    fn a_short_press_is_a_tap_and_a_long_one_sends() {
        let mut p = Presses::default();
        assert!(p.down(0, 1000));
        // Repeats of a held key, and the other key, change nothing.
        assert!(!p.down(0, 1030));
        assert!(!p.down(1, 1040));
        assert_eq!(p.up(1, 1100), None);
        assert_eq!(p.up(0, 1100), Some((Release::Tap, 100)));
        assert!(!p.holding());
        assert!(p.down(1, 2000));
        assert_eq!(p.up(1, 2000 + TAP_MS), Some((Release::Send, TAP_MS)));
        assert_eq!(p.up(1, 3000), None);
    }

    #[test]
    fn a_tap_hushes_the_voice_first_then_stops_the_work() {
        assert_eq!(tap_does(true, true), TapDoes::Hush);
        assert_eq!(tap_does(true, false), TapDoes::Hush);
        assert_eq!(tap_does(false, true), TapDoes::Stop);
        assert_eq!(tap_does(false, false), TapDoes::Nothing);
    }

    #[test]
    fn push_to_talk_is_the_default_and_written_as_a_word() {
        assert_eq!(Mode::default(), Mode::PushToTalk);
        assert_eq!(serde_json::to_string(&Mode::OpenMic).unwrap(), "\"open_mic\"");
    }
}
