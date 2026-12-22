//! The app's side of the talk key (decided 2026-12-20, docs/plan/skydive.md,
//! Push to talk): the Hireling is ready the moment Horadric runs, and a
//! held key in any program speaks to it.
//!
//! What is ready, and what it costs. The talk key's hooks are in from the
//! start ([`crate::talk_key`]), a thread idle in its message loop. The
//! speech model is loaded at the start ([`crate::dictate::held::prepare`]),
//! if it is on this machine: the memory the writer would hold after the
//! first sentence anyway, for no CPU while nothing is said. The talker, a
//! `claude` process, is not started until the first press: kept up from
//! the start, it would be a process and its memory for every Horadric run,
//! used or not, and the first sentence takes longer to say than it takes
//! to start. Nothing listens until the key is held.
//!
//! The cube comes up as the key goes down, so the human sees it heard
//! them, and goes away again once the answer is done ([`IDLE_FOR`]),
//! unless the human called it up themselves. Over a game in exclusive full
//! screen it stays away, since a window coming up over one can throw the
//! game out of its full screen: the voice answers there, and a soft tick
//! says the microphone opened.
//!
//! No key is watched until the human chose one (decided 2026-12-20, "the
//! first time a user starts the Hireling, they must set their own hotkey
//! for push to talk"): a default swallowed unasked is a mouse button that
//! stopped working for no reason the human can see. So the cube's first
//! start asks for key 1 before anything else, on the cube itself, the
//! press picking it, then offers key 2 ([`horadric_core::talk_key::Pick`]).

use std::cell::RefCell;
use std::time::{Duration, Instant};

use horadric_core::hireling_trace as trace;
use horadric_core::saved::SavedState;
use horadric_core::talk_key::{self as keys, Combo, Mode, Pick, Release, TalkKey, TapDoes};
use windows::Win32::UI::Shell::SHQueryUserNotificationState;
use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};

use super::super::App;
use crate::orb::{self, OrbState};
use crate::talk_key::{self as watch, Captured, Heard};

/// The cube brought up by the key goes away once the Hireling has been
/// idle this long: time to read its last line.
const IDLE_FOR: Duration = Duration::from_secs(4);

/// Said on the cube when a program that runs as administrator comes to
/// the front: Windows keeps the talk key's hooks out of its input.
const ELEVATED: &str = "This window runs as administrator, so I can't hear your talk key here.";

/// What the app keeps of the talk key, on the thread that draws.
#[derive(Default)]
struct Talk {
    /// Whether the voice was heard and the Hireling at work as the key
    /// went down, for what a tap does.
    spoke: bool,
    busy: bool,
    /// Since when the cube the key brought has had nothing to show.
    idle_since: Option<Instant>,
    /// The window last seen in front, and the processes running as
    /// administrator already told of.
    front: isize,
    told: Vec<u32>,
    /// The cube asking for the talk keys, from its first start or its
    /// menu, until the first talk or until it goes away.
    pick: Option<Pick>,
}

thread_local! {
    static TALK: RefCell<Talk> = RefCell::new(Talk::default());
}

fn with<R>(f: impl FnOnce(&mut Talk) -> R) -> R {
    TALK.with(|t| f(&mut t.borrow_mut()))
}

/// The talk key's settings from the state file, at the start, and the
/// Hireling made ready.
pub(crate) fn load(saved: &SavedState) {
    let dev = horadric_hooks::dev();
    watch::set_mode(saved.hireling_talk_mode);
    let chosen = keys::chosen_before(
        saved.hireling_talk_key_chosen,
        saved.hireling_talk_key.as_deref(),
        saved.hireling_talk_key2.as_deref(),
    );
    watch::set_chosen(chosen);
    watch::set_keys(match chosen {
        true => [
            keys::saved(saved.hireling_talk_key.as_deref(), default_mouse(dev)),
            keys::saved(saved.hireling_talk_key2.as_deref(), default_key(dev)),
        ],
        false => [None, None],
    });
    if watch::mode().is_push() {
        crate::dictate::held::prepare();
    }
    arm();
}

/// What the state file keeps of them.
pub(crate) fn save(saved: &mut SavedState) {
    let dev = horadric_hooks::dev();
    let [first, second] = watch::keys();
    saved.hireling_talk_mode = watch::mode();
    saved.hireling_talk_key_chosen = watch::chosen();
    if watch::chosen() {
        saved.hireling_talk_key = keys::to_save(first, default_mouse(dev));
        saved.hireling_talk_key2 = keys::to_save(second, default_key(dev));
    }
}

/// The slots' defaults, which a chosen slot equal to them is saved as.
fn default_mouse(dev: bool) -> Combo {
    Combo::single(TalkKey::default_mouse(dev))
}

fn default_key(dev: bool) -> Combo {
    Combo::single(TalkKey::default_key(dev))
}

/// Whether the talk key is watched and opens the microphone, as the mode
/// and the cube's mute say now. Called whenever either changes, and as the
/// cube comes and goes. Watched whether the cube is up or not: the
/// Hireling has no open or closed (decided 2026-12-20, "always open,
/// always on, and to speak to it you push to talk").
pub(crate) fn arm() {
    let push = watch::mode().is_push();
    let live = orb::mic_on();
    watch::arm(push, live);
    if !(push && live) {
        crate::dictate::held::close();
    }
    orb::set_talk(push.then(watch::names).flatten());
    orb::set_push(push);
}

/// Whether push to talk is the way the Hireling hears now.
pub(crate) fn push() -> bool {
    watch::mode().is_push()
}

/// Whether a game holds the screen in exclusive full screen, which a
/// window coming up over it can throw out of it.
fn full_screen_game() -> bool {
    // 3 is QUNS_RUNNING_D3D_FULL_SCREEN.
    unsafe { SHQueryUserNotificationState() }.is_ok_and(|s| s.0 == 3)
}

impl App {
    /// What the talk key's hooks heard, on each wake.
    pub(crate) fn hireling_talk_tend(&mut self) {
        for heard in watch::take() {
            match heard {
                Heard::Down {
                    turn,
                    speaking,
                    opened,
                } => self.talk_down(&turn, speaking, opened),
                Heard::Up { release, held_ms } => self.talk_up(release, held_ms),
                Heard::Growing {
                    combo, cube: true, ..
                } => self.pick_growing(combo),
                Heard::Growing { slot, combo, .. } => {
                    // Settings shows the combo as it is held.
                    watch::set_note(Some((slot, combo.name())));
                    self.refresh_settings();
                }
                Heard::Captured {
                    got, cube: true, ..
                } => self.pick_captured(got),
                Heard::Captured { slot, got, .. } => self.talk_captured(slot, got),
            }
        }
    }

    /// The key went down. The microphone is open already, and the voice
    /// cut, by the hook's thread: here the cube shows it.
    fn talk_down(&mut self, turn: &str, speaking: bool, opened: bool) {
        // Talking is the key tried: the asking is done, key 2 skipped.
        if with(|t| t.pick.take()).is_some() {
            watch::capture_from_cube(None, None);
            orb::set_pick(None, false);
        }
        let busy = speaking || self.hireling_busy();
        with(|t| {
            t.spoke = speaking;
            t.busy = busy;
            t.idle_since = None;
        });
        let game = full_screen_game();
        if !game {
            orb::show_by_key();
        }
        if !orb::mic_on() {
            trace::mark(turn, "dropped", None, "talk key, muted");
            orb::set_line("Muted. Click me to let me hear.");
            return;
        }
        if !opened {
            trace::mark(turn, "dropped", None, "talk key, no speech model");
            let key = self.keys[crate::hotkey::Action::DictateAnywhere.index()].name();
            super::fail(&format!(
                "No speech model yet. Dictate once with {key} to fetch it, then hold the talk key \
                 again. You can type to me meanwhile."
            ));
            return;
        }
        if game {
            crate::dictate::tick_open();
        }
        orb::set_held(true);
        // The talker starts on the first press, not with Horadric: by the
        // time the sentence is said it is mostly up.
        crate::voice::warm();
        orb::set_voice(crate::voice::is_on());
        self.hireling_summon();
    }

    /// The key came up after `held_ms`. Held, what was said is on its way
    /// to the writer; a tap does what [`keys::tap_does`] says.
    fn talk_up(&mut self, release: Release, held_ms: u64) {
        orb::set_held(false);
        let (spoke, busy) = with(|t| (t.spoke, t.busy));
        let turn = trace::new_turn("app", trace::now());
        match release {
            Release::Cancel => {
                trace::mark(&turn, "talk.up", Some(held_ms), "a shortcut, dropped");
                if full_screen_game() {
                    crate::dictate::tick_close();
                }
            }
            Release::Send => {
                trace::mark(&turn, "talk.up", Some(held_ms), "sent");
                if full_screen_game() {
                    crate::dictate::tick_close();
                }
            }
            Release::Tap => match keys::tap_does(spoke, busy) {
                TapDoes::Hush => {
                    trace::mark(&turn, "talk.up", Some(held_ms), "tap, hush");
                    self.hireling_hush();
                }
                TapDoes::Stop => {
                    trace::mark(&turn, "talk.up", Some(held_ms), "tap, stop");
                    crate::hireling_touch::chord_down();
                    self.hireling_stop();
                    self.hireling_tend();
                }
                TapDoes::Nothing => trace::mark(&turn, "talk.up", Some(held_ms), "tap"),
            },
        }
    }

    /// Settings' capture of a talk key ended with `got`.
    pub(super) fn talk_captured(&mut self, slot: usize, got: Captured) {
        let mut keys = watch::keys();
        let other = keys[1 - slot.min(1)];
        let note = match got {
            Captured::Keep => None,
            Captured::Clear => {
                keys[slot] = None;
                None
            }
            Captured::Key(k) => match k.refused(self.summon_combo()) {
                Some(why) => Some(why.to_string()),
                None if other == Some(k) => {
                    Some(format!("{} is the other talk key already", k.name()))
                }
                None => {
                    keys[slot] = Some(k);
                    None
                }
            },
        };
        if keys != watch::keys() {
            watch::set_chosen(true);
        }
        watch::set_keys(keys);
        watch::set_note(note.map(|n| (slot, n)));
        arm();
        self.save();
        self.refresh_settings();
    }

    /// The orb came up: at its first start in push to talk, with no key
    /// chosen, it asks for one before anything else, on the cube or on the
    /// edge's tag.
    pub(crate) fn talk_first_start(&mut self) {
        let must = keys::must_pick(watch::mode(), watch::chosen());
        if must && with(|t| t.pick.is_none()) {
            self.pick_show(Some(Pick::start()));
        }
    }

    /// Choose the talk keys, by the cube's menu or a click on it while it
    /// asks: asking already, it goes on; done, it starts again.
    pub(crate) fn talk_pick_again(&mut self) {
        match with(|t| t.pick) {
            Some(p) if p.slot().is_some() => self.pick_show(Some(p)),
            _ => self.pick_show(Some(Pick::start())),
        }
    }

    /// The cube went away: an asking not done is asked again at the next
    /// start, while no key is chosen.
    pub(crate) fn talk_pick_away(&mut self) {
        if with(|t| t.pick.take()).is_some() {
            watch::capture_from_cube(None, None);
            orb::set_pick(None, false);
        }
    }

    /// The cube's capture took `got`.
    fn pick_captured(&mut self, got: Captured) {
        let Some(pick) = with(|t| t.pick) else {
            return;
        };
        let next = match got {
            Captured::Keep => pick.skipped(),
            // Backspace types: refused like any key that does.
            Captured::Clear => pick.pressed(Combo::single(TalkKey::Key(0x08)), None),
            Captured::Key(k) => pick.pressed(k, self.summon_combo()),
        };
        let now = watch::keys();
        let keys = next.keys(now);
        if next.taken() && (keys != now || !watch::chosen()) {
            watch::set_chosen(true);
            watch::set_keys(keys);
            arm();
            self.save();
            self.refresh_settings();
        }
        self.pick_show(Some(next));
    }

    /// The combo held for the cube grew: it shows it as it is held.
    fn pick_growing(&mut self, combo: Combo) {
        let Some(pick) = with(|t| t.pick) else {
            return;
        };
        let p = pick.holding(combo);
        with(|t| t.pick = Some(p));
        orb::set_pick(Some((p.line(), p.hint())), true);
    }

    /// The Hireling's own chord as a combo, which no talk key may hold.
    /// One with the Windows key can never be held inside a talk key.
    fn summon_combo(&self) -> Option<Combo> {
        let c = self.keys[crate::hotkey::Action::Hireling.index()];
        if c.mods.win {
            return None;
        }
        let mods = [
            (c.mods.ctrl, keys::CTRL),
            (c.mods.shift, keys::SHIFT),
            (c.mods.alt, keys::ALT),
        ]
        .iter()
        .filter(|(on, _)| *on)
        .fold(0, |m, (_, b)| m | b);
        Some(Combo {
            mods,
            key: Some(TalkKey::Key(c.key)),
        })
    }

    /// The cube asks as `pick` says, and the capture waits for its slot.
    fn pick_show(&mut self, pick: Option<Pick>) {
        with(|t| t.pick = pick);
        let slot = pick.and_then(|p| p.slot());
        // Shown first: the edge's tag, whose window takes the keys, is
        // made by it.
        orb::set_pick(pick.map(|p| (p.line(), p.hint())), slot.is_some());
        watch::capture_from_cube(slot, orb::key_window());
    }

    /// Once a second: the cube the key brought goes away once the answer
    /// is done, and a window of a program that runs as administrator in
    /// front is told of once.
    pub(crate) fn hireling_talk_tick(&mut self) {
        if orb::auto_shown() {
            let quiet = !crate::dictate::held::held()
                && !crate::dictate::held::writing()
                && !self.hireling_busy()
                && self.takeover_orb_asking().is_none();
            let gone = with(|t| match quiet {
                false => {
                    t.idle_since = None;
                    false
                }
                true => t.idle_since.get_or_insert_with(Instant::now).elapsed() >= IDLE_FOR,
            });
            if gone {
                with(|t| t.idle_since = None);
                orb::hide();
            }
        }
        self.talk_elevated_front();
    }

    /// A program that runs as administrator came to the front while the
    /// talk key is watched: the key can not be heard there, which the
    /// human is told once per program run, not found out by pressing it.
    fn talk_elevated_front(&mut self) {
        if !watch::mode().is_push() || !orb::mic_on() {
            return;
        }
        let front = unsafe { GetForegroundWindow() };
        let h = front.0 as isize;
        if h == 0 || with(|t| std::mem::replace(&mut t.front, h)) == h || orb::owns(front) {
            return;
        }
        if !super::super::takeover::above_me(h) {
            return;
        }
        let mut pid = 0u32;
        unsafe { GetWindowThreadProcessId(front, Some(&mut pid)) };
        if with(|t| t.told.contains(&pid)) {
            return;
        }
        with(|t| t.told.push(pid));
        let turn = trace::new_turn("app", trace::now());
        trace::mark(
            &turn,
            "talk.elevated",
            None,
            "administrator window in front",
        );
        if full_screen_game() {
            return;
        }
        orb::show_by_key();
        orb::set_state(OrbState::Idle);
        orb::set_line(ELEVATED);
    }
}

/// The two ways of talking, for the Settings list.
pub(crate) fn mode_labels() -> (Vec<String>, usize) {
    let now = watch::mode();
    (
        Mode::ALL.iter().map(|m| m.label().to_string()).collect(),
        Mode::ALL.iter().position(|m| *m == now).unwrap_or(0),
    )
}
