//! The Hireling talked to by voice from a phone, through Town Portal: the
//! phone's microphone is an ear of the Hireling's
//! ([`crate::dictate::open::phone`]), its speaker the Hireling's voice
//! ([`crate::voice::set_sink`]), and what the orb shows goes to it as
//! well, so the human can talk with the Hireling away from the PC.
//!
//! Decided 2026-12-20:
//! - It works while the PC is locked. What needs no human's desktop is
//!   done (sessions, quests, Folios, the agent's desk); a takeover of the
//!   human's own desktop is refused with a reason the Hireling says
//!   ([`super::guard`]).
//! - A sentence from the phone counts as one said at the PC in a quiet
//!   room, whatever the PC plays meanwhile.
//! - While a phone talks with it the voice plays there and only there.
//!
//! One phone at a time: the newest takes over. The portal's plumbing calls
//! these; all but [`audio`] on the thread that draws.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use horadric_core::portal::b64url;
use serde_json::{json, Value};

use crate::dictate::open::{self as ear, phone as phone_ear};
use crate::orb::{Event, OrbState};
use crate::voice::{self, Sound};

/// Sends one message sealed to the phone; true puts it in the voice lane,
/// ahead of screen frames and in order with the other voice messages.
pub type PhoneSend = Arc<dyn Fn(Value, bool) + Send + Sync>;

/// What the phone is told when it has no speech model to listen with.
const NO_MODEL: &str = "No speech model on the PC yet, so I cannot hear you. Type to me, or \
    dictate once at the PC to fetch it.";

struct Session {
    ch: u32,
    send: PhoneSend,
    /// The phone's microphone switch.
    mic: bool,
}

static SESSION: Mutex<Option<Session>> = Mutex::new(None);

/// The orb's state as last set, so a phone that opens is told it.
static STATE: Mutex<OrbState> = Mutex::new(OrbState::Idle);

/// The number of the next frame of voice, counted on across sentences,
/// hushes and stops for the whole session.
static SEQ: AtomicU64 = AtomicU64::new(0);

fn session<R>(f: impl FnOnce(&mut Option<Session>) -> R) -> R {
    f(&mut SESSION.lock().unwrap_or_else(|e| e.into_inner()))
}

/// Sends `msg` to the phone, if one talks with the Hireling. Outside the
/// lock: the portal's send may take its own.
fn send(msg: Value, voice: bool) {
    if let Some(send) = session(|s| s.as_ref().map(|s| s.send.clone())) {
        send(msg, voice);
    }
}

fn is(ch: u32) -> bool {
    session(|s| s.as_ref().is_some_and(|s| s.ch == ch))
}

/// A phone on channel `ch` talks with the Hireling, taking over from any
/// other.
pub fn open(ch: u32, send_to: PhoneSend) {
    // The server already told a phone it took over from, in serving.rs.
    session(|s| {
        *s = Some(Session {
            ch,
            send: send_to,
            mic: true,
        });
    });
    // Counted from nothing for each session and never again within one:
    // the phone takes a number it has seen as late, after a stop too.
    SEQ.store(0, Ordering::Relaxed);
    voice::set_sink(Some(Arc::new(play)));
    // Loading the voice now spares the first sentence it.
    voice::warm();
    listen();
    tell_state();
    crate::orb::phone_open(true);
}

/// The phone on `ch` stopped talking with the Hireling: the voice comes
/// back to the PC.
pub fn close(ch: u32) {
    if !session(|s| s.take_if(|s| s.ch == ch).is_some()) {
        return;
    }
    phone_ear::stop();
    voice::set_sink(None);
    crate::orb::phone_open(false);
}

/// The phone's microphone, 16 bit mono at 16 kHz, from any thread.
pub fn audio(ch: u32, pcm: Vec<i16>) {
    if session(|s| s.as_ref().is_some_and(|s| s.ch == ch && s.mic)) {
        phone_ear::hear(pcm);
    }
}

/// A sentence typed on the phone, as one typed to the orb.
pub fn say(ch: u32, text: String) {
    if is(ch) && !text.trim().is_empty() {
        crate::app::push(crate::app::Input::Orb(Event::Text(text)));
    }
}

/// The phone's buttons: a hush, a stop, its microphone switch.
pub fn event(ch: u32, e: &str) {
    if !is(ch) {
        return;
    }
    match e {
        "hush" => {
            // Now, not at the app's next wake: the phone is still playing.
            voice::stop();
            crate::app::push(crate::app::Input::Orb(Event::Hush));
        }
        "stop" => {
            voice::stop();
            crate::app::push(crate::app::Input::Orb(Event::Stop));
        }
        "mic_on" | "mic_off" => {
            let on = e == "mic_on";
            session(|s| {
                if let Some(s) = s.as_mut() {
                    s.mic = on;
                }
            });
            match on {
                true => listen(),
                false => phone_ear::stop(),
            }
            tell_state();
        }
        _ => {}
    }
}

/// The phone's yes or no to the question `id` the orb put.
pub fn answer(ch: u32, id: &str, yes: bool) {
    let Ok(id) = id.parse::<u64>() else {
        return;
    };
    if is(ch) {
        crate::app::push(crate::app::Input::Orb(Event::Answer { id, yes }));
    }
}

/// Whether the PC is locked.
pub fn locked() -> bool {
    ear::locked()
}

/// Opens the phone's ear, or tells the phone why it can not.
fn listen() {
    if phone_ear::start() {
        return;
    }
    session(|s| {
        if let Some(s) = s.as_mut() {
            s.mic = false;
        }
    });
    line(NO_MODEL);
}

/// The voice's sound, from its playing thread.
fn play(sound: Sound) {
    let msg = match sound {
        Sound::Frame(pcm) => {
            let bytes: Vec<u8> = pcm.iter().flat_map(|s| s.to_le_bytes()).collect();
            json!({
                "t": "hireling_voice",
                "seq": SEQ.fetch_add(1, Ordering::Relaxed),
                "rate": voice::PHONE_RATE,
                "pcm": b64url(&bytes),
            })
        }
        Sound::End => json!({"t": "hireling_voice_end"}),
        Sound::Stop => json!({"t": "hireling_voice_stop"}),
    };
    send(msg, true);
}

/// The word the phone shows for the orb's `state`: at rest it listens
/// while its microphone is on.
fn word(state: OrbState, mic: bool) -> &'static str {
    match state {
        OrbState::Idle | OrbState::Typing if mic => "listening",
        OrbState::Idle | OrbState::Typing => "idle",
        OrbState::Thinking => "thinking",
        OrbState::Acting => "acting",
        OrbState::Speaking => "speaking",
        OrbState::Paused => "paused",
        OrbState::Asking => "asking",
        OrbState::Error => "error",
    }
}

fn tell_state() {
    let Some(mic) = session(|s| s.as_ref().map(|s| s.mic)) else {
        return;
    };
    let state = *STATE.lock().unwrap_or_else(|e| e.into_inner());
    send(
        json!({"t": "hireling_state", "state": word(state, mic), "locked": locked()}),
        false,
    );
}

/// What the orb shows, handed on every refresh: told only when it changed.
pub(crate) fn state(state: OrbState) {
    let was = std::mem::replace(&mut *STATE.lock().unwrap_or_else(|e| e.into_inner()), state);
    if was != state {
        tell_state();
    }
}

/// Whether a phone talks with the Hireling.
pub(crate) fn is_open() -> bool {
    session(|s| s.is_some())
}

/// The PC locked or unlocked.
pub(crate) fn locked_now(_locked: bool) {
    tell_state();
}

/// Words said to the Hireling, `whole` or the draft so far.
pub(crate) fn heard(text: &str, whole: bool) {
    if !text.is_empty() {
        send(
            json!({"t": "hireling_heard", "text": text, "final": whole}),
            false,
        );
    }
}

/// The draft of the words being said into the phone, from its ear's thread.
pub(crate) fn heard_draft(text: &str) {
    heard(text.trim(), false);
}

/// A line the orb shows: the Hireling's reply, sentence by sentence, or
/// what the app says itself.
pub(crate) fn line(text: &str) {
    if !text.is_empty() {
        send(json!({"t": "hireling_line", "text": text}), false);
    }
}

/// The orb asks `text`, to be answered yes or no as question `id`.
pub(crate) fn ask(id: u64, text: &str) {
    send(
        json!({"t": "hireling_ask", "id": id.to_string(), "text": text}),
        false,
    );
}
