//! Where the orb goes on a monitor, in screen pixels. A rectangle is
//! `[left, top, right, bottom]`, a work area the same. Pure, so it is
//! tested.

pub type Box4 = [i32; 4];

fn overlap(a: Box4, b: Box4) -> i64 {
    let w = (a[2].min(b[2]) - a[0].max(b[0])).max(0) as i64;
    let h = (a[3].min(b[3]) - a[1].max(b[1])).max(0) as i64;
    w * h
}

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

/// The corner of `work` that covers least of `avoid`, the window in
/// front, the first in [`corners`]' order of those that tie.
pub fn corner(work: Box4, size: (i32, i32), avoid: Option<Box4>, margin: i32) -> (i32, i32) {
    let all = corners(work, size, margin);
    let Some(avoid) = avoid else {
        return all[0];
    };
    all.into_iter()
        .min_by_key(|c| overlap(at(*c, size), avoid))
        .unwrap_or(all[0])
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
    fn the_orb_starts_bottom_right_with_nothing_in_front() {
        assert_eq!(corner(WORK, SIZE, None, 16), (1564, 864));
    }

    #[test]
    fn the_orb_sits_in_a_corner_the_front_window_leaves_free() {
        // A window over the right half: the left corners are clear.
        let right_half = [960, 0, 1920, 1040];
        assert_eq!(corner(WORK, SIZE, Some(right_half), 16), (16, 864));
        // A window over the bottom: the top right is clear.
        let bottom = [0, 600, 1920, 1040];
        assert_eq!(corner(WORK, SIZE, Some(bottom), 16), (1564, 16));
        // Maximized, every corner is as covered: the first one.
        assert_eq!(corner(WORK, SIZE, Some(WORK), 16), (1564, 864));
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
