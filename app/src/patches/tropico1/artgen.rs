// SPDX-License-Identifier: MIT
// From the Tropico resolution patch, https://github.com/mulgrath/tropico-resolution-patch
// (proxy/artgen.c at 41dac0979dcb696f8011cdf849fff760249ee2dd), copyright the Tropico resolution
// patch contributors; see third_party/tropico-resolution-patch/LICENSE. Ported to Rust for
// TropicoRecomp.
//! Interface art for any resolution, rescaled from the art in the game's archives (`*.pk2`).
//!
//! The names of the art are found in the executable and in the archives' `.WIN` records
//! ([`harvest`]), since the archives hold only hashes of them. Each piece is a container of
//! sprites, run-length coded; [`rescale_container`] writes it anew at another size. Pictures are
//! made of palette indices, which cannot be averaged: they are scaled by picking pixels. Fonts
//! are made of opacities only and go through a box filter, or are drawn from a larger size of
//! the same face ([`pick_master`]).
//!
//! The output is meant to be the same to the byte as the original's, so the form and the order
//! of the floating point operations, and rounding ties to even, matter.

use std::collections::{BTreeSet, HashMap};
use std::ffi::OsString;
use std::fs::File;
use std::io::Read;
use std::ops::Deref;
use std::path::{Path, PathBuf};

use rc_runtime::hostfs;

// Bytes

fn u16_at(d: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(*d.get(at..)?.first_chunk()?))
}

fn u32_at(d: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(*d.get(at..)?.first_chunk()?))
}

// Rows of pixels

/// A pixel. What it holds is carried along as it is: only the run headers are made anew.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Cell {
    Clear,
    /// A palette index.
    Literal(u8),
    /// Recolours what is below, in one of four ways.
    Tint(u8),
    /// An opacity; 0 stands for fully opaque.
    Alpha(u8),
    /// A palette index and an opacity.
    Blend(u8, u8),
}

impl Cell {
    fn from_opacity(opacity: u8) -> Self {
        match opacity {
            0 => Cell::Clear,
            255 => Cell::Alpha(0),
            n => Cell::Alpha(n),
        }
    }

    fn opacity(self) -> u8 {
        match self {
            Cell::Clear => 0,
            Cell::Literal(0) | Cell::Tint(0) | Cell::Alpha(0) | Cell::Blend(0, _) => 255,
            Cell::Literal(n) | Cell::Tint(n) | Cell::Alpha(n) | Cell::Blend(n, _) => n,
        }
    }

    /// The bytes it holds; only the first counts but in a [`Cell::Blend`].
    fn held(self) -> [u8; 2] {
        match self {
            Cell::Clear => [0, 0],
            Cell::Literal(n) | Cell::Tint(n) | Cell::Alpha(n) => [n, 0],
            Cell::Blend(index, opacity) => [index, opacity],
        }
    }

    /// Whether the two can be in one run.
    fn joins(self, other: Self) -> bool {
        match (self, other) {
            (Cell::Tint(a), Cell::Tint(b)) => a == b,
            _ => std::mem::discriminant(&self) == std::mem::discriminant(&other),
        }
    }
}

/// The end of a row, and of a sprite.
const END_ROW: u8 = 0x00;
const END_SPRITE: u8 = 0xc0;

/// The size of the header of the row at `at` and the row's length, header included.
fn row_header(d: &[u8], at: usize) -> Option<(usize, usize)> {
    let first = usize::from(*d.get(at)?);
    if first < 0x80 {
        Some((1, first))
    } else {
        Some((2, (first & 0x7f) << 8 | usize::from(*d.get(at + 1)?)))
    }
}

/// The length of the run whose opcode is at `at`, and where what follows the header is: the
/// length is in the opcode's low bits, or in the next byte if they are 0.
fn run_length(row: &[u8], at: usize, mask: u8) -> Option<(usize, usize)> {
    match row.get(at)? & mask {
        0 => Some((usize::from(*row.get(at + 1)?), at + 2)),
        n => Some((usize::from(n), at + 1)),
    }
}

/// Decodes the row at `at`, as wide as `cells`. Returns its length and the opcode that ended it,
/// if one did; `None` if it is malformed.
fn decode_row(d: &[u8], at: usize, cells: &mut [Cell]) -> Option<(usize, Option<u8>)> {
    let (header, len) = row_header(d, at)?;
    let row = d.get(at..at + len)?;
    cells.fill(Cell::Clear);
    let (mut q, mut x) = (header, 0);
    while q < len {
        let op = row[q];
        let n;
        match op {
            END_ROW | END_SPRITE => return Some((len, Some(op))),
            0x01..=0x7f => {
                n = usize::from(op);
                let from = row.get(q + 1..q + 1 + n)?;
                for (cell, &index) in cells.get_mut(x..x + n)?.iter_mut().zip(from) {
                    *cell = Cell::Literal(index);
                }
                q += 1 + n;
            }
            0x80..=0x9f => {
                (n, q) = run_length(row, q, 7)?;
                cells.get_mut(x..x + n)?.fill(Cell::Tint(op >> 3 & 3));
            }
            0xa0..=0xaf => {
                (n, q) = run_length(row, q, 15)?;
                let from = row.get(q..q + n)?;
                for (cell, &opacity) in cells.get_mut(x..x + n)?.iter_mut().zip(from) {
                    *cell = Cell::Alpha(opacity);
                }
                q += n;
            }
            0xb0..=0xbf => {
                (n, q) = run_length(row, q, 15)?;
                let from = row.get(q..q + 2 * n)?;
                for (cell, &[index, opacity]) in cells
                    .get_mut(x..x + n)?
                    .iter_mut()
                    .zip(from.as_chunks::<2>().0)
                {
                    *cell = Cell::Blend(index, opacity);
                }
                q += 2 * n;
            }
            0xc1..=0xff => {
                n = usize::from(op & 0x3f);
                q += 1;
            }
        }
        x += n;
        if x > cells.len() {
            return None;
        }
    }
    Some((len, None))
}

/// Encodes the rows of a sprite.
#[derive(Default)]
struct RowWriter {
    out: Vec<u8>,
    body: Vec<u8>,
}

impl RowWriter {
    /// The header of a run whose length goes into the opcode if it fits into `mask`.
    fn run(&mut self, op: u8, mask: u8, len: usize) {
        if len <= usize::from(mask) {
            self.body.push(op | len as u8);
        } else {
            self.body.extend([op, len as u8]);
        }
    }

    /// Adds a row; `None` if it is too long for its header. Transparency at its end is left out.
    fn row(&mut self, cells: &[Cell], end: Option<u8>) -> Option<()> {
        self.body.clear();
        let used = cells
            .iter()
            .rposition(|&c| c != Cell::Clear)
            .map_or(0, |i| i + 1);
        for run in cells[..used].chunk_by(|a, b| a.joins(*b)) {
            let longest = match run[0] {
                Cell::Clear => 0x3f,
                Cell::Literal(_) => 0x7f,
                _ => 0xff,
            };
            for part in run.chunks(longest) {
                match part[0] {
                    Cell::Clear => self.body.push(0xc0 | part.len() as u8),
                    Cell::Literal(_) => self.body.push(part.len() as u8),
                    Cell::Tint(how) => self.run(0x80 | how << 3, 7, part.len()),
                    Cell::Alpha(_) => self.run(0xa0, 15, part.len()),
                    Cell::Blend(..) => self.run(0xb0, 15, part.len()),
                }
                match part[0] {
                    Cell::Clear | Cell::Tint(_) => {}
                    Cell::Blend(..) => self.body.extend(part.iter().flat_map(|c| c.held())),
                    _ => self.body.extend(part.iter().map(|c| c.held()[0])),
                }
            }
        }
        self.body.extend(end);

        let len = self.body.len() + 1;
        if len < 0x80 {
            self.out.push(len as u8);
        } else {
            let len = len + 1;
            if len > 0x7fff {
                return None;
            }
            self.out.extend([0x80 | (len >> 8) as u8, len as u8]);
        }
        self.out.extend_from_slice(&self.body);
        Some(())
    }

    /// The end of the sprite, and all of its bytes.
    fn finish(mut self) -> Vec<u8> {
        self.out.push(END_SPRITE);
        self.out
    }
}

/// A sprite from a grid of opacities. Its last row has no end of its own.
fn encode_opacities(grid: &[u8], width: usize) -> Option<Vec<u8>> {
    let mut out = RowWriter::default();
    let mut cells = Vec::with_capacity(width);
    let mut rows = grid.chunks_exact(width).peekable();
    while let Some(row) = rows.next() {
        cells.clear();
        cells.extend(row.iter().map(|&n| Cell::from_opacity(n)));
        out.row(&cells, rows.peek().map(|_| END_ROW))?;
    }
    Some(out.finish())
}

// Containers

const CONTAINER_MAGIC: u16 = 0x27d8;
/// Where the header says at which offset the table is.
const TABLE_AT: usize = 0x07;
/// The ends of the seven regions, in the header: all of them the size of the file.
const REGION_ENDS: std::ops::Range<usize> = 0x23..0x3f;
const TABLE_RECORD: usize = 15;
const SPRITE_HEADER: usize = 13;
/// The format of the sprites made of rows; others are copied.
const ROWS: u8 = 2;

struct Sprite {
    x: i32,
    y: i32,
    w: usize,
    h: usize,
    format: u8,
    /// Its bytes in the container.
    at: usize,
    size: usize,
}

impl Sprite {
    fn has_rows(&self) -> bool {
        self.format == ROWS && self.w > 0 && self.h > 0
    }
}

struct Container<'a> {
    d: &'a [u8],
    table: usize,
    sprites: Vec<Sprite>,
}

impl<'a> Container<'a> {
    /// `None` if it is not a container, or one with more than its sprites in it.
    fn parse(d: &'a [u8]) -> Option<Self> {
        if d.len() < REGION_ENDS.end || u16_at(d, 0)? != CONTAINER_MAGIC {
            return None;
        }
        let count = usize::from(u16_at(d, 2)?);
        let table = u32_at(d, TABLE_AT)? as usize;
        let mut at = table.checked_add(TABLE_RECORD * count)?;
        let mut sprites = Vec::with_capacity(count);
        for _ in 0..count {
            let size = u32_at(d, at)? as usize;
            let sprite = Sprite {
                x: i32::from(u16_at(d, at + 4)? as i16),
                y: i32::from(u16_at(d, at + 6)? as i16),
                w: usize::from(u16_at(d, at + 8)?),
                h: usize::from(u16_at(d, at + 10)?),
                format: *d.get(at + 12)?,
                at: at + SPRITE_HEADER,
                size,
            };
            at = sprite.at.checked_add(size)?;
            if at > d.len() {
                return None;
            }
            sprites.push(sprite);
        }
        (at == d.len()).then_some(Self { d, table, sprites })
    }

    /// The sprites with rows that are in both containers under the number `i`.
    fn both<'b>(&'b self, other: &'b Self, i: usize) -> Option<(&'b Sprite, &'b Sprite)> {
        let (a, b) = (self.sprites.get(i)?, other.sprites.get(i)?);
        (a.has_rows() && b.has_rows()).then_some((a, b))
    }

    /// Whether all pixels are opacities, and there are any.
    fn is_font(&self) -> bool {
        self.count_opacities().is_some_and(|n| n > 0)
    }

    /// `None` if there are pixels of another kind.
    fn count_opacities(&self) -> Option<usize> {
        let mut seen = 0;
        for s in self.sprites.iter().filter(|s| s.format == ROWS) {
            let mut at = s.at;
            for _ in 0..s.h {
                let (header, len) = row_header(self.d, at)?;
                let mut q = at + header;
                at += len;
                while q < at {
                    match *self.d.get(q)? {
                        END_ROW | 0xc0..=0xff => q += 1,
                        0xa0..=0xaf => {
                            let (n, from) = run_length(self.d, q, 15)?;
                            seen += n;
                            q = from + n;
                        }
                        _ => return None,
                    }
                }
            }
        }
        Some(seen)
    }

    /// Whether a sprite's rows end where the sprite's end is marked.
    fn ends_at(&self, at: usize) -> bool {
        self.d.get(at) == Some(&END_SPRITE)
    }

    /// The opacities of a sprite's pixels, row by row.
    fn opacities(&self, s: &Sprite) -> Option<Vec<u8>> {
        let mut grid = Vec::with_capacity(s.w * s.h);
        let mut cells = vec![Cell::Clear; s.w];
        let mut at = s.at;
        for _ in 0..s.h {
            at += decode_row(self.d, at, &mut cells)?.0;
            grid.extend(cells.iter().map(|c| c.opacity()));
        }
        self.ends_at(at).then_some(grid)
    }
}

// Pictures

/// Which of `from` pixels each of `to` pixels shows: the one at its centre.
fn nearest(from: usize, to: usize) -> impl Iterator<Item = usize> {
    (0..to).map(move |i| ((2 * i + 1) * from / (2 * to)).min(from - 1))
}

/// A sprite at another size, by picking pixels.
fn rescale_picture(c: &Container, s: &Sprite, w: usize, h: usize) -> Option<Vec<u8>> {
    let mut rows = Vec::with_capacity(s.h);
    let mut at = s.at;
    for _ in 0..s.h {
        rows.push(at);
        at += row_header(c.d, at)?.1;
    }
    if !c.ends_at(at) {
        return None;
    }

    let columns: Vec<usize> = nearest(s.w, w).collect();
    let mut from = vec![Cell::Clear; s.w];
    let mut to = vec![Cell::Clear; w];
    let mut out = RowWriter::default();
    let (mut decoded, mut end) = (None, None);
    for (y, row) in nearest(s.h, h).enumerate() {
        if decoded != Some(row) {
            end = decode_row(c.d, rows[row], &mut from)?.1;
            decoded = Some(row);
            for (cell, &x) in to.iter_mut().zip(&columns) {
                *cell = from[x];
            }
        }
        // The last row is ended only by the end of a sprite, if its source is.
        let end = if y + 1 < h {
            Some(END_ROW)
        } else {
            end.filter(|&e| e != END_ROW)
        };
        out.row(&to, end)?;
    }
    Some(out.finish())
}

// Fonts

/// The mean of the grid over a rectangle, weighted by how much of each pixel is in it.
fn mean(grid: &[u8], (w, h): (usize, usize), (x0, x1): (f64, f64), (y0, y1): (f64, f64)) -> u8 {
    // (A negative number becomes 0.)
    let columns = x0.floor() as usize..(x1.ceil() as usize).min(w);
    let rows = y0.floor() as usize..(y1.ceil() as usize).min(h);
    let within = |i: usize, from: f64, to: f64| {
        let i = i as f64;
        (if i + 1.0 < to { i + 1.0 } else { to }) - (if i > from { i } else { from })
    };
    let (mut sum, mut area) = (0.0, 0.0);
    for y in rows {
        let high = within(y, y0, y1);
        if high <= 0.0 {
            continue;
        }
        let line = &grid[y * w..][..w];
        for x in columns.clone() {
            let wide = within(x, x0, x1);
            if wide <= 0.0 {
                continue;
            }
            let part = high * wide;
            area += part;
            sum += part * f64::from(line[x]);
        }
    }
    if area == 0.0 {
        0
    } else {
        (sum / area).round_ties_even() as u8
    }
}

/// The grid fitted into `to`.
fn box_resample(grid: &[u8], from: (usize, usize), to: (usize, usize)) -> Vec<u8> {
    let edges = |i: usize, from: usize, to: usize| {
        (
            (i * from) as f64 / to as f64,
            ((i + 1) * from) as f64 / to as f64,
        )
    };
    let columns: Vec<_> = (0..to.0).map(|x| edges(x, from.0, to.0)).collect();
    let mut out = Vec::with_capacity(to.0 * to.1);
    for y in 0..to.1 {
        let row = edges(y, from.1, to.1);
        out.extend(columns.iter().map(|&column| mean(grid, from, column, row)));
    }
    out
}

/// Opacities and the place of their top left pixel, relative to the pen.
struct Glyph {
    x: i32,
    y: i32,
    w: usize,
    h: usize,
    grid: Vec<u8>,
}

/// The sprite's grid scaled about the pen's place, not its own corner: so the lines all glyphs
/// share fall between the same pixels in each.
fn box_resample_at(grid: &[u8], s: &Sprite, scale: f64) -> Glyph {
    let span = |at: i32, len: usize| {
        let from = (f64::from(at) * scale).floor() as i32;
        let to = (f64::from(at + len as i32) * scale).ceil() as i32;
        from..to
    };
    let edges = |i: i32, at: i32| {
        (
            f64::from(i) / scale - f64::from(at),
            f64::from(i + 1) / scale - f64::from(at),
        )
    };
    let (columns, rows) = (span(s.x, s.w), span(s.y, s.h));
    let mut out = Vec::with_capacity(columns.len() * rows.len());
    for y in rows.clone() {
        let row = edges(y, s.y);
        out.extend(
            columns
                .clone()
                .map(|x| mean(grid, (s.w, s.h), edges(x, s.x), row)),
        );
    }
    Glyph {
        x: columns.start,
        y: rows.start,
        w: columns.len(),
        h: rows.len(),
        grid: out,
    }
}

// Fonts drawn from a larger size of the same face

/// The least likeness of two sizes of one face.
const FAMILY_MIN: f64 = 0.72;
/// A master this much too large is copied as it is.
const SNAP_UP: f64 = 0.08;
/// A master is scaled down by at least this much: closer to 1, some stems would come out sharp
/// and others soft.
const DOWN_MAX: f64 = 0.92;
/// How much the height of the capitals may be off in a copy.
const CAP_MAX: f64 = 0.08;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Band {
    Copied,
    ScaledDown,
}

/// The number of a character's sprite.
fn glyph_of(character: u8) -> usize {
    usize::from(character - b' ')
}

/// What to scale the master by for its text to be as wide as the font's own at `font_scale`,
/// over the capitals and digits.
fn master_scale(c: &Container, m: &Container, font_scale: f64) -> Option<f64> {
    let (mut own, mut masters) = (0, 0);
    for character in (b'0'..=b'9').chain(b'A'..=b'Z') {
        if let Some((s, t)) = c.both(m, glyph_of(character)) {
            own += i64::from(s.x) + s.w as i64;
            masters += i64::from(t.x) + t.w as i64;
        }
    }
    (own != 0 && masters != 0).then_some(font_scale * own as f64 / masters as f64)
}

/// How much higher the capitals of the master are, copied as they are.
fn cap_error(c: &Container, m: &Container, font_scale: f64) -> f64 {
    c.both(m, glyph_of(b'H'))
        .map_or(0.0, |(s, t)| t.h as f64 / (s.h as f64 * font_scale) - 1.0)
}

/// How a master would be used, and its scale; `None` if it does not fit.
fn master_band(c: &Container, m: &Container, font_scale: f64) -> Option<(Band, f64)> {
    let scale = master_scale(c, m, font_scale).filter(|&f| f > 0.0)?;
    if (1.0..=1.0 + SNAP_UP).contains(&scale) {
        (cap_error(c, m, font_scale).abs() <= CAP_MAX).then_some((Band::Copied, 1.0))
    } else {
        (scale <= DOWN_MAX).then_some((Band::ScaledDown, scale))
    }
}

fn correlation(a: &[u8], b: &[u8]) -> f64 {
    let mean = |v: &[u8]| v.iter().map(|&n| f64::from(n)).sum::<f64>() / v.len() as f64;
    let (mean_a, mean_b) = (mean(a), mean(b));
    let (mut both, mut only_a, mut only_b) = (0.0, 0.0, 0.0);
    for (&a, &b) in a.iter().zip(b) {
        let (x, y) = (f64::from(a) - mean_a, f64::from(b) - mean_b);
        both += x * y;
        only_a += x * x;
        only_b += y * y;
    }
    if only_a <= 0.0 || only_b <= 0.0 {
        0.0
    } else {
        both / (only_a * only_b).sqrt()
    }
}

/// A length scaled, at least 1.
fn scaled(len: usize, scale: f64) -> usize {
    ((len as f64 * scale).round_ties_even() as usize).max(1)
}

/// Whether the two are sizes of one face: the median likeness of their glyphs. (A translation
/// may have replaced one of them.)
fn same_face(c: &Container, m: &Container, font_scale: f64) -> bool {
    let mut likeness: Vec<f64> = (0..c.sprites.len())
        .filter_map(|i| {
            let (s, t) = c.both(m, i).filter(|(s, _)| s.w >= 4 && s.h >= 4)?;
            let to = (scaled(s.w, font_scale), scaled(s.h, font_scale));
            let own = box_resample(&c.opacities(s)?, (s.w, s.h), to);
            let masters = box_resample(&m.opacities(t)?, (t.w, t.h), to);
            Some(correlation(&own, &masters))
        })
        .collect();
    likeness.sort_by(f64::total_cmp);
    likeness.len() >= 8 && likeness[likeness.len() / 2] >= FAMILY_MIN
}

/// Where a sprite is and how large.
#[derive(Clone, Copy)]
struct Place {
    x: i32,
    y: i32,
    w: usize,
    h: usize,
}

/// Not ink: marks the extent of a glyph in its last column.
const EXTENT_MARK: u8 = 6;

/// A glyph of the master, put where the font's own would be: the place of the next glyph and the
/// line stay the same. The sprite grows to the left, up or down for the ink; ink that would be
/// too far to the right is moved left.
fn draw_from_master(m: &Container, t: &Sprite, scale: f64, own: Place) -> Option<(Place, Vec<u8>)> {
    let mut grid = m.opacities(t)?;
    for last in grid.iter_mut().skip(t.w - 1).step_by(t.w) {
        if *last == EXTENT_MARK {
            *last = 0;
        }
    }
    let glyph = box_resample_at(&grid, t, scale);

    // Without the empty columns the marks have left.
    let ink = |row: &[u8]| row.iter().rposition(|&n| n != 0).map_or(1, |x| x + 1);
    let ink = glyph.grid.chunks_exact(glyph.w).map(ink).max()?;

    let right = own.x + own.w as i32;
    let glyph_x = glyph.x.min(right - ink as i32);
    let bottom = (own.y + own.h as i32).max(glyph.y + glyph.h as i32);
    let (x, y) = (own.x.min(glyph.x).min(glyph_x), own.y.min(glyph.y));
    let place = Place {
        x,
        y,
        w: (right - x) as usize,
        h: (bottom - y) as usize,
    };

    let mut cell = vec![0; place.w * place.h];
    let (left, top) = ((glyph_x - x) as usize, (glyph.y - y) as usize);
    let rows = cell.chunks_exact_mut(place.w).skip(top);
    for (to, from) in rows.zip(glyph.grid.chunks_exact(glyph.w)) {
        to[left..left + ink].copy_from_slice(&from[..ink]);
    }
    Some((place, encode_opacities(&cell, place.w)?))
}

/// The face and the size in the name of a font: letters, digits, the extension.
fn font_name(name: &str) -> Option<(&str, u32)> {
    let stem = name.split_once('.').map_or(name, |(stem, _)| stem);
    let digits = stem.find(|c: char| !c.is_ascii_alphabetic())?;
    let (face, size) = stem.split_at(digits);
    let valid = !face.is_empty() && size.bytes().all(|c| c.is_ascii_digit());
    valid.then(|| size.parse().ok().map(|size| (face, size)))?
}

/// The asset to draw the font `i` from when it is made larger, if any: of the larger sizes of
/// its face, one that can be copied, else one to scale down, with the scale closest to 1.
/// `load` gives an asset's bytes.
pub fn pick_master<B: Deref<Target = [u8]>>(
    assets: &[Asset],
    i: usize,
    font_scale: f64,
    mut load: impl FnMut(usize) -> Option<B>,
) -> Option<usize> {
    if font_scale <= 1.0 {
        return None;
    }
    let bytes = load(i)?;
    let font = Container::parse(&bytes).filter(Container::is_font)?;

    let (face, size) = font_name(&assets[i].name)?;
    let mut larger: Vec<(u32, usize)> = assets
        .iter()
        .enumerate()
        .filter_map(|(j, a)| font_name(&a.name).map(|(f, s)| (f, s, j)))
        .filter(|&(f, s, _)| f == face && s > size)
        .map(|(_, s, j)| (s, j))
        .collect();
    larger.sort_unstable();
    larger.dedup_by_key(|&mut (s, _)| s);

    let mut best: Option<(Band, f64, usize)> = None;
    for (_, j) in larger {
        let Some(bytes) = load(j) else { continue };
        let Some(master) = Container::parse(&bytes) else {
            continue;
        };
        let Some((band, scale)) = master_band(&font, &master, font_scale) else {
            continue;
        };
        let off = (scale - 1.0).abs();
        if best.is_none_or(|(b, o, _)| band < b || band == b && off < o) {
            best = Some((band, off, j));
        }
    }
    best.map(|(_, _, j)| j)
}

// The container writer

/// A container made for a screen of the size `from`, for one of the size `to`; fonts are scaled
/// by `font_scale` instead, from `master` if it fits. `None` if it is not a container of sprites
/// only.
pub fn rescale_container(
    d: &[u8],
    from: (u32, u32),
    to: (u32, u32),
    font_scale: f64,
    master: Option<&[u8]>,
) -> Option<Vec<u8>> {
    let c = Container::parse(d)?;
    let font = c.is_font();
    let (scale_x, scale_y) = if font {
        (font_scale, font_scale)
    } else {
        (
            f64::from(to.0) / f64::from(from.0),
            f64::from(to.1) / f64::from(from.1),
        )
    };
    let master = master
        .filter(|_| font && font_scale > 1.0)
        .and_then(Container::parse)
        .and_then(|m| master_band(&c, &m, font_scale).map(|(_, scale)| (m, scale)))
        .filter(|(m, _)| same_face(&c, m, font_scale));

    let mut table = Vec::with_capacity(TABLE_RECORD * c.sprites.len());
    let mut blocks = Vec::with_capacity(d.len());
    let records = d[c.table..].as_chunks::<TABLE_RECORD>().0;
    for (i, (s, record)) in c.sprites.iter().zip(records).enumerate() {
        let (place, rows) = if s.has_rows() {
            let own = Place {
                x: (f64::from(s.x) * scale_x).round_ties_even() as i32,
                y: (f64::from(s.y) * scale_y).round_ties_even() as i32,
                w: scaled(s.w, scale_x),
                h: scaled(s.h, scale_y),
            };
            let from_master = master.as_ref().and_then(|(m, scale)| {
                let t = m.sprites.get(i).filter(|t| t.has_rows())?;
                draw_from_master(m, t, *scale, own)
            });
            match from_master {
                Some(drawn) => drawn,
                None if font => {
                    let grid = box_resample(&c.opacities(s)?, (s.w, s.h), (own.w, own.h));
                    (own, encode_opacities(&grid, own.w)?)
                }
                None => (own, rescale_picture(&c, s, own.w, own.h)?),
            }
        } else {
            let own = Place {
                x: s.x,
                y: s.y,
                w: s.w,
                h: s.h,
            };
            (own, d[s.at..s.at + s.size].to_vec())
        };
        // The length is in the table twice, and before the sprite.
        let len = (rows.len() as u32).to_le_bytes();
        table.extend_from_slice(&record[..7]);
        table.extend(len);
        table.extend(len);
        blocks.extend(len);
        for n in [
            place.x as u16,
            place.y as u16,
            place.w as u16,
            place.h as u16,
        ] {
            blocks.extend(n.to_le_bytes());
        }
        blocks.push(s.format);
        blocks.extend(rows);
    }

    let mut out = Vec::with_capacity(c.table + table.len() + blocks.len());
    out.extend_from_slice(&d[..c.table]);
    out.extend(table);
    out.extend(blocks);
    let size = (out.len() as u32).to_le_bytes();
    out.get_mut(REGION_ENDS)?.as_chunks_mut().0.fill(size);
    Some(out)
}

/// As [`rescale_container`], for one whose first entry is an animation (the gauge of glass): its
/// frames come first, then the other entries' sprites, and behind the regions more of its frames.
/// The first entry's lengths in the table are those of all its frames and of the first ones.
pub fn rescale_animation(d: &[u8], from: (u32, u32), to: (u32, u32)) -> Option<Vec<u8>> {
    if d.len() < REGION_ENDS.end || u16_at(d, 0)? != CONTAINER_MAGIC {
        return None;
    }
    let count = usize::from(u16_at(d, 2)?);
    let table = u32_at(d, TABLE_AT)? as usize;
    let regions_end = u32_at(d, REGION_ENDS.start)? as usize;
    let mut at = table.checked_add(TABLE_RECORD * count)?;
    let scale = |n: u16, to: u32, from: u32| f64::from(n as i16) * f64::from(to) / f64::from(from);
    let (scale_x, scale_y) = (
        f64::from(to.0) / f64::from(from.0),
        f64::from(to.1) / f64::from(from.1),
    );
    // A length for each sprite, and the sprites before the regions' end.
    let (mut lens, mut blocks) = (Vec::new(), Vec::new());
    let mut first = None;
    while at < d.len() {
        if at == regions_end {
            first = Some((lens.len(), blocks.len()));
        }
        let s = Sprite {
            x: scale(u16_at(d, at + 4)?, to.0, from.0).round_ties_even() as i32,
            y: scale(u16_at(d, at + 6)?, to.1, from.1).round_ties_even() as i32,
            w: usize::from(u16_at(d, at + 8)?),
            h: usize::from(u16_at(d, at + 10)?),
            format: *d.get(at + 12)?,
            at: at + SPRITE_HEADER,
            size: u32_at(d, at)? as usize,
        };
        let block = d.get(s.at..s.at.checked_add(s.size)?)?;
        let (w, h, rows) = if s.has_rows() {
            let (w, h) = (scaled(s.w, scale_x), scaled(s.h, scale_y));
            let c = Container {
                d,
                table,
                sprites: Vec::new(),
            };
            (w, h, rescale_picture(&c, &s, w, h)?)
        } else {
            (s.w, s.h, block.to_vec())
        };
        lens.push(rows.len() as u32);
        blocks.extend((rows.len() as u32).to_le_bytes());
        for n in [s.x as u16, s.y as u16, w as u16, h as u16] {
            blocks.extend(n.to_le_bytes());
        }
        blocks.push(s.format);
        blocks.extend(rows);
        at = s.at + s.size;
    }
    let (first, first_bytes) = first?;
    let frames = (first + 1).checked_sub(count).filter(|&n| n > 0)?;
    let own: u32 = lens[..frames].iter().sum();
    let all = own + lens[first..].iter().sum::<u32>();

    let mut out = d[..table].to_vec();
    let records = d[table..].as_chunks::<TABLE_RECORD>().0;
    let others = lens[frames..first].iter().map(|&n| [n, n]);
    for (record, sizes) in records.iter().zip([[all, own]].into_iter().chain(others)) {
        out.extend_from_slice(&record[..7]);
        out.extend(sizes.iter().flat_map(|n| n.to_le_bytes()));
    }
    let end = ((out.len() + first_bytes) as u32).to_le_bytes();
    out.extend(blocks);
    out.get_mut(REGION_ENDS)?.as_chunks_mut().0.fill(end);
    Some(out)
}

// The archives

/// A file in an archive.
#[derive(Clone, Copy, Debug)]
pub struct Entry {
    hash: u32,
    pub size: u32,
    /// From the start of the archive.
    pub offset: u32,
    /// The archive's number in [`Index::archives`].
    pub archive: usize,
}

/// The files in all archives.
pub struct Index {
    pub archives: Vec<PathBuf>,
    entries: Vec<Entry>,
    by_hash: HashMap<u32, usize>,
}

const ARCHIVE_MAGIC: u32 = 1000;
const ARCHIVE_RECORD: usize = 13;
const MAX_ARCHIVES: usize = 32;

/// The hash of a name in the archives. The game's upper case includes the bytes from 0xf0.
pub(super) fn name_hash(name: &str) -> u32 {
    name.bytes().fold(7, |hash: u32, c| {
        let upper = if matches!(c, b'a'..=b'z' | 0xf0..) {
            c - 0x20
        } else {
            c
        };
        hash.wrapping_mul(0x41c6_4e6e)
            .wrapping_add(u32::from(upper))
            .wrapping_add(0x3039)
    })
}

/// The archives in a folder and their sizes, in the order the game opens them: by the bytes of
/// their names. Of two files of the same name, the game uses the one in the later archive.
fn list_archives(dir: &Path) -> Vec<(OsString, u32)> {
    let is_archive = |name: &OsString| {
        let name = name.as_encoded_bytes();
        (5..64).contains(&name.len())
            && matches!(
                name[name.len() - 4..],
                [b'.', b'p' | b'P', b'k' | b'K', b'2']
            )
    };
    let mut names: Vec<OsString> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .filter_map(|e| Some(e.ok()?.file_name()))
        .filter(is_archive)
        .take(MAX_ARCHIVES)
        .collect();
    names.sort_by(|a, b| a.as_encoded_bytes().cmp(b.as_encoded_bytes()));
    names
        .into_iter()
        .map(|name| {
            let size = File::open(dir.join(&name)).and_then(|f| f.metadata());
            (name, size.map_or(0, |m| m.len() as u32))
        })
        .collect()
}

impl Index {
    /// Reads the tables of all archives in a folder. `None` if there are none or one is cut off;
    /// files that are not archives are skipped, as the game does.
    pub fn load(dir: &Path) -> Option<Self> {
        let mut index = Self {
            archives: Vec::new(),
            entries: Vec::new(),
            by_hash: HashMap::new(),
        };
        let mut any = false;
        for (name, _) in list_archives(dir) {
            let path = dir.join(name);
            let Ok(mut file) = File::open(&path) else {
                continue;
            };
            any = true;
            hostfs::prefetch(&file, 0, 8);
            let mut head = [0; 8];
            file.read_exact(&mut head).ok()?;
            if u32_at(&head, 0)? != ARCHIVE_MAGIC {
                continue;
            }
            let size = ARCHIVE_RECORD as u64 * u64::from(u32_at(&head, 4)?);
            hostfs::prefetch(&file, 8, size);
            let mut table = Vec::new();
            file.take(size).read_to_end(&mut table).ok()?;
            if table.len() as u64 != size {
                return None;
            }
            // Offsets count from the end of the table.
            let start = (head.len() + table.len()) as u32;
            for record in table.as_chunks::<ARCHIVE_RECORD>().0 {
                let entry = Entry {
                    hash: u32_at(record, 0)?,
                    size: u32_at(record, 4)?,
                    offset: start.wrapping_add(u32_at(record, 8)?),
                    archive: index.archives.len(),
                };
                index.by_hash.insert(entry.hash, index.entries.len());
                index.entries.push(entry);
            }
            index.archives.push(path);
        }
        any.then_some(index)
    }

    fn lookup(&self, name: &str) -> Option<&Entry> {
        self.by_hash
            .get(&name_hash(name))
            .map(|&i| &self.entries[i])
    }
}

// The names of the art

/// The longest name, without its extension.
const NAME_MAX: usize = 20;
/// The first dword of a `.WIN` record.
const WIN_MAGIC: u32 = 0x7d0;

/// Finds what the regular expression `[A-Za-z0-9_-]{1,20}\.imm` does.
fn scan_names(d: &[u8], names: &mut BTreeSet<String>) {
    const EXTENSION: &[u8] = b".imm";
    let is_name = |c: &&u8| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-');
    let (mut done, mut at) = (0, 0);
    while let Some(dot) = d[at..].iter().position(|&c| c == b'.').map(|i| at + i) {
        at = dot + 1;
        if !d[dot..].starts_with(EXTENSION) {
            continue;
        }
        let len = d[done..dot]
            .iter()
            .rev()
            .take(NAME_MAX)
            .take_while(is_name)
            .count();
        if len > 0 {
            at = dot + EXTENSION.len();
            done = at;
            names.insert(d[dot - len..at].iter().map(|&c| char::from(c)).collect());
        }
    }
}

/// The names (`*.imm`) of the art: those in the executable and in the archives' `.WIN` records,
/// and the other numbers of the ones that end in a number. `read` gives the bytes of an entry,
/// at most as many as asked for.
pub fn harvest(
    index: &Index,
    exe: &[u8],
    mut read: impl FnMut(&Entry, usize) -> Option<Vec<u8>>,
) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    scan_names(exe, &mut names);
    for entry in index.entries.iter().filter(|e| e.size >= 4) {
        let magic = read(entry, 4).and_then(|head| u32_at(&head, 0));
        if magic != Some(WIN_MAGIC) {
            continue;
        }
        if let Some(record) = read(entry, entry.size as usize) {
            scan_names(&record, &mut names);
        }
    }

    let families: BTreeSet<&str> = names
        .iter()
        .filter_map(|name| {
            let stem = name.strip_suffix(".imm")?;
            let family = stem.trim_end_matches(|c: char| c.is_ascii_digit());
            let valid = !family.is_empty()
                && family.len() < stem.len()
                && family.bytes().all(|c| c.is_ascii_alphabetic() || c == b'_');
            valid.then_some(family)
        })
        .collect();
    let numbered: Vec<String> = families
        .iter()
        .flat_map(|family| (0..1000).map(move |n| format!("{family}{n:02}")))
        .filter(|stem| index.lookup(&format!("{stem}.i16")).is_some())
        .map(|stem| stem + ".imm")
        .collect();
    names.extend(numbered);
    names
}

/// A piece of art to make.
pub struct Asset {
    /// The name of the file, `*.i16`.
    pub name: String,
    /// What it is made from.
    pub entry: Entry,
    /// The size of the screen that is for.
    pub screen: (u32, u32),
}

/// The art there is of the names: at 1600x1200, then what (the menu's) is only at 640x480.
pub fn resolve(index: &Index, names: &BTreeSet<String>) -> Vec<Asset> {
    let find = |extension: &str, screen: (u32, u32)| -> Vec<Asset> {
        names
            .iter()
            .filter_map(|name| {
                let stem = name.strip_suffix(".imm")?;
                let entry = *index.lookup(&format!("{stem}.{extension}"))?;
                Some(Asset {
                    name: format!("{stem}.i16"),
                    entry,
                    screen,
                })
            })
            .collect()
    };
    let mut assets = find("i16", (1600, 1200));
    let menu = find("i06", (640, 480));
    assets.extend(menu.into_iter().filter(|a| index.lookup(&a.name).is_none()));
    assets
}

/// What a set of art was made for and from: the resolution, the archives with their sizes, and
/// the way fonts are made.
pub fn marker_text(dir: &Path, w: u32, h: u32) -> Vec<u8> {
    let mut text = format!("{w}x{h}").into_bytes();
    for (name, size) in list_archives(dir) {
        text.push(b'\n');
        text.extend_from_slice(name.as_encoded_bytes());
        text.extend(format!(" {size}").bytes());
    }
    text.extend(b"\nfonts uniform-master");
    text
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    /// A container of sprites: their x, y, width, height and rows.
    pub fn container(sprites: &[(i16, i16, u16, u16, &[u8])]) -> Vec<u8> {
        let mut d = vec![0; REGION_ENDS.end];
        d[..2].copy_from_slice(&CONTAINER_MAGIC.to_le_bytes());
        d[2..4].copy_from_slice(&(sprites.len() as u16).to_le_bytes());
        d[TABLE_AT] = REGION_ENDS.end as u8;
        for (.., rows) in sprites {
            let len = (rows.len() as u32).to_le_bytes();
            d.extend([[0; 7].as_slice(), &len, &len].concat());
        }
        for &(x, y, w, h, rows) in sprites {
            d.extend((rows.len() as u32).to_le_bytes());
            for n in [x as u16, y as u16, w, h] {
                d.extend(n.to_le_bytes());
            }
            d.push(ROWS);
            d.extend(rows);
        }
        let size = (d.len() as u32).to_le_bytes();
        d[REGION_ENDS].as_chunks_mut().0.fill(size);
        d
    }

    #[test]
    fn rows_survive_the_round_trip() {
        let mut cells = vec![Cell::Clear; 70];
        cells.extend((0..200).map(Cell::Literal));
        cells.extend([Cell::Tint(1); 5]);
        cells.extend([Cell::Tint(2); 300]);
        cells.extend((0..9).map(Cell::Alpha));
        cells.extend((0..40).map(|n| Cell::Blend(n, 255 - n)));
        cells.extend([Cell::Clear; 3]);
        let mut out = RowWriter::default();
        out.row(&cells, Some(END_ROW)).unwrap();
        let mut back = vec![Cell::Literal(1); cells.len()];
        let decoded = decode_row(&out.out, 0, &mut back);
        assert_eq!(decoded, Some((out.out.len(), Some(END_ROW))));
        assert_eq!(back, cells);
    }

    #[test]
    fn an_animation_keeps_its_frames() {
        // Two entries, the first of two frames, with one more behind the regions.
        let row: &[u8] = &[4, 2, 5, 6, END_SPRITE];
        let one: &[u8] = &[1, END_SPRITE];
        let mut d = container(&[(2, 2, 2, 1, row), (2, 2, 2, 1, row), (0, 0, 1, 1, one)]);
        d[2] = 2;
        d.drain(REGION_ENDS.end..REGION_ENDS.end + TABLE_RECORD);
        let end = d.len() as u32;
        let frame = d[d.len() - (15 + 18)..d.len() - 15].to_vec();
        d.extend(frame);
        d[REGION_ENDS].as_chunks_mut().0.fill(end.to_le_bytes());

        assert!(rescale_container(&d, (2, 2), (1, 1), 1.0, None).is_none());
        let same = rescale_animation(&d, (2, 2), (2, 2)).unwrap();
        let at = REGION_ENDS.end;
        assert_eq!(same[at + TABLE_RECORD * 2..], d[at + TABLE_RECORD * 2..]);
        assert_eq!(
            (u32_at(&same, at + 7), u32_at(&same, at + 11)),
            (Some(15), Some(10))
        );
        let half = rescale_animation(&d, (2, 2), (1, 1)).unwrap();
        assert!(half.len() < same.len());
    }

    #[test]
    fn malformed_rows_are_refused() {
        let mut cells = [Cell::Clear; 4];
        for row in [
            &[][..],
            &[0x80],
            &[5, 1, 7],
            &[3, 2, 7, 9],
            &[7, 5, 1, 2, 3, 4, 5],
            &[2, 0xc5],
            &[2, 0xa0],
        ] {
            assert_eq!(decode_row(row, 0, &mut cells), None, "{row:?}");
        }
    }

    #[test]
    fn fonts_go_through_the_box_filter() {
        // Two opaque pixels and two clear ones, in one and a half times the size.
        let font = container(&[(1, 2, 4, 1, &[4, 0xa2, 0, 0, 0xc0])]);
        let made = rescale_container(&font, (1600, 1200), (1, 1), 1.5, None).unwrap();
        // The last row has no end of its own.
        let expected = container(&[(2, 3, 6, 2, &[6, 0xa3, 0, 0, 0, 0, 5, 0xa3, 0, 0, 0, 0xc0])]);
        assert_eq!(made, expected);
    }

    #[test]
    fn the_filter_weighs_by_area_and_rounds_ties_to_even() {
        assert_eq!(box_resample(&[0, 255, 255, 0], (4, 1), (2, 1)), [128, 128]);
        assert_eq!(box_resample(&[1, 2, 2, 3], (4, 1), (2, 1)), [2, 2]);
        assert_eq!(box_resample(&[0, 90, 180], (3, 1), (2, 1)), [30, 150]);
    }

    #[test]
    fn other_files_are_no_containers() {
        assert!(rescale_container(&[0; 100], (4, 3), (4, 3), 1.0, None).is_none());
        let mut longer = container(&[]);
        assert!(rescale_container(&longer, (4, 3), (4, 3), 1.0, None).is_some());
        longer.push(0);
        assert!(rescale_container(&longer, (4, 3), (4, 3), 1.0, None).is_none());
    }

    #[test]
    fn names_are_found_as_by_the_regular_expression() {
        let mut names = BTreeSet::new();
        scan_names(
            b"\0a-b_1.imm .imm x.im y.imm.imm 0123456789abcdefghijKLM.imm",
            &mut names,
        );
        let names: Vec<_> = names.iter().map(String::as_str).collect();
        assert_eq!(names, ["3456789abcdefghijKLM.imm", "a-b_1.imm", "y.imm"]);
        assert_eq!(name_hash("Test.i16"), name_hash("TEST.I16"));
        assert_eq!(name_hash(""), 7);
    }

    #[test]
    fn font_names_are_a_face_and_a_size() {
        assert_eq!(font_name("copp08.i16"), Some(("copp", 8)));
        assert_eq!(font_name("copp.i16"), None);
        assert_eq!(font_name("08.i16"), None);
        assert_eq!(font_name("copp8b.i16"), None);
    }
}
