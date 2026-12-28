// SPDX-License-Identifier: MIT
//! The strategic map on a screen larger than the interface's size.
//!
//! Its picture, its zones and flags are art made for each of the game's sizes: as wide as the
//! size, and as high as is free above the HUD. On a larger screen the game draws it at the top
//! left and nothing beside it. So the game draws it as ever, and what it drew is shown as large
//! as fits above the HUD, with the same map, darkened, around it; the pointer over it is moved
//! to where the game has what is shown there.

use rc_hle::api::{Global, ld32};
use rc_hle::ddraw::{self, Place};

use super::super::{W_HEIGHT, W_WIDTH, children, is_shown, rect, with_parents};
use super::sizes::{STOCK, slot_of};

/// The map's window, and the windows of its zones, which together cover its picture: their
/// vtables.
const MAP: u32 = 0x0093_c640;
const ZONE: u32 = 0x0093_c8bc;

/// The map as last drawn larger.
struct Shown {
    window: u32,
    place: Place,
}

static SHOWN: Global<Option<Shown>> = Global::new(None);

pub fn is_map(w: u32) -> bool {
    ld32(w) == MAP
}

/// How large the map's picture is.
fn picture(map: u32) -> (u32, u32) {
    let zones = children(map)
        .flat_map(children)
        .filter(|&z| ld32(z) == ZONE);
    let ends = zones.map(rect).map(|(x, y, w, h)| (x + w, y + h));
    let (w, h) = ends.fold((0, 0), |a, b| (a.0.max(b.0), a.1.max(b.1)));
    (w as u32, h as u32)
}

/// Where a picture goes on a screen, `free` of whose rows are above the HUD.
fn fitted((w, h): (u32, u32), wide: u32, free: u32) -> (u32, u32, u32, u32) {
    let by_height = (w * free / h, free);
    let (pw, ph) = if by_height.0 <= wide {
        by_height
    } else {
        (wide, h * wide / w)
    };
    ((wide - pw) / 2, (free - ph) / 2, pw, ph)
}

/// The game has drawn the map.
pub fn drawn(map: u32) {
    *SHOWN.get() = None;
    let screen = (ld32(map + W_WIDTH), ld32(map + W_HEIGHT));
    let Some(own) = slot_of(screen).map(|s| STOCK[s]) else {
        return;
    };
    let size = picture(map);
    if size.0 == 0 || size.1 == 0 || size.0 > screen.0 || size.1 > own.1 {
        return;
    }
    let to = fitted(size, screen.0, size.1 + screen.1 - own.1);
    let place = Place { size, to };
    if ddraw::enlarge(place) {
        *SHOWN.get() = Some(Shown { window: map, place });
    }
}

pub fn window_gone(w: u32) {
    SHOWN.get().take_if(|s| s.window == w);
}

/// Where the game has what the map shows at (x, y); beside the map, a point it has nothing at.
pub fn pointer_map(x: i32, y: i32) -> Option<(i32, i32)> {
    let shown = SHOWN.get().as_ref()?;
    with_parents(shown.window).all(is_shown).then_some(())?;
    Some(back(&shown.place, x, y))
}

fn back(place: &Place, x: i32, y: i32) -> (i32, i32) {
    let (left, top, wide, high) = place.to;
    let (w, h) = place.size;
    let along = |at: i32, start: u32, long: u32, size: u32| {
        let at = at - start as i32;
        (0..long as i32)
            .contains(&at)
            .then(|| (i64::from(at) * i64::from(size) / i64::from(long)) as i32)
    };
    match (along(x, left, wide, w), along(y, top, high, h)) {
        (Some(x), Some(y)) => (x, y),
        _ => (w as i32, h as i32),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_map_above_the_hud() {
        assert_eq!(fitted((1280, 751), 1920, 807), (272, 0, 1375, 807));
        assert_eq!(fitted((1000, 500), 1200, 1000), (0, 200, 1200, 600));
    }

    #[test]
    fn the_pointer_on_the_map() {
        let place = Place {
            size: (100, 50),
            to: (10, 0, 200, 100),
        };
        assert_eq!(back(&place, 10, 0), (0, 0));
        assert_eq!(back(&place, 209, 99), (99, 49));
        assert_eq!(back(&place, 9, 20), (100, 50));
        assert_eq!(back(&place, 50, 100), (100, 50));
    }
}
