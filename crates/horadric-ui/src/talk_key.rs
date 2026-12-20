//! The Hireling's talk key, watched in every program (decided 2026-12-20,
//! docs/plan/skydive.md, Push to talk): held, the microphone opens at once
//! ([`crate::dictate::held`]); let go, what was said goes to the Hireling.
//!
//! Not `RegisterHotKey`: many games and full screen programs read the
//! keyboard in ways a registered hotkey never hears, and a mouse button
//! can not be one at all. A low level keyboard hook and a low level mouse
//! hook hear the key before any program does, on a thread of their own
//! that does nothing but pump messages, as the stops' hooks do
//! (`ghost/touch.rs`): Windows waits for a low level hook before it
//! delivers the input to anyone, and drops one that is slow without a
//! word, so a busy UI thread must never be where it runs. The callbacks
//! compare a number and post a message; what a press does is done on this
//! thread after they return, and the app is told after that.
//!
//! The talk key is swallowed, down and up: it is the human's key for
//! talking to the Hireling, and a game that also saw Mouse 5 would do its
//! own thing with it as well. That is why keys that type, Esc and the
//! modifiers shortcuts are made with can not be one
//! ([`horadric_core::talk_key::TalkKey::refused`]). Input a program sent
//! is never the talk key: the key proves the human meant to speak.
//!
//! What it can not hear, and says so rather than failing silently: a
//! window of a program that runs as administrator in front (Windows keeps
//! a hook of a process that is not elevated out of its input), which the
//! app tells on the cube (`App::hireling_talk_tick`); and a game whose
//! anti-cheat blocks low level hooks, which nothing here can detect.
//!
//! Settings asks this thread for the next key or button pressed
//! ([`capture`]), since the Settings window's own keyboard hook knows no
//! mouse buttons. So does the cube at the first start ([`capture_from_cube`]),
//! which asks for the keys before any is watched.

use std::cell::{Cell, RefCell};
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, AtomicU8, Ordering};
use std::sync::mpsc;
use std::sync::Mutex;
use std::time::Instant;

use horadric_core::hireling_stops as stops;
use horadric_core::talk_key::{Mode, Presses, Release, TalkKey};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, GetMessageW, PeekMessageW, PostThreadMessageW, SetTimer, SetWindowsHookExW,
    UnhookWindowsHookEx, GetForegroundWindow, GetWindowThreadProcessId, HC_ACTION, HHOOK,
    WINDOWS_HOOK_ID, KBDLLHOOKSTRUCT, MSG, MSLLHOOKSTRUCT, PM_NOREMOVE,
    WH_KEYBOARD_LL, WH_MOUSE_LL, WM_KEYDOWN, WM_KEYUP, WM_MBUTTONDOWN, WM_MBUTTONUP,
    WM_SYSKEYDOWN, WM_SYSKEYUP, WM_TIMER, WM_USER, WM_XBUTTONDOWN, WM_XBUTTONUP,
};

/// The two talk keys, packed ([`TalkKey::pack`]), for the hooks to read
/// without a lock.
static KEYS: [AtomicU32; 2] = [AtomicU32::new(0), AtomicU32::new(0)];
/// The keys are watched and swallowed.
static WATCH: AtomicBool = AtomicBool::new(false);
/// A press opens the microphone: watched and not muted. Watched and
/// muted, a press only shows the cube muted, so the human knows why
/// nothing hears them.
static LIVE: AtomicBool = AtomicBool::new(false);
/// Settings waits for a key or button for this slot, plus one; 0 for
/// none.
static CAPTURE: AtomicU8 = AtomicU8::new(0);
/// The key or button a capture took, packed: its up is swallowed too, or
/// a browser would go back on the side button's up.
static CAPTURED_UP: AtomicU32 = AtomicU32::new(0);
/// The capture is the cube's: a mouse button is taken whichever window is
/// in front, since the cube asked for one and a side button types
/// nothing, and a talk key already set goes on talking, so key 1 can be
/// tried while key 2 is asked for.
static FROM_CUBE: AtomicBool = AtomicBool::new(false);
/// The cube's window that holds the keyboard while it asks.
static CUBE_FRONT: AtomicIsize = AtomicIsize::new(0);
/// Whether the human chose the keys; until then none is set.
static CHOSEN: AtomicBool = AtomicBool::new(false);

/// The settings, kept here so the hook thread, the app and Settings read
/// one copy.
static MODE: Mutex<Mode> = Mutex::new(Mode::PushToTalk);
static SLOTS: Mutex<[Option<TalkKey>; 2]> = Mutex::new([None, None]);

/// The hook thread, made the first time the keys are watched or captured.
static PUMP: Mutex<Option<u32>> = Mutex::new(None);

/// What the hook thread is told.
const SET: u32 = WM_USER + 1;
/// The hooks heard something; posted by the thread to itself, so the
/// callback returns at once.
const HEARD_MSG: u32 = WM_USER + 2;

/// A press held this long is let go by itself: an up the hooks never saw
/// (a secure desktop came between, or the key was let go over a window
/// of a program that runs as administrator) would hold the microphone
/// open for good.
const LONGEST_HOLD_MS: u64 = 60_000;
/// How often the thread looks at itself: a held press past its longest,
/// and a beat this late that Windows may have dropped the hooks for.
const BEAT_MS: u32 = 1000;
const STALLED_MS: u128 = 1500;

/// What the hooks heard, for the app.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Heard {
    /// A talk key went down: `turn` the trace turn the sentence is in,
    /// `speaking` whether the Hireling's voice was heard (cut since),
    /// `opened` whether the microphone opened (false while muted or with
    /// no speech model).
    Down {
        turn: String,
        speaking: bool,
        opened: bool,
    },
    /// It went up after `held_ms`.
    Up { release: Release, held_ms: u64 },
    /// The capture for `slot` took this; `cube` whether the cube asked,
    /// not Settings.
    Captured {
        slot: usize,
        got: Captured,
        cube: bool,
    },
}

/// A key pressed while Settings waits for one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Captured {
    Key(TalkKey),
    /// Esc: the key stays as it was.
    Keep,
    /// Backspace: the slot has no key.
    Clear,
}

static OUT: Mutex<Vec<Heard>> = Mutex::new(Vec::new());

/// What the hooks heard since last time, on the app's thread.
pub(crate) fn take() -> Vec<Heard> {
    OUT.lock().map(|mut o| std::mem::take(&mut *o)).unwrap_or_default()
}

fn tell(h: Heard) {
    if let Ok(mut o) = OUT.lock() {
        o.push(h);
    }
    crate::app::wake();
}

pub(crate) fn mode() -> Mode {
    MODE.lock().map(|m| *m).unwrap_or_default()
}

pub(crate) fn set_mode(mode: Mode) {
    if let Ok(mut m) = MODE.lock() {
        *m = mode;
    }
}

/// The two slots' keys.
pub(crate) fn keys() -> [Option<TalkKey>; 2] {
    SLOTS.lock().map(|s| *s).unwrap_or_default()
}

pub(crate) fn set_keys(keys: [Option<TalkKey>; 2]) {
    if let Ok(mut s) = SLOTS.lock() {
        *s = keys;
    }
    for (slot, key) in keys.iter().enumerate() {
        KEYS[slot].store(TalkKey::pack(*key), Ordering::Release);
    }
    // A key of the other kind may need the other hook now.
    poke();
}

/// Why the last key Settings captured for a slot was not taken, until
/// the next try.
static NOTE: Mutex<Option<(usize, String)>> = Mutex::new(None);

pub(crate) fn note() -> Option<(usize, String)> {
    NOTE.lock().ok().and_then(|n| n.clone())
}

pub(crate) fn set_note(note: Option<(usize, String)>) {
    if let Ok(mut n) = NOTE.lock() {
        *n = note;
    }
}

/// The keys' names, "Mouse 5 or Right Ctrl", None with none set.
pub(crate) fn names() -> Option<String> {
    let names: Vec<String> = keys().iter().flatten().map(|k| k.name()).collect();
    (!names.is_empty()).then(|| names.join(" or "))
}

pub(crate) fn chosen() -> bool {
    CHOSEN.load(Ordering::Relaxed)
}

pub(crate) fn set_chosen(on: bool) {
    CHOSEN.store(on, Ordering::Relaxed);
}

/// The slot Settings or the cube waits on, if one does.
pub(crate) fn capturing() -> Option<usize> {
    match CAPTURE.load(Ordering::Acquire) {
        0 => None,
        n => Some(usize::from(n) - 1),
    }
}

/// Whether the keys are watched and whether a press opens the microphone,
/// from the app as the mode or the cube's mute change.
pub(crate) fn arm(watch: bool, live: bool) {
    WATCH.store(watch, Ordering::Release);
    LIVE.store(watch && live, Ordering::Release);
    poke();
}

/// Settings waits for the next key or mouse button pressed anywhere for
/// talk key `slot`, or no longer (None).
pub(crate) fn capture(slot: Option<usize>) {
    FROM_CUBE.store(false, Ordering::Release);
    CAPTURE.store(slot.map_or(0, |s| s as u8 + 1), Ordering::Release);
    poke();
}

/// The cube waits for the next key or mouse button for talk key `slot`,
/// or no longer (None). A key counts only while `front`, the cube's own
/// window that holds the keyboard, is in front: not any Horadric window,
/// since the human types in Horadric's terminals, and an Esc meant for a
/// session there was taken as the cube's "later".
pub(crate) fn capture_from_cube(slot: Option<usize>, front: Option<HWND>) {
    CUBE_FRONT.store(front.map_or(0, |h| h.0 as isize), Ordering::Release);
    CAPTURE.store(slot.map_or(0, |s| s as u8 + 1), Ordering::Release);
    FROM_CUBE.store(slot.is_some(), Ordering::Release);
    poke();
}

/// Tells the hook thread the switches changed, starting it the first time
/// it is needed.
fn poke() {
    let wanted = WATCH.load(Ordering::Acquire) || CAPTURE.load(Ordering::Acquire) != 0;
    let id = match PUMP.lock() {
        Ok(mut pump) => match *pump {
            Some(id) => Some(id),
            None if wanted => {
                let (tx, rx) = mpsc::channel::<u32>();
                let spawned = std::thread::Builder::new()
                    .name("hireling-talk-key".into())
                    .spawn(move || run(tx));
                *pump = spawned.ok().and_then(|_| rx.recv().ok());
                *pump
            }
            None => None,
        },
        Err(_) => None,
    };
    if let Some(id) = id {
        unsafe {
            let _ = PostThreadMessageW(id, SET, WPARAM(0), LPARAM(0));
        }
    }
}

/// What the callbacks hand the thread, for after they return.
enum Event {
    Down(usize),
    Up(usize),
    Captured(Captured),
}

thread_local! {
    // The hook thread's own: the callbacks run on it.
    // The keyboard's hook and the mouse's, each in only while a talk key
    // of its kind is set: a mouse hook is called for every move of the
    // mouse, a thousand times a second with a gaming mouse.
    static KEY_HOOK: Cell<Option<HHOOK>> = const { Cell::new(None) };
    static MOUSE_HOOK: Cell<Option<HHOOK>> = const { Cell::new(None) };
    static PRESSES: RefCell<Presses> = RefCell::new(Presses::default());
    static EVENTS: RefCell<Vec<Event>> = const { RefCell::new(Vec::new()) };
    static BORN: Cell<Option<Instant>> = const { Cell::new(None) };
    static LAST_BEAT: Cell<Option<Instant>> = const { Cell::new(None) };
}

/// Milliseconds on this thread's own clock.
fn now_ms() -> u64 {
    let born = BORN.get().unwrap_or_else(|| {
        let now = Instant::now();
        BORN.set(Some(now));
        now
    });
    born.elapsed().as_millis() as u64
}

fn run(ready: mpsc::Sender<u32>) {
    unsafe {
        // Makes the thread's queue, so a message posted at once is kept.
        let mut msg = MSG::default();
        let _ = PeekMessageW(&mut msg, None, WM_USER, WM_USER, PM_NOREMOVE);
        let _ = ready.send(GetCurrentThreadId());
        let _ = SetTimer(None, 0, BEAT_MS, None);
        settle();
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            if !msg.hwnd.is_invalid() {
                continue;
            }
            match msg.message {
                SET => settle(),
                HEARD_MSG => {
                    let events = EVENTS.with(|e| std::mem::take(&mut *e.borrow_mut()));
                    for e in events {
                        handle(e);
                    }
                }
                WM_TIMER => beat(),
                _ => {}
            }
        }
    }
}

/// Each hook in while a talk key of its kind is watched, or Settings
/// captures one, and out otherwise.
fn settle() {
    let watch = WATCH.load(Ordering::Acquire);
    let capture = CAPTURE.load(Ordering::Acquire) != 0;
    if !watch {
        // A press under way when the watch ended is let go unsaid.
        let held = PRESSES.with(|p| p.borrow().holding());
        PRESSES.with(|p| p.borrow_mut().forget());
        if held {
            crate::dictate::held::release(false);
            tell(Heard::Up {
                release: Release::Tap,
                held_ms: 0,
            });
        }
    }
    let set = |mouse: bool| {
        (0..2).any(|slot| {
            let key = TalkKey::unpack(KEYS[slot].load(Ordering::Acquire));
            key.is_some_and(|k| matches!(k, TalkKey::Mouse(_)) == mouse)
        })
    };
    hook(&KEY_HOOK, capture || (watch && set(false)), WH_KEYBOARD_LL);
    hook(&MOUSE_HOOK, capture || (watch && set(true)), WH_MOUSE_LL);
}

/// Puts the hook of kind `kind` in or takes it out, as `wanted`.
fn hook(
    cell: &'static std::thread::LocalKey<Cell<Option<HHOOK>>>,
    wanted: bool,
    kind: WINDOWS_HOOK_ID,
) {
    match (wanted, cell.get()) {
        (true, None) => {
            let module = unsafe { GetModuleHandleW(None) }.ok().map(Into::into);
            let proc = match kind {
                WH_MOUSE_LL => mouse as HookProc,
                _ => keyboard as HookProc,
            };
            match unsafe { SetWindowsHookExW(kind, Some(proc), module, 0) } {
                Ok(h) => {
                    cell.set(Some(h));
                    LAST_BEAT.set(Some(Instant::now()));
                }
                Err(e) => eprintln!("horadric: the talk key's hook could not go in: {e}"),
            }
        }
        (false, Some(h)) => {
            cell.set(None);
            unsafe {
                let _ = UnhookWindowsHookEx(h);
            }
        }
        _ => {}
    }
}

type HookProc = unsafe extern "system" fn(i32, WPARAM, LPARAM) -> LRESULT;

/// Both hooks out, for [`settle`] to put in again.
fn hooks_out() {
    hook(&KEY_HOOK, false, WH_KEYBOARD_LL);
    hook(&MOUSE_HOOK, false, WH_MOUSE_LL);
}

/// Once a second: a press held past its longest is let go and sent, and
/// a late beat means this thread stalled, which Windows may have taken a
/// hook out for without a word, so both go in again.
fn beat() {
    let now = now_ms();
    let stuck = PRESSES.with(|p| p.borrow().holding());
    let too_long = HELD_SINCE
        .get()
        .is_some_and(|t| now.saturating_sub(t) > LONGEST_HOLD_MS);
    if stuck && too_long {
        handle(Event::Up(HELD_SLOT.get()));
    }
    let late = LAST_BEAT
        .replace(Some(Instant::now()))
        .is_some_and(|t| t.elapsed().as_millis() > STALLED_MS);
    if late && !stuck {
        hooks_out();
        settle();
    }
}

thread_local! {
    static HELD_SINCE: Cell<Option<u64>> = const { Cell::new(None) };
    static HELD_SLOT: Cell<usize> = const { Cell::new(0) };
}

/// What a press does, on the hook thread once the callback returned: the
/// microphone opens and the voice stops here, not at the app's next wake,
/// so the first syllable is not lost to a busy UI thread.
fn handle(e: Event) {
    match e {
        Event::Down(slot) => {
            let now = now_ms();
            if !PRESSES.with(|p| p.borrow_mut().down(slot, now)) {
                return;
            }
            HELD_SINCE.set(Some(now));
            HELD_SLOT.set(slot);
            let turn = horadric_core::hireling_trace::new_turn("app", horadric_core::hireling_trace::now());
            horadric_core::hireling_trace::mark(&turn, "talk.down", None, "");
            let speaking = crate::voice::speaking();
            if speaking {
                // Holding the key over the voice cuts it: the human has the
                // word, and no echo canceller is needed to know it.
                crate::app::hireling::hush();
            }
            let opened = LIVE.load(Ordering::Acquire) && crate::dictate::held::press(&turn);
            tell(Heard::Down {
                turn,
                speaking,
                opened,
            });
        }
        Event::Up(slot) => {
            let Some((release, held_ms)) = PRESSES.with(|p| p.borrow_mut().up(slot, now_ms()))
            else {
                return;
            };
            HELD_SINCE.set(None);
            crate::dictate::held::release(release == Release::Send);
            tell(Heard::Up { release, held_ms });
        }
        Event::Captured(got) => {
            let Some(slot) = capturing() else { return };
            CAPTURE.store(0, Ordering::Release);
            let cube = FROM_CUBE.swap(false, Ordering::AcqRel);
            tell(Heard::Captured { slot, got, cube });
            settle();
        }
    }
}

/// Queues `e` for after the callback, and wakes the thread for it.
fn heard(e: Event) {
    EVENTS.with(|q| q.borrow_mut().push(e));
    unsafe {
        let _ = PostThreadMessageW(GetCurrentThreadId(), HEARD_MSG, WPARAM(0), LPARAM(0));
    }
}

/// Whether a window of Horadric's is in front: a capture takes a key
/// only there, so Settings closed while it waited never eats a key typed
/// into another program.
fn ours_in_front() -> bool {
    if FROM_CUBE.load(Ordering::Acquire) {
        let front = unsafe { GetForegroundWindow() }.0 as isize;
        return front != 0 && front == CUBE_FRONT.load(Ordering::Acquire);
    }
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut pid)) };
    pid == std::process::id()
}

/// Whether a key's down is a fresh press, not a repeat of one held as
/// the capture began (the chord that brought the cube up): a low level
/// hook sees the down before the key's state says it, so only a repeat
/// finds it down already.
fn fresh(vk: u32) -> bool {
    unsafe { GetAsyncKeyState(vk as i32) >= 0 }
}

/// Whether the cube's capture lets this press through to talk: it is a
/// talk key already, watched, and the cube asks for the other one.
fn talking_past(is: impl Fn(TalkKey) -> bool) -> bool {
    FROM_CUBE.load(Ordering::Acquire) && WATCH.load(Ordering::Acquire) && slot_of(is).is_some()
}

/// Which talk key slot `is` matches, if any.
fn slot_of(is: impl Fn(TalkKey) -> bool) -> Option<usize> {
    (0..2).find(|&slot| TalkKey::unpack(KEYS[slot].load(Ordering::Acquire)).is_some_and(&is))
}

unsafe extern "system" fn keyboard(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        let k = &*(lparam.0 as *const KBDLLHOOKSTRUCT);
        if !stops::key_injected(k.flags.0) {
            let msg = wparam.0 as u32;
            let down = matches!(msg, WM_KEYDOWN | WM_SYSKEYDOWN);
            let up = matches!(msg, WM_KEYUP | WM_SYSKEYUP);
            if CAPTURE.load(Ordering::Acquire) != 0
                && down
                && ours_in_front()
                && fresh(k.vkCode)
                && !talking_past(|t| t.is_key(k.vkCode))
            {
                let got = match k.vkCode {
                    0x1B => Captured::Keep,
                    0x08 => Captured::Clear,
                    vk => Captured::Key(TalkKey::Key(vk as u16)),
                };
                CAPTURED_UP.store(TalkKey::pack(Some(TalkKey::Key(k.vkCode as u16))), Ordering::Release);
                heard(Event::Captured(got));
                return LRESULT(1);
            }
            if up && CAPTURED_UP.load(Ordering::Acquire) == TalkKey::pack(Some(TalkKey::Key(k.vkCode as u16))) {
                CAPTURED_UP.store(0, Ordering::Release);
                return LRESULT(1);
            }
            if WATCH.load(Ordering::Acquire) && (down || up) {
                if let Some(slot) = slot_of(|t| t.is_key(k.vkCode)) {
                    heard(if down { Event::Down(slot) } else { Event::Up(slot) });
                    return LRESULT(1);
                }
            }
        }
    }
    CallNextHookEx(None::<HHOOK>, code, wparam, lparam)
}

unsafe extern "system" fn mouse(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        let msg = wparam.0 as u32;
        let button = matches!(
            msg,
            WM_MBUTTONDOWN | WM_MBUTTONUP | WM_XBUTTONDOWN | WM_XBUTTONUP
        );
        if button {
            let m = &*(lparam.0 as *const MSLLHOOKSTRUCT);
            if !stops::mouse_injected(m.flags) {
                let middle = matches!(msg, WM_MBUTTONDOWN | WM_MBUTTONUP);
                let x = (m.mouseData >> 16) as u16;
                let down = matches!(msg, WM_MBUTTONDOWN | WM_XBUTTONDOWN);
                let anywhere = FROM_CUBE.load(Ordering::Acquire);
                if CAPTURE.load(Ordering::Acquire) != 0
                    && down
                    && (anywhere || ours_in_front())
                    && !talking_past(|t| t.is_button(middle, x))
                {
                    use horadric_core::talk_key::Button;
                    let b = match (middle, x) {
                        (true, _) => Some(Button::Middle),
                        (false, 1) => Some(Button::Back),
                        (false, 2) => Some(Button::Forward),
                        _ => None,
                    };
                    if let Some(b) = b {
                        let key = TalkKey::Mouse(b);
                        CAPTURED_UP.store(TalkKey::pack(Some(key)), Ordering::Release);
                        heard(Event::Captured(Captured::Key(key)));
                        return LRESULT(1);
                    }
                }
                let captured = TalkKey::unpack(CAPTURED_UP.load(Ordering::Acquire));
                if !down && captured.is_some_and(|c| c.is_button(middle, x)) {
                    CAPTURED_UP.store(0, Ordering::Release);
                    return LRESULT(1);
                }
                if WATCH.load(Ordering::Acquire) {
                    if let Some(slot) = slot_of(|t| t.is_button(middle, x)) {
                        heard(if down { Event::Down(slot) } else { Event::Up(slot) });
                        return LRESULT(1);
                    }
                }
            }
        }
    }
    CallNextHookEx(None::<HHOOK>, code, wparam, lparam)
}
