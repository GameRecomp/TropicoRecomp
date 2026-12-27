// SPDX-License-Identifier: MIT
//! What lies over the world on the hardware: the primary surface's own pixels, clear where they
//! show the world. Little of it changes from frame to frame (a number, a tooltip), and on a
//! large screen turning all of it into the texture's pixels and sending them took longer than
//! drawing the world. So what the texture holds is kept here, and only the tiles that differ
//! are sent.

use std::sync::{Mutex, PoisonError};

use super::blit::{from_565, Surface, WORLD_KEY};
use crate::api::bytes;
use rc_platform::parallel;

/// A tile's size in pixels.
const ROWS: usize = 32;
const COLUMNS: usize = 128;

/// A part of the picture: x, y, width, height.
pub type Part = (i32, i32, i32, i32);

/// The surface's pixels as the texture has them, row after row (empty: it has none).
pub struct Over {
    width: usize,
    raw: Vec<u8>,
}

impl Over {
    pub const fn new() -> Over {
        Over {
            width: 0,
            raw: Vec::new(),
        }
    }

    /// The texture is gone, or was not given the last parts.
    pub fn forget(&mut self) {
        self.raw.clear();
    }

    /// The parts of an RGB565 surface that differ from what the texture has, their pixels as
    /// 0xAARRGGBB at their places in `argb` (as large as the surface; the rest of it is left
    /// as it is).
    pub fn update(&mut self, s: &Surface, argb: &mut [u32]) -> Vec<Part> {
        let row = |y: usize| bytes(s.pixels + y as u32 * s.pitch, 2 * s.w as usize) as &[u8];
        self.update_from(s.w as usize, s.h as usize, &row, argb)
    }

    fn update_from<'a>(
        &mut self,
        width: usize,
        height: usize,
        row: &(dyn Fn(usize) -> &'a [u8] + Sync),
        argb: &mut [u32],
    ) -> Vec<Part> {
        let size = 2 * width * height;
        let all = self.raw.len() != size || self.width != width;
        if all {
            self.raw.clear();
            self.raw.resize(size, 0);
            self.width = width;
        }
        struct Band<'b> {
            raw: &'b mut [u8],
            argb: &'b mut [u32],
            /// The columns of its tiles that differ, from and to.
            runs: Vec<(usize, usize)>,
        }
        let raw = self.raw.chunks_mut(2 * width * ROWS);
        let bands: Vec<_> = raw
            .zip(argb.chunks_mut(width * ROWS))
            .map(|(raw, argb)| {
                Mutex::new(Band {
                    raw,
                    argb,
                    runs: Vec::new(),
                })
            })
            .collect();
        parallel::run(bands.len(), &|i| {
            let mut band = bands[i].lock().unwrap_or_else(PoisonError::into_inner);
            let Band { raw, argb, runs } = &mut *band;
            let rows = raw.len() / (2 * width);
            for from in (0..width).step_by(COLUMNS) {
                let to = (from + COLUMNS).min(width);
                let differs = |y: usize| {
                    raw[2 * (y * width + from)..2 * (y * width + to)]
                        != row(i * ROWS + y)[2 * from..2 * to]
                };
                if !all && !(0..rows).any(differs) {
                    continue;
                }
                for y in 0..rows {
                    let source = &row(i * ROWS + y)[2 * from..2 * to];
                    let at = y * width + from..y * width + to;
                    raw[2 * at.start..2 * at.end].copy_from_slice(source);
                    for (o, p) in argb[at].iter_mut().zip(source.as_chunks::<2>().0) {
                        let p = u16::from_le_bytes(*p);
                        let opaque = from_565(p.into()) | 0xff00_0000;
                        *o = if p == WORLD_KEY { 0 } else { opaque };
                    }
                }
                match runs.last_mut() {
                    Some(last) if last.1 == from => last.1 = to,
                    _ => runs.push((from, to)),
                }
            }
        });
        let mut parts: Vec<Part> = Vec::new();
        for (i, band) in bands.into_iter().enumerate() {
            let band = band.into_inner().unwrap_or_else(PoisonError::into_inner);
            let (y, rows) = ((i * ROWS) as i32, (band.argb.len() / width) as i32);
            for (from, to) in band.runs {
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
    }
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
            over.update_from(w, h, &|y| &pixels[2 * w * y..][..2 * w], argb)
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
}
