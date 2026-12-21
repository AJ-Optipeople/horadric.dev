//! The Hireling's stops on the app's side (docs/plan/skydive.md, step 3):
//! the human's touch, Esc twice and the talk chord.
//!
//! While the Hireling has a run in flight, from its first allowed action
//! of a turn until the turn ends or is stopped, a low level keyboard hook
//! and a low level mouse hook are in. While the Hireling is only seen at
//! work (thinking, speaking, a task handed over) they are in too,
//! [`watch`], but only Esc counts then, once to cut the voice and twice to
//! stop. They are out otherwise: a mouse hook is called for every move of
//! the mouse on the machine. What counts is the human's input, never one a
//! program sent (the engine's own included): any key down, any button
//! down, the wheel, and movement past a few pixels (`hireling_stops`), but
//! not movement in the second after a Yes on the orb. A touch ends
//! nothing: the engine waits with its next input until the hand is off and
//! goes on by itself (decided 2026-12-21). Esc twice or the talk chord
//! stops the run.
//!
//! The engine that sends the input is another process, `horadric mcp`, and
//! it must look right before every `SendInput`, after the app's yes. So the
//! times go into named shared memory ([`stops::flag_name`]), which the
//! engine reads without a call: the last touch, the last stop, and the hook
//! thread's beat, which says the hooks are still in. Shared memory and not
//! a named event, because a time tells how long the hand has been off, and
//! a stop after the engine's yes from one before, where one bit does not.
//! Hooks that would not go in are tried again with every beat, and the
//! Hireling acts meanwhile.
//!
//! The hooks live on a thread of their own that does nothing but pump
//! messages: Windows calls a low level hook before it delivers the input
//! to anyone and waits for it, so on the UI thread one slow frame would
//! stall the mouse of the whole machine, and Windows drops a hook that is
//! slow without a word. Not on `input.rs`'s thread: that one lives as long
//! as control is on, which is not the run's life. Each callback reads the
//! flags, compares a point, stores a number; what the Hireling does about
//! a touch is done after it returns.
//!
//! In a program that runs as administrator these hooks most likely hear
//! nothing, and the elevated helper hooks the human's input itself. What
//! it hears it publishes in memory of its own ([`stops::helper_flag_name`]),
//! labelled high so nothing that is not elevated can write it. The app
//! reads it ([`from_helper`]) before every yes and with every beat, to
//! stop the Hireling as its own hooks would, and takes its word on what to
//! spare: the human answering the helper's own question.

use std::cell::{Cell, RefCell};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::Mutex;
use std::time::Duration;

use horadric_core::hireling_stops::{self as stops, EscTaps, HelperFlag, Input, Movement, Tap};
use horadric_core::hireling_trace as trace;
use windows::core::HSTRING;
use windows::Win32::Foundation::{
    CloseHandle, LocalFree, HANDLE, HLOCAL, INVALID_HANDLE_VALUE, LPARAM, LRESULT, WPARAM,
};
use windows::Win32::Security::Authorization::{GetSecurityInfo, SE_KERNEL_OBJECT};
use windows::Win32::Security::{
    GetAce, GetSidSubAuthority, GetSidSubAuthorityCount, ACE_HEADER, ACL,
    LABEL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID, SYSTEM_MANDATORY_LABEL_ACE,
};
use windows::Win32::Storage::FileSystem::READ_CONTROL;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Memory::{
    CreateFileMappingW, MapViewOfFile, OpenFileMappingW, FILE_MAP_READ, FILE_MAP_WRITE,
    PAGE_READWRITE,
};
use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Input::KeyboardAndMouse::VK_ESCAPE;
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, GetMessageW, KillTimer, PeekMessageW, PostThreadMessageW, SetTimer,
    SetWindowsHookExW, UnhookWindowsHookEx, HC_ACTION, HHOOK, KBDLLHOOKSTRUCT, MSG, MSLLHOOKSTRUCT,
    PM_NOREMOVE, WH_KEYBOARD_LL, WH_MOUSE_LL, WM_KEYDOWN, WM_LBUTTONDOWN, WM_MBUTTONDOWN,
    WM_MOUSEHWHEEL, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_RBUTTONDOWN, WM_SYSKEYDOWN, WM_TIMER, WM_USER,
    WM_XBUTTONDOWN,
};

/// A run is in flight: a touch holds its next input back and Esc is
/// swallowed.
static ACTING: AtomicBool = AtomicBool::new(false);
/// The Hireling is seen at work with no run in flight ([`watch`]): Esc
/// twice stops it, nothing is swallowed and no touch counts.
static WATCHING: AtomicBool = AtomicBool::new(false);
/// What the hooks heard and the Hireling has not been told: [`STOPPED`]
/// and [`HUSHED`] bits. A touch is not among them: it is the engine's to
/// wait for, from the memory.
static HEARD: AtomicU8 = AtomicU8::new(0);
const STOPPED: u8 = 2;
/// The talk chord's stop, told straight from [`chord_down`].
const CHORD: u8 = 4;
/// Esc once while the voice is heard and no run is in flight: the voice
/// is cut and nothing else. No stop, so nothing waits on it as one
/// ([`heard_pending`]).
const HUSHED: u8 = 8;
/// When [`act`] was last called, for the run's end when nobody says so.
static LAST_ACT: AtomicU64 = AtomicU64::new(0);
/// When the human last touched the mouse or the keys in a run.
static LAST_TOUCH: AtomicU64 = AtomicU64::new(0);
/// A run with neither an allowed action nor a touch for this long is over,
/// even unsaid: the turn's end should have said so with [`rest`]. The
/// touch counts because an action may be waiting for the hand to be off.
const RUN_IDLE_US: u64 = 90_000_000;
/// And over this long after its last allowed action whatever the hand
/// does: a human at work would otherwise keep a run nobody ended in
/// flight, and their Esc swallowed, for as long as they work.
const RUN_MOST_US: u64 = 900_000_000;
/// When the human last said Yes on the orb to a Hireling action, 0 for
/// never: the hook spares their movement for a moment after it
/// ([`stops::is_touch`]). Applied here, by not writing the touch at all,
/// so every look before a `SendInput` agrees.
static ORB_YES: AtomicU64 = AtomicU64::new(0);
/// Set while the app acts on a Yes from the orb, so the [`act`] it leads
/// to opens the grace and an ordinary yes never does.
static ON_ORB_YES: AtomicBool = AtomicBool::new(false);

/// The shared memory's first word, 0 until it was made.
static MEMORY: AtomicUsize = AtomicUsize::new(0);

/// The `hireling_elevated` setting: the Hireling works in programs that
/// run as administrator, through the elevated helper and its own hooks.
/// Off until the human has tried those (docs/hireling-testing.md).
static ELEVATED: AtomicBool = AtomicBool::new(false);

/// The elevated helper's memory, mapped read only, 0 until it was found.
static HELPER: AtomicUsize = AtomicUsize::new(0);
/// Its label says only an elevated process could have written it.
static HELPER_TRUSTED: AtomicBool = AtomicBool::new(false);
/// When the helper's memory was last looked for, so a missing one costs
/// a call at most twice a second.
static HELPER_LOOKED: AtomicU64 = AtomicU64::new(0);
/// The helper's touch and stop the Hireling was last told of.
static HELPER_SEEN: Mutex<(u64, u64)> = Mutex::new((0, 0));
const HELPER_LOOK_US: u64 = 500_000;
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
const WATCH: u32 = WM_USER + 4;

/// How long [`act`] waits for the hooks to go in.
const READY_WAIT: Duration = Duration::from_millis(500);
/// A beat this late means the hook thread stalled, and Windows may have
/// dropped its hooks for it.
const STALLED_US: u64 = 250_000;

/// Said on the orb when Windows asks the human to let the elevated helper
/// run: only they may answer it, and the Hireling never touches it.
pub(crate) const WINDOWS_ASKS: &str =
    "Windows is asking you for administrator rights for my helper. Only you can answer it.";

/// Why a Hireling action was refused when [`act`] could not watch it.
/// Since 2026-12-21 [`act`] always answers with a time, so this is never
/// said.
pub(crate) const UNWATCHED: &str = "Horadric could not watch the human's mouse and keys, and \
    the Hireling does not act without that watch; nothing was done";

/// A run of the Hireling's is in flight from now: the hooks go in, if they
/// are not, before this returns. Called right before the app answers yes
/// to a Hireling session's operate action, every time, since the time of
/// that yes goes into the memory for the engine. Always Some, with that
/// time: hooks that will not go in are tried again with every beat, and
/// the Hireling is not held up for them (decided 2026-12-21).
pub(crate) fn act() -> Option<u64> {
    let kept = memory().is_some();
    // Found now if it is up, so what it heard before this run is behind it.
    from_helper();
    // Before the run is in flight, so the first move after the Yes is
    // already spared.
    if ON_ORB_YES.swap(false, Ordering::AcqRel) {
        ORB_YES.store(clock(), Ordering::Release);
    }
    // The yes counts from before the wait for the hooks, so a stop during
    // it is a stop of this action.
    let now = clock();
    LAST_ACT.store(now, Ordering::Release);
    ACTING.store(true, Ordering::Release);
    if !(kept && hooks_asked_in()) {
        eprintln!("horadric: the Hireling's hooks are not in, so it acts unwatched for now");
        trace::mark_here("hireling.unwatched", None, "");
    }
    write(stops::W_YES, now);
    Some(now)
}

/// Has the hook thread put the hooks in and waits for its word on it.
fn hooks_asked_in() -> bool {
    let Some(pump) = pump() else {
        return false;
    };
    let (tx, rx) = mpsc::channel();
    if let Ok(mut ready) = READY.lock() {
        *ready = Some(tx);
    }
    unsafe { PostThreadMessageW(pump, ACT, WPARAM(0), LPARAM(0)) }.is_ok()
        && rx.recv_timeout(READY_WAIT) == Ok(true)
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

/// The run is over: the turn ended, or it was stopped. The hooks come out,
/// once a first Esc tap has had its time to be doubled.
pub(crate) fn rest() {
    ACTING.store(false, Ordering::Release);
    if let Some(pump) = pump_id() {
        unsafe {
            let _ = PostThreadMessageW(pump, REST, WPARAM(0), LPARAM(0));
        }
    }
}

/// Whether the Hireling is seen at work (`busy`), from the thread that
/// draws: while it is, the keyboard hook is in so Esc twice stops it even
/// when it only thinks or speaks.
pub(crate) fn watch(busy: bool) {
    if WATCHING.swap(busy, Ordering::AcqRel) == busy {
        return;
    }
    let pump = match busy {
        true => pump(),
        false => pump_id(),
    };
    if let Some(pump) = pump {
        unsafe {
            let _ = PostThreadMessageW(pump, if busy { WATCH } else { REST }, WPARAM(0), LPARAM(0));
        }
    }
}

/// Whether a run is in flight.
pub(crate) fn acting() -> bool {
    ACTING.load(Ordering::Acquire)
}

/// Whether the hooks heard a stop the Hireling has not been told of yet:
/// it is stopped already, the telling is on its way. The elevated helper's
/// are looked at here too, so a yes is never given after a stop only the
/// helper heard. A touch is none of this: the engine waits it out.
pub(crate) fn heard_pending() -> bool {
    from_helper();
    HEARD.load(Ordering::Acquire) & STOPPED != 0
}

/// The `hireling_elevated` setting from the state file, at the app's
/// start, or from Settings.
pub(crate) fn set_elevated_saved(on: bool) {
    ELEVATED.store(on, Ordering::Release);
}

/// The `hireling_elevated` setting, for the state file and the rule that
/// keeps the Hireling out of programs that run as administrator.
pub(crate) fn elevated_saved() -> bool {
    ELEVATED.load(Ordering::Acquire)
}

/// Takes in what the elevated helper's hooks heard since last time: a
/// touch the engine waits for and a double Esc that stops the Hireling, as
/// the app's own hooks would. Written into the app's memory too, so the engine's look
/// between a script's actions sees it.
fn from_helper() {
    let Some(h) = helper_flag() else {
        return;
    };
    let Ok(mut seen) = HELPER_SEEN.lock() else {
        return;
    };
    let (touched, stopped) = stops::helper_news(*seen, &h);
    if !touched && !stopped {
        return;
    }
    *seen = (h.touch.max(seen.0), h.stop.max(seen.1));
    drop(seen);
    if touched {
        write(stops::W_TOUCH, h.touch);
        LAST_TOUCH.store(h.touch, Ordering::Release);
    }
    if stopped {
        write(stops::W_STOP, h.stop);
        heard_from_helper(STOPPED);
    }
}

/// Hands the helper's news to the hook thread, as its own hooks do, or
/// straight to the Hireling when there is no hook thread yet.
fn heard_from_helper(bits: u8) {
    if HEARD.fetch_or(bits, Ordering::AcqRel) & bits == bits {
        return;
    }
    match pump_id() {
        Some(pump) => unsafe {
            let _ = PostThreadMessageW(pump, HEARD_MSG, WPARAM(0), LPARAM(0));
        },
        None => {
            let bits = HEARD.swap(0, Ordering::AcqRel);
            if bits != 0 {
                ACTING.store(false, Ordering::Release);
                told(bits);
            }
        }
    }
}

/// The helper's memory as it is now, None while no helper made one.
fn helper_flag() -> Option<HelperFlag> {
    let at = helper_view()?;
    Some(read_helper(at))
}

/// The helper's memory, read in a hook's callback too: only loads.
fn read_helper(at: usize) -> HelperFlag {
    let mut w = [0u64; stops::HELPER_WORDS];
    for (i, word) in w.iter_mut().enumerate() {
        // The view is HELPER_SIZE long and stays mapped for the app's life.
        *word = unsafe { (*(at as *const AtomicU64).add(i)).load(Ordering::Acquire) };
    }
    HelperFlag::from_words(w)
}

/// Whether the helper says to spare the human's `input` at `now`: they are
/// answering its own question, or moving off its yes.
fn helper_spares(input: Input, now: u64) -> bool {
    let at = HELPER.load(Ordering::Acquire);
    at != 0
        && stops::helper_spares(
            &read_helper(at),
            HELPER_TRUSTED.load(Ordering::Acquire),
            input,
            now,
        )
}

/// Maps the helper's memory once it is there, kept for the app's life:
/// a later helper finds it and writes on. What was in it before counts as
/// seen.
fn helper_view() -> Option<usize> {
    let at = HELPER.load(Ordering::Acquire);
    if at != 0 {
        return Some(at);
    }
    let now = clock();
    let last = HELPER_LOOKED.load(Ordering::Acquire);
    if last != 0 && now.saturating_sub(last) < HELPER_LOOK_US {
        return None;
    }
    HELPER_LOOKED.store(now, Ordering::Release);
    let name = HSTRING::from(stops::helper_flag_name(horadric_hooks::dev()));
    let (at, trusted) = unsafe {
        let mapping = OpenFileMappingW(FILE_MAP_READ.0 | READ_CONTROL.0, false, &name).ok()?;
        let trusted = labelled_high(mapping);
        let at = MapViewOfFile(mapping, FILE_MAP_READ, 0, 0, stops::HELPER_SIZE).Value as usize;
        // The view keeps the memory, the handle is not needed.
        let _ = CloseHandle(mapping);
        (at, trusted)
    };
    if at == 0 {
        return None;
    }
    let h = read_helper(at);
    if let Ok(mut seen) = HELPER_SEEN.lock() {
        *seen = (h.touch, h.stop);
    }
    HELPER_TRUSTED.store(trusted, Ordering::Release);
    HELPER.store(at, Ordering::Release);
    Some(at)
}

/// Whether the object `handle` carries a label only an elevated process
/// could have put on it (`hireling_stops::labelled_high`). The elevated
/// helper checks the same of this memory before it writes in it.
unsafe fn labelled_high(handle: HANDLE) -> bool {
    let mut sacl: *mut ACL = std::ptr::null_mut();
    let mut sd = PSECURITY_DESCRIPTOR::default();
    let read = GetSecurityInfo(
        handle,
        SE_KERNEL_OBJECT,
        LABEL_SECURITY_INFORMATION,
        None,
        None,
        None,
        Some(&mut sacl),
        Some(&mut sd),
    );
    let mut high = false;
    if read.is_ok() && !sacl.is_null() {
        let mut ace: *mut core::ffi::c_void = std::ptr::null_mut();
        if GetAce(sacl, 0, &mut ace).is_ok() && !ace.is_null() {
            let header = &*(ace as *const ACE_HEADER);
            // SYSTEM_MANDATORY_LABEL_ACE_TYPE
            if header.AceType == 0x11 {
                let label = &*(ace as *const SYSTEM_MANDATORY_LABEL_ACE);
                let sid = PSID(&label.SidStart as *const u32 as *mut _);
                let count = *GetSidSubAuthorityCount(sid);
                if count > 0 {
                    let rid = *GetSidSubAuthority(sid, u32::from(count) - 1);
                    high = stops::labelled_high(rid, label.Mask);
                }
            }
        }
    }
    if !sd.0.is_null() {
        let _ = LocalFree(Some(HLOCAL(sd.0)));
    }
    high
}

/// The talk chord went down. While the Hireling acts it is a stop: a
/// prompt sent while a turn runs is only taken at a tool boundary, so "no,
/// stop" would wait behind the rest of a script. Its first key down was a
/// touch, which holds the run's input back but leaves it in flight. True
/// when it was a stop. A sentence the orb's open microphone hears is a
/// stop the same way.
pub(crate) fn chord_down() -> bool {
    if !acting() {
        return false;
    }
    write(stops::W_STOP, clock());
    rest();
    told(CHORD);
    true
}

/// The human said or typed "stop": written into the memory as Esc twice
/// is, so the engine refuses any input of an action already allowed, and
/// a `takeover_do` script drops the rest. Written even when no run is in
/// flight: it only refuses what was allowed before now.
pub(crate) fn stop_now() {
    if memory().is_some() {
        write(stops::W_STOP, clock());
    }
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
        // only lets it stop the Hireling or, already running as the human,
        // hide a touch or a stop (the plan's "Who else can write it").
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
    /// Esc taps while only [`WATCHING`]: kept apart from [`TAPS`], whose
    /// swallowing would eat the human's Esc in their own program.
    static WATCH_TAPS: RefCell<EscTaps> = RefCell::new(EscTaps::default());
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
                    // Asked twice: a hook Windows refuses once it most
                    // often takes the next time.
                    let ok = hooks_in() || hooks_in();
                    beat_on();
                    if fresh {
                        MOVES.with(|m| m.borrow_mut().reset());
                    }
                    if let Some(tx) = READY.lock().ok().and_then(|mut r| r.take()) {
                        let _ = tx.send(ok);
                    }
                }
                WATCH => {
                    end_timer(&LINGER_TIMER);
                    if HOOKS.get().is_none() {
                        hooks_in();
                        MOVES.with(|m| m.borrow_mut().reset());
                    }
                    beat_on();
                }
                REST => maybe_out(),
                HEARD_MSG => {
                    let bits = HEARD.swap(0, Ordering::AcqRel);
                    // A hush alone ends no run.
                    if bits & STOPPED != 0 {
                        ACTING.store(false, Ordering::Release);
                    }
                    if bits != 0 {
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

/// Starts the beat, which also tries the hooks again when they would not
/// go in.
fn beat_on() {
    if BEAT_TIMER.get() == 0 {
        BEAT_TIMER.set(unsafe { SetTimer(None, 0, stops::BEAT_EVERY_MS, None) });
    }
}

/// Puts both hooks in, unless they are in. Whether they are.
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
            write(stops::W_BEAT, clock());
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

/// Takes both hooks out and stops the beat.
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
    if ACTING.load(Ordering::Acquire) || WATCHING.load(Ordering::Acquire) {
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

/// The beat, ten times a second while the hooks are wanted. A late one
/// means this thread stalled, and Windows may have taken a hook out for
/// being slow without saying so: both go in again, to be sure. Hooks that
/// are not in are tried again, and until they are the memory has no beat.
fn beat() {
    from_helper();
    let now = clock();
    let acted = LAST_ACT.load(Ordering::Acquire);
    let used = acted.max(LAST_TOUCH.load(Ordering::Acquire));
    if ACTING.load(Ordering::Acquire)
        && (now.saturating_sub(used) > RUN_IDLE_US || now.saturating_sub(acted) > RUN_MOST_US)
    {
        ACTING.store(false, Ordering::Release);
        maybe_out();
        if BEAT_TIMER.get() == 0 {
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
    }
    if hooks_in() {
        write(stops::W_BEAT, now);
    }
}

/// A human touch while a run is in flight: only written down, for the
/// engine to wait until the hand is off.
fn touch(now: u64) {
    write(stops::W_TOUCH, now);
    LAST_TOUCH.store(now, Ordering::Release);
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
            let now = clock();
            // Answering the helper's own question: Esc there is its no.
            let acting = ACTING.load(Ordering::Acquire) && !helper_spares(Input::Key, now);
            let watched = !ACTING.load(Ordering::Acquire)
                && WATCHING.load(Ordering::Acquire)
                && !TAPS.with(|t| t.borrow().pending(now));
            if k.vkCode == u32::from(VK_ESCAPE.0) && watched {
                WATCH_TAPS.with(|t| {
                    let mut t = t.borrow_mut();
                    if !down {
                        t.up();
                        return;
                    }
                    match t.down(now, true).0 {
                        Tap::Second => stop(now),
                        // Once cuts the voice, twice stops the work too.
                        Tap::First if crate::voice::speaking() => heard(HUSHED),
                        _ => {}
                    }
                });
                // An up whose down went to the run's taps is theirs to
                // swallow.
                if !down && TAPS.with(|t| t.borrow_mut().up()) {
                    return LRESULT(1);
                }
            } else if k.vkCode == u32::from(VK_ESCAPE.0) {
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
                if moved
                    && acting
                    && stops::is_touch(Input::Move, now, orb_yes)
                    && !helper_spares(Input::Move, now)
                {
                    touch(now);
                }
            }
            WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_XBUTTONDOWN | WM_MOUSEWHEEL
            | WM_MOUSEHWHEEL
                if !injected && acting =>
            {
                let now = clock();
                if stops::is_touch(Input::Button, now, ORB_YES.load(Ordering::Acquire))
                    && !helper_spares(Input::Button, now)
                {
                    touch(now);
                }
            }
            _ => {}
        }
    }
    CallNextHookEx(None::<HHOOK>, code, wparam, lparam)
}

/// Hands what the hooks heard to the Hireling, which takes it from any
/// thread: Esc twice and the talk chord end the talker's turn and drop
/// what it planned. The engine has refused any input after either already,
/// from the shared memory.
fn told(bits: u8) {
    if bits & (STOPPED | CHORD) != 0 {
        trace::mark_here("hireling.stop", None, "");
        crate::app::hireling::interrupt();
    } else if bits & HUSHED != 0 {
        trace::mark_here("hireling.hush", None, "esc once");
        crate::app::hireling::hush();
    }
}
