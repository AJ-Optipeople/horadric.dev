//! Where the orb goes on a monitor, in screen pixels. A rectangle is
//! `[left, top, right, bottom]`, a work area the same. Pure, so it is
//! tested.

pub type Box4 = [i32; 4];

fn at(pos: (i32, i32), size: (i32, i32)) -> Box4 {
    [pos.0, pos.1, pos.0 + size.0, pos.1 + size.1]
}

/// The four corners of `work`, `margin` in from its edges, bottom right
/// first: where a helper is looked for, and the corner a window is least
/// often busy in.
fn corners(work: Box4, size: (i32, i32), margin: i32) -> [(i32, i32); 4] {
    let left = work[0] + margin;
    let top = work[1] + margin;
    let right = (work[2] - margin - size.0).max(left);
    let bottom = (work[3] - margin - size.1).max(top);
    [(right, bottom), (right, top), (left, bottom), (left, top)]
}

/// Where the orb opens until the human drags it, and again when the
/// monitor it was dragged to is gone: the bottom middle of `work`, the
/// primary monitor's work area, `gap` above its bottom. The work area
/// already ends at the taskbar, so the gap is only air. One fixed place,
/// whatever window is in front, so the human always knows where to look.
pub fn bottom_middle(work: Box4, size: (i32, i32), gap: i32) -> (i32, i32) {
    let x = (work[0] + (work[2] - work[0] - size.0) / 2).max(work[0]);
    let y = (work[3] - gap - size.1).max(work[1]);
    (x, y)
}

/// A place kept as an offset from the work area's top left, put back
/// inside `work` whole, since the monitor may have shrunk or the taskbar
/// moved since.
pub fn kept(work: Box4, size: (i32, i32), offset: (i32, i32)) -> (i32, i32) {
    let x = (work[0] + offset.0).min(work[2] - size.0).max(work[0]);
    let y = (work[1] + offset.1).min(work[3] - size.1).max(work[1]);
    (x, y)
}

/// Where the orb at `pos` goes so the point `p` is not under it or
/// within `margin` of it: the corner of `work` farthest from `p` among
/// those clear of it. None when `p` is clear already, or no corner is.
pub fn clear_of(
    work: Box4,
    size: (i32, i32),
    pos: (i32, i32),
    p: (i32, i32),
    margin: i32,
) -> Option<(i32, i32)> {
    let near = |c: (i32, i32)| {
        let r = at(c, size);
        p.0 >= r[0] - margin && p.0 < r[2] + margin && p.1 >= r[1] - margin && p.1 < r[3] + margin
    };
    if !near(pos) {
        return None;
    }
    let far = |c: &(i32, i32)| {
        let dx = (c.0 + size.0 / 2 - p.0) as i64;
        let dy = (c.1 + size.1 / 2 - p.1) as i64;
        dx * dx + dy * dy
    };
    corners(work, size, margin)
        .into_iter()
        .filter(|c| !near(*c))
        .max_by_key(far)
}

#[cfg(test)]
mod tests {
    use super::*;

    const WORK: Box4 = [0, 0, 1920, 1040];
    const SIZE: (i32, i32) = (340, 160);

    #[test]
    fn the_orb_starts_at_the_bottom_middle_of_the_primary() {
        assert_eq!(bottom_middle(WORK, SIZE, 16), (790, 864));
        // A taskbar on the left moves the work area, and the orb with it.
        let left_bar = [62, 0, 1920, 1080];
        assert_eq!(bottom_middle(left_bar, SIZE, 16), (821, 904));
    }

    #[test]
    fn the_orb_stays_on_a_screen_too_small_for_it() {
        let tiny = [0, 0, 200, 100];
        assert_eq!(bottom_middle(tiny, SIZE, 16), (0, 0));
    }

    #[test]
    fn a_kept_place_is_put_back_on_a_smaller_screen() {
        assert_eq!(kept(WORK, SIZE, (100, 200)), (100, 200));
        let small = [0, 0, 1280, 680];
        assert_eq!(kept(small, SIZE, (1500, 900)), (940, 520));
        // A second monitor to the left of the first.
        let left = [-1920, 0, 0, 1040];
        assert_eq!(kept(left, SIZE, (100, 200)), (-1820, 200));
    }

    #[test]
    fn a_click_under_the_orb_moves_it_to_the_far_corner() {
        let pos = (1564, 864);
        assert_eq!(clear_of(WORK, SIZE, pos, (1700, 900), 24), Some((24, 24)));
        // Just outside, within the margin, still moves it.
        assert!(clear_of(WORK, SIZE, pos, (1550, 900), 24).is_some());
        // Far away, it stays.
        assert_eq!(clear_of(WORK, SIZE, pos, (500, 500), 24), None);
    }
}
