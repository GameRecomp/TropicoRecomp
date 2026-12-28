// SPDX-License-Identifier: MIT
//! Which parts of a surface show nothing but the world on the hardware ([`WORLD_KEY`]).
//!
//! The game clears its picture, draws the interface at an edge of it, and copies it to the
//! screen, in every frame; there it is compared with what was shown last. Each of these went
//! over the whole screen, most of which is empty: at 1440p some 40 MB a frame. Now the copy looks
//! which tiles are empty (the game writes through a pointer, so nothing less than looking tells),
//! and the others leave out those that were empty before and are again.

use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

use super::blit::{Surface, WORLD_KEY};
use crate::api::bytes;
use rc_platform::parallel;

/// A tile's size in pixels.
pub const ROWS: usize = 32;
pub const COLUMNS: usize = 128;

/// The tiles of a surface known to be empty, row after row, when its version was this one.
#[derive(Default)]
pub struct Empty {
    version: u32,
    size: (u32, u32),
    tiles: Vec<bool>,
}

/// Each tile of a band: its number and its columns.
fn tiles_of(width: usize, band: usize) -> impl Iterator<Item = (usize, std::ops::Range<usize>)> {
    let columns = width.div_ceil(COLUMNS);
    (0..columns).map(move |c| {
        let from = c * COLUMNS;
        (band * columns + c, from..(from + COLUMNS).min(width))
    })
}

fn row_of(s: &Surface, y: usize, x: &std::ops::Range<usize>) -> &'static mut [u8] {
    let at = s.pixels + y as u32 * s.pitch + 2 * x.start as u32;
    bytes(at, 2 * x.len())
}

/// At most a tile's width.
fn is_empty(row: &[u8]) -> bool {
    const KEY: [u8; 2] = WORLD_KEY.to_le_bytes();
    const ALL: [[u8; 2]; COLUMNS] = [KEY; COLUMNS];
    row == &ALL.as_flattened()[..row.len()]
}

impl Empty {
    /// What is known of the surface as it is now; nothing while the program may be writing.
    pub fn of(&self, s: &Surface) -> Option<&[bool]> {
        let is_it = self.version == s.version && self.size == (s.w, s.h);
        (is_it && s.locked == 0 && !self.tiles.is_empty()).then_some(&self.tiles)
    }

    fn set(&mut self, s: &Surface, tiles: Vec<bool>) {
        (self.version, self.size, self.tiles) = (s.version, (s.w, s.h), tiles);
    }

    /// Make all of a 16-bit surface empty. `before` is it as it was when last written on, `now`
    /// with its new version.
    pub fn clear(&mut self, before: &Surface, now: &Surface) {
        let (width, height) = (now.w as usize, now.h as usize);
        let known = self.of(before);
        parallel::run_few(height.div_ceil(ROWS), &|band| {
            let rows = band * ROWS..((band + 1) * ROWS).min(height);
            for y in rows {
                for (i, x) in tiles_of(width, band) {
                    if !known.is_some_and(|k| k[i]) {
                        let row = row_of(now, y, &x).as_chunks_mut::<2>().0;
                        row.fill(WORLD_KEY.to_le_bytes());
                    }
                }
            }
        });
        let count = width.div_ceil(COLUMNS) * height.div_ceil(ROWS);
        self.set(now, vec![true; count]);
    }

    /// Copy all of a 16-bit surface onto another of its size. `self` is of the one copied from,
    /// `other` of the one copied to: `before` as it was, `to` with its new version.
    pub fn copy(&mut self, from: &Surface, other: &mut Empty, before: &Surface, to: &Surface) {
        let (width, height) = (to.w as usize, to.h as usize);
        let known = other.of(before);
        let count = width.div_ceil(COLUMNS) * height.div_ceil(ROWS);
        let empty: Vec<AtomicBool> = (0..count).map(|_| AtomicBool::new(true)).collect();
        parallel::run_few(height.div_ceil(ROWS), &|band| {
            let rows = band * ROWS..((band + 1) * ROWS).min(height);
            for y in rows.clone() {
                for (i, x) in tiles_of(width, band) {
                    if empty[i].load(Relaxed) && !is_empty(row_of(from, y, &x)) {
                        empty[i].store(false, Relaxed);
                    }
                }
            }
            for y in rows {
                for (i, x) in tiles_of(width, band) {
                    if empty[i].load(Relaxed) && known.is_some_and(|k| k[i]) {
                        continue;
                    }
                    let (new, old) = (row_of(from, y, &x), row_of(to, y, &x));
                    if new != old {
                        old.copy_from_slice(new);
                    }
                }
            }
        });
        let tiles: Vec<bool> = empty.into_iter().map(AtomicBool::into_inner).collect();
        self.set(from, tiles.clone());
        other.set(to, tiles);
    }
}
