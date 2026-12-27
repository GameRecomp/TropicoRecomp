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
        return original(c, DRAW_SPRITE);
    }
    let cpu = &mut *c;
    sprite(cpu);
    ret(cpu, 0, 9);
}

fn sprite(c: &Cpu) {
    let (head, surface) = (c.r[ECX], c.r[EDX]);
    let short = |a: u32| i32::from(ld16(a) as i16);
    let int = |i| arg(c, i) as i32;
    let left = int(0).wrapping_add(short(head));
    let mut y = int(1).wrapping_add(short(head + 2));
    let mut clip = (int(2) != 0).then(|| Clip {
        left: int(3),
        top: int(4),
        right: int(5),
        bottom: int(6),
    });
    if let Some(c) = clip {
        let (right, bottom) = (left + short(head + 4) - 1, y + short(head + 6) - 1);
        if left > c.right || right < c.left || y > c.bottom || bottom < c.top {
            return;
        }
        if left >= c.left && y >= c.top && right <= c.right && bottom <= c.bottom {
            clip = None;
        }
    }
    let palette = arg(c, 7);
    let plain = arg(c, 8) as u16;
    let mut colour = if plain != 0 {
        channels(plain)
    } else {
        // The routine does not work out black: it takes what is in the variables' places.
        [int(0), int(1), ld32(c.r[ESP].wrapping_sub(0x30)) as i32]
    };
    let (opacity, hard) = (ld32(OPACITY) as i32, ld32(HARD) != 0);
    let pitch = 2 * short(surface + 4);
    let mut row = ld32(surface + 9).wrapping_add_signed(pitch.wrapping_mul(y));

    let mut data = ld32(head + 9);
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
        if code == 0 {
            y += 1;
            if clip.is_some_and(|c| y > c.bottom) {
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
            let (first, count) = visible(clip, x, y, n);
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
            let table = ld32(ld32(SHADES).wrapping_add(4 * u32::from(code >> 3 & 3)));
            let (first, count) = visible(clip, x, y, n);
            let mut to = place(first);
            for _ in 0..count {
                st16(to, ld16(table.wrapping_add(2 * u32::from(ld16(to)))));
                to = to.wrapping_add(2);
            }
            x += n;
        } else if code & 0x10 == 0 {
            // The one colour, an opacity for each pixel.
            let n = length(15);
            let (first, count) = visible(clip, x, y, n);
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
            let (first, count) = visible(clip, x, y, n);
            let (mut from, mut to) = (data.wrapping_add(2 * first as u32), place(first));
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

pub fn register() {
    hook(DRAW_SPRITE, draw_sprite);
}
