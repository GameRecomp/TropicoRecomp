// SPDX-License-Identifier: MIT
//! The ground and the sprites of a view are drawn on all cores: while the world's painter runs,
//! its pieces are only noted down, and then drawn at once: in tiles, of which those that are as
//! they were are only copied (`tiles.rs`), or the screen cut into bands of rows, each with its
//! pieces in their order.
//!
//! Every other routine of the painter that reads or writes pixels has what is noted drawn before
//! it runs ([`WRITERS`]); so has the one that frees memory, as a piece's texture or palette may
//! be in it.

use std::cell::Cell;

use rc_hle::api::{Global, arg, ret};
use rc_platform::parallel;
use rc_runtime::cpu::Cpu;
use rc_runtime::dispatch::{hook, on_point};
use rc_runtime::imports::call_guest;
use rc_runtime::mem::{self, ld32};

use super::ground::Ground;
use super::original;
use super::sprite::{Shape, Sprite};
use super::tiles::{self, HEIGHT, Sources};

/// Not 0: the painter looks for what is under the mouse, by a pixel it reads after each piece.
const LOOKING: u32 = 0x0061_6448;

/// Frees memory (one argument, which the caller takes off the stack).
const FREE: u32 = 0x0054_e74b;
/// In the drawing of the island's edge (`0x00522860`), before a column's pixels.
const EDGE_COLUMN: u32 = 0x0052_3064;

/// The rows of a band.
const BAND: i32 = 64;
/// More rows than any screen has: a piece's place is not to be trusted.
const ROWS: i32 = 1 << 14;
/// Fewer pieces than this are drawn at once: waking the other cores takes longer.
const FEW: usize = 24;
/// A piece of more pixels than this is worth it alone.
const LARGE: i32 = 200_000;

/// Where pieces are drawn.
#[derive(Clone, Copy)]
pub struct Target<'a> {
    /// Where the pixel at 0, 0 is or would be, and the bytes from a row to the next.
    pub pixels: *mut u8,
    pub pitch: isize,
    /// Nothing is drawn outside: left, top, right, bottom, all inside.
    pub area: [i32; 4],
    /// The pixels the ground has covered, for a tile.
    pub cover: Option<&'a [Cell<u128>; HEIGHT as usize]>,
    /// Where that tile is.
    pub corner: [i32; 2],
}

impl Target<'_> {
    /// Further out than any screen, and far from an overflow.
    const FAR: i32 = 1 << 20;

    fn surface((pixels, pitch): (u32, i32)) -> Target<'static> {
        Target {
            // SAFETY: an address inside the guest's memory.
            pixels: unsafe { mem::base().add(pixels as usize) },
            pitch: pitch as isize,
            area: [-Self::FAR, -Self::FAR, Self::FAR, Self::FAR],
            cover: None,
            corner: [0; 2],
        }
    }

    /// A pixel's row and column in the tile.
    pub fn in_tile(&self, x: i32, y: i32) -> (usize, i32) {
        ((y - self.corner[1]) as usize, x - self.corner[0])
    }

    pub fn at(&self, x: i32, y: i32) -> *mut u8 {
        let offset = y as isize * self.pitch + 2 * x as isize;
        self.pixels.wrapping_offset(offset)
    }
}

pub enum Piece {
    Ground(Ground),
    Sprite(Sprite),
}

impl Piece {
    /// The first and the last row it may draw in.
    fn rows(&self) -> [i32; 2] {
        match self {
            Piece::Ground(g) => g.rows(),
            Piece::Sprite(s) => s.rows(),
        }
    }

    pub fn draw(&self, to: &Target, shape: Option<&Shape>) {
        match self {
            Piece::Ground(g) => g.draw(to),
            Piece::Sprite(s) => s.draw(to, shape),
        }
    }

    pub fn clip(&self) -> Option<[i32; 4]> {
        match self {
            Piece::Ground(g) => g.clip(),
            Piece::Sprite(s) => s.clip(),
        }
    }

    /// The rectangle it may draw in, but for its clip.
    pub fn bounds(&self) -> [i32; 4] {
        match self {
            Piece::Ground(g) => g.bounds(),
            Piece::Sprite(s) => s.bounds(),
        }
    }

    /// A sum of all that it is drawn from but its place, which is given too.
    pub fn sum(&self, sources: &Sources, shape: Option<&Shape>) -> ([i32; 2], u64) {
        match self {
            Piece::Ground(g) => g.sum(sources),
            Piece::Sprite(s) => s.sum(sources, shape),
        }
    }
}

struct Noted {
    /// The painter runs, and its pieces may wait.
    open: bool,
    /// The surface of all of them: its pixels and the bytes of a row.
    surface: (u32, i32),
    pieces: Vec<Piece>,
    /// No piece of this view has been drawn yet.
    first: bool,
    /// Memory to free once all are.
    freed: Vec<u32>,
}

static NOTED: Global<Noted> = Global::new(Noted {
    open: false,
    surface: (0, 0),
    pieces: Vec::new(),
    first: false,
    freed: Vec::new(),
});

/// Draws a piece, now or later.
pub fn add(surface: (u32, i32), piece: Piece) {
    let noted = NOTED.get();
    if !noted.open {
        return draw_now(&Target::surface(surface), &piece);
    }
    if noted.surface != surface {
        flush();
        noted.surface = surface;
    }
    noted.pieces.push(piece);
}

/// A band of the target's rows, for the other cores.
struct Bands<'a>(Target<'a>);
// SAFETY: each core draws in rows of its own.
unsafe impl Sync for Bands<'_> {}

impl Bands<'_> {
    fn rows(&self, from: i32, to: i32) -> Target<'_> {
        let [left, _, right, _] = self.0.area;
        Target {
            area: [left, from, right, to],
            ..self.0
        }
    }
}

/// Draws a single piece: a large one (of the panel) on all cores.
fn draw_now(to: &Target, piece: &Piece) {
    let [left, _, right, _] = piece.bounds();
    let [first, last] = piece.rows();
    let rows = last.saturating_sub(first);
    let large = rows > 2 * BAND && right.saturating_sub(left).saturating_mul(rows) > LARGE;
    if !large || rows > ROWS || parallel::workers() < 2 {
        return piece.draw(to, None);
    }
    let shape = match piece {
        Piece::Sprite(s) => tiles::shape_of(s.data()),
        Piece::Ground(_) => None,
    };
    let bands = Bands(*to);
    parallel::run((rows / BAND + 1) as usize, &|i| {
        let from = first + i as i32 * BAND;
        piece.draw(&bands.rows(from, from + BAND - 1), shape);
    });
}

/// Draws all that is noted.
pub fn flush() {
    let noted = NOTED.get();
    if noted.pieces.is_empty() {
        return;
    }
    // (Nothing below notes a piece.)
    let pieces = std::mem::take(&mut noted.pieces);
    draw_all(&Target::surface(noted.surface), &pieces);
    noted.pieces = pieces;
    noted.pieces.clear();
}

fn draw_all(to: &Target, pieces: &[Piece]) {
    let rows: Vec<_> = pieces.iter().map(Piece::rows).collect();
    let first = rows.iter().map(|r| r[0]).min().unwrap_or(0);
    let last = rows.iter().map(|r| r[1]).max().unwrap_or(0);
    let height = last.saturating_sub(first);
    if pieces.len() < FEW || !(1..ROWS).contains(&height) {
        for piece in pieces {
            piece.draw(to, None);
        }
        return;
    }
    // (What is drawn over other things is not known by its pieces.)
    let first_ones = std::mem::take(&mut NOTED.get().first);
    if first_ones && tiles::draw(to, pieces) {
        return;
    }
    let bands = Bands(*to);
    parallel::run((height / BAND + 1) as usize, &|i| {
        let from = first + i as i32 * BAND;
        let band = bands.rows(from, from + BAND - 1);
        for ([top, bottom], piece) in rows.iter().zip(pieces) {
            if *top <= band.area[3] && *bottom >= from {
                piece.draw(&band, None);
            }
        }
    });
}

/// Runs the world's painter `f`, and draws what it has noted.
///
/// # Safety
/// `c` is the calling guest thread's CPU.
pub unsafe fn painting(c: *mut Cpu, f: impl FnOnce()) {
    let noted = NOTED.get();
    let before = noted.open;
    flush();
    noted.open = ld32(LOOKING) == 0;
    noted.first = true;
    f();
    flush();
    let noted = NOTED.get();
    noted.open = before;
    let registers = (*c).r;
    for memory in std::mem::take(&mut noted.freed) {
        call_guest(c, FREE, &[memory]);
        (*c).r = registers;
    }
}

/// Memory a noted piece may be drawn with is freed: that waits until all are drawn.
unsafe extern "C" fn free(c: *mut Cpu) {
    let noted = NOTED.get();
    if noted.open && !noted.pieces.is_empty() {
        noted.freed.push(arg(&*c, 0));
        return ret(&mut *c, 0, 0);
    }
    original(c, FREE);
}

/// A column of the island's edge is to be seen, and about to be drawn.
unsafe extern "C" fn edge_column(_: *mut Cpu) {
    flush();
}

/// A routine that needs the pixels as they would be by now.
unsafe extern "C" fn after_all<const ROUTINE: u32>(c: *mut Cpu) {
    flush();
    original(c, ROUTINE);
}

macro_rules! after_all {
    ($($addr:literal)*) => { $( hook($addr, after_all::<$addr>); )* };
}

pub fn register() {
    hook(FREE, free);
    // Fill the view, draw a picture into it, and draw the grid and the marks over it.
    after_all!(0x004f_ed40 0x004f_fdd0 0x0050_0120 0x0051_0d70 0x0052_32e0);
    on_point(EDGE_COLUMN, edge_column);
    // Sprites: larger, mirrored, as shadows.
    after_all!(0x0053_3ca0 0x0053_6d10 0x0053_9c10);
    after_all!(0x0053_adb0 0x0053_bb20 0x0053_cba0 0x0053_dca0 0x0053_e9d0 0x0053_f9e0);
    after_all!(0x0053_fbc0 0x0053_fd60 0x0053_fe80 0x0054_0060);
    // Ground: other kinds, and other depths of colour.
    after_all!(0x0054_4350 0x0054_4c40 0x0054_5b90 0x0054_85a0);
    after_all!(0x0054_8e80 0x0054_9720 0x0054_a610 0x0054_cee0);
}
