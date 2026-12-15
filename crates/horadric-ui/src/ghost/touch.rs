//! The Hireling's stops on the app's side (docs/plan/skydive.md, step 3):
//! the human's touch, Esc twice and the talk chord.
//!
//! While the Hireling has a run in flight, from its first allowed action
//! of a turn until the turn ends or pauses, a low level keyboard hook and
//! a low level mouse hook are in. They are out otherwise: a mouse hook is
//! called for every move of the mouse on the machine. What counts is the
//! human's input, never one a program sent (the engine's own included): any
//! key down, any button down, the wheel, and movement past a few pixels
//! (`hireling_stops`), but not movement in the second after a Yes on the
//! orb. A touch pauses the run; Esc twice or the talk chord stops it.
//!
//! The engine that sends the input is another process, `horadric mcp`, and
//! it must look right before every `SendInput`, after the app's yes. So the
//! times go into named shared memory ([`stops::flag_name`]), which the
//! engine reads without a call: the last touch, the last stop, and the hook
//! thread's beat, which says the hooks are still in. Shared memory and not
//! a named event, because a time tells a touch after the engine's yes from
//! one before, and a dead hook from a quiet human, where one bit does not.
//!
//! The hooks live on a thread of their own that does nothing but pump
//! messages: Windows calls a low level hook before it delivers the input
//! to anyone and waits for it, so on the UI thread one slow frame would
//! stall the mouse of the whole machine, and Windows drops a hook that is
//! slow without a word. Not on `input.rs`'s thread: that one lives as long
//! as control is on, which is not the run's life. Each callback reads the
//! flags, compares a point, stores a number; what the Hireling does about
//! a touch is done after it returns.

use std::cell::{Cell, RefCell};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::Mutex;
use std::time::Duration;

use horadric_core::hireling_stops::{self as stops, EscTaps, Input, Movement, Tap};
use horadric_core::hireling_trace as trace;
use windows::core::HSTRING;
use windows::Win32::Foundation::{INVALID_HANDLE_VALUE, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Memory::{
    CreateFileMappingW, MapViewOfFile, FILE_MAP_READ, FILE_MAP_WRITE, PAGE_READWRITE,
};
use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Input::KeyboardAndMouse::VK_ESCAPE;
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, GetMessageW, KillTimer, PeekMessageW, PostThreadMessageW, SetTimer,
    SetWindowsHookExW, UnhookWindowsHookEx, HC_ACTION, HHOOK, KBDLLHOOKSTRUCT, MSG,
    MSLLHOOKSTRUCT, PM_NOREMOVE, WH_KEYBOARD_LL, WH_MOUSE_LL, WM_KEYDOWN, WM_LBUTTONDOWN,
    WM_MBUTTONDOWN, WM_MOUSEHWHEEL, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_RBUTTONDOWN, WM_SYSKEYDOWN,
    WM_TIMER, WM_USER, WM_XBUTTONDOWN,
};

/// A run is in flight: a touch pauses it and Esc is swallowed.
static ACTING: AtomicBool = AtomicBool::new(false);
/// What the hooks heard and the Hireling has not been told: [`TOUCHED`]
/// and [`STOPPED`] bits.
static HEARD: AtomicU8 = AtomicU8::new(0);
const TOUCHED: u8 = 1;
const STOPPED: u8 = 2;
/// The talk chord's stop, told straight from [`chord_down`].
const CHORD: u8 = 4;
/// When [`act`] was last called, for the run's end when nobody says so.
static LAST_ACT: AtomicU64 = AtomicU64::new(0);
/// A run with no allowed action for this long is over, even unsaid: the
/// turn's end should have said so with [`rest`], and a run left in flight
/// would pause the Hireling at the human's next move of the mouse.
const RUN_IDLE_US: u64 = 90_000_000;
/// When a touch last paused a run, so the talk chord pressed right after
/// (its first key was that touch) is still a stop.
static PAUSED_AT: AtomicU64 = AtomicU64::new(0);
/// How long after a touch's pause the talk chord still stops the run.
const CHORD_GRACE_US: u64 = 1_500_000;
/// When the human last said Yes on the orb to a Hireling action, 0 for
/// never: the hook spares their movement for a moment after it
/// ([`stops::is_touch`]). Applied here, by not writing the touch at all,
/// so the app's pause and the engine's look before `SendInput` agree.
static ORB_YES: AtomicU64 = AtomicU64::new(0);
/// Set while the app acts on a Yes from the orb, so the [`act`] it leads
/// to opens the grace and an ordinary yes never does.
static ON_ORB_YES: AtomicBool = AtomicBool::new(false);

/// The shared memory's first word, 0 until it was made.
static MEMORY: AtomicUsize = AtomicUsize::new(0);
/// The hook thread, made once and kept: idle in `GetMessageW` it costs
/// nothing, and starting it again for every run would cost each first
/// action a thread's start.
static PUMP: Mutex<Option<u32>> = Mutex::new(None);
/// Where the hook thread says the hooks are in, for [`act`] waiting on it.
static READY: Mutex<Option<Sender<bool>>> = Mutex::new(None);

/// What the hook thread is told.
const ACT: u32 = WM_USER + 1;
const REST: u32 = WM_USER + 2;
/// The hooks heard something; posted by the hook thread to itself, so the
/// callback returns at once.
const HEARD_MSG: u32 = WM_USER + 3;

/// How long [`act`] waits for the hooks to go in.
const READY_WAIT: Duration = Duration::from_millis(500);
/// A beat this late means the hook thread stalled, and Windows may have
/// dropped its hooks for it.
const STALLED_US: u64 = 250_000;

/// Why a Hireling action is refused when [`act`] could not watch it.
pub(crate) const UNWATCHED: &str = "Horadric could not watch the human's mouse and keys, and \
    the Hireling does not act without that watch; nothing was done";

/// A run of the Hireling's is in flight from now: the hooks go in, if they
/// are not, before this returns. Called right before the app answers yes
/// to a Hireling session's operate action, every time, since the time of
/// that yes goes into the memory for the engine. Some with that time;
/// None when the hooks could not go in or the memory could not be made,
/// and then the answer must be no ([`UNWATCHED`]): the Hireling does not
/// act unwatched.
pub(crate) fn act() -> Option<u64> {
    memory()?;
    let pump = pump()?;
    let (tx, rx) = mpsc::channel();
    if let Ok(mut ready) = READY.lock() {
        *ready = Some(tx);
    }
    unsafe {
        PostThreadMessageW(pump, ACT, WPARAM(0), LPARAM(0)).ok()?;
    }
    if rx.recv_timeout(READY_WAIT) != Ok(true) {
        eprintln!("horadric: the Hireling's hooks did not go in, so it does not act");
        // Hooks that go in late, with no run to end them, would stay in.
        rest();
        return None;
    }
    // Before the run is in flight, so the first move after the Yes is
    // already spared.
    if ON_ORB_YES.swap(false, Ordering::AcqRel) {
        ORB_YES.store(clock(), Ordering::Release);
    }
    ACTING.store(true, Ordering::Release);
    let now = clock();
    LAST_ACT.store(now, Ordering::Release);
    write(stops::W_YES, now);
    Some(now)
}

/// Runs `answer`, the app acting on the human's Yes on the orb: the yes it
/// gives a Hireling action spares the hand moving away from the orb. Taken
/// back after, so a Yes that ends in a refusal leaves nothing behind for a
/// later ordinary yes.
pub(crate) fn on_orb_yes<T>(answer: impl FnOnce() -> T) -> T {
    ON_ORB_YES.store(true, Ordering::Release);
    let done = answer();
    ON_ORB_YES.store(false, Ordering::Release);
    done
}

/// The run is over: the turn ended, or it paused. The hooks come out,
/// once a first Esc tap has had its time to be doubled.
pub(crate) fn rest() {
    ACTING.store(false, Ordering::Release);
    if let Some(pump) = pump_id() {
        unsafe {
            let _ = PostThreadMessageW(pump, REST, WPARAM(0), LPARAM(0));
        }
    }
}

/// Whether a run is in flight.
pub(crate) fn acting() -> bool {
    ACTING.load(Ordering::Acquire)
}

/// Whether the hooks heard a touch or a stop the Hireling has not been
/// told of yet: it is stopped already, the telling is on its way.
pub(crate) fn heard_pending() -> bool {
    HEARD.load(Ordering::Acquire) != 0
}

/// The talk chord went down. While the Hireling acts it is a stop: a
/// prompt sent while a turn runs is only taken at a tool boundary, so "no,
/// stop" would wait behind the rest of a script. Its first key down was a
/// touch that paused the run already, so a chord right after that pause
/// counts as during the run. True when it was a stop. A sentence the
/// orb's open microphone hears is a stop the same way.
pub(crate) fn chord_down() -> bool {
    let now = clock();
    let paused = PAUSED_AT.load(Ordering::Acquire);
    let lately = paused != 0 && now.saturating_sub(paused) <= CHORD_GRACE_US;
    if !acting() && !lately {
        return false;
    }
    write(stops::W_STOP, now);
    PAUSED_AT.store(0, Ordering::Release);
    rest();
    told(CHORD);
    true
}

/// The shared memory, made on first use and kept for the app's life.
fn memory() -> Option<usize> {
    let at = MEMORY.load(Ordering::Acquire);
    if at != 0 {
        return Some(at);
    }
    let name = HSTRING::from(stops::flag_name(horadric_hooks::dev()));
    let at = unsafe {
        // Default security: any program of this user may open it, which
        // only lets it pause the Hireling or, already running as the
        // human, hide a dead hook (the plan's "Who else can write it").
        let mapping = CreateFileMappingW(
            INVALID_HANDLE_VALUE,
            None,
            PAGE_READWRITE,
            0,
            stops::SIZE as u32,
            &name,
        )
        .ok()?;
        MapViewOfFile(mapping, FILE_MAP_READ | FILE_MAP_WRITE, 0, 0, stops::SIZE).Value as usize
    };
    if at == 0 {
        return None;
    }
    MEMORY.store(at, Ordering::Release);
    write(stops::W_MAGIC, stops::MAGIC);
    Some(at)
}

/// Now on the stops' clock, every time the memory holds and the yes the
/// app sends with its answer (`at`): `QueryPerformanceCounter`, one
/// counter for the whole machine, so the engine's process reads the same
/// one, and it never goes back. The wall clock, which Windows sets back
/// now and then, would make a touch after a yes read as one before it.
/// Kept here and in the engine's `takeover/touch.rs` alike, the
/// arithmetic in `hireling_stops::ticks_us`.
fn clock() -> u64 {
    static PER_SECOND: std::sync::OnceLock<i64> = std::sync::OnceLock::new();
    let per_second = *PER_SECOND.get_or_init(|| {
        let mut f = 0;
        let _ = unsafe { QueryPerformanceFrequency(&mut f) };
        f
    });
    let mut ticks = 0;
    let _ = unsafe { QueryPerformanceCounter(&mut ticks) };
    stops::ticks_us(ticks, per_second)
}

/// Writes one word whole, so the engine never reads half of it.
fn write(word: usize, value: u64) {
    let at = MEMORY.load(Ordering::Acquire);
    if at == 0 || word >= stops::WORDS {
        return;
    }
    unsafe { (*(at as *const AtomicU64).add(word)).store(value, Ordering::Release) };
}

fn pump_id() -> Option<u32> {
    *PUMP.lock().ok()?
}

/// The hook thread, started the first time.
fn pump() -> Option<u32> {
    let mut pump = PUMP.lock().ok()?;
    if let Some(id) = *pump {
        return Some(id);
    }
    let (tx, rx) = mpsc::channel::<u32>();
    std::thread::Builder::new()
        .name("hireling-touch".into())
        .spawn(move || run(tx))
        .ok()?;
    *pump = rx.recv().ok();
    *pump
}

thread_local! {
    // The hook thread's own: the callbacks run on it.
    static HOOKS: Cell<Option<(HHOOK, HHOOK)>> = const { Cell::new(None) };
    static MOVES: RefCell<Movement> = RefCell::new(Movement::default());
    static TAPS: RefCell<EscTaps> = RefCell::new(EscTaps::default());
    static BEAT_TIMER: Cell<usize> = const { Cell::new(0) };
    static LINGER_TIMER: Cell<usize> = const { Cell::new(0) };
    static LAST_BEAT: Cell<u64> = const { Cell::new(0) };
}

fn run(ready: Sender<u32>) {
    unsafe {
        // Makes the thread's queue, so a message posted at once is kept.
        let mut msg = MSG::default();
        let _ = PeekMessageW(&mut msg, None, WM_USER, WM_USER, PM_NOREMOVE);
        let _ = ready.send(GetCurrentThreadId());
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            if !msg.hwnd.is_invalid() {
                continue;
            }
            match msg.message {
                ACT => {
                    end_timer(&LINGER_TIMER);
                    let fresh = HOOKS.get().is_none();
                    let ok = hooks_in();
                    if fresh {
                        MOVES.with(|m| m.borrow_mut().reset());
                    }
                    if let Some(tx) = READY.lock().ok().and_then(|mut r| r.take()) {
                        let _ = tx.send(ok);
                    }
                }
                REST => maybe_out(),
                HEARD_MSG => {
                    let bits = HEARD.swap(0, Ordering::AcqRel);
                    if bits != 0 {
                        if bits & STOPPED == 0 {
                            PAUSED_AT.store(clock(), Ordering::Release);
                        }
                        ACTING.store(false, Ordering::Release);
                        told(bits);
                    }
                    maybe_out();
                }
                WM_TIMER if msg.wParam.0 == BEAT_TIMER.get() => beat(),
                WM_TIMER if msg.wParam.0 == LINGER_TIMER.get() => {
                    end_timer(&LINGER_TIMER);
                    maybe_out();
                }
                _ => {}
            }
        }
    }
}

/// Puts both hooks in and starts the beat, unless they are in. Whether
/// they are.
fn hooks_in() -> bool {
    if HOOKS.get().is_some() {
        return true;
    }
    let module = unsafe { GetModuleHandleW(None) }.ok().map(Into::into);
    let keys = unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard), module, 0) };
    let mouse = unsafe { SetWindowsHookExW(WH_MOUSE_LL, Some(mouse), module, 0) };
    match (keys, mouse) {
        (Ok(k), Ok(m)) => {
            HOOKS.set(Some((k, m)));
            LAST_BEAT.set(0);
            beat();
            if BEAT_TIMER.get() == 0 {
                BEAT_TIMER.set(unsafe { SetTimer(None, 0, stops::BEAT_EVERY_MS, None) });
            }
            true
        }
        (k, m) => {
            for hook in [k.ok(), m.ok()].into_iter().flatten() {
                let _ = unsafe { UnhookWindowsHookEx(hook) };
            }
            false
        }
    }
}

/// Takes both hooks out and stops the beat, so the engine refuses from
/// now on.
fn hooks_out() {
    end_timer(&BEAT_TIMER);
    if let Some((k, m)) = HOOKS.take() {
        unsafe {
            let _ = UnhookWindowsHookEx(k);
            let _ = UnhookWindowsHookEx(m);
        }
    }
}

/// Out unless a run is in flight or a first Esc tap waits for its second,
/// which then has the rest of its time.
fn maybe_out() {
    if ACTING.load(Ordering::Acquire) {
        return;
    }
    let left = TAPS.with(|t| t.borrow().left(clock()));
    if left == 0 {
        end_timer(&LINGER_TIMER);
        hooks_out();
        return;
    }
    if LINGER_TIMER.get() == 0 {
        let ms = (left / 1000) as u32 + 1;
        LINGER_TIMER.set(unsafe { SetTimer(None, 0, ms, None) });
    }
}

fn end_timer(timer: &'static std::thread::LocalKey<Cell<usize>>) {
    let id = timer.replace(0);
    if id != 0 {
        unsafe {
            let _ = KillTimer(None, id);
        }
    }
}

/// The beat, ten times a second while the hooks are in. A late one means
/// this thread stalled, and Windows may have taken a hook out for being
/// slow without saying so: both go in again, to be sure.
fn beat() {
    let now = clock();
    if ACTING.load(Ordering::Acquire)
        && now.saturating_sub(LAST_ACT.load(Ordering::Acquire)) > RUN_IDLE_US
    {
        ACTING.store(false, Ordering::Release);
        maybe_out();
        if HOOKS.get().is_none() {
            return;
        }
    }
    let last = LAST_BEAT.replace(now);
    if last != 0 && now.saturating_sub(last) > STALLED_US {
        if let Some((k, m)) = HOOKS.take() {
            unsafe {
                let _ = UnhookWindowsHookEx(k);
                let _ = UnhookWindowsHookEx(m);
            }
        }
        if !hooks_in() {
            // No beat then: the engine refuses, as it must.
            hooks_out();
            return;
        }
    }
    write(stops::W_BEAT, now);
}

/// A human touch while a run is in flight.
fn touch(now: u64) {
    write(stops::W_TOUCH, now);
    heard(TOUCHED);
}

/// Esc twice: a stop, which is a touch as well.
fn stop(now: u64) {
    write(stops::W_STOP, now);
    write(stops::W_TOUCH, now);
    heard(STOPPED);
}

/// Tells the hook thread itself, after the callback has returned.
fn heard(bit: u8) {
    if HEARD.fetch_or(bit, Ordering::AcqRel) & bit == 0 {
        unsafe {
            let _ = PostThreadMessageW(GetCurrentThreadId(), HEARD_MSG, WPARAM(0), LPARAM(0));
        }
    }
}

unsafe extern "system" fn keyboard(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        let k = &*(lparam.0 as *const KBDLLHOOKSTRUCT);
        if !stops::key_injected(k.flags.0) {
            let down = matches!(wparam.0 as u32, WM_KEYDOWN | WM_SYSKEYDOWN);
            let acting = ACTING.load(Ordering::Acquire);
            let now = clock();
            if k.vkCode == u32::from(VK_ESCAPE.0) {
                let swallow = TAPS.with(|t| {
                    let mut t = t.borrow_mut();
                    if !down {
                        return t.up();
                    }
                    let (tap, swallow) = t.down(now, acting);
                    match tap {
                        Tap::First if acting => touch(now),
                        Tap::Second => stop(now),
                        _ => {}
                    }
                    swallow
                });
                if swallow {
                    return LRESULT(1);
                }
            } else if down && acting {
                touch(now);
            }
        }
    }
    CallNextHookEx(None::<HHOOK>, code, wparam, lparam)
}

unsafe extern "system" fn mouse(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        let m = &*(lparam.0 as *const MSLLHOOKSTRUCT);
        let injected = stops::mouse_injected(m.flags);
        let acting = ACTING.load(Ordering::Acquire);
        match wparam.0 as u32 {
            WM_MOUSEMOVE => {
                let now = clock();
                // Seen even while spared, so the first move after the
                // grace is measured from where the pointer is then.
                let moved = MOVES.with(|v| v.borrow_mut().see(now, m.pt.x, m.pt.y, injected));
                let orb_yes = ORB_YES.load(Ordering::Acquire);
                if moved && acting && stops::is_touch(Input::Move, now, orb_yes) {
                    touch(now);
                }
            }
            WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_XBUTTONDOWN | WM_MOUSEWHEEL
            | WM_MOUSEHWHEEL
                if !injected && acting =>
            {
                let now = clock();
                if stops::is_touch(Input::Button, now, ORB_YES.load(Ordering::Acquire)) {
                    touch(now);
                }
            }
            _ => {}
        }
    }
    CallNextHookEx(None::<HHOOK>, code, wparam, lparam)
}

/// Hands what the hooks heard to the Hireling, which takes it from any
/// thread: a touch pauses it, and "go on" from the human resumes it as a
/// new command; Esc twice ends the talker's turn and drops what it
/// planned; the talk chord does both, since the human is about to speak.
/// The engine has refused any input after either already, from the
/// shared memory.
fn told(bits: u8) {
    trace::mark_here(
        if bits & STOPPED != 0 { "hireling.stop" } else { "hireling.touch" },
        None,
        "",
    );
    if bits & (TOUCHED | CHORD) != 0 {
        crate::app::hireling::pause();
    }
    if bits & (STOPPED | CHORD) != 0 {
        crate::app::hireling::interrupt();
    }
}
