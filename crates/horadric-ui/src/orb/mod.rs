//! The orb: the Hireling's small floating window, the one thing the human
//! looks at while it hears, thinks and acts (docs/plan/skydive.md, The orb).
//!
//! # The interface
//!
//! What the Hireling's side calls, all on the UI thread:
//!
//! - [`show`], [`hide`], [`toggle`]: up or away. Shown on the monitor of
//!   the window in front, at the place the human last dragged it to on
//!   that monitor, else in a corner clear of that window.
//! - [`set_state`] with an [`OrbState`]: what the runes do and the word
//!   under the stone.
//! - [`set_heard`]: the words as they are heard, dictation's drafts. An
//!   empty text clears it.
//! - [`set_line`]: what it is doing or says, one or two lines.
//! - [`ask`]: a risky question with Yes and No, by an id the answer comes
//!   back with. [`unask`] takes a question down unanswered.
//! - [`set_voice`]: the voice switch as the app has it.
//! - [`set_listening`]: whether its microphone is open; idle, it then
//!   says Listening, its runes lit and moving while speech is heard.
//! - [`mic_on`]: whether its mic switch is on, which the app opens the
//!   microphone by.
//! - [`set_limit`]: a small rune by the state's word while a limit of the
//!   account is past 80 percent, so a long task is started knowingly.
//! - [`window`]: the orb's window while it is up, for takeover's covered
//!   check to leave out.
//! - [`clear_of`]: moves it to another corner when a click's point is
//!   under it or near it, before the click is let through.
//!
//! What the app learns, as [`crate::app::Input::Orb`] with an [`Event`],
//! queued by [`crate::app::push`] like every other window's input:
//!
//! - [`Event::Summoned`]: the chord or a call brought it up; a warm session
//!   can start now.
//! - [`Event::Text`]: a command typed into its field, sent with Enter.
//! - [`Event::Answer`]: Yes or No to the question with that id.
//! - [`Event::Voice`]: the human flipped the voice switch, to on or off.
//! - [`Event::Mic`]: the human flipped the mic switch, to on or off.
//! - [`Event::Hidden`]: it went away, by the chord, Esc or its cross.
//!
//! The app hands each one to `App::orb_event` (`orb/app_side.rs`), which
//! is where the Hireling's session takes them.
//!
//! The window never takes the focus but for its text field: a click there
//! makes it the foreground window so the keys reach it, and Enter or Esc
//! gives the focus back to the window that had it.

pub mod cube;
pub mod cube_shot;
pub mod float;
mod place;
pub mod shot;
mod spots;
mod window;

use std::cell::RefCell;
use std::rc::Rc;

use windows::Win32::Foundation::HWND;

use crate::field::Field;
use crate::window::Shared;

/// What the Hireling is doing, which is what the orb's runes show.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum OrbState {
    #[default]
    Idle,
    Listening,
    Thinking,
    Acting,
    Speaking,
    Paused,
    Asking,
}

impl OrbState {
    /// The word under the stone.
    pub fn word(self) -> &'static str {
        match self {
            OrbState::Idle => "Ready",
            OrbState::Listening => "Listening",
            OrbState::Thinking => "Thinking",
            OrbState::Acting => "Acting",
            OrbState::Speaking => "Speaking",
            OrbState::Paused => "Paused",
            OrbState::Asking => "Asking",
        }
    }
}

/// What the human did on the orb, for the app.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    Summoned,
    Text(String),
    Answer { id: u64, yes: bool },
    Voice(bool),
    Mic(bool),
    /// Show the session at work on the stage.
    Show,
    Hidden,
}

/// A question waiting on Yes or No.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Question {
    id: u64,
    text: String,
}

/// What the orb shows, kept while it is hidden so it comes back as it was.
struct Model {
    state: OrbState,
    heard: String,
    line: String,
    question: Option<Question>,
    voice: bool,
    /// The mic switch: on, the microphone is open while the orb is up.
    /// Kept while the app runs, so a mute holds when it comes up again.
    mic: bool,
    /// The microphone is open now.
    listening: bool,
    /// A limit of the account is past 80 percent.
    limit: bool,
    field: Field,
}

/// The longest command the field takes, in characters.
const FIELD_MAX: usize = 2000;

impl Default for Model {
    fn default() -> Self {
        Model {
            state: OrbState::Idle,
            heard: String::new(),
            line: String::new(),
            question: None,
            voice: true,
            mic: true,
            listening: false,
            limit: false,
            field: Field::new("", false, FIELD_MAX),
        }
    }
}

thread_local! {
    static SHARED: RefCell<Option<Rc<Shared>>> = const { RefCell::new(None) };
    static MODEL: RefCell<Option<Model>> = const { RefCell::new(None) };
}

fn with_model<T>(f: impl FnOnce(&mut Model) -> T) -> T {
    MODEL.with(|m| f(m.borrow_mut().get_or_insert_with(Model::default)))
}

/// What the window is drawn with, set by the app as it starts.
pub fn init(shared: &Rc<Shared>) {
    SHARED.with(|s| *s.borrow_mut() = Some(Rc::clone(shared)));
}

fn shared() -> Option<Rc<Shared>> {
    SHARED.with(|s| s.borrow().clone())
}

fn send(e: Event) {
    crate::app::push(crate::app::Input::Orb(e));
}

/// Brings it up where the work is. Already up, it stays where it is.
pub fn show() {
    let Some(shared) = shared() else {
        return;
    };
    if window::open(&shared) {
        send(Event::Summoned);
    }
}

pub fn hide() {
    if window::close() {
        send(Event::Hidden);
    }
}

pub fn toggle() {
    if window().is_some() {
        hide();
    } else {
        show();
    }
}

/// Its window while it is up.
pub fn window() -> Option<HWND> {
    window::hwnd()
}

pub fn set_state(state: OrbState) {
    if with_model(|m| std::mem::replace(&mut m.state, state)) != state {
        redraw();
    }
}

pub fn set_heard(text: &str) {
    if with_model(|m| set_text(&mut m.heard, text)) {
        redraw();
    }
}

pub fn set_line(text: &str) {
    if with_model(|m| set_text(&mut m.line, text)) {
        redraw();
    }
}

/// Puts a question up with Yes and No. A newer one replaces one not yet
/// answered, whose answer then never comes.
pub fn ask(question: &str, id: u64) {
    with_model(|m| {
        m.question = Some(Question {
            id,
            text: question.trim().to_string(),
        })
    });
    redraw();
}

/// Takes question `id` down unanswered, when the session no longer waits
/// on it.
pub fn unask(id: u64) {
    if with_model(|m| {
        let up = m.question.as_ref().is_some_and(|q| q.id == id);
        if up {
            m.question = None;
        }
        up
    }) {
        redraw();
    }
}

/// The voice switch as the app has it: on hears, off is muted.
pub fn set_voice(on: bool) {
    if with_model(|m| std::mem::replace(&mut m.voice, on)) != on {
        redraw();
    }
}

/// Whether the microphone is open, for the word under the stone and the
/// mic switch's light.
pub fn set_listening(on: bool) {
    if with_model(|m| std::mem::replace(&mut m.listening, on)) != on {
        redraw();
    }
}

/// Whether the mic switch is on.
pub fn mic_on() -> bool {
    with_model(|m| m.mic)
}

/// The limits' mark: on while a limit of the account is past 80 percent.
pub fn set_limit(on: bool) {
    if with_model(|m| std::mem::replace(&mut m.limit, on)) != on {
        redraw();
    }
}

/// Moves it to another corner of its monitor when the screen point `at`
/// is under it or within a margin of it. True if it moved.
pub fn clear_of(at: (i32, i32)) -> bool {
    window::clear_of(at)
}

/// Whether `text` changed what `kept` holds, which it now is.
fn set_text(kept: &mut String, text: &str) -> bool {
    let text = text.trim();
    if kept == text {
        return false;
    }
    kept.clear();
    kept.push_str(text);
    true
}

fn redraw() {
    window::redraw();
}

thread_local! {
    /// The trace turn whose next paint is the first the human sees of it.
    static UNSHOWN: RefCell<Option<String>> = const { RefCell::new(None) };
}

/// Marks `orb.shown` in turn `turn` at the orb's next paint: how long
/// after the human stopped speaking the orb first showed anything, which
/// the work the app does before it returns to painting adds to.
pub fn trace_shown(turn: &str) {
    UNSHOWN.with(|u| *u.borrow_mut() = Some(turn.to_string()));
}

/// The orb was painted.
fn painted() {
    if let Some(turn) = UNSHOWN.with(|u| u.borrow_mut().take()) {
        horadric_core::hireling_trace::mark(&turn, "orb.shown", None, "");
    }
}
