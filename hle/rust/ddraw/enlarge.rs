// SPDX-License-Identifier: MIT
//! A picture a program drew at the top left of its screen, shown larger: for a screen larger
//! than the program has art for. Around it the same picture fills the screen, darkened.
//!
//! The program draws it anew in every frame, and little of it changes between them, so the
//! result is kept, and only the rows that come from rows that differ are made again.

use std::ops::Range;
use std::sync::{Mutex, PoisonError};

use super::blit::Surface;
use crate::api::bytes;
use rc_platform::parallel;

/// How much is left of the light around the picture, in 32nds.
const AROUND: u32 = 11;
/// Rows a core takes at a time.
const ROWS: usize = 32;

/// How large the picture is drawn by the program, and where it goes: x, y, width, height.
#[derive(Clone, Copy, PartialEq)]
pub struct Place {
    pub size: (u32, u32),
    pub to: (u32, u32, u32, u32),
}

pub struct Enlarged {
    place: Option<Place>,
    screen: (u32, u32),
    /// The picture as last drawn, and the screen made of it.
    from: Vec<u16>,
    made: Vec<u16>,
}

/// For a pixel of the screen, the pixel of the picture it starts from and how far it is to the
/// next, in 32nds.
type Step = (usize, u32);

/// The steps for `count` pixels that show a picture `size` long as `long`, the first at `start`.
fn steps(size: u32, long: u32, start: i64, count: u32) -> Vec<Step> {
    let (size, long) = (i64::from(size), i64::from(long.max(1)));
    let last = (size - 1) * 32;
    let step = |i: i64| {
        // Pixel centres on pixel centres.
        let at = ((2 * (start + i) + 1) * size * 16 / long - 16).clamp(0, last);
        ((at / 32) as usize, (at % 32) as u32)
    };
    (0..i64::from(count)).map(step).collect()
}

/// A 5-6-5 pixel with room between its channels for a weight of five bits.
fn spread(p: u16) -> u32 {
    let p = u32::from(p);
    (p | p << 16) & 0x07e0_f81f
}

fn joined(p: u32) -> u16 {
    (p | p >> 16) as u16
}

fn between(a: u32, b: u32, weight: u32) -> u32 {
    ((a * (32 - weight) + b * weight) >> 5) & 0x07e0_f81f
}

struct Rows<'a> {
    from: &'a [u16],
    width: usize,
}

impl Rows<'_> {
    /// A row of the screen (or a part of one), `light` 32nds as light.
    fn draw(&self, (y, below): Step, columns: &[Step], light: u32, out: &mut [u16]) {
        let row = |y: usize| &self.from[y * self.width..(y + 1) * self.width];
        let upper = row(y);
        let lower = if below == 0 { upper } else { row(y + 1) };
        for (o, &(x, right)) in out.iter_mut().zip(columns) {
            let next = if right == 0 { x } else { x + 1 };
            let top = between(spread(upper[x]), spread(upper[next]), right);
            let bottom = between(spread(lower[x]), spread(lower[next]), right);
            *o = joined(between(0, between(top, bottom, below), light));
        }
    }
}

impl Enlarged {
    pub const fn new() -> Enlarged {
        Enlarged {
            place: None,
            screen: (0, 0),
            from: Vec::new(),
            made: Vec::new(),
        }
    }

    /// Show what is at the top left of an RGB565 surface at its place; false if it cannot be.
    pub fn show(&mut self, s: &Surface, place: Place) -> bool {
        let (w, h) = place.size;
        let (x, y, wide, high) = place.to;
        let fits = w > 0 && h > 0 && w <= s.w && h <= s.h && x + wide <= s.w && y + high <= s.h;
        if !fits || s.bpp != 16 || s.masks[1] != 0x07e0 {
            return false;
        }
        let row_of = |y: usize, width: u32| {
            let at = s.pixels + y as u32 * s.pitch;
            // SAFETY: a row of two-byte pixels of the surface, which starts at a multiple of 4.
            unsafe { bytes(at, 2 * width as usize).align_to_mut::<u16>().1 }
        };
        let new = self.place != Some(place) || self.screen != (s.w, s.h);
        if new {
            (self.place, self.screen) = (Some(place), (s.w, s.h));
            self.from = vec![0; (w * h) as usize];
            self.made = vec![0; (s.w * s.h) as usize];
        }
        let mut differs = vec![new; h as usize];
        for (y, kept) in self.from.chunks_exact_mut(w as usize).enumerate() {
            let row = &*row_of(y, w);
            if new || row != kept {
                differs[y] = true;
                kept.copy_from_slice(row);
            }
        }
        if differs.contains(&true) {
            self.make(place, &differs);
        }
        let rows = |i: usize| i * ROWS..((i + 1) * ROWS).min(s.h as usize);
        parallel::run((s.h as usize).div_ceil(ROWS), &|i| {
            for y in rows(i) {
                let at = y * s.w as usize;
                row_of(y, s.w).copy_from_slice(&self.made[at..at + s.w as usize]);
            }
        });
        true
    }

    /// The rows of the screen that come from rows that differ.
    fn make(&mut self, place: Place, differs: &[bool]) {
        let ((w, h), (x, y, wide, high)) = (place.size, place.to);
        let (sw, sh) = self.screen;
        // Around it, the picture as large as covers the screen, its middle in the middle.
        let (cover_w, cover_h) = if u64::from(sw) * u64::from(h) >= u64::from(sh) * u64::from(w) {
            (sw, (sw * h).div_ceil(w))
        } else {
            ((sh * w).div_ceil(h), sh)
        };
        let middle = |cover: u32, screen: u32| i64::from(cover - screen) / 2;
        let around = steps(w, cover_w, middle(cover_w, sw), sw);
        let around_down = steps(h, cover_h, middle(cover_h, sh), sh);
        let (across, down) = (steps(w, wide, 0, wide), steps(h, high, 0, high));
        let inside: Range<usize> = x as usize..(x + wide) as usize;
        let rows = Rows {
            from: &self.from,
            width: w as usize,
        };
        let new = |(y, below): Step| differs[y] || (below != 0 && differs[y + 1]);
        let row = |at: usize, out: &mut [u16]| {
            if new(around_down[at]) {
                for part in [0..inside.start, inside.end..sw as usize] {
                    rows.draw(
                        around_down[at],
                        &around[part.clone()],
                        AROUND,
                        &mut out[part],
                    );
                }
            }
            let picture = at.checked_sub(y as usize).and_then(|i| down.get(i));
            match picture {
                Some(&step) if new(step) => rows.draw(step, &across, 32, &mut out[inside.clone()]),
                None if new(around_down[at]) => {
                    let part = inside.clone();
                    rows.draw(
                        around_down[at],
                        &around[part.clone()],
                        AROUND,
                        &mut out[part],
                    );
                }
                _ => {}
            }
        };
        let width = sw as usize;
        let bands: Vec<_> = self.made.chunks_mut(ROWS * width).map(Mutex::new).collect();
        parallel::run(bands.len(), &|i| {
            let mut band = bands[i].lock().unwrap_or_else(PoisonError::into_inner);
            for (n, out) in band.chunks_exact_mut(width).enumerate() {
                row(i * ROWS + n, out);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_stay_in_the_picture() {
        let all = steps(10, 25, 0, 25);
        assert_eq!(all[0], (0, 0));
        assert_eq!(all[24], (9, 0));
        assert!(all.is_sorted());
        assert_eq!(steps(10, 10, 0, 10)[7], (7, 0));
    }

    #[test]
    fn only_rows_that_differ() {
        let place = Place {
            size: (2, 2),
            to: (2, 0, 4, 4),
        };
        let mut e = Enlarged::new();
        (e.screen, e.from) = ((8, 6), vec![0xffff; 4]);
        e.made = vec![0; 48];
        e.make(place, &[true, true]);
        assert_eq!(e.made[2], 0xffff);
        assert!(e.made[0] != 0 && e.made[0] != 0xffff);
        assert_eq!(e.made[4 * 8 + 3], e.made[0]);
        e.from[2..].fill(0);
        let before = e.made.clone();
        e.make(place, &[false, false]);
        assert_eq!(e.made, before);
        e.make(place, &[false, true]);
        assert_eq!(e.made[..8], before[..8]);
        assert_eq!(e.made[3 * 8 + 3], 0);
    }
}
