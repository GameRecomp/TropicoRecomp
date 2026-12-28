// SPDX-License-Identifier: MIT
//! The world as it was drawn last, in tiles, so that only what changes is drawn: in a view that
//! stands almost nothing does, and in one that moves most of it is only elsewhere.
//!
//! A tile is known again by a sum of all that goes into it: its pieces in their order, where they
//! lie in the tile, and the contents of every texture, table and palette they are drawn with. The
//! tiles lie on the island, not on the screen (`ORIGIN` is where it begins), so that they stay
//! what they are as the view moves. Only a tile that the ground covers whole is kept: what is
//! under the pieces of any other is not known.

use std::cell::Cell;
use std::collections::HashMap;
use std::sync::{Mutex, PoisonError};

use rc_hle::api::Global;
use rc_platform::parallel;
use rc_runtime::mem::{ld32, slice};

use super::later::{Piece, Target};
use super::sprite::Shape;

/// The rectangle the world is drawn in (left, top, right, bottom, all inside).
const VIEW: [u32; 4] = [0x0061_4610, 0x0061_472c, 0x0061_3a20, 0x0061_44c4];
/// Where on the screen the island begins (the painter adds it to every place).
const ORIGIN: [u32; 2] = [0x0061_3c2c, 0x0061_45b0];

/// A tile's size in pixels; a row of it has a bit for each pixel in a `Row`.
pub const WIDTH: i32 = 128;
pub const HEIGHT: i32 = 64;
type Row = u128;
const PIXELS: usize = (WIDTH * HEIGHT) as usize;

/// A smaller view (the detail in a corner) is just drawn.
const LEAST_WIDTH: i32 = 640;

#[derive(Clone, Copy, Default, PartialEq)]
enum State {
    #[default]
    None,
    /// Its pixels are kept.
    Kept,
    /// The ground does not cover it.
    Open,
}

struct Store {
    /// Tiles beside and below each other.
    size: [i32; 2],
    /// Where the island began last.
    origin: [i32; 2],
    known: Vec<Cell<(u64, State)>>,
    pixels: Vec<u16>,
}

static STORE: Global<Option<Store>> = Global::new(None);

/// The sprites seen, by where their runs are.
static SHAPES: Global<Option<HashMap<u32, Shape>>> = Global::new(None);

/// The sprites' shapes; from time to time without those of long ago.
fn shapes() -> &'static mut HashMap<u32, Shape> {
    let shapes = SHAPES.get().get_or_insert_with(HashMap::new);
    if shapes.len() > 4096 {
        shapes.clear();
    }
    shapes
}

/// The shape of the sprite with its runs there, if it is a sound one.
pub fn shape_of((at, height): (u32, i32)) -> Option<&'static Shape> {
    let shape = shapes().entry(at).or_default();
    shape.look(at, height);
    Some(&*shape).filter(|s| s.is_sound())
}

/// Shared with the other cores, each of which works on tiles of its own.
struct Shared<T>(T);
// SAFETY: as said; `draw` sees to it.
unsafe impl<T> Sync for Shared<T> {}
impl<T> Shared<T> {
    fn get(&self) -> &T {
        &self.0
    }
}

const PRIME: u64 = 0x9e37_79b9_7f4a_7c15;

/// A sum of numbers, in their order.
#[derive(Clone, Copy)]
pub struct Sum(u64);

impl Sum {
    pub fn new() -> Sum {
        Sum(PRIME)
    }

    pub fn add(&mut self, v: u64) {
        let h = (self.0 ^ v).wrapping_mul(PRIME);
        self.0 = h ^ h >> 32;
    }

    pub fn pair(&mut self, a: i32, b: i32) {
        self.add(u64::from(a as u32) << 32 | u64::from(b as u32));
    }

    pub fn value(self) -> u64 {
        self.0
    }
}

/// What the pieces are drawn with: stretches of memory, each with the sum of its contents.
#[derive(Default)]
pub struct Sources {
    at: HashMap<u32, usize>,
    /// Where it begins, how long it is, and the sum.
    all: Vec<(u32, u32, u64)>,
    last: (u32, usize),
    lights: Vec<Lights>,
}

/// The bytes of a brightness in a table of lights: a colour for each texel.
const LIGHT: u32 = 512;

/// A table of lights. Its brightnesses are summed one by one: as the view moves, others are used.
struct Lights {
    at: u32,
    least: u32,
    most: u32,
    /// The sum of all before each one from the least on, and of all.
    sums: Vec<u64>,
}

impl Sources {
    /// So many bytes from there on are used (none at 0: a letter has no palette).
    pub fn uses(&mut self, start: u32, len: u32) {
        if start == 0 {
            return;
        }
        let i = if self.last.0 == start {
            self.last.1
        } else {
            let next = self.all.len();
            let i = *self.at.entry(start).or_insert(next);
            if i == next {
                self.all.push((start, len, 0));
            }
            self.last = (start, i);
            i
        };
        let s = &mut self.all[i];
        s.1 = s.1.max(len);
    }

    /// These brightnesses of a table of lights are used, and those between them.
    pub fn uses_lights(&mut self, at: u32, [least, most]: [u32; 2]) {
        match self.lights.iter_mut().find(|l| l.at == at) {
            Some(l) => (l.least, l.most) = (l.least.min(least), l.most.max(most)),
            None => self.lights.push(Lights {
                at,
                least,
                most,
                sums: Vec::new(),
            }),
        }
    }

    /// The sum of the one that begins there.
    pub fn sum(&self, start: u32) -> u64 {
        self.at.get(&start).map_or(0, |&i| self.all[i].2)
    }

    pub fn sum_of_lights(&self, at: u32, [least, most]: [u32; 2]) -> u64 {
        self.lights.iter().find(|l| l.at == at).map_or(0, |l| {
            let before = |light: u32| l.sums[(light - l.least) as usize];
            before(most + 1).wrapping_sub(before(least))
        })
    }

    fn add_up(&mut self) {
        let sums: Vec<_> = self.all.iter_mut().map(Mutex::new).collect();
        parallel::run(sums.len(), &|i| {
            let mut s = sums[i].lock().unwrap_or_else(PoisonError::into_inner);
            s.2 = contents(s.0, s.1);
        });
        for l in &mut self.lights {
            let mut all = 0u64;
            l.sums.push(all);
            for light in l.least..=l.most {
                let mut sum = Sum::new();
                sum.add(contents(l.at.wrapping_add(light * LIGHT), LIGHT));
                sum.add(light.into());
                all = all.wrapping_add(sum.value());
                l.sums.push(all);
            }
        }
    }
}

/// The sum of the `len` bytes at `at`.
pub fn contents(at: u32, len: u32) -> u64 {
    // SAFETY: memory of the game's that a piece is drawn with.
    let bytes: &[u8] = unsafe { slice(at, len as usize) };
    let mut sum = Sum::new();
    sum.add(rc_hle::ddraw::sum_of(std::iter::once(bytes)));
    sum.add(len.into());
    sum.value()
}

/// A piece as the tiles see it.
struct Entry {
    /// The rectangle it may draw in, and the place its sum counts from.
    bounds: [i32; 4],
    place: [i32; 2],
    clip: Option<[i32; 4]>,
    sum: u64,
}

fn overlap(a: [i32; 4], b: [i32; 4]) -> [i32; 4] {
    [
        a[0].max(b[0]),
        a[1].max(b[1]),
        a[2].min(b[2]),
        a[3].min(b[3]),
    ]
}

fn is_empty(r: [i32; 4]) -> bool {
    r[0] > r[2] || r[1] > r[3]
}

/// Draws the pieces, or puts their tiles as they were before. False: they are not a view of the
/// world, and nothing was done.
pub fn draw(target: &Target, pieces: &[Piece]) -> bool {
    let view = VIEW.map(|a| ld32(a) as i32);
    let [left, top, right, bottom] = view;
    let sizes = [right - left + 1, bottom - top + 1];
    if left < 0 || top < 0 || sizes[0] < LEAST_WIDTH || sizes.iter().any(|&s| s > 1 << 13) {
        return false;
    }
    let store = STORE.get().get_or_insert_with(|| Store {
        size: [0; 2],
        origin: [0; 2],
        known: Vec::new(),
        pixels: Vec::new(),
    });
    let size = [sizes[0] / WIDTH + 2, sizes[1] / HEIGHT + 2];
    if store.size != size {
        let tiles = (size[0] * size[1]) as usize;
        store.size = size;
        store.known = vec![Cell::default(); tiles];
        store.pixels = vec![0; tiles * PIXELS];
    }

    // The contents of all that they are drawn with.
    let known = shapes();
    let mut sprites = HashMap::new();
    for p in pieces {
        if let Piece::Sprite(s) = p {
            let (at, height) = s.data();
            sprites
                .entry(at)
                .or_insert_with(|| (height, known.remove(&at).unwrap_or_default()));
        }
    }
    let looked: Vec<_> = sprites
        .into_iter()
        .map(|(at, (height, shape))| (at, height, Mutex::new(shape)))
        .collect();
    parallel::run(looked.len(), &|i| {
        let (at, height, shape) = &looked[i];
        let mut shape = shape.lock().unwrap_or_else(PoisonError::into_inner);
        shape.look(*at, *height);
    });
    for (at, _, shape) in looked {
        let shape = shape.into_inner().unwrap_or_else(PoisonError::into_inner);
        known.insert(at, shape);
    }
    let shapes = &*known;
    let mut sources = Sources::default();
    for p in pieces {
        match p {
            Piece::Ground(g) => g.sources(&mut sources),
            Piece::Sprite(s) => s.sources(&mut sources, shapes.get(&s.data().0)),
        }
    }
    sources.add_up();

    let mut entries = Vec::with_capacity(pieces.len());
    for p in pieces {
        let clip = p.clip();
        let bounds = p.bounds();
        // (The ground's have a pixel more on each side, to be safe.)
        let spare = i32::from(matches!(p, Piece::Ground(_)));
        let inner = [bounds[0] + spare, bounds[1], bounds[2] - spare, bounds[3]];
        let inside = overlap(inner, view) == inner;
        if clip.is_some_and(|c| c != view) || clip.is_none() && !inside {
            return false;
        }
        let shape = match p {
            Piece::Sprite(s) => match shapes.get(&s.data().0) {
                Some(shape) if shape.is_sound() => Some(shape),
                _ => return false,
            },
            Piece::Ground(_) => None,
        };
        let (place, sum) = p.sum(&sources, shape);
        let bounds = overlap(bounds, view);
        entries.push((
            Entry {
                bounds,
                place,
                clip,
                sum,
            },
            shape,
        ));
    }

    let origin = ORIGIN.map(|a| ld32(a) as i32 & 0xff_ffff);
    let before = std::mem::replace(&mut store.origin, origin);
    let by = [0, 1].map(|i| origin[i].wrapping_sub(before[i]));
    if by != [0; 2] && by[0].abs() < sizes[0] && by[1].abs() < sizes[1] {
        rc_hle::ddraw::moved(view, (by[0], by[1]));
    }
    let first = |i: usize, from: i32, tile: i32| (from - origin[i]).div_euclid(tile);
    let (first_column, first_row) = (first(0, left, WIDTH), first(1, top, HEIGHT));
    let columns = first(0, right, WIDTH) - first_column + 1;
    let rows = first(1, bottom, HEIGHT) - first_row + 1;
    let shared = Shared((store.known.as_slice(), store.pixels.as_mut_ptr(), target));
    let entries = Shared(entries);
    parallel::run(rows as usize, &|row| {
        let (known, pixels, target) = *shared.get();
        let entries = entries.get();
        let y = (first_row + row as i32) * HEIGHT + origin[1];
        let x0 = first_column * WIDTH + origin[0];
        let mut lists: Vec<(Sum, Vec<u32>)> =
            (0..columns).map(|_| (Sum::new(), Vec::new())).collect();
        for (i, (e, _)) in entries.iter().enumerate() {
            if is_empty(e.bounds) || e.bounds[1] >= y + HEIGHT || e.bounds[3] < y {
                continue;
            }
            for column in (e.bounds[0] - x0) / WIDTH..=(e.bounds[2] - x0) / WIDTH {
                let x = x0 + column * WIDTH;
                let (sum, list) = &mut lists[column as usize];
                sum.add(e.sum);
                sum.pair(e.place[0] - x, e.place[1] - y);
                if let Some(c) = e.clip {
                    let tile = [x, y, x + WIDTH - 1, y + HEIGHT - 1];
                    let c = overlap(c, tile);
                    if c != tile {
                        sum.pair(c[0] - x, c[1] - y);
                        sum.pair(c[2] - x, c[3] - y);
                    }
                }
                list.push(i as u32);
            }
        }
        for (column, (sum, list)) in (0..).zip(lists) {
            if list.is_empty() {
                continue;
            }
            let x = x0 + column * WIDTH;
            let seen = overlap(view, [x, y, x + WIDTH - 1, y + HEIGHT - 1]);
            let slot = (first_row + row as i32).rem_euclid(size[1]) * size[0]
                + (first_column + column).rem_euclid(size[0]);
            let slot = slot as usize;
            // SAFETY: inside the store; no other tile of the view has this slot.
            let tile = unsafe { pixels.add(slot * PIXELS) };
            let cover = [const { Cell::new(0) }; HEIGHT as usize];
            let own = |cover| Target {
                pixels: tile
                    .cast::<u8>()
                    .wrapping_offset(-(y as isize * 2 * WIDTH as isize + 2 * x as isize)),
                pitch: 2 * WIDTH as isize,
                area: seen,
                cover,
                corner: [x, y],
            };
            let paint = |to: &Target, i: u32| {
                let i = i as usize;
                pieces[i].draw(to, entries[i].1);
            };
            let key = sum.value();
            let mut state = match known[slot].get() {
                (k, state) if k == key => state,
                _ => State::None,
            };
            if state == State::None {
                let on_ground = own(Some(&cover));
                let ground = |&&i: &&u32| matches!(pieces[i as usize], Piece::Ground(_));
                let ground = list.iter().take_while(ground).count();
                for &i in &list[..ground] {
                    paint(&on_ground, i);
                }
                let wide = seen[2] - seen[0] + 1;
                let full = (Row::MAX >> (WIDTH - wide)) << (seen[0] - x);
                let covered = (seen[1]..=seen[3]).all(|v| cover[(v - y) as usize].get() == full);
                state = if covered { State::Kept } else { State::Open };
                if covered {
                    let to = own(None);
                    for &i in &list[ground..] {
                        paint(&to, i);
                    }
                }
                known[slot].set((key, state));
            }
            if state == State::Open {
                let to = Target {
                    area: seen,
                    cover: None,
                    ..*target
                };
                for &i in &list {
                    paint(&to, i);
                }
                continue;
            }
            let bytes = 2 * (seen[2] - seen[0] + 1) as usize;
            let from = own(None);
            for v in seen[1]..=seen[3] {
                // SAFETY: a row of the tile onto the part of the view it stands for.
                unsafe {
                    let (from, to) = (from.at(seen[0], v), target.at(seen[0], v));
                    std::ptr::copy_nonoverlapping(from, to, bytes);
                }
            }
        }
    });
    true
}

/// The bits of the pixels `first..=last` of a row.
pub fn bits(first: i32, last: i32) -> Row {
    (Row::MAX >> (WIDTH - 1 - (last - first))) << first
}
