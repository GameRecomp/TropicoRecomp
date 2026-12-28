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
use rc_runtime::mem::{ld8, ld16, ld32};

use super::later::{self, Piece, Target};
use super::original;
use super::tiles::{self, Sources, Sum};

/// The game's routines: plain; only every other pixel, like a chessboard (what is being built or
/// about to be); and both made smaller.
const DRAW_SPRITE: u32 = 0x0053_8ba0;
const DRAW_CHESSBOARD: u32 = 0x0053_5c60;
const DRAW_SMALLER: u32 = 0x0053_7e70;
const DRAW_CHESSBOARD_SMALLER: u32 = 0x0053_4e80;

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

/// The sprite in `ecx` onto the surface in `edx`; on the stack its place, whether to clip and the
/// rectangle, the palette, the colour of the runs in one, and for the smaller ones how often its
/// size is halved.
unsafe extern "C" fn draw_sprite<const ROUTINE: u32>(c: *mut Cpu) {
    let smaller = matches!(ROUTINE, DRAW_SMALLER | DRAW_CHESSBOARD_SMALLER);
    let cpu = &mut *c;
    let halved = if smaller {
        u32::from(arg(cpu, 9) as u16)
    } else {
        0
    };
    if ld32(FORMAT) != 0 || ld32(ALPHA_BIT) != 0 || halved > 8 {
        later::flush();
        return original(c, ROUTINE);
    }
    let surface = cpu.r[EDX];
    let width = i32::from(ld16(surface + 4) as i16);
    let pixels = ld32(surface + 9);
    let chessboard = matches!(ROUTINE, DRAW_CHESSBOARD | DRAW_CHESSBOARD_SMALLER)
        .then_some([(pixels >> 1) as i32 & 1, (width + 1) & 1]);
    // The routines do not work out black: they take what is in the variables' places.
    let local = |i: u32| ld32(cpu.r[ESP].wrapping_sub(i)) as i32;
    let place = [arg(cpu, 0) as i32, arg(cpu, 1) as i32];
    let black = match ROUTINE {
        DRAW_SMALLER => [local(0x2c), place[0], place[1]],
        DRAW_CHESSBOARD_SMALLER => [local(0x28), local(0x30), local(0x2c)],
        _ => [place[0], place[1], local(0x30)],
    };
    if let Some(s) = sprite(cpu, halved, chessboard, black) {
        later::add((pixels, 2 * width), Piece::Sprite(s));
    }
    ret(cpu, 0, if smaller { 10 } else { 9 });
}

/// All that a sprite's drawing needs.
pub struct Sprite {
    /// Its runs.
    data: u32,
    data_rows: i32,
    /// How often its size is halved: of so many rows and columns only the last is drawn.
    halved: u32,
    /// Its place and size on the screen.
    left: i32,
    top: i32,
    width: i32,
    height: i32,
    /// If only every other pixel is drawn: whether they are odd at (0, 0), and whether that
    /// changes with the row.
    chessboard: Option<[i32; 2]>,
    clip: Option<Clip>,
    palette: u32,
    /// The colour of the runs in one, and its channels.
    plain: u16,
    colour: [i32; 3],
    opacity: i32,
    hard: bool,
    shades: [u32; 4],
}

/// The sprite asked for, if any of it is to be seen.
fn sprite(c: &Cpu, halved: u32, chessboard: Option<[i32; 2]>, black: [i32; 3]) -> Option<Sprite> {
    let head = c.r[ECX];
    let short = |a: u32| i32::from(ld16(a) as i16);
    let int = |i| arg(c, i) as i32;
    let left = int(0).wrapping_add(short(head) >> halved);
    let top = int(1).wrapping_add(short(head + 2) >> halved);
    let [width, height] = [4, 6].map(|i| ((short(head + i) - 1) >> halved) + 1);
    let mut clip = (int(2) != 0).then(|| Clip {
        left: int(3),
        top: int(4),
        right: int(5),
        bottom: int(6),
    });
    if let Some(c) = clip {
        let (right, bottom) = (left + width - 1, top + height - 1);
        if left > c.right || right < c.left || top > c.bottom || bottom < c.top {
            return None;
        }
        if left >= c.left && top >= c.top && right <= c.right && bottom <= c.bottom {
            clip = None;
        }
    }
    let plain = arg(c, 8) as u16;
    let colour = if plain != 0 { channels(plain) } else { black };
    Some(Sprite {
        data: ld32(head + 9),
        data_rows: short(head + 6),
        halved,
        chessboard,
        left,
        top,
        width,
        height,
        clip,
        palette: arg(c, 7),
        plain,
        colour,
        opacity: ld32(OPACITY) as i32,
        hard: ld32(HARD) != 0,
        shades: std::array::from_fn(|i| ld32(ld32(SHADES).wrapping_add(4 * i as u32))),
    })
}

/// What is known of a sprite's runs from a look through them.
#[derive(Default)]
pub struct Shape {
    /// How many bytes they are, and the sum of these; 0: they have no end.
    len: u32,
    sum: u64,
    /// Where each row's first run is.
    rows: Vec<u32>,
    /// Whether it has runs in the one colour, and in many.
    plain: bool,
    many: bool,
    /// Whether it has some through a table of shades.
    shades: bool,
}

impl Shape {
    /// Looks through the runs, if they are not the ones known.
    pub fn look(&mut self, data: u32, height: i32) {
        if self.len != 0 && tiles::contents(data, self.len) == self.sum {
            return;
        }
        *self = Shape::default();
        let start = |at: u32| at + 1 + u32::from(ld8(data.wrapping_add(at)) >> 7);
        let mut at = start(0);
        self.rows.push(at);
        loop {
            let code = ld8(data.wrapping_add(at));
            at += 1;
            if code == 0 {
                if self.rows.len() as i32 > height {
                    return;
                }
                at = start(at);
                self.rows.push(at);
                continue;
            }
            if code & 0xc0 == 0xc0 {
                if code & 0x3f == 0 {
                    break;
                }
                continue;
            }
            if code & 0x80 == 0 {
                at += u32::from(code);
                continue;
            }
            let bits = if code & 0x20 == 0 { 7 } else { 15 };
            let mut n = u32::from(code & bits);
            if n == 0 {
                n = ld8(data.wrapping_add(at)).into();
                at += 1;
            }
            self.shades |= code & 0x20 == 0;
            if code & 0x20 != 0 {
                let many = code & 0x10 != 0;
                self.many |= many;
                self.plain |= !many;
                at += if many { 2 * n } else { n };
            }
        }
        self.len = at;
        self.sum = tiles::contents(data, at);
    }

    pub fn is_sound(&self) -> bool {
        self.len != 0
    }

    /// A row can be drawn without those above it: no colour goes from one run to a later one.
    fn rows_are_alone(&self) -> bool {
        !(self.plain && self.many)
    }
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

    pub fn clip(&self) -> Option<[i32; 4]> {
        self.clip.map(|c| [c.left, c.top, c.right, c.bottom])
    }

    pub fn bounds(&self) -> [i32; 4] {
        let (right, bottom) = (self.left + self.width - 1, self.top + self.height - 1);
        [self.left, self.top, right, bottom]
    }

    /// Where its runs are, and how many rows it has.
    pub fn data(&self) -> (u32, i32) {
        (self.data, self.data_rows)
    }

    /// Notes what it is drawn with.
    pub fn sources(&self, sources: &mut Sources, shape: Option<&Shape>) {
        sources.uses(self.palette, 512);
        if shape.is_none_or(|s| s.shades) {
            for table in self.shades {
                sources.uses(table, 0x2_0000);
            }
        }
    }

    pub fn sum(&self, sources: &Sources, shape: Option<&Shape>) -> ([i32; 2], u64) {
        let mut sum = Sum::new();
        sum.add(sources.sum(self.palette));
        if shape.is_none_or(|s| s.shades) {
            for table in self.shades {
                sum.add(sources.sum(table));
            }
        }
        sum.pair(self.width, self.height);
        let [odd, by_row] = self.chessboard.unwrap_or([-2, 0]);
        sum.pair(
            self.halved as i32,
            (odd + self.left + self.top * by_row) & 1,
        );
        sum.pair(self.chessboard.is_some().into(), by_row);
        sum.pair(self.opacity, self.hard.into());
        sum.pair(self.plain.into(), 1);
        if let Some(s) = shape {
            sum.add(s.sum);
            if s.plain {
                self.colour.iter().for_each(|&v| sum.add(v as u64));
            }
            if let Some(c) = self.clip.filter(|_| !s.rows_are_alone()) {
                // Which colour stays depends on what of a run is to be seen.
                sum.pair(c.left - self.left, c.top - self.top);
                sum.pair(c.right - self.left, c.bottom - self.top);
            }
        }
        ([self.left, self.top], sum.value())
    }

    /// The pixels to draw of a run of `n` at `x` (counted in the sprite's own) for row `y` of the
    /// screen, between two of its columns.
    fn seen(&self, (x, n): (i32, i32), y: i32, [first, last]: [i32; 2], other: bool) -> Seen {
        let mask = (1 << self.halved) - 1;
        let start = x + (!x & mask);
        let column = self.left + (start >> self.halved);
        let end = (self.left + ((x + n) >> self.halved)).min(last.saturating_add(1));
        let mut from = column.max(first);
        if let Some([odd, by_row]) = self.chessboard {
            from += (odd + from + y * by_row + i32::from(other)) & 1;
        }
        let step = self.step();
        Seen {
            first: start - x + ((from - column) << self.halved),
            count: (end - from + step - 1).max(0) / step,
            column: from,
        }
    }

    /// From one pixel drawn to the next on the screen.
    fn step(&self) -> i32 {
        1 + i32::from(self.chessboard.is_some())
    }

    /// The part of it in the target's area; with its shape, rows and ends of rows outside are
    /// not gone through.
    pub fn draw(&self, to: &Target, shape: Option<&Shape>) {
        let Sprite {
            left,
            halved,
            clip,
            palette,
            plain,
            opacity,
            hard,
            ..
        } = *self;
        let [area_left, first_row, area_right, last_row] = to.area;
        // The columns of the clip, and those of them in the area.
        let [clip_left, clip_right] =
            clip.map_or([i32::MIN / 4, i32::MAX / 4], |c| [c.left, c.right]);
        let area = [area_left.max(clip_left), area_right.min(clip_right)];
        let [clip_top, clip_bottom] = clip.map_or([i32::MIN, i32::MAX], |c| [c.top, c.bottom]);
        let last_row = last_row.min(clip_bottom);
        if last_row < self.top {
            return;
        }
        let alone = shape.filter(|s| s.rows_are_alone());
        let byte = |data: &mut u32| {
            let v = ld8(*data);
            *data = data.wrapping_add(1);
            v
        };
        // A row starts with its length, in one byte or two; from there to the next one's. Where
        // one would start the sprite may end instead (seen by the routines that leave out rows).
        let start = |data: u32| match ld8(data) {
            0xc0.. if halved > 0 => None,
            n => Some(data.wrapping_add(1 + u32::from(n >> 7))),
        };
        let past_row = |data: u32| match ld8(data) {
            n @ 0..0x80 => Some(data.wrapping_add(n.into())),
            n @ 0x80..0xc0 => {
                let low = u32::from(ld8(data.wrapping_add(1)));
                Some(data.wrapping_add(u32::from(n & 0x7f) << 8 | low))
            }
            _ => None,
        };
        // The runs of the row drawn next, if `data` is where the rows after the last one start.
        let next_row = |data: u32| {
            (1..1 << halved)
                .try_fold(data, |data, _| past_row(data))
                .and_then(start)
        };
        // The runs of the row drawn at `y`.
        let row_at = |y: i32| {
            let row = ((y - self.top + 1) << halved) - 1;
            let rows = &alone?.rows;
            rows.get(row as usize).map(|&at| self.data.wrapping_add(at))
        };
        let (mut y, mut colour) = (self.top, self.colour);
        let first = if alone.is_some() {
            y = y.max(first_row);
            row_at(y)
        } else {
            next_row(self.data)
        };
        let Some(mut data) = first else {
            return;
        };
        // From one pixel drawn to the next: in the run, and on the target.
        let step = self.step();
        let (step_from, step_to) = ((step << halved) as u32, 2 * step as usize);
        // SAFETY: a pixel of the target; the guest's surface or a tile.
        let get = |at: *mut u8| unsafe { at.cast::<u16>().read_unaligned() };
        let put = |at: *mut u8, v: u16| unsafe { at.cast::<u16>().write_unaligned(v) };
        let mut x = 0;
        loop {
            let past = alone.is_some() && left + (x >> halved) > area[1];
            let code = if past { 0 } else { byte(&mut data) };
            if code == 0 {
                y += 1;
                if y > last_row {
                    return;
                }
                let Some(at) = (if past { row_at(y) } else { next_row(data) }) else {
                    return;
                };
                (x, data) = (0, at);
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
            let shown = y >= first_row && y >= clip_top;
            let seen = |x, n, other| match self.seen((x, n), y, area, other) {
                seen if shown => seen,
                seen => Seen { count: 0, ..seen },
            };
            if code & 0x80 == 0 {
                let n = i32::from(code);
                // (On a chessboard at full size these are the pixels that the other runs leave.)
                let part = seen(x, n, halved > 0);
                let mut from = data.wrapping_add(part.first as u32);
                let mut to = to.at(part.column, y);
                for _ in 0..part.count {
                    put(to, ld16(palette.wrapping_add(2 * u32::from(ld8(from)))));
                    from = from.wrapping_add(step_from);
                    to = to.wrapping_add(step_to);
                }
                data = data.wrapping_add(n as u32);
                x += n;
            } else if code & 0x20 == 0 {
                // What is there, through a table.
                let n = length(7);
                let table = self.shades[usize::from(code >> 3 & 3)];
                let part = seen(x, n, true);
                let mut to = to.at(part.column, y);
                for _ in 0..part.count {
                    put(to, ld16(table.wrapping_add(2 * u32::from(get(to)))));
                    to = to.wrapping_add(step_to);
                }
                x += n;
            } else if code & 0x10 == 0 {
                // The one colour, an opacity for each pixel.
                let n = length(15);
                let part = seen(x, n, true);
                let mut from = data.wrapping_add(part.first as u32);
                let mut to = to.at(part.column, y);
                for _ in 0..part.count {
                    // 0 is opaque: a slip of the routine, seen on the screen.
                    let a = i32::from(ld8(from));
                    let pixel = match (a, opacity) {
                        (0, 0) => plain,
                        (0, _) => mix(get(to), colour, opacity),
                        (_, 0) => mix(get(to), colour, a),
                        _ => mix(get(to), colour, a.wrapping_mul(opacity) >> 8),
                    };
                    put(to, pixel);
                    from = from.wrapping_add(step_from);
                    to = to.wrapping_add(step_to);
                }
                data = data.wrapping_add(n as u32);
                x += n;
            } else {
                // A colour and an opacity for each pixel.
                let n = length(15);
                let own = |from: u32| ld16(palette.wrapping_add(2 * u32::from(ld8(from))));
                if !hard && y >= clip_top {
                    // Kept where the one colour is: later runs in one take the last one's.
                    let all = self.seen((x, n), y, [clip_left, clip_right], true);
                    if all.count > 0 {
                        let last = all.first as u32 + (all.count - 1) as u32 * step_from;
                        colour = channels(own(data.wrapping_add(2 * last)));
                    }
                }
                let part = seen(x, n, true);
                let mut from = data.wrapping_add(2 * part.first as u32);
                let mut to = to.at(part.column, y);
                for _ in 0..part.count {
                    let a = ld8(from.wrapping_add(1));
                    if !hard {
                        put(to, mix(get(to), channels(own(from)), a.into()));
                    } else if a >= 0x80 {
                        put(to, own(from));
                    }
                    from = from.wrapping_add(2 * step_from);
                    to = to.wrapping_add(step_to);
                }
                data = data.wrapping_add(2 * n as u32);
                x += n;
            }
        }
    }
}

/// Pixels of a run: the first one's number in it, how many, and the first one's column on the
/// screen.
struct Seen {
    first: i32,
    count: i32,
    column: i32,
}

pub fn register() {
    hook(DRAW_SPRITE, draw_sprite::<DRAW_SPRITE>);
    hook(DRAW_CHESSBOARD, draw_sprite::<DRAW_CHESSBOARD>);
    hook(DRAW_SMALLER, draw_sprite::<DRAW_SMALLER>);
    hook(
        DRAW_CHESSBOARD_SMALLER,
        draw_sprite::<DRAW_CHESSBOARD_SMALLER>,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use rc_runtime::mem::{self, st16};

    /// Drawn in tiles of any size, a sprite with each kind of run is the same as in one go;
    /// also in black, where a run takes the colour of one before it, maybe in another tile; and
    /// without such runs, when the rows outside a tile are skipped.
    #[test]
    fn tiles_make_the_whole() {
        const AT: u32 = 0x10_0000;
        const PIXELS: u32 = AT + 0x1_0000;
        const TABLE: u32 = AT + 0x4_0000;
        assert!(mem::reserve(64 << 20) && mem::commit(AT, 0x8_0000));
        for many in [true, false] {
            let mut runs = Vec::new();
            for y in 0..24u8 {
                let start = runs.len();
                runs.push(0); // the row's length
                runs.extend([0xc0 | (y % 5 + 1), 3, y, y + 1, y + 2, 0x84 | (y % 4) << 3]);
                runs.extend([0xa3, 0, 90, 200]);
                if many && y % 7 == 2 {
                    runs.extend([0xb2, y, 100, y + 9, 255]);
                }
                runs.extend([0xa2, 40, 250, 0]);
                runs[start] = (runs.len() - start) as u8;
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
                    for (halved, chessboard) in
                        [(0, None), (0, Some([1, 1])), (1, None), (2, Some([0, 1]))]
                    {
                        let sprite = Sprite {
                            data: AT,
                            data_rows: 24,
                            halved,
                            chessboard,
                            left: 2,
                            top: 3,
                            width: 24,
                            height: 24,
                            clip,
                            palette: TABLE,
                            plain,
                            colour: [1, 2, 3],
                            opacity: 0,
                            hard: false,
                            shades: [TABLE; 4],
                        };
                        let screen_part = |area| Target {
                            pixels: bytes(PIXELS, 1).as_mut_ptr(),
                            pitch: 64,
                            area,
                            cover: None,
                            corner: [0; 2],
                        };
                        let mut shape = Shape::default();
                        shape.look(AT, 24);
                        assert!(shape.is_sound() && shape.len as usize == runs.len());
                        screen();
                        let blank = bytes(PIXELS, 32 * 40 * 2).to_vec();
                        sprite.draw(&screen_part([0, 0, 31, 39]), None);
                        let whole = bytes(PIXELS, 32 * 40 * 2).to_vec();
                        assert_ne!(whole, blank);
                        for shape in [None, Some(&shape)] {
                            for (wide, high) in [(32, 1), (32, 2), (32, 7), (5, 16), (3, 3)] {
                                screen();
                                for i in (0..40 / high + 1).rev() {
                                    for j in 0..32 / wide + 1 {
                                        let (x, y) = (j * wide, i * high);
                                        let area =
                                            [x, y, (x + wide - 1).min(31), (y + high - 1).min(39)];
                                        sprite.draw(&screen_part(area), shape);
                                    }
                                }
                                let same = bytes(PIXELS, 32 * 40 * 2) == whole;
                                assert!(same, "tiles of {wide} x {high}");
                            }
                        }
                    }
                }
            }
        }
    }
}
