// SPDX-License-Identifier: MIT
//! The island's ground, drawn by our own code: half of the time of a frame was spent in the two
//! routines that do it.
//!
//! They draw a piece of ground from the globals its corners are in: one a tile (a four-sided
//! piece: top, left, right and bottom corner), the other a triangle. Each row of pixels goes
//! from a left edge to a right one; the texture's coordinates change by a fixed step per pixel,
//! the brightness from one edge's to the other's. All numbers are 16.16 fixed point and rounded
//! as the game does it, so that every pixel comes out as from its own routines.

use rc_hle::api::ret;
use rc_runtime::cpu::{Cpu, ECX};
use rc_runtime::dispatch::hook;
use rc_runtime::imports::call_guest;
use rc_runtime::mem::{self, ld8, ld32, st32};

use super::later::{self, Piece, Target};
use super::tiles::{self, Sources, Sum};

const DRAW_TILE: u32 = 0x0054_5120;
const DRAW_TRIANGLE: u32 = 0x0054_6e00;
/// The same for a piece whose corners are equally bright, or that is not to be shaded: all of it
/// is as bright as the first corner.
const DRAW_EVEN_TILE: u32 = 0x0054_4610;
const DRAW_EVEN_TRIANGLE: u32 = 0x0054_6060;
/// The table from a brightness (its high byte) and a texel to a pixel, for a palette (`ecx`).
const LIGHT_TABLE: u32 = 0x0051_fb30;

/// The kind of ground being drawn: a record with its palette and its textures by variant.
const KIND: u32 = 0x0061_4090;
const VARIANT: u32 = 0x0061_39f0;

/// The texture's size: the mask of the row's coordinate in the high half, of the column's in the
/// low one; the column's is then shifted down.
const MASK: u32 = 0x0061_633c;
const SHIFT: u32 = 0x0061_440c;
/// The coordinates' steps per pixel to the right, and what is added to the corners'.
const STEP_U: u32 = 0x0061_3a1c;
const STEP_V: u32 = 0x0061_4424;
const START_U: u32 = 0x0061_3b84;
const START_V: u32 = 0x0061_3b80;
/// Not 0: drawn only where a mask has a texel, the texels reached through a table of 16-bit
/// places; or, for triangles, only where the texel is not 0.
const MASKED: u32 = 0x0061_6388;
const KEYED: u32 = 0x0061_638c;
const MASK_TEXELS: u32 = 0x0061_38c4;
const PLACES: u32 = 0x005f_7b40;

/// The screen (16-bit pixels) and its pitch in pixels.
const SCREEN: u32 = 0x0061_3c64;
const SCREEN_PITCH: u32 = 0x0061_3c54;
/// The clip rectangle, whether it is used in any case, and whether that is taken as it is
/// without a look at the corners.
const CLIP: [u32; 4] = [0x0061_4610, 0x0061_472c, 0x0061_3a20, 0x0061_44c4];
const CLIPPED: u32 = 0x0061_3c28;
const AS_CLIPPED: u32 = 0x0061_6340;
/// A triangle's rows go from right to left.
const BACKWARDS: u32 = 0x0061_3c30;
/// The brightness of a tile's top corner, and of a triangle's three.
const TILE_LIGHT: u32 = 0x0061_44a0;
const TRIANGLE_LIGHTS: u32 = 0x0061_4084;

fn int(a: u32) -> i32 {
    ld32(a) as i32
}

/// `(b - a) / n` in 16.16 fixed point.
fn slope(a: i32, b: i32, n: i32) -> i32 {
    (b.wrapping_sub(a) << 16).wrapping_div(n)
}

/// A corner of a piece of ground.
#[derive(Clone, Copy, Default)]
struct Corner {
    x: i32,
    y: i32,
    light: i32,
    u: i32,
    v: i32,
}

/// Where an edge is in a row, and how it goes on to the next one.
#[derive(Clone, Copy, Default)]
struct Edge {
    x: i32,
    light: i32,
    u: i32,
    v: i32,
}

impl Edge {
    fn at(c: Corner, [u, v]: [i32; 2]) -> Edge {
        Edge {
            x: c.x << 16,
            light: c.light << 16,
            u: c.u.wrapping_add(u),
            v: c.v.wrapping_add(v),
        }
    }

    /// The step per row from `a` to `b`; the one before if they are in one row.
    fn step(&mut self, a: Corner, b: Corner) {
        let n = b.y.wrapping_sub(a.y);
        if n != 0 {
            *self = Edge {
                x: slope(a.x, b.x, n),
                light: slope(a.light, b.light, n),
                u: b.u.wrapping_sub(a.u).wrapping_div(n),
                v: b.v.wrapping_sub(a.v).wrapping_div(n),
            };
        }
    }

    fn advance(&mut self, by: &Edge) {
        self.x = self.x.wrapping_add(by.x);
        self.light = self.light.wrapping_add(by.light);
        self.u = self.u.wrapping_add(by.u);
        self.v = self.v.wrapping_add(by.v);
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Texels {
    Plain,
    /// Those that are 0 left out.
    Keyed,
    /// Those where the mask is 0 left out.
    Masked,
}

/// [`Texels`], as a constant to compile for.
const ALL: u8 = 0;
const NOT_ZERO: u8 = 1;
const BY_MASK: u8 = 2;

/// What all rows of a piece have in common.
struct Painter {
    /// Where these are in the guest's memory.
    texture: u32,
    light: u32,
    mask: u32,
    places: u32,
    row_mask: i32,
    column_mask: i32,
    shift: u32,
    du: i32,
    dv: i32,
    /// What is added to the corners' coordinates.
    start: [i32; 2],
    screen: u32,
    pitch: i32,
    /// Left, top, right, bottom, all inside.
    clip: Option<[i32; 4]>,
    texels: Texels,
}

/// A piece of ground, with all that its drawing needs.
pub struct Ground {
    painter: Painter,
    sides: Sides,
    /// Its rows go from right to left.
    backwards: bool,
}

impl Ground {
    /// The first and the last row it may draw in.
    pub fn rows(&self) -> [i32; 2] {
        let (top, end) = (self.sides.top.y, self.sides.end);
        match self.painter.clip {
            Some([_, first, _, last]) => [top.max(first), end.min(last)],
            None => [top, end],
        }
    }

    pub fn draw(&self, to: &Target) {
        // Its clip and the target's in one.
        let mut to = *to;
        if let Some([left, top, right, bottom]) = self.painter.clip {
            let a = to.area;
            to.area = [
                a[0].max(left),
                a[1].max(top),
                a[2].min(right),
                a[3].min(bottom),
            ];
        }
        if self.backwards {
            self.sides.draw::<true>(&self.painter, &to);
        } else {
            self.sides.draw::<false>(&self.painter, &to);
        }
    }

    pub fn clip(&self) -> Option<[i32; 4]> {
        self.painter.clip
    }

    fn corners(&self) -> [Corner; 5] {
        let Sides { top, a, b, .. } = self.sides;
        [top, a[0], a[1], b[0], b[1]]
    }

    pub fn bounds(&self) -> [i32; 4] {
        let x = self.corners().map(|c| c.x);
        let [left, right] = x.iter().fold([x[0]; 2], |[l, r], &x| [l.min(x), r.max(x)]);
        [left - 1, self.sides.top.y, right + 1, self.sides.end]
    }

    /// The least and the most brightness of its corners.
    fn lights(&self) -> [u32; 2] {
        let light = self.corners().map(|c| c.light.clamp(0, 0xff) as u32);
        let widen = |[a, b]: [u32; 2], &l: &u32| [a.min(l), b.max(l)];
        light.iter().fold([light[0]; 2], widen)
    }

    /// Notes what it is drawn with.
    pub fn sources(&self, sources: &mut Sources) {
        let p = &self.painter;
        let texels = (p.row_mask + (p.column_mask >> p.shift) + 1) as u32;
        sources.uses(p.texture, texels);
        sources.uses_lights(p.light, self.lights());
        if p.texels == Texels::Masked {
            sources.uses(p.mask, texels);
            sources.uses(p.places, 2 * texels);
        }
    }

    pub fn sum(&self, sources: &Sources) -> ([i32; 2], u64) {
        let (p, top) = (&self.painter, self.sides.top);
        let mut sum = Sum::new();
        sum.add(sources.sum(p.texture));
        sum.add(sources.sum_of_lights(p.light, self.lights()));
        sum.pair(p.texels as i32, self.backwards.into());
        if p.texels == Texels::Masked {
            sum.add(sources.sum(p.mask));
            sum.add(sources.sum(p.places));
        }
        sum.pair(p.row_mask, p.column_mask);
        sum.pair(p.shift as i32, self.sides.end - top.y);
        sum.pair(p.du, p.dv);
        sum.pair(p.start[0], p.start[1]);
        sum.pair(self.sides.again.into(), 0);
        for c in self.corners() {
            sum.pair(c.x - top.x, c.y - top.y);
            sum.pair(c.u, c.v);
            sum.add(c.light as u64);
        }
        ([top.x, top.y], sum.value())
    }

    /// Draws it, now or later.
    fn add(self) {
        let surface = (self.painter.screen, self.painter.pitch.wrapping_mul(2));
        later::add(surface, Piece::Ground(self));
    }
}

fn host(a: u32) -> *mut u8 {
    // SAFETY: an address inside the guest's memory.
    unsafe { mem::base().add(a as usize) }
}

impl Painter {
    /// `light`: the brightness that the corners' are counted from.
    ///
    /// # Safety
    /// `c` is the running guest thread's CPU.
    unsafe fn new(c: *mut Cpu, clipped: bool, texels: Texels, light: i32) -> Painter {
        let kind = ld32(KIND);
        let variant = i32::from(ld8(ld32(VARIANT).wrapping_add(kind).wrapping_add(4)) as i8);
        let entry = ld32(kind + 0x1e).wrapping_add_signed(variant * 30 + 0x1a);
        let texture = ld32(ld32(entry).wrapping_add(9));
        (*c).r[ECX] = ld32(kind + 0x1a);
        let light = call_guest(c, LIGHT_TABLE, &[light as u32]);
        let mask = int(MASK);
        Painter {
            texture,
            light,
            mask: ld32(MASK_TEXELS),
            places: ld32(PLACES),
            row_mask: mask >> 16,
            column_mask: mask,
            shift: ld32(SHIFT) & 31,
            du: int(STEP_U),
            dv: int(STEP_V),
            start: [int(START_U), int(START_V)],
            screen: ld32(SCREEN),
            pitch: int(SCREEN_PITCH),
            clip: clipped.then(|| CLIP.map(int)),
            texels,
        }
    }

    /// The pixels from `x` to `end` of row `y`, both inside: to the right the first one a step
    /// after `from`, to the left at it. The brightness goes to `light`.
    fn row<const LEFT: bool>(&self, to: &Target, y: i32, from: &Edge, end: i32, light: i32) {
        let (mut x, mut end) = (from.x >> 16, end >> 16);
        let long = if LEFT { x - end } else { end - x };
        if long < 0 {
            return;
        }
        let by = if LEFT { long } else { long + 1 };
        let step = if long == 0 {
            0
        } else {
            light.wrapping_sub(from.light).wrapping_div(by)
        };
        let (mut u, mut v, mut light) = (from.u, from.v, from.light);
        {
            let [left, top, right, bottom] = to.area;
            let (first, last) = if LEFT { (end, x) } else { (x, end) };
            if y < top || y > bottom || last < left || first > right {
                return;
            }
            // Pixels cut off where the row starts.
            let n = if LEFT { x - right } else { left - x };
            if n > 0 {
                u = u.wrapping_add(n.wrapping_mul(self.du));
                v = v.wrapping_add(n.wrapping_mul(self.dv));
                light = light.wrapping_add(n.wrapping_mul(step));
                x = if LEFT { right } else { left };
            }
            end = if LEFT { end.max(left) } else { end.min(right) };
        }
        if !LEFT {
            u = u.wrapping_add(self.du);
            v = v.wrapping_add(self.dv);
            light = light.wrapping_add(step);
        }
        let count = if LEFT { x - end } else { end - x } + 1;
        if let Some(cover) = to.cover.filter(|_| self.texels == Texels::Plain) {
            let (row, column) = to.in_tile(x.min(end), y);
            let row = &cover[row];
            row.set(row.get() | tiles::bits(column, column + count - 1));
        }
        let to = to.at(x, y);
        let start = [u, v, light, step];
        match self.texels {
            Texels::Plain => self.pixels::<LEFT, ALL>(to, count, start),
            Texels::Keyed => self.pixels::<LEFT, NOT_ZERO>(to, count, start),
            Texels::Masked => self.pixels::<LEFT, BY_MASK>(to, count, start),
        }
    }

    #[inline(always)]
    fn pixels<const LEFT: bool, const TEXELS: u8>(
        &self,
        mut to: *mut u8,
        count: i32,
        [mut u, mut v, mut light, step]: [i32; 4],
    ) {
        let [texture, table, mask, places] =
            [self.texture, self.light, self.mask, self.places].map(|a| host(a).cast_const());
        for _ in 0..count {
            let row = (u >> 16) & self.row_mask;
            let at = row.wrapping_add((v & self.column_mask) >> self.shift) as isize;
            // SAFETY: the texture, the tables and the screen are the game's, and read and
            // written where it would.
            unsafe {
                let texel = match TEXELS {
                    BY_MASK if *mask.offset(at) == 0 => None,
                    BY_MASK => {
                        let place = places.cast::<u16>().offset(at).read_unaligned();
                        Some(*texture.add(usize::from(place)))
                    }
                    _ => Some(*texture.offset(at)).filter(|&t| TEXELS == ALL || t != 0),
                };
                if let Some(texel) = texel {
                    let i = (light >> 8 & !0xff) as isize + isize::from(texel);
                    let pixel = table.cast::<u16>().offset(i).read_unaligned();
                    to.cast::<u16>().write_unaligned(pixel);
                }
                to = if LEFT {
                    to.wrapping_sub(2)
                } else {
                    to.wrapping_add(2)
                };
            }
            u = u.wrapping_add(self.du);
            v = v.wrapping_add(self.dv);
            light = light.wrapping_add(step);
        }
    }
}

/// The two edges a piece's rows go between: `a` where they start, whose coordinates count, and
/// `b`. Each goes from the top corner over one of its own to the bottom.
struct Sides {
    top: Corner,
    a: [Corner; 2],
    b: [Corner; 2],
    /// The first row below the piece.
    end: i32,
    /// Both corners in between are looked for again after the first one.
    again: bool,
}

impl Sides {
    /// `LEFT`: the rows go to the left. The edge at the right is a hair further in: a pixel on
    /// it belongs to the next piece.
    fn draw<const LEFT: bool>(&self, painter: &Painter, to: &Target) {
        let [_, first_row, _, last_row] = to.area;
        let first = |c| {
            let mut e = Edge::at(c, painter.start);
            e.x = e.x.wrapping_sub(i32::from(LEFT));
            e
        };
        let second = |c, inside: bool| {
            let mut e = Edge::at(c, painter.start);
            e.x = e.x.wrapping_sub(i32::from(!LEFT && inside));
            e
        };
        let (top, [a1, a2], [b1, b2]) = (self.top, self.a, self.b);
        let (mut a, mut b) = (first(top), second(top, true));
        let (mut da, mut db) = (Edge::default(), Edge::default());
        da.step(top, a1);
        db.step(top, b1);
        // The row of the next corner; the top one's own is left out, unless another is in it.
        let mut next = a1.y.min(b1.y);
        let mut y = top.y;
        if y != next {
            y = y.wrapping_add(1);
        }
        loop {
            if y >= self.end && y != top.y || y > last_row {
                return;
            }
            let corner = y == next;
            if corner && !self.again {
                next = i32::MIN;
            }
            if corner && y == a1.y {
                if self.again {
                    next = b1.y;
                }
                da.step(a1, a2);
                a = first(a1);
            } else if y != top.y {
                a.advance(&da);
            }
            if corner && y == b1.y {
                if self.again {
                    next = a1.y;
                }
                db.step(b1, b2);
                // A tile's keeps its corner's own pixel.
                b = second(b1, !self.again);
            } else if y != top.y {
                b.advance(&db);
            }
            if y >= first_row {
                painter.row::<LEFT>(to, y, &a, b.x, b.light);
            }
            y = y.wrapping_add(1);
        }
    }
}

/// A tile: its left edge goes over the left corner, its right one over the right corner.
///
/// # Safety
/// `c` is the running guest thread's CPU, as the routine is entered.
unsafe fn tile(c: *mut Cpu, even: bool) {
    let light = if even { int(TILE_LIGHT) } else { 0 };
    let corner = |x, y, light, u, v| Corner {
        x: int(x),
        y: int(y),
        light: if even { 0 } else { int(light) },
        u: int(u),
        v: int(v),
    };
    let top = corner(0x61_406c, 0x61_4074, TILE_LIGHT, 0x61_4614, 0x61_45c4);
    let left = corner(0x61_4070, 0x61_4050, 0x61_4464, 0x61_62a8, 0x61_45d0);
    // The coordinates follow the left edge: the right corner's do not count.
    let right = corner(0x61_4078, 0x61_4064, 0x61_44a8, 0x61_62a8, 0x61_45d0);
    let bottom = corner(0x61_4080, 0x61_4068, 0x61_44a4, 0x61_62a4, 0x61_45cc);

    let mut clipped = ld32(CLIPPED) != 0;
    if ld32(AS_CLIPPED) == 0 {
        let [l, t, r, b] = CLIP.map(int);
        if right.x < l || left.x > r || bottom.y < t || top.y > b {
            return;
        }
        clipped |= left.x < l || right.x > r || top.y < t || bottom.y > b;
    }
    let texels = if ld32(MASKED) != 0 {
        Texels::Masked
    } else {
        Texels::Plain
    };
    let painter = Painter::new(c, clipped, texels, light);
    let sides = Sides {
        top,
        a: [left, bottom],
        b: [right, bottom],
        end: bottom.y,
        again: true,
    };
    Ground {
        painter,
        sides,
        backwards: false,
    }
    .add();
}

/// A triangle, whose corners' order says which is on which side.
///
/// # Safety
/// As [`tile`].
unsafe fn triangle(c: *mut Cpu, even: bool) {
    let light = if even { int(TRIANGLE_LIGHTS) } else { 0 };
    let corners = [0, 4, 8].map(|i| Corner {
        x: int(0x61_4590 + i),
        y: int(0x61_459c + i),
        light: if even { 0 } else { int(TRIANGLE_LIGHTS + i) },
        u: int(0x61_6344 + i),
        v: int(0x61_3c10 + i),
    });
    let [p, q, r] = corners;
    let mut clipped = ld32(CLIPPED) != 0;
    let mut inside = true;
    if ld32(AS_CLIPPED) == 0 {
        let [left, top, right, bottom] = CLIP.map(int);
        if q.x < left && r.x < left
            || q.x > right && r.x > right
            || q.y < top && r.y < top
            || p.y > bottom && q.y > bottom && r.y > bottom
        {
            return;
        }
        inside = [q, r].iter().all(|c| (left..=right).contains(&c.x))
            && [p, q, r].iter().all(|c| c.y >= top)
            && [q, r].iter().all(|c| c.y <= bottom);
    }
    clipped |= !inside || (q.x == 0 || r.x == 0) && corners.iter().any(|c| c.y <= 0);

    let backwards = ld32(BACKWARDS) != 0;
    // The corner at the top, that of the edge the rows start at, and the other one's.
    let (top, a, b) = if backwards {
        if p.y == q.y && p.x == q.x {
            return;
        }
        for step in [STEP_U, STEP_V] {
            st32(step, ld32(step).wrapping_neg());
        }
        if p.y < r.y { (p, q, r) } else { (r, p, q) }
    } else {
        if p.y == r.y && p.x == r.x {
            return;
        }
        if p.y < q.y { (p, r, q) } else { (q, p, r) }
    };
    let texels = if ld32(MASKED) != 0 {
        Texels::Masked
    } else if ld32(KEYED) != 0 {
        Texels::Keyed
    } else {
        Texels::Plain
    };
    let painter = Painter::new(c, clipped, texels, light);
    let sides = Sides {
        top,
        a: [a, b],
        b: [b, a],
        end: a.y.max(b.y),
        again: false,
    };
    Ground {
        painter,
        sides,
        backwards,
    }
    .add();
}

unsafe extern "C" fn draw_tile<const EVEN: bool>(c: *mut Cpu) {
    tile(c, EVEN);
    ret(&mut *c, 0, 0);
}

unsafe extern "C" fn draw_triangle<const EVEN: bool>(c: *mut Cpu) {
    triangle(c, EVEN);
    ret(&mut *c, 0, 0);
}

pub fn register() {
    hook(DRAW_TILE, draw_tile::<false>);
    hook(DRAW_TRIANGLE, draw_triangle::<false>);
    hook(DRAW_EVEN_TILE, draw_tile::<true>);
    hook(DRAW_EVEN_TRIANGLE, draw_triangle::<true>);
}
