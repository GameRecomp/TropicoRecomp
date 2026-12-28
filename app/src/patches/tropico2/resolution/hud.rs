// SPDX-License-Identifier: MIT
//! The HUD across the whole width and at the bottom of a larger game screen, and the world
//! behind it on the whole of it.
//!
//! The game screen's root window lays out its two parts: the HUD's, from the HUD's top to the
//! bottom at the screen's width, and the world's, from the top to the HUD's top. At the calls
//! that size them, the HUD's part is given the size's own width until its bar is arranged for
//! the whole width, and the world's the whole height (else the world is not drawn beside and
//! behind the HUD). On a higher screen the HUD's part stays where the layout puts it and is
//! drawn lower. The bar is arranged for the whole width when it is drawn.

use rc_hle::api::{Cpu, Global, arg, ld32, st8, st32};
use rc_hle::ddraw::{rc_ddraw_stretch_next, rc_ddraw_widen_next};
use rc_runtime::cpu::{ECX, ESP};
use rc_runtime::dispatch::on_point;
use rc_runtime::process::PATCH_VARS;

use super::super::menu;
use super::super::{
    W_HEIGHT, W_NAME, W_PLACE, W_RECT, W_SHOWN, W_WIDTH, call, call_method, children, guest_fns,
    hook, int, local, name, original, parent, preserving, rect, with_parents,
};
use super::dialogs;
use super::sizes::{STOCK, slot_of};
use super::split;

/// In the root window's layout, the calls of the parts' resize method (ecx the part, the width
/// and the height on the stack): the HUD's part, then the world's. The screen's width and height
/// are in the layout's frame.
const HUD_SIZE: u32 = 0x006a_7fda;
const WORLD_SIZE: u32 = 0x006a_80af;
const LAYOUT_W: i32 = -0x14;
const LAYOUT_H: i32 = -0x30;

/// The parts in the root window.
const ROOT_HUD: u32 = 0x198;
const ROOT_WORLD: u32 = 0xd4;
/// A window's method that resizes it (width and height).
const RESIZE: u32 = 0x14;

/// The HUD's bar (a panel in the HUD's part, its pieces windows of their own) draws itself
/// (thiscall, two arguments); an image window (a piece) too: the surface and the clip.
const BAR_DRAW: u32 = 0x0064_4a20;
const IMAGE_DRAW: u32 = 0x008d_ffb0;
/// A picture is drawn by its image (thiscall: the surface, x, y, width and height (an image
/// window passes its own), and the source's x and y).
const PICTURE_DRAW: u32 = 0x008e_a170;
/// Sizes and places the box on the island map that shows what is in view (thiscall on the bar).
const MAP_BOX: u32 = 0x0064_4900;
/// A clip of the patch's own, in guest memory.
const VAR_CLIP: u32 = PATCH_VARS + 0x20;
/// A window is destroyed (thiscall; every window's destructor ends in this one, also for windows
/// that are members of another, such as the HUD's part in the root).
const WINDOW_GONE: u32 = 0x008d_ce40;

/// The HUD's part, and how far below its place in the layout it is drawn: on a higher screen
/// than the size's own, by as much (so that it is at the bottom). The game keeps it at its place
/// in the layout, since what it makes in the HUD later it places from the layout's stock screen
/// coordinates; it is only drawn lower, the pointer over it is moved up by as much, and the
/// game's hit test does not find it for a pointer over the world where it would be in the
/// layout ([`dialogs`]).
pub struct Hud {
    pub part: u32,
    pub down: i32,
}

pub static HUD: Global<Hud> = Global::new(Hud { part: 0, down: 0 });

/// How a piece is drawn wider.
#[derive(Clone, Copy)]
pub enum How {
    /// Its middle repeated (the planks).
    Middles,
    /// One column stretched between its halves (the rail's flat piece, a moulding whose shading
    /// changes along it, so that any slice repeated shows its joints).
    Column,
    /// Its pattern repeated between its halves (the balustrade: its right end then meets the
    /// rail's rising piece, whose posts continue its own).
    Pattern,
}

/// The bar as arranged. The game sets some widths and places back when a panel opens, so they
/// are kept here.
struct Bar {
    /// 0: none.
    window: u32,
    /// How far its right part moved.
    moved: i32,
    /// The pieces that fill its new width: the window, the width of its picture and how.
    tiles: Vec<(u32, u32, How)>,
    /// Windows and the widths they keep.
    widths: Vec<(u32, u32)>,
    /// Windows and the places (x) they keep.
    places: Vec<(u32, u32)>,
    /// What arranging changed, to be put back when the shape changes: windows, their places (x)
    /// and widths.
    undo: Vec<(u32, u32, u32)>,
    /// The game hides it behind a panel that on a wider bar does not cover it.
    balustrade: u32,
}

impl Bar {
    const NONE: Bar = Bar {
        window: 0,
        moved: 0,
        tiles: Vec::new(),
        widths: Vec::new(),
        places: Vec::new(),
        undo: Vec::new(),
        balustrade: 0,
    };

    fn remember(&mut self, w: u32) {
        if self.undo.iter().all(|u| u.0 != w) {
            self.undo.push((w, ld32(w + W_PLACE), ld32(w + W_WIDTH)));
        }
    }

    fn widen(&mut self, w: u32, by: u32) {
        self.remember(w);
        st32(w + W_WIDTH, ld32(w + W_WIDTH).wrapping_add(by));
    }

    /// Wider, and kept so.
    fn widen_for_good(&mut self, w: u32, by: u32) {
        self.widen(w, by);
        self.widths.push((w, ld32(w + W_WIDTH)));
    }

    fn forget(&mut self, w: u32) {
        self.undo.retain(|u| u.0 != w);
        self.tiles.retain(|t| t.0 != w);
        self.widths.retain(|k| k.0 != w);
        self.places.retain(|k| k.0 != w);
        if self.balustrade == w {
            self.balustrade = 0;
        }
    }
}

static BAR: Global<Bar> = Global::new(Bar::NONE);

/// The bar arranged, if one is.
pub fn bar() -> Option<u32> {
    let bar = BAR.get().window;
    (bar != 0).then_some(bar)
}

/// The bar arranged for a wider screen.
pub struct Moved {
    pub window: u32,
    /// The size's own width, and how much wider the bar is.
    pub own: u32,
    pub by: u32,
}

pub fn moved() -> Option<Moved> {
    let bar = BAR.get();
    let undo = bar.undo.iter().find(|u| u.0 == bar.window)?;
    Some(Moved {
        window: bar.window,
        own: undo.2,
        by: bar.moved as u32,
    })
}

/// How wide the picture is of a piece that fills the bar's width.
pub fn picture_width(w: u32) -> Option<u32> {
    BAR.get().tiles.iter().find(|t| t.0 == w).map(|t| t.1)
}

/// A window's rectangle and its children's from their places.
pub fn place(w: u32) {
    let within = parent(w);
    for at in [0, 4] {
        let origin = if within != 0 {
            ld32(within + W_RECT + at)
        } else {
            0
        };
        st32(w + W_RECT + at, ld32(w + W_PLACE + at).wrapping_add(origin));
    }
    children(w).for_each(place);
}

/// Nothing kept of the bar: it is laid out again when next drawn.
fn forget_bar() {
    *BAR.get() = Bar::NONE;
    dialogs::forget_desktop();
}

/// The bar as the game laid it out, for a screen of another width.
pub fn unarrange() {
    let Some(window) = bar() else {
        return;
    };
    for &(w, x, width) in &BAR.get().undo {
        st32(w + W_PLACE, x);
        st32(w + W_WIDTH, width);
    }
    place(window);
    forget_bar();
}

/// The size and the own width of the game screen being laid out, if it is not of the size's own.
fn laid_out(c: &Cpu) -> Option<((u32, u32), (u32, u32))> {
    let screen = (ld32(local(c, LAYOUT_W)), ld32(local(c, LAYOUT_H)));
    slot_of(screen).map(|s| (screen, STOCK[s]))
}

/// Whether it had another height.
fn resize_to(c: &mut Cpu, win: u32, w: u32, h: u32) -> bool {
    let other = ld32(win + W_HEIGHT) != h;
    if other {
        preserving(c, |c| {
            st32(win + W_WIDTH, w);
            st32(win + W_HEIGHT, h);
            call_method(c, win, RESIZE, &[w, h]);
        });
    }
    other
}

/// A window and the windows in it that are as wide (the world's window and its view), at w x h.
fn resize_tree(c: &mut Cpu, win: u32, w: u32, h: u32, depth: u32) -> bool {
    let mut any = resize_to(c, win, w, h);
    if depth < 4 {
        for k in children(win) {
            if ld32(k + W_WIDTH) == w {
                any |= resize_tree(c, k, w, h, depth + 1);
            }
        }
    }
    any
}

/// The world's part is the whole height, and the world's view in it as high; after the screen
/// changes size while playing, the view keeps its height (the part's resize does not reach it),
/// which leaves the rows below it black (also on a screen that is only wider). They are resized;
/// true if one was.
fn keep_world_high(c: &mut Cpu) -> bool {
    let part = HUD.get().part;
    let root = if part != 0 { parent(part) } else { 0 };
    if root == 0 || root + ROOT_HUD != part {
        return false;
    }
    let (w, h) = (ld32(root + W_WIDTH), ld32(root + W_HEIGHT));
    slot_of((w, h)).is_some() && resize_tree(c, root + ROOT_WORLD, w, h, 0)
}

/// The bar laid out for the size's own width, on a wider screen: its right part (from the
/// rail's right end, the wheel and what is beside it) moves to the right edge, and with it the
/// rail's middle, which already rises towards the wheel (repeated, it would make steps); the
/// rail's flat left piece, the balustrade behind the panels and the planks at the bottom are
/// drawn as often as the width needs; the panels between the balusters stay at the left, as the
/// game puts them; the status line (in the planks) is as wide as the planks, so that it stays
/// centred. True if it was laid out now.
fn arrange(window: u32) -> bool {
    let part = parent(window);
    let root = if part != 0 { parent(part) } else { 0 };
    if root == 0 {
        return false;
    }
    let screen = (ld32(root + W_WIDTH), ld32(root + W_HEIGHT));
    let Some(own) = slot_of(screen).map(|s| STOCK[s].0) else {
        return false;
    };
    if screen.0 < own || ld32(window + W_WIDTH) != own {
        return false;
    }
    let by = screen.0 - own;
    // The rail's right end: from there on, the right part.
    let rail_end = children(window).filter(|k| ld32(k + W_NAME) == name(b"bar0"));
    let right = match rail_end.last().map(|k| int(k + W_PLACE)) {
        Some(x) if x >= 0 => x,
        _ => return false,
    };
    let bar = BAR.get();
    *bar = Bar::NONE;
    for k in children(window) {
        let named = ld32(k + W_NAME);
        let how = match &named.to_be_bytes() {
            b"bal0" => Some(How::Column),
            b"bak0" => Some(How::Pattern),
            b"bott" | b"bot0" => Some(How::Middles),
            _ => None,
        };
        let x = int(k + W_PLACE);
        if let Some(how) = how {
            bar.tiles.push((k, ld32(k + W_WIDTH), how));
            bar.widen_for_good(k, by);
            if named == name(b"bak0") {
                bar.balustrade = k;
            }
            if named == name(b"bott") {
                children(k).for_each(|t| bar.widen_for_good(t, by));
            }
        } else if named == name(b"_deb") {
            // The panels stay where the game puts them: what they hold is placed from the stock
            // layout when they open.
        } else if x >= right || named == name(b"bac0") {
            bar.remember(k);
            let x = (x as u32).wrapping_add(by);
            st32(k + W_PLACE, x);
            bar.places.push((k, x));
        }
    }
    bar.widen(part, screen.0.wrapping_sub(ld32(part + W_WIDTH)));
    bar.widen(window, by);
    place(window);
    bar.window = window;
    bar.moved = by as i32;
    true
}

/// The game places what it opens later in a piece (the scales' detailed display) at the piece's
/// place in the stock layout, relative to where the piece is now: by as much as the piece moved
/// too far left, where no stock layout puts anything. Such a window moves back by that much when
/// its parent is drawn (outside, it would not be drawn itself).
fn fix_place(w: u32) {
    let bar = BAR.get();
    if bar.window == 0 || w == bar.window {
        return;
    }
    // The bar's child this window is in: the panels did not move.
    let piece = with_parents(w).take(16).find(|&k| parent(k) == bar.window);
    if piece.is_none_or(|k| k == w || ld32(k + W_NAME) == name(b"_deb")) {
        return;
    }
    let (x, by) = (int(w + W_PLACE), bar.moved);
    if by > 8 && x < -by / 2 && x + by >= -16 {
        st32(w + W_PLACE, (x + by) as u32);
        place(w);
    }
}

// ---- pieces drawn wider ----

/// The pixels at a picture's end that show as a seam.
const TILE_EDGE: u32 = 6;

/// A part of a piece's picture, while the piece is drawn once more further right.
#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub struct Copy {
    /// Where, from the piece's left.
    pub at: u32,
    /// The columns taken from the picture (0 wide: as the game draws it).
    pub from: u32,
    pub width: u32,
    /// The rows left out at the picture's top.
    pub down: u32,
    /// Drawn in another rectangle than the piece's: x, y, width, height.
    pub instead: Option<(i32, i32, i32, i32)>,
    /// The one column is stretched this wide, and is the most typical one within a range.
    pub stretch: Option<(u32, u32)>,
    /// The pattern is drawn this wide.
    pub widen: u32,
}

impl Copy {
    /// The picture as the game draws it.
    pub fn whole() -> Copy {
        Copy::default()
    }
}

static COPY: Global<Option<Copy>> = Global::new(None);

/// The draws that fill a piece `total` wide with its picture, `piece` wide. `gap` is the part of
/// what lies between the picture's halves that is to be drawn, from the piece's left.
fn copies(how: How, piece: u32, total: u32, gap: std::ops::Range<i32>) -> Vec<Copy> {
    let half = piece / 2;
    match how {
        // DirectDraw widens it.
        How::Pattern => vec![Copy {
            width: piece,
            widen: total,
            ..Copy::default()
        }],
        // The right half at the right end; between them a column of the middle.
        How::Column => {
            let left = Copy {
                width: half,
                ..Copy::default()
            };
            let middle = Copy {
                at: gap.start as u32,
                from: half,
                width: 1,
                stretch: Some((gap.len() as u32, piece / 4)),
                ..Copy::default()
            };
            let right = Copy {
                at: total - piece + half,
                from: half,
                width: piece - half,
                ..Copy::default()
            };
            let all = [left, middle, right].into_iter();
            all.filter(|c| c.stretch.is_none() || !gap.is_empty())
                .collect()
        }
        // The picture whole, then its middle (but its edges) as often as the gap needs, each
        // copy where the last one's ends. None goes beyond the window: the width given replaces
        // the game's, which was cut to it.
        How::Middles => {
            let middle = piece - 2 * TILE_EDGE;
            let whole = Copy {
                width: piece,
                ..Copy::default()
            };
            let more = (piece - TILE_EDGE..total).step_by(middle as usize);
            let more = more.map(|at| Copy {
                at,
                from: TILE_EDGE,
                width: middle.min(total - at),
                ..Copy::default()
            });
            std::iter::once(whole).chain(more).collect()
        }
    }
}

guest_fns! {
    /// At the HUD part's resize: the size's own width.
    fn hud_size(c) {
        let part = c.r[ECX];
        let hud = HUD.get();
        *hud = Hud { part, down: 0 };
        if let Some((screen, own)) = laid_out(c) {
            hud.down = (screen.1 - own.1) as i32;
            st32(c.r[ESP], own.0);
            st32(part + W_WIDTH, own.0);
        }
    }

    /// At the world part's resize: the whole height.
    fn world_size(c) {
        if let Some((screen, _)) = laid_out(c) {
            st32(c.r[ESP] + 4, screen.1);
            st32(c.r[ECX] + W_HEIGHT, screen.1);
        }
    }

    /// What is kept of the window, or of the windows in it, is forgotten: on starting a game the
    /// game screen goes, and its memory is reused.
    fn window_gone(c) {
        let w = c.r[ECX];
        let holds = |of: u32| with_parents(of).take(16).any(|k| k == w);
        if let Some(bar) = bar() {
            if holds(bar) {
                forget_bar();
            } else {
                BAR.get().forget(w);
            }
        }
        if holds(HUD.get().part) {
            *HUD.get() = Hud { part: 0, down: 0 };
            dialogs::hud_gone();
        }
        dialogs::window_gone(w);
        original(c, WINDOW_GONE);
    }

    fn bar_draw(c) {
        let window = c.r[ECX];
        let resized = keep_world_high(c);
        if arrange(window) || resized {
            // The game sized the island map's box for the old screen, or the lower view.
            preserving(c, |c| {
                c.r[ECX] = window;
                call(c, MAP_BOX, &[]);
            });
        }
        let bar = BAR.get();
        if window == bar.window {
            for &(w, width) in &bar.widths {
                st32(w + W_WIDTH, width);
            }
            for &(w, x) in &bar.places {
                if ld32(w + W_PLACE) != x {
                    st32(w + W_PLACE, x);
                    place(w);
                }
            }
            if bar.balustrade != 0 {
                st8(bar.balustrade + W_SHOWN, 1);
            }
        }
        original(c, BAR_DRAW);
    }

    /// While a piece is drawn again further right, its picture moves with it, and only a part of
    /// it is drawn.
    fn picture_draw(c) {
        if let Some(copy) = *COPY.get() {
            let esp = c.r[ESP];
            st32(esp + 8, ld32(esp + 8).wrapping_add(copy.at));
            if copy.width != 0 {
                st32(esp + 16, copy.width);
            }
            if copy.down != 0 {
                st32(esp + 28, ld32(esp + 28).wrapping_add(copy.down));
            }
            st32(esp + 24, ld32(esp + 24).wrapping_add(copy.from));
            if let Some((width, range)) = copy.stretch {
                rc_ddraw_stretch_next(width, range);
            }
            if copy.widen != 0 {
                rc_ddraw_widen_next(copy.widen);
            }
        }
        original(c, PICTURE_DRAW);
        rc_ddraw_stretch_next(0, 0);
        rc_ddraw_widen_next(0);
    }

    /// A piece to fill is drawn once for each part of its new width.
    fn image_draw(c) {
        let w = c.r[ECX];
        if bar().is_some() && parent(w) == 0 {
            dialogs::see_desktop(w);
        }
        children(w).for_each(fix_place);
        if split::draw(c, w) {
            return;
        }
        let tile = BAR.get().tiles.iter().find(|t| t.0 == w).copied();
        let total = ld32(w + W_WIDTH);
        match tile {
            Some((_, piece, how)) if piece > 8 * TILE_EDGE && piece < total => {
                draw_wider(c, w, how, piece, total);
            }
            _ => draw_mended(c, w, menu::mended(w)),
        }
    }
}

/// Draw a piece, whose drawing the game has just entered, `total` wide with its picture, `piece`
/// wide.
pub fn draw_wider(c: &mut Cpu, w: u32, how: How, piece: u32, total: u32) {
    // The part of the gap within this drawing's clip.
    let (left, clip) = (int(w + W_RECT), arg(c, 1));
    let start = (piece / 2) as i32;
    let end = start + total as i32 - piece as i32;
    let gap = start.max(int(clip) - left)..end.min(int(clip + 8) - left);
    draw_copies(c, w, &copies(how, piece, total, gap));
}

fn set(at: u32, rect: [i32; 4]) {
    for (at, v) in (at..).step_by(4).zip(rect) {
        st32(at, v as u32);
    }
}

/// Draw parts of a piece's picture, where the game has just entered its drawing.
pub fn draw_copies(c: &mut Cpu, w: u32, parts: &[Copy]) {
    let esp = c.r[ESP];
    let entry = [ld32(esp), ld32(esp + 4), ld32(esp + 8)];
    for part in parts {
        // Entered anew, with what the last draw took off the stack.
        c.r[ESP] = esp;
        for (at, v) in (esp..).step_by(4).zip(entry) {
            st32(at, v);
        }
        let own = rect(w);
        if let Some((x, y, width, height)) = part.instead {
            set(w + W_RECT, [x, y, width, height]);
            set(VAR_CLIP, [x, y, x + width, y + height]);
            st32(esp + 8, VAR_CLIP);
        }
        c.r[ECX] = w;
        *COPY.get() = Some(*part);
        original(c, IMAGE_DRAW);
        if part.instead.is_some() {
            set(w + W_RECT, own.into());
        }
    }
    *COPY.get() = None;
}

/// Rows of a window's picture shown over others: where from and where to (from the window's top),
/// and how many.
pub struct Rows {
    pub from: i32,
    pub to: i32,
    pub count: i32,
    /// The columns: the first, and the one after the last.
    pub columns: (i32, i32),
}

/// Draw a window's picture, where the game has just entered its drawing, and parts of some rows
/// once more over others.
fn draw_mended(c: &mut Cpu, w: u32, over: &[Rows]) {
    let esp = c.r[ESP];
    let entry = [ld32(esp), ld32(esp + 4), ld32(esp + 8)];
    original(c, IMAGE_DRAW);
    if over.is_empty() {
        return;
    }
    let own @ (x, y, width, height) = rect(w);
    let clip = [0, 4, 8, 12].map(|i| int(entry[2] + i));
    for rows in over {
        let top = (y + rows.to).max(clip[1]);
        let bottom = (y + rows.to + rows.count).min(clip[3]);
        let left = (x + rows.columns.0).max(clip[0]);
        let right = (x + rows.columns.1).min(clip[2]);
        if top >= bottom || left >= right {
            continue;
        }
        c.r[ESP] = esp;
        for (at, v) in (esp..).step_by(4).zip(entry) {
            st32(at, v);
        }
        set(w + W_RECT, [x, y + rows.to - rows.from, width, height]);
        set(VAR_CLIP, [left, top, right, bottom]);
        st32(esp + 8, VAR_CLIP);
        c.r[ECX] = w;
        original(c, IMAGE_DRAW);
    }
    set(w + W_RECT, own.into());
}

pub fn register() {
    on_point(HUD_SIZE, hud_size);
    on_point(WORLD_SIZE, world_size);
    hook(BAR_DRAW, bar_draw);
    hook(IMAGE_DRAW, image_draw);
    hook(PICTURE_DRAW, picture_draw);
    hook(WINDOW_GONE, window_gone);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The draws leave no column of the piece out.
    fn covered(how: How, piece: u32, total: u32) {
        let gap = (piece / 2) as i32..(piece / 2 + total - piece) as i32;
        let mut end = 0;
        for c in copies(how, piece, total, gap) {
            assert!(c.at <= end, "{c:?}");
            end = c.at + c.stretch.map_or(c.width.max(c.widen), |s| s.0);
        }
        assert_eq!(end, total);
    }

    #[test]
    fn copies_fill_the_piece() {
        for how in [How::Middles, How::Column, How::Pattern] {
            covered(how, 301, 1200);
            covered(how, 800, 804);
        }
    }

    #[test]
    fn a_gap_outside_the_clip_is_not_drawn() {
        let clip_right = 20;
        assert_eq!(copies(How::Column, 100, 300, 50..clip_right).len(), 2);
    }
}
