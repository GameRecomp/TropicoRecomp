// SPDX-License-Identifier: MIT
//! The ground and the sprites of a view are drawn on all cores: while the world's painter runs,
//! its pieces are only noted down, and then drawn at once, the screen cut into bands of rows and
//! each band's pieces in their order.
//!
//! Every other routine of the painter that reads or writes pixels has what is noted drawn before
//! it runs ([`WRITERS`]); so has the one that frees memory, as a piece's texture or palette may
//! be in it.

use rc_hle::api::Global;
use rc_platform::parallel;
use rc_runtime::cpu::Cpu;
use rc_runtime::dispatch::hook;
use rc_runtime::mem::ld32;

use super::ground::Ground;
use super::original;
use super::sprite::Sprite;

/// Not 0: the painter looks for what is under the mouse, by a pixel it reads after each piece.
const LOOKING: u32 = 0x0061_6448;

/// The rows of a band.
const BAND: i32 = 32;
/// More rows than any screen has: a piece's place is not to be trusted.
const ROWS: i32 = 1 << 14;
/// Fewer pieces than this are drawn at once: waking the other cores takes longer.
const FEW: usize = 24;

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

    /// The part of it in these rows, the last one inside.
    fn draw(&self, rows: [i32; 2]) {
        match self {
            Piece::Ground(g) => g.draw(rows),
            Piece::Sprite(s) => s.draw(rows),
        }
    }
}

struct Noted {
    /// The painter runs, and its pieces may wait.
    open: bool,
    /// The surface of all of them: its pixels and the bytes of a row.
    surface: (u32, i32),
    pieces: Vec<([i32; 2], Piece)>,
}

static NOTED: Global<Noted> = Global::new(Noted {
    open: false,
    surface: (0, 0),
    pieces: Vec::new(),
});

/// Draws a piece, now or later.
pub fn add(surface: (u32, i32), piece: Piece) {
    let noted = NOTED.get();
    if !noted.open {
        return piece.draw([i32::MIN, i32::MAX]);
    }
    if noted.surface != surface {
        flush();
        noted.surface = surface;
    }
    noted.pieces.push((piece.rows(), piece));
}

/// Draws all that is noted.
pub fn flush() {
    let pieces = &mut NOTED.get().pieces;
    if pieces.is_empty() {
        return;
    }
    let first = pieces.iter().map(|p| p.0[0]).min().unwrap_or(0);
    let last = pieces.iter().map(|p| p.0[1]).max().unwrap_or(0);
    let rows = last.saturating_sub(first);
    if pieces.len() < FEW || !(1..ROWS).contains(&rows) {
        for (_, piece) in pieces.iter() {
            piece.draw([i32::MIN, i32::MAX]);
        }
    } else {
        let bands = (rows / BAND + 1) as usize;
        let shared: &[_] = pieces;
        parallel::run(bands, &|i| {
            let from = first + i as i32 * BAND;
            let to = from + (BAND - 1);
            for ([top, bottom], piece) in shared {
                if *top <= to && *bottom >= from {
                    piece.draw([from, to]);
                }
            }
        });
    }
    pieces.clear();
}

/// Runs the world's painter `f`, and draws what it has noted.
pub fn painting(f: impl FnOnce()) {
    let noted = NOTED.get();
    let before = noted.open;
    flush();
    noted.open = ld32(LOOKING) == 0 && parallel::workers() > 1;
    f();
    flush();
    NOTED.get().open = before;
}

/// A routine that needs the pixels as they would be by now, or frees memory.
unsafe extern "C" fn after_all<const ROUTINE: u32>(c: *mut Cpu) {
    flush();
    original(c, ROUTINE);
}

macro_rules! after_all {
    ($($addr:literal)*) => { $( hook($addr, after_all::<$addr>); )* };
}

pub fn register() {
    // Frees memory.
    after_all!(0x0054_e74b);
    // Fill the view, draw a picture into it, and draw the grid and the marks over it.
    after_all!(0x004f_ed40 0x004f_fdd0 0x0050_0120 0x0051_0d70 0x0052_2860 0x0052_32e0);
    // Sprites: scaled, mirrored, as shadows.
    after_all!(0x0053_3ca0 0x0053_4e80 0x0053_5c60 0x0053_6d10 0x0053_7e70 0x0053_9c10);
    after_all!(0x0053_adb0 0x0053_bb20 0x0053_cba0 0x0053_dca0 0x0053_e9d0 0x0053_f9e0);
    after_all!(0x0053_fbc0 0x0053_fd60 0x0053_fe80 0x0054_0060);
    // Ground: other kinds, and other depths of colour.
    after_all!(0x0054_4350 0x0054_4c40 0x0054_5b90 0x0054_85a0);
    after_all!(0x0054_8e80 0x0054_9720 0x0054_a610 0x0054_cee0);
}
