//! The pure half of showing this PC's screen on a phone in Town Portal:
//! the size a stream is drawn at, the messages, the H.264 access units the
//! encoder makes and what is done with them, the bitrate that keeps each
//! frame under the relay's cap, and the pixels from the desktop's BGRA to
//! the encoder's NV12. Capture (DXGI Desktop Duplication) and encoding
//! (Media Foundation) are Win32 and live in the UI crate. The protocol is
//! "the PC's screen" in `docs/PORTAL.md`.

use serde_json::{json, Value};

use crate::portal::b64url;

/// The most raw bytes one `display_frame` carries, so the sealed frame
/// stays well under the relay's 1 MB.
pub const MAX_FRAME: usize = 256 * 1024;

/// The most frames a second, and only while the screen changes.
pub const FPS: u32 = 15;

/// The largest side a stream is drawn at, whatever the phone asks: a
/// phone shows no more, and a 4K desktop at full size would be all
/// keyframes too big to send.
pub const MAX_SIDE: u32 = 1920;

/// The size a `src` sized screen is drawn at to fit within `max`, keeping
/// its aspect and never larger than it is, both sides even as NV12 needs.
/// None when either is empty or too small to draw anything at.
pub fn fit(src: (u32, u32), max: (u32, u32)) -> Option<(u32, u32)> {
    let (sw, sh) = src;
    let (mw, mh) = (max.0.min(MAX_SIDE), max.1.min(MAX_SIDE));
    if sw < 2 || sh < 2 || mw < 2 || mh < 2 {
        return None;
    }
    let (w, h) = if sw <= mw && sh <= mh {
        (sw, sh)
    } else if sw as u64 * mh as u64 >= sh as u64 * mw as u64 {
        (mw, (sh as u64 * mw as u64 / sw as u64) as u32)
    } else {
        ((sw as u64 * mh as u64 / sh as u64) as u32, mh)
    };
    Some(((w & !1).max(2), (h & !1).max(2)))
}

/// The most a `display_watch` asks to be drawn at, None when it says no
/// usable size.
pub fn watch(msg: &Value) -> Option<(u32, u32)> {
    let side = |k: &str| {
        msg[k]
            .as_u64()
            .filter(|&n| n >= 2)
            .map(|n| n.min(u32::MAX as u64) as u32)
    };
    Some((side("w")?, side("h")?))
}

/// Told before the first frame and whenever the size or codec changes.
pub fn on(w: u32, h: u32, codec: &str) -> Value {
    json!({"t": "display", "state": "on", "w": w, "h": h, "codec": codec})
}

/// Told when the PC refuses or stops a stream, with why in a few words.
pub fn off(why: &str) -> Value {
    json!({"t": "display", "state": "off", "why": why})
}

/// One access unit, as sent.
pub fn frame(seq: u64, key: bool, ts: u64, au: &[u8]) -> Value {
    json!({"t": "display_frame", "seq": seq, "key": key, "ts": ts, "b64": b64url(au)})
}

/// The NAL unit types this needs to know.
const IDR: u8 = 5;
const SPS: u8 = 7;
const PPS: u8 = 8;

/// The NAL units of an Annex B access unit, each without its start code.
pub fn nal_units(au: &[u8]) -> Vec<&[u8]> {
    let mut starts = Vec::new();
    let mut i = 0;
    while i + 3 <= au.len() {
        if au[i] == 0 && au[i + 1] == 0 && au[i + 2] == 1 {
            starts.push(i + 3);
            i += 3;
        } else {
            i += 1;
        }
    }
    let mut units = Vec::with_capacity(starts.len());
    for (n, &s) in starts.iter().enumerate() {
        let mut end = starts.get(n + 1).map_or(au.len(), |&next| next - 3);
        // The zero before a 4 byte start code belongs to it, not to the
        // unit before.
        while end > s && au[end - 1] == 0 && n + 1 < starts.len() {
            end -= 1;
        }
        if end > s {
            units.push(&au[s..end]);
        }
    }
    units
}

fn nal_type(unit: &[u8]) -> u8 {
    unit.first().map_or(0, |b| b & 0x1f)
}

/// Whether the access unit starts a picture that needs nothing before it.
pub fn is_key(au: &[u8]) -> bool {
    nal_units(au).iter().any(|u| nal_type(u) == IDR)
}

/// The WebCodecs codec string the access unit's SPS says, as
/// `avc1.PPCCLL`: profile, constraint flags and level, in hex.
pub fn codec(au: &[u8]) -> Option<String> {
    let sps = nal_units(au).into_iter().find(|u| nal_type(u) == SPS)?;
    let b = sps.get(1..4)?;
    Some(format!("avc1.{:02X}{:02X}{:02X}", b[0], b[1], b[2]))
}

/// The SPS and PPS in `au`, each after a 4 byte start code, so a keyframe
/// without them can be given them. None when it has not both.
pub fn parameter_sets(au: &[u8]) -> Option<Vec<u8>> {
    let units = nal_units(au);
    let sps = units.iter().find(|u| nal_type(u) == SPS)?;
    let pps = units.iter().find(|u| nal_type(u) == PPS)?;
    let mut out = Vec::with_capacity(sps.len() + pps.len() + 8);
    for u in [sps, pps] {
        out.extend_from_slice(&[0, 0, 0, 1]);
        out.extend_from_slice(u);
    }
    Some(out)
}

/// A keyframe as sent: with the SPS and PPS first, as the page decodes
/// every keyframe on its own. An encoder that put them only in its media
/// type, or only in the first keyframe, has them given back from `sets`.
pub fn with_parameter_sets(au: Vec<u8>, sets: Option<&[u8]>) -> Vec<u8> {
    let has = nal_units(&au).iter().any(|u| nal_type(u) == SPS);
    match sets {
        Some(sets) if !has && is_key(&au) => {
            let mut out = Vec::with_capacity(sets.len() + au.len());
            out.extend_from_slice(sets);
            out.extend_from_slice(&au);
            out
        }
        _ => au,
    }
}

/// The bitrate, in bits a second, that keeps frames under [`MAX_FRAME`]:
/// lowered at once when one comes near it, raised slowly back to where it
/// began once frames stay small for a while.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rate {
    pub bitrate: u32,
    start: u32,
    /// Frames in a row well under the cap.
    calm: u32,
}

/// The lowest bitrate tried: below this a screen is a smear anyway.
pub const MIN_BITRATE: u32 = 150_000;
/// How many small frames in a row before the bitrate climbs a step.
const CALM: u32 = 150;

/// What a frame of some size comes to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fits {
    /// Send it.
    Yes,
    /// Send it, and the encoder is to run at the new bitrate from now on.
    Lowered,
    /// Too big to send: drop it, run the encoder at the new bitrate and
    /// start again from a keyframe, since what follows referred to it.
    No,
    /// Too big even at the lowest bitrate: the stream cannot go on, and
    /// the phone is told so rather than left with a frozen picture.
    Never,
}

impl Rate {
    /// A start for `w` by `h`: about a tenth of a bit a pixel at
    /// [`FPS`], which reads text well on a screen that mostly stands still,
    /// and never past 4 Mbit/s, so a busy 1920 wide screen's frames stay
    /// well under the cap.
    pub fn new(w: u32, h: u32) -> Rate {
        let bits = (w as u64 * h as u64 * FPS as u64 / 10).clamp(500_000, 4_000_000) as u32;
        Rate {
            bitrate: bits,
            start: bits,
            calm: 0,
        }
    }

    /// Takes a frame of `len` bytes, and says what to do with it.
    pub fn took(&mut self, len: usize) -> Fits {
        if len > MAX_FRAME && self.bitrate <= MIN_BITRATE {
            return Fits::Never;
        }
        if len > MAX_FRAME {
            self.bitrate = (self.bitrate / 2).max(MIN_BITRATE);
            self.calm = 0;
            return Fits::No;
        }
        if len > MAX_FRAME * 3 / 4 {
            self.bitrate = (self.bitrate / 4 * 3).max(MIN_BITRATE);
            self.calm = 0;
            return Fits::Lowered;
        }
        if len < MAX_FRAME / 4 && self.bitrate < self.start {
            self.calm += 1;
            if self.calm >= CALM {
                self.calm = 0;
                self.bitrate = (self.bitrate / 10 * 11).min(self.start);
                return Fits::Lowered;
            }
        } else {
            self.calm = 0;
        }
        Fits::Yes
    }
}

/// How a monitor is turned, as DXGI says: Desktop Duplication hands
/// over the image as the monitor scans it out, so a portrait monitor's
/// comes on its side and is turned upright here.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Turn {
    #[default]
    None,
    /// `DXGI_MODE_ROTATION_ROTATE90`.
    Quarter,
    /// `DXGI_MODE_ROTATION_ROTATE180`.
    Half,
    /// `DXGI_MODE_ROTATION_ROTATE270`.
    ThreeQuarters,
}

impl Turn {
    /// From `DXGI_MODE_ROTATION`'s value; unspecified reads as none.
    pub fn of_dxgi(rotation: i32) -> Turn {
        match rotation {
            2 => Turn::Quarter,
            3 => Turn::Half,
            4 => Turn::ThreeQuarters,
            _ => Turn::None,
        }
    }

    /// The size the desktop shows at, from the size of the image as
    /// scanned out.
    pub fn upright(self, (w, h): (u32, u32)) -> (u32, u32) {
        match self {
            Turn::Quarter | Turn::ThreeQuarters => (h, w),
            _ => (w, h),
        }
    }

    /// The pixel of a scanned out image `src` pixels big that shows at
    /// `(u, v)` upright. As the Desktop Duplication sample turns its
    /// dirty rects.
    pub fn source(self, (u, v): (usize, usize), (w, h): (usize, usize)) -> (usize, usize) {
        match self {
            Turn::None => (u, v),
            Turn::Quarter => (v, h - 1 - u),
            Turn::Half => (w - 1 - u, h - 1 - v),
            Turn::ThreeQuarters => (w - 1 - v, u),
        }
    }
}

/// Where the pointer's tip lands on a `drawn` sized stream of a desktop
/// `upright` pixels big. Desktop Duplication tells the pointer in the
/// desktop's own upright space, so only the scale applies.
pub fn pointer_at((x, y): (i32, i32), upright: (u32, u32), drawn: (u32, u32)) -> (i32, i32) {
    let scale = |p: i32, from: u32, to: u32| (p as i64 * to as i64 / from.max(1) as i64) as i32;
    (scale(x, upright.0, drawn.0), scale(y, upright.1, drawn.1))
}

/// Fills `out` with the NV12 picture of a `dst` sized copy of a BGRA
/// image turned upright: `src` rows of `pitch` bytes, `src_size` pixels
/// as scanned out. Each pixel is the average of the 2 by 2 source pixels
/// about its centre when shrinking, the nearest one otherwise; colour is
/// BT.709 in video range, what a browser takes an H.264 stream without
/// colour info to be.
pub fn nv12(
    src: &[u8],
    src_size: (u32, u32),
    pitch: usize,
    turn: Turn,
    dst: (u32, u32),
    out: &mut Vec<u8>,
) {
    let (sw, sh) = (src_size.0 as usize, src_size.1 as usize);
    let (dw, dh) = (dst.0 as usize & !1, dst.1 as usize & !1);
    out.clear();
    out.resize(dw * dh * 3 / 2, 0);
    if sw == 0 || sh == 0 || dw == 0 || dh == 0 || src.len() < pitch * (sh - 1) + sw * 4 {
        return;
    }
    let (uw, uh) = turn.upright(src_size);
    let (uw, uh) = (uw as usize, uh as usize);
    // Where each column and row samples, worked out once a frame.
    let taps = |d: usize, s: usize| -> Vec<(usize, usize)> {
        (0..d)
            .map(|i| {
                let c = ((2 * i + 1) * s) / (2 * d);
                if s > d && s >= 2 {
                    let a = c.saturating_sub(1).min(s - 2);
                    (a, a + 1)
                } else {
                    let a = c.min(s - 1);
                    (a, a)
                }
            })
            .collect()
    };
    let xs = taps(dw, uw);
    let ys = taps(dh, uh);
    let (y_plane, uv_plane) = out.split_at_mut(dw * dh);
    let mut rgb = vec![[0i32; 3]; dw * 2];
    for row in (0..dh).step_by(2) {
        for k in 0..2 {
            let (v0, v1) = ys[row + k];
            for (col, &(u0, u1)) in xs.iter().enumerate() {
                let mut sum = [0i32; 3];
                for v in [v0, v1] {
                    for u in [u0, u1] {
                        let (x, y) = turn.source((u, v), (sw, sh));
                        let p = &src[y * pitch + x * 4..y * pitch + x * 4 + 3];
                        sum[0] += p[2] as i32;
                        sum[1] += p[1] as i32;
                        sum[2] += p[0] as i32;
                    }
                }
                let px = [(sum[0] + 2) / 4, (sum[1] + 2) / 4, (sum[2] + 2) / 4];
                rgb[k * dw + col] = px;
                y_plane[(row + k) * dw + col] = luma(px);
            }
        }
        let uv = &mut uv_plane[(row / 2) * dw..(row / 2) * dw + dw];
        for col in (0..dw).step_by(2) {
            let mut sum = [0i32; 3];
            for i in [col, col + 1, dw + col, dw + col + 1] {
                for (s, v) in sum.iter_mut().zip(rgb[i]) {
                    *s += v;
                }
            }
            let px = [(sum[0] + 2) / 4, (sum[1] + 2) / 4, (sum[2] + 2) / 4];
            let (u, v) = chroma(px);
            uv[col] = u;
            uv[col + 1] = v;
        }
    }
}

/// BT.709 video range, in fixed point with 8 fraction bits.
fn luma([r, g, b]: [i32; 3]) -> u8 {
    ((47 * r + 157 * g + 16 * b + 128) / 256 + 16).clamp(16, 235) as u8
}

fn chroma([r, g, b]: [i32; 3]) -> (u8, u8) {
    let u = (-26 * r - 86 * g + 112 * b + 128).div_euclid(256) + 128;
    let v = (112 * r - 102 * g - 10 * b + 128).div_euclid(256) + 128;
    (u.clamp(16, 240) as u8, v.clamp(16, 240) as u8)
}

/// The pointer, as an arrow 12 rows tall: `#` its dark edge, `o` its
/// light inside.
const POINTER: [&str; 12] = [
    "#", "##", "#o#", "#oo#", "#ooo#", "#oooo#", "#ooooo#", "#oooooo#", "#ooo####", "#o#o#",
    "## #o#", "#   ##",
];

/// Draws the pointer into an NV12 picture of `size` with its tip at `at`,
/// since Desktop Duplication leaves it out of the image. Its chroma goes
/// grey, so the arrow reads on any colour.
pub fn draw_pointer(nv12: &mut [u8], size: (u32, u32), at: (i32, i32)) {
    let (w, h) = (size.0 as i32, size.1 as i32);
    if nv12.len() < (w * h * 3 / 2) as usize {
        return;
    }
    let (y_plane, uv_plane) = nv12.split_at_mut((w * h) as usize);
    for (dy, line) in POINTER.iter().enumerate() {
        for (dx, c) in line.bytes().enumerate() {
            let (x, y) = (at.0 + dx as i32, at.1 + dy as i32);
            if c == b' ' || x < 0 || y < 0 || x >= w || y >= h {
                continue;
            }
            y_plane[(y * w + x) as usize] = if c == b'#' { 16 } else { 235 };
            let i = ((y / 2) * w + (x & !1)) as usize;
            uv_plane[i] = 128;
            uv_plane[i + 1] = 128;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::portal::unb64url;

    #[test]
    fn fit_keeps_the_aspect_and_evens_both_sides() {
        assert_eq!(fit((2560, 1440), (1280, 1280)), Some((1280, 720)));
        assert_eq!(fit((2560, 1440), (390, 844)), Some((390, 218)));
        assert_eq!(fit((1440, 2560), (1000, 1000)), Some((562, 1000)));
        assert_eq!(fit((1366, 768), (1000, 1000)), Some((1000, 562)));
    }

    #[test]
    fn fit_never_draws_larger_than_the_screen_or_the_cap() {
        assert_eq!(fit((1280, 720), (4000, 4000)), Some((1280, 720)));
        assert_eq!(fit((1281, 721), (4000, 4000)), Some((1280, 720)));
        assert_eq!(fit((3840, 2160), (9999, 9999)), Some((1920, 1080)));
        assert_eq!(fit((1920, 1080), (1, 500)), None);
        assert_eq!(fit((0, 1080), (500, 500)), None);
        assert_eq!(fit((5000, 2), (100, 100)), Some((100, 2)));
    }

    #[test]
    fn a_watch_needs_both_sides() {
        assert_eq!(watch(&json!({"w": 800, "h": 600})), Some((800, 600)));
        assert_eq!(watch(&json!({"w": 800})), None);
        assert_eq!(watch(&json!({"w": 0, "h": 600})), None);
        assert_eq!(watch(&json!({"w": "800", "h": 600})), None);
    }

    #[test]
    fn messages_say_what_the_protocol_says() {
        assert_eq!(
            on(1280, 720, "avc1.42E01F"),
            json!({"t":"display","state":"on","w":1280,"h":720,"codec":"avc1.42E01F"})
        );
        assert_eq!(off("switched off")["state"], "off");
        let f = frame(3, true, 66_666, &[0, 0, 0, 1, 0x65, 0xff]);
        assert_eq!(f["t"], "display_frame");
        assert_eq!(f["seq"], 3);
        assert_eq!(f["key"], true);
        assert_eq!(f["ts"], 66_666);
        let b64 = f["b64"].as_str().unwrap();
        assert!(!b64.contains('='));
        assert_eq!(unb64url(b64).unwrap(), vec![0, 0, 0, 1, 0x65, 0xff]);
    }

    /// A keyframe as an encoder might make it: SPS, PPS, then an IDR
    /// slice, with 4 and 3 byte start codes mixed.
    fn keyframe() -> Vec<u8> {
        let mut au = vec![0, 0, 0, 1, 0x67, 0x42, 0xE0, 0x1F, 0xAA, 0x00];
        au.extend([0, 0, 1, 0x68, 0xCE, 0x3C, 0x80]);
        au.extend([0, 0, 0, 1, 0x65, 0x88, 0x84, 0x00, 0x10]);
        au
    }

    #[test]
    fn nal_units_split_on_both_start_codes() {
        let au = keyframe();
        let units = nal_units(&au);
        assert_eq!(units.len(), 3);
        // A zero before a start code is the start code's, never the unit's.
        assert_eq!(units[0], &[0x67, 0x42, 0xE0, 0x1F, 0xAA][..]);
        assert_eq!(units[1], &[0x68, 0xCE, 0x3C, 0x80][..]);
        assert_eq!(units[2], &[0x65, 0x88, 0x84, 0x00, 0x10][..]);
        assert!(nal_units(&[1, 2, 3]).is_empty());
    }

    #[test]
    fn the_codec_string_is_read_from_the_sps() {
        assert_eq!(codec(&keyframe()).as_deref(), Some("avc1.42E01F"));
        assert!(is_key(&keyframe()));
        let delta = vec![0, 0, 0, 1, 0x41, 0x9a, 0x02];
        assert_eq!(codec(&delta), None);
        assert!(!is_key(&delta));
    }

    #[test]
    fn a_keyframe_without_sps_is_given_the_last_ones() {
        let sets = parameter_sets(&keyframe()).unwrap();
        let bare = vec![0, 0, 0, 1, 0x65, 0x88, 0x84];
        let given = with_parameter_sets(bare.clone(), Some(&sets));
        assert_eq!(codec(&given).as_deref(), Some("avc1.42E01F"));
        assert!(given.ends_with(&bare));
        // One that has them, or no keyframe, is left as it is.
        assert_eq!(with_parameter_sets(keyframe(), Some(&sets)), keyframe());
        let delta = vec![0, 0, 0, 1, 0x41, 0x9a];
        assert_eq!(with_parameter_sets(delta.clone(), Some(&sets)), delta);
        assert_eq!(with_parameter_sets(bare.clone(), None), bare);
    }

    #[test]
    fn a_frame_too_big_is_dropped_and_the_bitrate_halves() {
        let mut r = Rate::new(1280, 720);
        let start = r.bitrate;
        assert_eq!(r.took(20_000), Fits::Yes);
        assert_eq!(r.took(MAX_FRAME + 1), Fits::No);
        assert_eq!(r.bitrate, start / 2);
        assert_eq!(r.took(MAX_FRAME), Fits::Lowered);
        assert!(r.bitrate < start / 2);
        for _ in 0..40 {
            r.took(MAX_FRAME * 2);
        }
        assert_eq!(r.bitrate, MIN_BITRATE);
        assert_eq!(r.took(MAX_FRAME + 1), Fits::Never);
        assert_eq!(r.took(1000), Fits::Yes);
    }

    #[test]
    fn a_turned_monitor_is_drawn_upright() {
        // Scanned out 3 by 2, a portrait desktop 2 by 3. Each pixel's blue
        // is its index, so where each lands shows.
        let (w, h) = (3usize, 2usize);
        let src: Vec<u8> = (0..w * h).flat_map(|i| [i as u8 * 40, 0, 0, 255]).collect();
        assert_eq!(Turn::Quarter.upright((3, 2)), (2, 3));
        assert_eq!(Turn::Half.upright((3, 2)), (3, 2));
        // Each turn visits every source pixel once over the upright grid.
        for turn in [Turn::None, Turn::Quarter, Turn::Half, Turn::ThreeQuarters] {
            let (uw, uh) = turn.upright((3, 2));
            let mut seen: Vec<(usize, usize)> = (0..uh as usize)
                .flat_map(|v| (0..uw as usize).map(move |u| turn.source((u, v), (w, h))))
                .collect();
            seen.sort();
            seen.dedup();
            assert_eq!(seen.len(), w * h, "{turn:?}");
        }
        // The upright corners, as the Desktop Duplication sample turns.
        assert_eq!(Turn::Quarter.source((0, 0), (w, h)), (0, 1));
        assert_eq!(Turn::Quarter.source((1, 0), (w, h)), (0, 0));
        assert_eq!(Turn::Half.source((0, 0), (w, h)), (2, 1));
        assert_eq!(Turn::ThreeQuarters.source((0, 0), (w, h)), (2, 0));
        assert_eq!(Turn::of_dxgi(2), Turn::Quarter);
        assert_eq!(Turn::of_dxgi(1), Turn::None);
        assert_eq!(Turn::of_dxgi(0), Turn::None);
        let mut out = Vec::new();
        nv12(&src, (3, 2), w * 4, Turn::Quarter, (2, 2), &mut out);
        assert_eq!(out.len(), 6);
    }

    #[test]
    fn the_pointer_scales_from_the_desktop_to_the_stream() {
        assert_eq!(
            pointer_at((1280, 720), (2560, 1440), (1280, 720)),
            (640, 360)
        );
        assert_eq!(
            pointer_at((100, 2000), (1440, 2560), (562, 1000)),
            (39, 781)
        );
        assert_eq!(pointer_at((5, 5), (0, 0), (10, 10)), (50, 50));
    }

    #[test]
    fn the_bitrate_climbs_back_after_calm_but_never_past_its_start() {
        let mut r = Rate::new(1280, 720);
        let start = r.bitrate;
        r.took(MAX_FRAME + 1);
        let low = r.bitrate;
        for _ in 0..CALM - 1 {
            assert_eq!(r.took(1000), Fits::Yes);
        }
        assert_eq!(r.took(1000), Fits::Lowered);
        assert!(r.bitrate > low);
        for _ in 0..CALM * 20 {
            r.took(1000);
        }
        assert_eq!(r.bitrate, start);
    }

    fn bgra(w: usize, h: usize, px: [u8; 4]) -> Vec<u8> {
        px.iter().copied().cycle().take(w * h * 4).collect()
    }

    #[test]
    fn nv12_has_the_right_planes_and_colours() {
        let mut out = Vec::new();
        nv12(
            &bgra(8, 6, [255, 255, 255, 255]),
            (8, 6),
            32,
            Turn::None,
            (4, 2),
            &mut out,
        );
        assert_eq!(out.len(), 4 * 2 * 3 / 2);
        assert!(out[..8].iter().all(|&y| y == 235));
        assert!(out[8..].iter().all(|&c| c == 128));
        nv12(
            &bgra(4, 4, [0, 0, 0, 255]),
            (4, 4),
            16,
            Turn::None,
            (4, 4),
            &mut out,
        );
        assert!(out[..16].iter().all(|&y| y == 16));
        // Pure red: low luma, V high, U low.
        nv12(
            &bgra(2, 2, [0, 0, 255, 255]),
            (2, 2),
            8,
            Turn::None,
            (2, 2),
            &mut out,
        );
        assert_eq!(out[0], 63);
        assert!(out[4] < 128 && out[5] > 200);
    }

    #[test]
    fn nv12_reads_rows_by_pitch_and_shrinks_by_averaging() {
        // 4 by 2, a padded pitch: left half black, right half white.
        let pitch = 24;
        let mut src = vec![7u8; pitch * 2];
        for y in 0..2 {
            for x in 0..4 {
                let v = if x < 2 { 0 } else { 255 };
                src[y * pitch + x * 4..y * pitch + x * 4 + 4].copy_from_slice(&[v, v, v, 255]);
            }
        }
        let mut out = Vec::new();
        nv12(&src, (4, 2), pitch, Turn::None, (2, 2), &mut out);
        assert_eq!(&out[..4], &[16, 235, 16, 235]);
        // A source too short for its size draws nothing rather than panic.
        nv12(&src[..10], (4, 2), pitch, Turn::None, (2, 2), &mut out);
        assert_eq!(out.len(), 6);
    }

    #[test]
    fn the_pointer_is_drawn_where_it_is_and_clipped_at_the_edges() {
        let mut pic = vec![100u8; 16 * 16 * 3 / 2];
        draw_pointer(&mut pic, (16, 16), (2, 3));
        assert_eq!(pic[3 * 16 + 2], 16);
        assert_eq!(pic[5 * 16 + 3], 235);
        assert_eq!(pic[0], 100);
        draw_pointer(&mut pic, (16, 16), (14, 14));
        draw_pointer(&mut pic, (16, 16), (-5, -5));
    }
}
