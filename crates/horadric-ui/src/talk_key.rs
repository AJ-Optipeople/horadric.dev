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
use horadric_core::talk_key::{
    missed_up, Act, Build, Built, Button, Combo, Input, Matcher, Mode, Presses, Release, Start,
    TalkKey, ALT, CTRL, SHIFT,
};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, GetForegroundWindow, GetMessageW, GetWindowThreadProcessId, KillTimer,
    PeekMessageW, PostThreadMessageW, SetTimer, SetWindowsHookExW, UnhookWindowsHookEx, HC_ACTION,
    HHOOK, KBDLLHOOKSTRUCT, MSG, MSLLHOOKSTRUCT, PM_NOREMOVE, WH_KEYBOARD_LL, WH_MOUSE_LL,
    WINDOWS_HOOK_ID, WM_KEYDOWN, WM_KEYUP, WM_MBUTTONDOWN, WM_MBUTTONUP, WM_SYSKEYDOWN,
    WM_SYSKEYUP, WM_TIMER, WM_USER, WM_XBUTTONDOWN, WM_XBUTTONUP,
};

/// The two talk keys, packed ([`Combo::pack`]), for the hooks to read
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
static SLOTS: Mutex<[Option<Combo>; 2]> = Mutex::new([None, None]);

/// The hook thread, made the first time the keys are watched or captured.
static PUMP: Mutex<Option<u32>> = Mutex::new(None);

/// What the hook thread is told.
const SET: u32 = WM_USER + 1;
/// The hooks heard something; posted by the thread to itself, so the
/// callback returns at once.
const HEARD_MSG: u32 = WM_USER + 2;

/// How often the thread looks at itself: a held press whose up it missed,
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
    /// The combo held for `slot` grew to this, not yet let go.
    Growing {
        slot: usize,
        combo: Combo,
        cube: bool,
    },
}

/// A key pressed while Settings waits for one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Captured {
    Key(Combo),
    /// Esc: the key stays as it was.
    Keep,
    /// Backspace: the slot has no key.
    Clear,
}

static OUT: Mutex<Vec<Heard>> = Mutex::new(Vec::new());

/// What the hooks heard since last time, on the app's thread.
pub(crate) fn take() -> Vec<Heard> {
    OUT.lock()
        .map(|mut o| std::mem::take(&mut *o))
        .unwrap_or_default()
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
pub(crate) fn keys() -> [Option<Combo>; 2] {
    SLOTS.lock().map(|s| *s).unwrap_or_default()
}

pub(crate) fn set_keys(keys: [Option<Combo>; 2]) {
    if let Ok(mut s) = SLOTS.lock() {
        *s = keys;
    }
    for (slot, key) in keys.iter().enumerate() {
        KEYS[slot].store(Combo::pack(*key), Ordering::Release);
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
    Cancel(usize),
    Captured(Captured),
    Growing(Combo),
}

thread_local! {
    // The hook thread's own: the callbacks run on it.
    // The keyboard's hook and the mouse's, each in only while a talk key
    // of its kind is set: a mouse hook is called for every move of the
    // mouse, a thousand times a second with a gaming mouse.
    static KEY_HOOK: Cell<Option<HHOOK>> = const { Cell::new(None) };
    static MOUSE_HOOK: Cell<Option<HHOOK>> = const { Cell::new(None) };
    static PRESSES: RefCell<Presses> = RefCell::new(Presses::default());
    static MATCHER: Cell<Matcher> = Cell::new(Matcher::default());
    static BUILD: RefCell<Build> = RefCell::new(Build::default());
    static EVENTS: RefCell<Vec<Event>> = const { RefCell::new(Vec::new()) };
    static BORN: Cell<Option<Instant>> = const { Cell::new(None) };
    static LAST_BEAT: Cell<Option<Instant>> = const { Cell::new(None) };
    /// The press under way while its grace runs: how it started, its trace
    /// turn, whether the microphone opened, and the grace's timer.
    static QUIET: RefCell<Option<(Start, String, bool, usize)>> = const { RefCell::new(None) };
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
                WM_TIMER if quiet_timer(msg.wParam.0) => grace(),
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
    if !capture {
        BUILD.with(|b| *b.borrow_mut() = Build::default());
    }
    if !watch {
        // A press under way when the watch ended is let go unsaid.
        let held = PRESSES.with(|p| p.borrow().holding());
        PRESSES.with(|p| p.borrow_mut().forget());
        MATCHER.set(Matcher::default());
        // One still in its grace showed nothing, so nothing is taken back.
        if held && quiet_end() {
            crate::dictate::held::release(false);
        } else if held {
            crate::dictate::held::release(false);
            tell(Heard::Up {
                release: Release::Tap,
                held_ms: 0,
            });
        }
    }
    // The keyboard's hook for any combo, since its modifiers are keys; the
    // mouse's only for one with a button.
    let any = combos().iter().any(Option::is_some);
    let mouse = combos()
        .iter()
        .flatten()
        .any(|c| matches!(c.key, Some(TalkKey::Mouse(_))));
    hook(&KEY_HOOK, capture || (watch && any), WH_KEYBOARD_LL);
    hook(&MOUSE_HOOK, capture || (watch && mouse), WH_MOUSE_LL);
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

/// Once a second: a press whose up was missed is let go and sent, and
/// a late beat means this thread stalled, which Windows may have taken a
/// hook out for without a word, so both go in again.
fn beat() {
    let now = now_ms();
    let stuck = PRESSES.with(|p| p.borrow().holding());
    let missed = HELD_SINCE.get().is_some_and(|t| {
        let down = combos()[HELD_SLOT.get()].and_then(|c| c.still_down(mods_now(), key_down));
        // Muted, nothing listens: then the hold is as long as the quiet.
        let quiet = crate::dictate::held::quiet_ms().min(now.saturating_sub(t));
        missed_up(down, quiet)
    });
    if stuck && missed {
        handle(Event::Up(HELD_SLOT.get()));
        MATCHER.set(Matcher::default());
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
            let turn = horadric_core::hireling_trace::new_turn(
                "app",
                horadric_core::hireling_trace::now(),
            );
            horadric_core::hireling_trace::mark(&turn, "talk.down", None, "");
            let opened = LIVE.load(Ordering::Acquire) && crate::dictate::held::press(&turn);
            let start = combos()[slot].map(|c| Start::of(c, now));
            match start {
                Some(s) if !s.shown() => {
                    let timer = unsafe { SetTimer(None, 0, s.left(now) as u32, None) };
                    quiet_end();
                    QUIET.with(|q| *q.borrow_mut() = Some((s, turn, opened, timer)));
                }
                _ => shown_down(turn, opened),
            }
        }
        Event::Up(slot) | Event::Cancel(slot) if quiet_end() => {
            // Still in its grace: nothing was shown, so it goes unsaid.
            if PRESSES
                .with(|p| p.borrow_mut().up(slot, now_ms()))
                .is_some()
            {
                HELD_SINCE.set(None);
                crate::dictate::held::release(false);
            }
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
        Event::Cancel(slot) => {
            let Some((_, held_ms)) = PRESSES.with(|p| p.borrow_mut().up(slot, now_ms())) else {
                return;
            };
            HELD_SINCE.set(None);
            crate::dictate::held::release(false);
            tell(Heard::Up {
                release: Release::Cancel,
                held_ms,
            });
        }
        Event::Growing(combo) => {
            if let Some(slot) = capturing() {
                let cube = FROM_CUBE.load(Ordering::Acquire);
                tell(Heard::Growing { slot, combo, cube });
            }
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

/// What shows of a press: the voice cut and the app told, which brings up
/// the cube and the talker.
fn shown_down(turn: String, opened: bool) {
    let speaking = crate::voice::speaking();
    if speaking {
        // Holding the key over the voice cuts it: the human has the
        // word, and no echo canceller is needed to know it.
        crate::app::hireling::hush();
    }
    tell(Heard::Down {
        turn,
        speaking,
        opened,
    });
}

/// Whether `id` is the grace's timer.
fn quiet_timer(id: usize) -> bool {
    QUIET.with(|q| q.borrow().as_ref().is_some_and(|(_, _, _, t)| *t == id))
}

/// The grace's timer: shown now, unless the clock says a little more is
/// left (a timer may fire early by a tick).
fn grace() {
    let now = now_ms();
    let Some((mut s, turn, opened, timer)) = QUIET.with(|q| q.borrow_mut().take()) else {
        return;
    };
    unsafe {
        let _ = KillTimer(None, timer);
    }
    if s.tick(now) {
        shown_down(turn, opened);
    } else {
        let timer = unsafe { SetTimer(None, 0, s.left(now).max(1) as u32, None) };
        QUIET.with(|q| *q.borrow_mut() = Some((s, turn, opened, timer)));
    }
}

/// Ends a press still in its grace, its timer killed: true when there was
/// one.
fn quiet_end() -> bool {
    let Some((s, turn, _, timer)) = QUIET.with(|q| q.borrow_mut().take()) else {
        return false;
    };
    unsafe {
        let _ = KillTimer(None, timer);
    }
    horadric_core::hireling_trace::mark(&turn, "dropped", None, "talk key, within its grace");
    s.silent_end()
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
    !key_down(vk as u16)
}

fn key_down(vk: u16) -> bool {
    unsafe { GetAsyncKeyState(i32::from(vk)) < 0 }
}

/// The modifiers held just before the event the hook is called for: a
/// low level hook runs before the key's state changes.
fn mods_now() -> u8 {
    let down = |vk: i32| unsafe { GetAsyncKeyState(vk) } < 0;
    [(0x11, CTRL), (0x10, SHIFT), (0x12, ALT)]
        .iter()
        .filter(|(vk, _)| down(*vk))
        .fold(0, |m, (_, b)| m | b)
}

fn combos() -> [Option<Combo>; 2] {
    [0, 1].map(|slot| Combo::unpack(KEYS[slot].load(Ordering::Acquire)))
}

/// Whether the cube's capture lets this press through to talk: it starts
/// a talk key already set, and the cube asks for the other one, so key 1
/// can be tried while key 2 is asked for.
fn talking_past(input: Input, mods: u8) -> bool {
    if !(FROM_CUBE.load(Ordering::Acquire) && WATCH.load(Ordering::Acquire)) {
        return false;
    }
    let mut probe = MATCHER.get();
    matches!(
        probe.event(combos(), input, true, mods).1,
        Some(Act::Down(_))
    )
}

/// What the capture does with `input`, while one waits: true when it
/// swallows it. A down counts only with `front` (the capture's window in
/// front, or any window for the cube's mouse buttons) and only when fresh,
/// not a repeat of a key held as it began; an up of a part held always
/// counts, so the combo is taken wherever the human let go.
fn captured(input: Input, down: bool, front: bool, fresh: bool, mods: u8) -> bool {
    if CAPTURE.load(Ordering::Acquire) == 0 {
        return false;
    }
    if down && (!front || talking_past(input, mods)) {
        return false;
    }
    if down && !fresh {
        // A repeat of the key being held is swallowed as its down was.
        return BUILD.with(|b| {
            b.borrow()
                .combo()
                .key
                .is_some_and(|k| Input::from(k) == input)
        });
    }
    let (swallow, built) = BUILD.with(|b| b.borrow_mut().event(input, down));
    let key = TalkKey::pack(Some(input.key()));
    if swallow && down {
        CAPTURED_UP.store(key, Ordering::Release);
    } else if swallow && CAPTURED_UP.load(Ordering::Acquire) == key {
        CAPTURED_UP.store(0, Ordering::Release);
    }
    match built {
        Built::Nothing => {}
        Built::Keep => heard(Event::Captured(Captured::Keep)),
        Built::Clear => heard(Event::Captured(Captured::Clear)),
        Built::Growing(c) => heard(Event::Growing(c)),
        Built::Took(c) => heard(Event::Captured(Captured::Key(c))),
    }
    swallow
}

/// An up whose down the capture swallowed after the capture ended.
fn captured_up(input: Input) -> bool {
    let key = TalkKey::pack(Some(input.key()));
    if CAPTURED_UP.load(Ordering::Acquire) == key {
        CAPTURED_UP.store(0, Ordering::Release);
        return true;
    }
    false
}

/// What a talk key does with `input`: true when it swallows it.
fn watched(input: Input, down: bool, mods: u8) -> bool {
    if !WATCH.load(Ordering::Acquire) {
        return false;
    }
    let mut m = MATCHER.get();
    let (swallow, act) = m.event(combos(), input, down, mods);
    MATCHER.set(m);
    match act {
        Some(Act::Down(slot)) => heard(Event::Down(slot)),
        Some(Act::Up(slot)) => heard(Event::Up(slot)),
        Some(Act::Cancel(slot)) => heard(Event::Cancel(slot)),
        None => {}
    }
    swallow
}

unsafe extern "system" fn keyboard(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        let k = &*(lparam.0 as *const KBDLLHOOKSTRUCT);
        let msg = wparam.0 as u32;
        let down = matches!(msg, WM_KEYDOWN | WM_SYSKEYDOWN);
        let up = matches!(msg, WM_KEYUP | WM_SYSKEYUP);
        if !stops::key_injected(k.flags.0) && (down || up) {
            let input = Input::Key(k.vkCode as u16);
            let mods = mods_now();
            let front = down && ours_in_front();
            let fresh = down && fresh(k.vkCode);
            let mut swallow = captured(input, down, front, fresh, mods);
            if !swallow && up {
                swallow = captured_up(input);
            }
            // Watched even when the capture took it, unless it swallowed
            // it: a modifier passes to both.
            if !swallow {
                swallow = watched(input, down, mods);
            }
            if swallow {
                return LRESULT(1);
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
        let m = &*(lparam.0 as *const MSLLHOOKSTRUCT);
        if button && !stops::mouse_injected(m.flags) {
            let middle = matches!(msg, WM_MBUTTONDOWN | WM_MBUTTONUP);
            let b = match (middle, (m.mouseData >> 16) as u16) {
                (true, _) => Some(Button::Middle),
                (false, 1) => Some(Button::Back),
                (false, 2) => Some(Button::Forward),
                _ => None,
            };
            if let Some(b) = b {
                let input = Input::Button(b);
                let down = matches!(msg, WM_MBUTTONDOWN | WM_XBUTTONDOWN);
                let mods = mods_now();
                // The cube asked for a button, which types nothing: taken
                // whichever window is in front.
                let front = down && (FROM_CUBE.load(Ordering::Acquire) || ours_in_front());
                let mut swallow = captured(input, down, front, down, mods);
                if !swallow && !down {
                    swallow = captured_up(input);
                }
                if !swallow {
                    swallow = watched(input, down, mods);
                }
                if swallow {
                    return LRESULT(1);
                }
            }
        }
    }
    CallNextHookEx(None::<HHOOK>, code, wparam, lparam)
}
