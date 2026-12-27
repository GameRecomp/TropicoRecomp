// SPDX-License-Identifier: MIT
//! The game's sizes, and the game screen each has for the size wanted.

use rc_hle::api::{Global, ld32};

/// The setting of the screen size, 0 to 4.
pub const SIZE_SETTING: u32 = 0x0099_3de8;

/// The game's own sizes.
pub const STOCK: [(u32, u32); 5] = [
    (640, 480),
    (800, 600),
    (1024, 768),
    (1280, 1024),
    (1600, 1200),
];

const WIDEST: u32 = 4096;
const HIGHEST: u32 = 3072;

/// The size wanted of the game screen; `None` for the game's own.
pub static WANTED: Global<Option<(u32, u32)>> = Global::new(None);

/// The interface's size it was taken for, in per cent of the largest that fits.
pub static INTERFACE: Global<u32> = Global::new(100);

/// The size the screen changes to, which the setting does not say then.
pub static CHANGING_TO: Global<Option<usize>> = Global::new(None);

/// The setting, if it is one of the game's sizes.
pub fn setting() -> Option<usize> {
    let slot = ld32(SIZE_SETTING) as usize;
    (slot < STOCK.len()).then_some(slot)
}

/// The height that counts of a window or screen: no narrower than 4:3 (a taller window shows the
/// game screen with bars).
pub fn height_in_shape((w, h): (u32, u32)) -> u32 {
    h.min(w * 3 / 4)
}

/// The game screen for a size of the game: the size wanted, when it is at least as high as the
/// size's own; else the size's own height at the wanted shape. A multiple of 4 wide (rows are
/// not padded), never smaller than the size's own.
fn screen_for(stock: (u32, u32), wanted: Option<(u32, u32)>) -> (u32, u32) {
    let Some((w, h)) = wanted.filter(|&(w, h)| w != 0 && h != 0) else {
        return stock;
    };
    let h = height_in_shape((w, h));
    let (w, h, own) = (u64::from(w), u64::from(h), u64::from(stock.1));
    let (wide, high) = if h >= own {
        let high = h.min(u64::from(HIGHEST));
        (w * high / h, high)
    } else {
        ((own * w + h / 2) / h.max(1), own)
    };
    let wide = wide.min(u64::from(WIDEST)) as u32 & !3;
    (wide.max(stock.0), high as u32)
}

pub fn size_of(slot: usize) -> (u32, u32) {
    screen_for(STOCK[slot], *WANTED.get())
}

/// The size is not the game's own.
pub fn changed(slot: usize) -> bool {
    size_of(slot) != STOCK[slot]
}

/// The size of the game a screen is at, if the screen is not the size's own: the one in effect
/// first, since several may share a screen when the size wanted is higher than theirs.
pub fn slot_of(screen: (u32, u32)) -> Option<usize> {
    let now = CHANGING_TO.get().or_else(setting);
    now.into_iter()
        .chain(0..STOCK.len())
        .find(|&s| size_of(s) == screen && changed(s))
}

/// The interface size for a game screen: the largest of the game's that fits `percent` of its
/// width and height, the smallest if none does.
pub fn slot_for(screen: (u32, u32), percent: u32) -> usize {
    let (wide, high) = (screen.0 * percent, height_in_shape(screen) * percent);
    (1..STOCK.len())
        .rev()
        .find(|&s| STOCK[s].1 * 100 <= high && STOCK[s].0 * 100 <= wide)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_screen_for_a_window() {
        let at = |slot: usize, w, h| screen_for(STOCK[slot], Some((w, h)));
        assert_eq!(screen_for(STOCK[2], None), (1024, 768));
        assert_eq!(at(2, 1920, 1080), (1920, 1080));
        // Lower than the size: its height, as wide as the window's shape.
        assert_eq!(at(4, 1920, 1080), (2132, 1200));
        // Narrower than 4:3.
        assert_eq!(at(2, 1200, 1600), (1200, 900));
        assert_eq!(at(0, 8000, 4000), (4096, 3072));
    }

    #[test]
    fn the_interface_for_a_screen() {
        assert_eq!(slot_for((1920, 1080), 100), 3);
        assert_eq!(slot_for((2560, 1440), 100), 4);
        assert_eq!(slot_for((1706, 960), 100), 2);
        assert_eq!(slot_for((700, 500), 100), 0);
        assert_eq!(slot_for((1920, 1080), 75), 2);
        assert_eq!(slot_for((1920, 1080), 50), 0);
        assert_eq!(slot_for((2560, 1440), 75), 3);
        assert_eq!(slot_for((2560, 1440), 50), 1);
    }
}
