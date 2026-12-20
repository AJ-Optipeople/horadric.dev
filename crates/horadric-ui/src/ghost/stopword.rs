//! The Hireling's last hard stop, read back from the stops' shared memory.
//!
//! `touch.rs` writes that memory for the engine and tells the Hireling of
//! a touch and of a stop alike, as one pause. The app's yes has to tell
//! them apart for an action that sends no input, which a touch does not
//! hold back and a stop does. Every hard stop (Esc twice, the talk chord,
//! a spoken or typed stop) writes the stop word, and a touch never does,
//! so the word itself is what tells: read here the way the engine reads
//! it, through a view of its own that only loads.

use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

use horadric_core::hireling_stops as stops;
use windows::core::HSTRING;
use windows::Win32::Foundation::CloseHandle;
use windows::Win32::System::Memory::{MapViewOfFile, OpenFileMappingW, FILE_MAP_READ};

/// The view's first word, 0 until the memory was found.
static VIEW: AtomicUsize = AtomicUsize::new(0);

/// When the human last stopped the Hireling outright, on the stops' clock,
/// 0 for never. None while the memory is not there or is not the stops':
/// the caller then has nothing to tell a touch from a stop by, and must
/// take the pause for a stop.
pub(crate) fn last_stop() -> Option<u64> {
    let at = view()?;
    let word = |i: usize| {
        // The view is SIZE long and stays mapped for the app's life.
        unsafe { (*(at as *const AtomicU64).add(i)).load(Ordering::Acquire) }
    };
    (word(stops::W_MAGIC) == stops::MAGIC).then(|| word(stops::W_STOP))
}

/// The memory, mapped read only once it exists. Looked for again each
/// time until then: `touch.rs` makes it at the Hireling's first action or
/// stop, which may be after the first call asks here.
fn view() -> Option<usize> {
    let at = VIEW.load(Ordering::Acquire);
    if at != 0 {
        return Some(at);
    }
    let name = HSTRING::from(stops::flag_name(horadric_hooks::dev()));
    let at = unsafe {
        let mapping = OpenFileMappingW(FILE_MAP_READ.0, false, &name).ok()?;
        let at = MapViewOfFile(mapping, FILE_MAP_READ, 0, 0, stops::SIZE).Value as usize;
        // The view keeps the memory, the handle is not needed.
        let _ = CloseHandle(mapping);
        at
    };
    if at == 0 {
        return None;
    }
    VIEW.store(at, Ordering::Release);
    Some(at)
}
