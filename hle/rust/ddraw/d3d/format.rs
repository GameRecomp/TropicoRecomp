// SPDX-License-Identifier: MIT
//! Pixel formats. Colours are four 8-bit channels. A surface's format is worked out once per
//! draw (where each channel is and how wide), so that a pixel is taken apart and put together
//! with shifts and small tables.

use super::super::blit::Surface;
use crate::api::Global;

/// Red, green, blue, alpha: 0..255.
pub type Colour = [i32; 4];

pub const CLEAR: Colour = [0; 4];
pub const WHITE: Colour = [255; 4];

/// A channel of a pixel format: where it is and how many bits it has (0: absent, read as 255).
#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub struct Channel {
    pub shift: u8,
    pub bits: u8,
}

#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub struct Format {
    pub channels: [Channel; 4],
    pub bpp: u32,
}

/// `EXPAND[b][x]`: an x of b bits widened to 8.
pub static EXPAND: [[u8; 256]; 9] = {
    let mut t = [[0; 256]; 9];
    let mut b = 1;
    while b <= 8 {
        let most = (1 << b) - 1;
        let mut x = 0;
        while x <= most {
            t[b][x] = ((x * 255 + most / 2) / most) as u8;
            x += 1;
        }
        b += 1;
    }
    t
};

impl Channel {
    pub fn of(mask: u32) -> Channel {
        if mask == 0 {
            return Channel::default();
        }
        let shift = mask.trailing_zeros();
        let bits = (mask >> shift).trailing_ones();
        // Of a wider one the top 8.
        let over = bits.saturating_sub(8);
        Channel {
            shift: (shift + over) as u8,
            bits: (bits - over) as u8,
        }
    }

    #[inline(always)]
    fn get(self, v: u32) -> i32 {
        if self.bits == 0 {
            return 255;
        }
        let x = (v >> self.shift) & ((1 << self.bits) - 1);
        EXPAND[self.bits as usize][(x & 255) as usize].into()
    }

    #[inline(always)]
    fn put(self, x: i32) -> u32 {
        if self.bits == 0 {
            return 0;
        }
        (x as u32 >> (8 - self.bits)) << self.shift
    }
}

impl Format {
    pub fn of(s: &Surface) -> Format {
        let [r, g, b, a] = s.masks;
        let [r, g, b] = match [r, g, b] {
            [0, 0, 0] if s.bpp == 16 => [0xf800, 0x07e0, 0x001f],
            [0, 0, 0] => [0xff0000, 0x00ff00, 0x0000ff],
            given => given,
        };
        Format {
            channels: [r, g, b, a].map(Channel::of),
            bpp: s.bpp,
        }
    }

    pub fn is_565(&self) -> bool {
        let [r, g, b, a] = self.channels;
        self.bpp == 16 && r.shift == 11 && [r.bits, g.bits, b.bits, a.bits] == [5, 6, 5, 0]
    }

    #[inline(always)]
    pub fn unpack(&self, v: u32) -> Colour {
        let [r, g, b, a] = self.channels;
        [r.get(v), g.get(v), b.get(v), a.get(v)]
    }

    #[inline(always)]
    pub fn pack(&self, c: Colour) -> u32 {
        let [r, g, b, a] = self.channels;
        r.put(c[0]) | g.put(c[1]) | b.put(c[2]) | a.put(c[3])
    }
}

pub fn from_argb(v: u32) -> Colour {
    let [b, g, r, a] = v.to_le_bytes();
    [r, g, b, a].map(i32::from)
}

/// Every pixel value's channels at once: red, green, blue, alpha from the low byte up.
pub type Texels = [u32; 65536];

const TEXEL_TABLES: usize = 8;

/// The table of a 16-bit format: made when a draw is set up (on one core), for a few formats at
/// most.
pub fn texel_table(f: &Format) -> Option<&'static Texels> {
    static TABLES: Global<Vec<(Format, &'static Texels)>> = Global::new(Vec::new());
    let tables = TABLES.get();
    if let Some((_, t)) = tables.iter().find(|(of, _)| of == f) {
        return Some(t);
    }
    if tables.len() == TEXEL_TABLES {
        return None;
    }
    let all: Box<[u32]> = (0..65536)
        .map(|v| u32::from_le_bytes(f.unpack(v).map(|c| c as u8)))
        .collect();
    let t: &'static Texels = Box::leak(all.try_into().ok()?);
    tables.push((*f, t));
    Some(t)
}

/// Pixel `x` of a row.
///
/// # Safety
/// The row must have it.
#[inline(always)]
pub unsafe fn raw_at(row: *const u8, bpp: u32, x: usize) -> u32 {
    match bpp {
        8 => (*row.add(x)).into(),
        16 => row.add(2 * x).cast::<u16>().read_unaligned().into(),
        32 => row.add(4 * x).cast::<u32>().read_unaligned(),
        _ => {
            let [b0, b1, b2] = row.add(3 * x).cast::<[u8; 3]>().read();
            u32::from_le_bytes([b0, b1, b2, 0])
        }
    }
}

/// Set pixel `x` of a row.
///
/// # Safety
/// As [`raw_at`].
#[inline(always)]
pub unsafe fn raw_put(row: *mut u8, bpp: u32, x: usize, v: u32) {
    match bpp {
        8 => row.add(x).write(v as u8),
        16 => row.add(2 * x).cast::<u16>().write_unaligned(v as u16),
        32 => row.add(4 * x).cast::<u32>().write_unaligned(v),
        _ => {
            let [b0, b1, b2, _] = v.to_le_bytes();
            row.add(3 * x).cast::<[u8; 3]>().write([b0, b1, b2]);
        }
    }
}
