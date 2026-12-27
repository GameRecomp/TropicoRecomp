// SPDX-License-Identifier: MIT
//! The sprites (trees, buildings, people), drawn by our own code: the next in time after the
//! ground.
//!
//! A sprite is a list of rows, each of runs: transparent, plain, seen through, or changing what
//! is under them. The colour depths other than the one the runtime offers (16 bits, 5-6-5) are
//! left to the game's routine.

use rc_hle::api::{arg, ret};
use rc_runtime::cpu::{Cpu, ECX, EDX, ESP};
use rc_runtime::dispatch::hook;
use rc_runtime::mem::{ld8, ld16, ld32, st16};

use super::later::{self, Piece};
use super::original;

const DRAW_SPRITE: u32 = 0x0053_8ba0;

/// The pixels' format (0: 5-6-5), and whether they have a bit of alpha.
const FORMAT: u32 = 0x005a_0f98;
const ALPHA_BIT: u32 = 0x005a_0f8c;
/// What the opacity of runs in one colour is multiplied by, of 256; 0 for as it is.
const OPACITY: u32 = 0x0061_3084;
/// Not 0: pixels half opaque or more are drawn plainly, the others not at all.
const HARD: u32 = 0x0061_3080;
/// Four tables from a pixel to another one (shades).
const SHADES: u32 = 0x0061_2fbc;

/// Red, green and blue of 5 bits each: the game leaves green's lowest one out here.
fn channels(pixel: u16) -> [i32; 3] {
    let p = i32::from(pixel);
    [p >> 11, p >> 6 & 31, p & 31]
}

/// `colour` over `under`, by an opacity of 255.
fn mix(under: u16, colour: [i32; 3], opacity: i32) -> u16 {
    let under = channels(under);
    let rest = opacity ^ 0xff;
    let [r, g, b] = std::array::from_fn(|i| {
        let sum = rest
            .wrapping_mul(under[i])
            .wrapping_add(opacity.wrapping_mul(colour[i]));
        sum >> 8
    });
    ((r << 5 | g) << 6 | b) as u16
}

/// The rectangle drawn in, its edges inside.
#[derive(Clone, Copy)]
struct Clip {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

/// The part of a run of `n` pixels at `x` in row `y` that is drawn: its first pixel's number and
/// how many.
fn visible(clip: Option<Clip>, x: i32, y: i32, n: i32) -> (i32, i32) {
    let Some(c) = clip else {
        return (0, n);
    };
    if y < c.top || y > c.bottom {
        return (0, 0);
    }
    let first = c.left.max(x);
    let end = (c.right + 1).min(x + n);
    (first - x, (end - first).max(0))
}

/// The sprite in `ecx` onto the surface in `edx`; on the stack its place, whether to clip and the
/// rectangle, the palette and the colour of the runs in one.
unsafe extern "C" fn draw_sprite(c: *mut Cpu) {
    if ld32(FORMAT) != 0 || ld32(ALPHA_BIT) != 0 {
        later::flush();
        return original(c, DRAW_SPRITE);
    }
    let cpu = &mut *c;
    if let Some(s) = sprite(cpu) {
        later::add((s.pixels, s.pitch), Piece::Sprite(s));
    }
    ret(cpu, 0, 9);
}

/// All that a sprite's drawing needs.
pub struct Sprite {
    /// Its runs.
    data: u32,
    left: i32,
    top: i32,
    height: i32,
    clip: Option<Clip>,
    palette: u32,
    /// The colour of the runs in one, and its channels.
    plain: u16,
    colour: [i32; 3],
    opacity: i32,
    hard: bool,
    shades: [u32; 4],
    /// The surface's pixels and the bytes of a row.
    pixels: u32,
    pitch: i32,
}

/// The sprite asked for, if any of it is to be seen.
fn sprite(c: &Cpu) -> Option<Sprite> {
    let (head, surface) = (c.r[ECX], c.r[EDX]);
    let short = |a: u32| i32::from(ld16(a) as i16);
    let int = |i| arg(c, i) as i32;
    let left = int(0).wrapping_add(short(head));
    let top = int(1).wrapping_add(short(head + 2));
    let height = short(head + 6);
    let mut clip = (int(2) != 0).then(|| Clip {
        left: int(3),
        top: int(4),
        right: int(5),
        bottom: int(6),
    });
    if let Some(c) = clip {
        let (right, bottom) = (left + short(head + 4) - 1, top + height - 1);
        if left > c.right || right < c.left || top > c.bottom || bottom < c.top {
            return None;
        }
        if left >= c.left && top >= c.top && right <= c.right && bottom <= c.bottom {
            clip = None;
        }
    }
    let plain = arg(c, 8) as u16;
    let colour = if plain != 0 {
        channels(plain)
    } else {
        // The routine does not work out black: it takes what is in the variables' places.
        [int(0), int(1), ld32(c.r[ESP].wrapping_sub(0x30)) as i32]
    };
    Some(Sprite {
        data: ld32(head + 9),
        left,
        top,
        height,
        clip,
        palette: arg(c, 7),
        plain,
        colour,
        opacity: ld32(OPACITY) as i32,
        hard: ld32(HARD) != 0,
        shades: std::array::from_fn(|i| ld32(ld32(SHADES).wrapping_add(4 * i as u32))),
        pixels: ld32(surface + 9),
        pitch: 2 * short(surface + 4),
    })
}

impl Sprite {
    /// The first and the last row it may draw in.
    pub fn rows(&self) -> [i32; 2] {
        let (top, bottom) = (self.top, self.top.saturating_add(self.height - 1));
        match self.clip {
            Some(c) => [top.max(c.top), bottom.min(c.bottom)],
            None => [top, bottom],
        }
    }

    /// The part of it in these rows, the last one inside.
    pub fn draw(&self, [first_row, last_row]: [i32; 2]) {
        let Sprite {
            left,
            clip,
            palette,
            plain,
            opacity,
            hard,
            pitch,
            ..
        } = *self;
        if last_row < self.top {
            return;
        }
        let (mut y, mut colour, mut data) = (self.top, self.colour, self.data);
        let mut row = self.pixels.wrapping_add_signed(pitch.wrapping_mul(y));
        let byte = |data: &mut u32| {
            let v = ld8(*data);
            *data = data.wrapping_add(1);
            v
        };
        // A row starts with its length, in one byte or two.
        let start = |data: u32| data.wrapping_add(1 + u32::from(ld8(data) >> 7));
        data = start(data);
        let mut x = left;
        loop {
            let code = byte(&mut data);
            let above = y < first_row;
            let seen = |x, y, n| {
                if above {
                    (0, 0)
                } else {
                    visible(clip, x, y, n)
                }
            };
            if code == 0 {
                y += 1;
                if y > last_row || clip.is_some_and(|c| y > c.bottom) {
                    return;
                }
                row = row.wrapping_add_signed(pitch);
                data = start(data);
                x = left;
                continue;
            }
            if code & 0xc0 == 0xc0 {
                // Transparent, or the end.
                if code & 0x3f == 0 {
                    return;
                }
                x += i32::from(code & 0x3f);
                continue;
            }
            // The other runs' length is in the code, or in the byte after it.
            let mut length = |bits: u8| match code & bits {
                0 => i32::from(byte(&mut data)),
                n => i32::from(n),
            };
            let place = |first: i32| row.wrapping_add_signed((x + first) * 2);
            if code & 0x80 == 0 {
                let n = i32::from(code);
                let (first, count) = seen(x, y, n);
                let (mut from, mut to) = (data.wrapping_add(first as u32), place(first));
                for _ in 0..count {
                    st16(to, ld16(palette.wrapping_add(2 * u32::from(ld8(from)))));
                    from = from.wrapping_add(1);
                    to = to.wrapping_add(2);
                }
                data = data.wrapping_add(n as u32);
                x += n;
            } else if code & 0x20 == 0 {
                // What is there, through a table.
                let n = length(7);
                let table = self.shades[usize::from(code >> 3 & 3)];
                let (first, count) = seen(x, y, n);
                let mut to = place(first);
                for _ in 0..count {
                    st16(to, ld16(table.wrapping_add(2 * u32::from(ld16(to)))));
                    to = to.wrapping_add(2);
                }
                x += n;
            } else if code & 0x10 == 0 {
                // The one colour, an opacity for each pixel.
                let n = length(15);
                let (first, count) = seen(x, y, n);
                let (mut from, mut to) = (data.wrapping_add(first as u32), place(first));
                for _ in 0..count {
                    // 0 is opaque: a slip of the routine, seen on the screen.
                    let a = i32::from(ld8(from));
                    let pixel = match (a, opacity) {
                        (0, 0) => plain,
                        (0, _) => mix(ld16(to), colour, opacity),
                        (_, 0) => mix(ld16(to), colour, a),
                        _ => mix(ld16(to), colour, a.wrapping_mul(opacity) >> 8),
                    };
                    st16(to, pixel);
                    from = from.wrapping_add(1);
                    to = to.wrapping_add(2);
                }
                data = data.wrapping_add(n as u32);
                x += n;
            } else {
                // A colour and an opacity for each pixel.
                let n = length(15);
                let (first, mut count) = visible(clip, x, y, n);
                let (mut from, mut to) = (data.wrapping_add(2 * first as u32), place(first));
                if above {
                    if count > 0 && !hard {
                        let last = from.wrapping_add(2 * (count - 1) as u32);
                        colour = channels(ld16(palette.wrapping_add(2 * u32::from(ld8(last)))));
                    }
                    count = 0;
                }
                for _ in 0..count {
                    let own = ld16(palette.wrapping_add(2 * u32::from(ld8(from))));
                    let a = ld8(from.wrapping_add(1));
                    if !hard {
                        // Kept where the one colour is: later runs in one take this.
                        colour = channels(own);
                        st16(to, mix(ld16(to), colour, a.into()));
                    } else if a >= 0x80 {
                        st16(to, own);
                    }
                    from = from.wrapping_add(2);
                    to = to.wrapping_add(2);
                }
                data = data.wrapping_add(2 * n as u32);
                x += n;
            }
        }
    }
}

pub fn register() {
    hook(DRAW_SPRITE, draw_sprite);
}

#[cfg(test)]
mod tests {
    use super::*;
    use rc_runtime::mem;

    /// Drawn in bands of any height, a sprite with each kind of run is the same as in one go;
    /// also in black, where a run takes the colour of one before it, maybe in another band.
    #[test]
    fn bands_make_the_whole() {
        const AT: u32 = 0x10_0000;
        const PIXELS: u32 = AT + 0x1_0000;
        const TABLE: u32 = AT + 0x4_0000;
        assert!(mem::reserve(64 << 20) && mem::commit(AT, 0x8_0000));
        let mut runs = Vec::new();
        for y in 0..24u8 {
            runs.push(0); // the row's length, which drawing does not read
            runs.extend([0xc0 | (y % 5 + 1), 3, y, y + 1, y + 2, 0x84 | (y % 4) << 3]);
            runs.extend([0xa3, 0, 90, 200]);
            if y % 7 == 2 {
                runs.extend([0xb2, y, 100, y + 9, 255]);
            }
            runs.extend([0xa2, 40, 250, 0]);
        }
        *runs.last_mut().unwrap() = 0xc0;
        let bytes = |at: u32, len: usize| unsafe { mem::slice(at, len) };
        bytes(AT, runs.len()).copy_from_slice(&runs);
        for i in 0..0x1_0000 {
            st16(TABLE + 2 * i, (i as u16).wrapping_mul(40503) ^ 0x1234);
        }
        let screen = || {
            for i in 0..32 * 40 {
                st16(PIXELS + 2 * i, (i as u16).wrapping_mul(2654));
            }
        };
        for plain in [0, 0x8410] {
            let clip = Clip {
                left: 4,
                top: 5,
                right: 14,
                bottom: 26,
            };
            for clip in [None, Some(clip)] {
                let sprite = Sprite {
                    data: AT,
                    left: 2,
                    top: 3,
                    height: 24,
                    clip,
                    palette: TABLE,
                    plain,
                    colour: [1, 2, 3],
                    opacity: 0,
                    hard: false,
                    shades: [TABLE; 4],
                    pixels: PIXELS,
                    pitch: 64,
                };
                screen();
                let blank = bytes(PIXELS, 32 * 40 * 2).to_vec();
                sprite.draw([i32::MIN, i32::MAX]);
                let whole = bytes(PIXELS, 32 * 40 * 2).to_vec();
                assert_ne!(whole, blank);
                for band in [1, 2, 7, 16] {
                    screen();
                    for i in (0..40 / band + 1).rev() {
                        sprite.draw([i * band, i * band + band - 1]);
                    }
                    assert!(bytes(PIXELS, 32 * 40 * 2) == whole, "bands of {band}");
                }
            }
        }
    }
}
