// SPDX-License-Identifier: MIT
//! What lies over the world on the hardware: the primary surface's own pixels, clear where they
//! show the world. Little of it changes from frame to frame (a number, a tooltip), and on a
//! large screen turning all of it into the texture's pixels and sending them took longer than
//! drawing the world. So what the texture holds is kept here, and only the tiles that differ
//! are sent. The same for a primary surface that is all of the picture; there the texture's own
//! pixels are moved first where the picture has only moved.

use std::sync::atomic::{AtomicU8, Ordering::Relaxed};
use std::sync::{Mutex, PoisonError};

use super::blit::{from_565, Surface, WORLD_KEY};
use super::empty::{COLUMNS, ROWS};
use crate::api::bytes;
use rc_platform::{parallel, Change};

/// What a tile is to the picture that the texture has: the same, the same from elsewhere, or new.
const SAME: u8 = 0;
const MOVED: u8 = 1;
const NEW: u8 = 2;

/// An area (left, top, right, bottom, all inside) and how far what it shows moved.
pub type Moved = ([i32; 4], (i32, i32));

/// A part of the picture: x, y, width, height.
pub type Part = (i32, i32, i32, i32);

/// The surface's pixels as the texture has them, row after row (empty: it has none).
pub struct Over {
    width: usize,
    raw: Vec<u8>,
    /// The tiles known to show only the world there.
    empty: Vec<bool>,
}

impl Over {
    pub const fn new() -> Over {
        Over {
            width: 0,
            raw: Vec::new(),
            empty: Vec::new(),
        }
    }

    /// The texture is gone, or was not given the last parts.
    pub fn forget(&mut self) {
        self.raw.clear();
        self.empty.clear();
    }

    /// The parts of an RGB565 surface that differ from what the texture has, their pixels as
    /// 0xAARRGGBB at their places in `argb` (as large as the surface; the rest of it is left
    /// as it is). What shows the world is 0 there.
    /// `empty`: the surface's tiles known to show only the world.
    pub fn update(&mut self, s: &Surface, argb: &mut [u32], empty: Option<&[bool]>) -> Vec<Part> {
        let pixel = |p| match p {
            WORLD_KEY => 0,
            p => from_565(p.into()) | 0xff00_0000,
        };
        self.update_from(size_of(s), &rows_of(s), argb, None, empty, pixel)
            .parts
    }

    /// The same for a surface that is all of the picture, of 0x00RRGGBB. Much of it may be what
    /// was in the area (left, top, right, bottom, all inside), moved so far.
    pub fn update_whole(&mut self, s: &Surface, rgb: &mut [u32], moved: Option<Moved>) -> Change {
        self.update_from(size_of(s), &rows_of(s), rgb, moved, None, |p| {
            from_565(p.into())
        })
    }

    fn update_from<'a>(
        &mut self,
        (width, height): (usize, usize),
        row: &(dyn Fn(usize) -> &'a [u8] + Sync),
        argb: &mut [u32],
        moved: Option<Moved>,
        empty: Option<&[bool]>,
        pixel: impl Fn(u16) -> u32 + Sync,
    ) -> Change {
        let size = 2 * width * height;
        let all = self.raw.len() != size || self.width != width;
        if all {
            self.empty.clear();
            self.raw.clear();
            self.raw.resize(size, 0);
            self.width = width;
        }
        // What each tile is to the texture's picture.
        let columns = width.div_ceil(COLUMNS);
        let tiles: Vec<AtomicU8> = (0..columns * height.div_ceil(ROWS))
            .map(|_| AtomicU8::new(NEW))
            .collect();
        let old = &self.raw;
        let was_empty = |i: usize| self.empty.get(i) == Some(&true);
        if !all {
            parallel::run_few(height.div_ceil(ROWS), &|i| {
                let rows = i * ROWS..((i + 1) * ROWS).min(height);
                for column in 0..columns {
                    let tile = i * columns + column;
                    if empty.is_some_and(|e| e[tile]) && was_empty(tile) {
                        tiles[tile].store(SAME, Relaxed);
                        continue;
                    }
                    let from = column * COLUMNS;
                    let to = (from + COLUMNS).min(width);
                    let is_same = |by: (i32, i32)| {
                        rows.clone().all(|y| {
                            let x = from.wrapping_add_signed(-by.0 as isize);
                            let start = 2 * (y.wrapping_add_signed(-by.1 as isize) * width + x);
                            old[start..][..2 * (to - from)] == row(y)[2 * from..2 * to]
                        })
                    };
                    // Whether all of it comes from inside the area (and the picture).
                    let is_inside = |&([l, t, r, b], by): &Moved| {
                        let (x, y) = (from as i32 - by.0, rows.start as i32 - by.1);
                        let (w, h) = ((to - from) as i32, rows.len() as i32);
                        x >= l.max(0)
                            && y >= t.max(0)
                            && x + w <= (r + 1).min(width as i32)
                            && y + h <= (b + 1).min(height as i32)
                    };
                    let tile = if is_same((0, 0)) {
                        SAME
                    } else if moved.filter(is_inside).is_some_and(|(_, by)| is_same(by)) {
                        MOVED
                    } else {
                        NEW
                    };
                    tiles[i * columns + column].store(tile, Relaxed);
                }
            });
        }

        let raw = self.raw.chunks_mut(2 * width * ROWS);
        let bands: Vec<_> = raw
            .zip(argb.chunks_mut(width * ROWS))
            .map(Mutex::new)
            .collect();
        parallel::run_few(bands.len(), &|i| {
            let mut band = bands[i].lock().unwrap_or_else(PoisonError::into_inner);
            let (raw, argb) = &mut *band;
            for column in 0..columns {
                if tiles[i * columns + column].load(Relaxed) == SAME {
                    continue;
                }
                let from = column * COLUMNS;
                let to = (from + COLUMNS).min(width);
                for y in 0..raw.len() / (2 * width) {
                    let source = &row(i * ROWS + y)[2 * from..2 * to];
                    let at = y * width + from..y * width + to;
                    raw[2 * at.start..2 * at.end].copy_from_slice(source);
                    for (o, p) in argb[at].iter_mut().zip(source.as_chunks::<2>().0) {
                        *o = pixel(u16::from_le_bytes(*p));
                    }
                }
            }
        });
        drop(bands);

        let tiles: Vec<u8> = tiles.into_iter().map(AtomicU8::into_inner).collect();
        let is_empty = |i: usize| match empty {
            Some(empty) => empty[i],
            None => tiles[i] == SAME && was_empty(i),
        };
        let now_empty = (0..tiles.len()).map(is_empty).collect();
        self.empty = now_empty;
        // Moving some takes a copy of the whole picture: it is to save an eighth of it.
        let few = tiles.iter().filter(|&&t| t == MOVED).count() < tiles.len() / 8;
        let parts_of = |is_one: &dyn Fn(u8) -> bool| {
            let mut parts: Vec<Part> = Vec::new();
            for (i, tiles) in tiles.chunks(columns).enumerate() {
                let y = (i * ROWS) as i32;
                let rows = (height - i * ROWS).min(ROWS) as i32;
                let mut runs: Vec<(usize, usize)> = Vec::new();
                for (column, &tile) in tiles.iter().enumerate() {
                    if !is_one(tile) {
                        continue;
                    }
                    let from = column * COLUMNS;
                    let to = (from + COLUMNS).min(width);
                    match runs.last_mut() {
                        Some(last) if last.1 == from => last.1 = to,
                        _ => runs.push((from, to)),
                    }
                }
                for (from, to) in runs {
                    let (x, w) = (from as i32, (to - from) as i32);
                    // One with the part above it, if that is as wide.
                    let above = |p: &&mut Part| (p.0, p.2) == (x, w) && p.1 + p.3 == y;
                    match parts.iter_mut().find(above) {
                        Some(part) => part.3 += rows,
                        None => parts.push((x, y, w, rows)),
                    }
                }
            }
            parts
        };
        Change {
            moved: parts_of(&|tile| tile == MOVED && !few),
            by: moved.map_or((0, 0), |m| m.1),
            parts: parts_of(&|tile| tile == NEW || tile == MOVED && few),
        }
    }
}

fn size_of(s: &Surface) -> (usize, usize) {
    (s.w as usize, s.h as usize)
}

fn rows_of(s: &Surface) -> impl Fn(usize) -> &'static [u8] + Sync {
    let (pixels, pitch, width) = (s.pixels, s.pitch, 2 * s.w as usize);
    move |y| bytes(pixels + y as u32 * pitch, width) as &[u8]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_differs() {
        let (w, h) = (300usize, 70usize);
        let mut pixels = vec![0u8; 2 * w * h];
        let mut over = Over::new();
        let mut argb = vec![1u32; w * h];
        let mut update = |pixels: &[u8], argb: &mut [u32], forget: bool| {
            if forget {
                over.forget();
            }
            over.update_from(
                (w, h),
                &|y| &pixels[2 * w * y..][..2 * w],
                argb,
                None,
                None,
                |p| match p {
                    WORLD_KEY => 0,
                    p => from_565(p.into()) | 0xff00_0000,
                },
            )
            .parts
        };
        let whole = vec![(0, 0, w as i32, h as i32)];
        assert_eq!(update(&pixels, &mut argb, false), whole);
        assert!(argb.iter().all(|&p| p == 0xff00_0000));
        assert_eq!(update(&pixels, &mut argb, false), []);
        // The last column of the last two bands' rows, and one pixel that shows the world.
        for y in [40, 69] {
            pixels[2 * (y * w + w - 1)..][..2].copy_from_slice(&0xffffu16.to_le_bytes());
        }
        pixels[0..2].copy_from_slice(&WORLD_KEY.to_le_bytes());
        let parts = update(&pixels, &mut argb, false);
        assert_eq!(parts, [(0, 0, 128, 32), (256, 32, 44, 38)]);
        assert_eq!((argb[0], argb[1]), (0, 0xff00_0000));
        assert_eq!(argb[69 * w + w - 1], 0xffff_ffff);
        assert_eq!(update(&pixels, &mut argb, true), whole);
    }

    #[test]
    fn a_moved_picture() {
        let (w, h) = (640usize, 256usize);
        let noise = |x: usize, y: usize| ((x * 40503) ^ (y * 2654)) as u16;
        let picture = |by: (usize, usize)| -> Vec<u8> {
            let at = |i: usize| (i % w, i / w);
            (0..w * h)
                .map(at)
                .flat_map(|(x, y)| {
                    // A panel below, that stays.
                    let (x, y) = if y < 200 {
                        (x + by.0, y + by.1)
                    } else {
                        (x, y)
                    };
                    noise(x, y).to_le_bytes()
                })
                .collect()
        };
        let mut over = Over::new();
        let mut rgb = vec![0u32; w * h];
        let mut texture = vec![0u32; w * h];
        let mut show = |pixels: &[u8], by: (i32, i32)| {
            let row = |y: usize| &pixels[2 * w * y..][..2 * w];
            let moved = Some(([0, 0, w as i32 - 1, 199], by));
            let change =
                over.update_from((w, h), &row, &mut rgb, moved, None, |p| from_565(p.into()));
            let before = texture.clone();
            let mut areas = |parts: &[Part], from: &[u32], by: (i32, i32)| {
                for &(x, y, w1, h1) in parts {
                    for (x, y) in (y..y + h1).flat_map(|y| (x..x + w1).map(move |x| (x, y))) {
                        texture[y as usize * w + x as usize] =
                            from[(y - by.1) as usize * w + (x - by.0) as usize];
                    }
                }
            };
            areas(&change.moved, &before, change.by);
            areas(&change.parts, &rgb, (0, 0));
            assert!(texture == rgb);
            let sent: i32 = change.parts.iter().map(|p| p.2 * p.3).sum();
            (!change.moved.is_empty(), sent as usize)
        };
        assert_eq!(show(&picture((0, 0)), (0, 0)), (false, w * h));
        // Up and to the left by (7, 3).
        let (moves, sent) = show(&picture((7, 3)), (-7, -3));
        assert!(moves && sent < w * h / 2);
        // A wrong word for it does no harm.
        assert!(!show(&picture((14, 6)), (-6, -3)).0);
        assert_eq!(show(&picture((14, 6)), (-7, -3)), (false, 0));
    }
}
