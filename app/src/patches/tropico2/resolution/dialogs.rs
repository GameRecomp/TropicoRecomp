// SPDX-License-Identifier: MIT
//! Dialogs in the middle of a larger game screen, and the pointer over what is drawn elsewhere
//! than the game has it.
//!
//! The dialogs (the game's menu, the settings book) are windows of the desktop beside the game
//! screen, or parts of a layer as large as the screen; the game lays them out for its own width,
//! in its screen coordinates (a window made later, such as a page of the book, is placed and
//! sized from them and its parent's place). So the game keeps them where it put them, and on a
//! larger screen they are only drawn further right and down, by half the difference (their
//! places and rectangles are moved while they are drawn, and back after), and the pointer over
//! them is moved back by as much for the program. The HUD's part is drawn lower the same way.

use rc_hle::api::{Global, arg, ld32, ret, st32};
use rc_hle::user32::input;
use rc_runtime::cpu::ECX;

use super::super::{
    W_HEIGHT, W_PLACE, W_RECT, W_WIDTH, children, guest_fns, hook, int, is_shown, original, parent,
    rect, with_parents,
};
use super::chart;
use super::hud::{self, HUD, place};
use super::sizes::{STOCK, slot_of};
use super::split;

/// A window and the windows in it are drawn (thiscall: the surface and the clip; a window clips
/// with its rectangle).
const TREE_DRAW: u32 = 0x008d_e6e0;
/// The game's hit test (thiscall on a window: x and y; returns the window that gets the mouse
/// there, or 0; the game also asks windows in the HUD, such as its bar, directly).
const HIT_TEST: u32 = 0x008d_f1d0;
/// Sizes and places one of the HUD's two gauges (thiscall on the bar: the gauge and its value, in
/// per cent); the bar calls it as it is drawn.
const GAUGE_SET: u32 = 0x0064_4b50;

/// The game hides some windows by placing them there.
const HIDDEN_AT: i32 = -10000;

/// The desktop, once the game screen is in it (else 0), and how far right and down dialogs are
/// drawn on it.
struct Desktop {
    window: u32,
    by: (i32, i32),
}

static DESKTOP: Global<Desktop> = Global::new(Desktop {
    window: 0,
    by: (0, 0),
});

/// Where the pointer is on the screen, whatever the game is told.
static POINTER: Global<(i32, i32)> = Global::new((0, 0));

pub fn pointer() -> (i32, i32) {
    *POINTER.get()
}

/// The pointer, as last seen, is over the HUD as drawn.
static POINTER_IN_HUD: Global<bool> = Global::new(false);

/// A window in what is drawn moved, and its place before.
struct Placed {
    window: u32,
    place: (i32, i32),
}

/// A window drawn moved now, by how much, and the windows in it.
struct Draw {
    window: u32,
    by: (i32, i32),
    placed: Vec<Placed>,
}

/// The draws under way, the innermost last.
static DRAWS: Global<Vec<Draw>> = Global::new(Vec::new());

pub fn forget_desktop() {
    *DESKTOP.get() = Desktop {
        window: 0,
        by: (0, 0),
    };
}

pub fn hud_gone() {
    *POINTER_IN_HUD.get() = false;
}

pub fn window_gone(w: u32) {
    if DESKTOP.get().window == w {
        forget_desktop();
    }
    for draw in DRAWS.get() {
        draw.placed.retain(|p| p.window != w);
    }
    chart::window_gone(w);
}

/// The desktop is drawn, with the game screen in it. Dialogs go half of what the screen is
/// larger than the size's own.
pub fn see_desktop(window: u32) {
    let (w, h) = (ld32(window + W_WIDTH), ld32(window + W_HEIGHT));
    let half = |screen: u32, own: u32| screen.wrapping_sub(own) as i32 / 2;
    let by = slot_of((w, h)).map_or((0, 0), |s| (half(w, STOCK[s].0), half(h, STOCK[s].1)));
    *DESKTOP.get() = Desktop { window, by };
}

/// The dialogs of the desktop, shown or not.
fn dialogs() -> Vec<u32> {
    let mut found = Vec::new();
    let desktop = DESKTOP.get().window;
    let Some(bar) = hud::bar().filter(|_| desktop != 0) else {
        return found;
    };
    // The bar is in the HUD's part, that in the root, and that in the game screen.
    let Some(screen) = with_parents(bar).nth(3) else {
        return found;
    };
    if parent(screen) != desktop {
        return found;
    }
    let wide = ld32(desktop + W_WIDTH);
    let narrower = |w: &u32| ld32(w + W_WIDTH) < wide;
    for k in children(desktop).filter(|&k| k != screen) {
        if narrower(&k) {
            found.push(k);
        } else {
            found.extend(children(k).filter(narrower));
        }
    }
    found
}

/// A dialog is open over the game screen.
pub fn is_one_open() -> bool {
    dialogs().into_iter().any(is_shown)
}

/// How far right and down a window itself is drawn moved, if it is.
fn moved(w: u32) -> Option<(i32, i32)> {
    let (hud, desktop) = (HUD.get(), DESKTOP.get());
    if w == hud.part && hud.down != 0 {
        return Some((0, hud.down));
    }
    (desktop.by != (0, 0) && dialogs().contains(&w)).then_some(desktop.by)
}

/// How far right of and below its rectangle a window is drawn.
pub fn drawn_by(w: u32) -> (i32, i32) {
    let (hud, desktop) = (HUD.get(), DESKTOP.get());
    if hud.down != 0 && with_parents(w).any(|k| k == hud.part) {
        return (0, hud.down);
    }
    if desktop.by != (0, 0) {
        let dialogs = dialogs();
        if with_parents(w).any(|k| dialogs.contains(&k)) {
            return desktop.by;
        }
    }
    (0, 0)
}

fn add(at: u32, (dx, dy): (i32, i32)) {
    st32(at, ld32(at).wrapping_add_signed(dx));
    st32(at + 4, ld32(at + 4).wrapping_add_signed(dy));
}

/// A window's rectangle and its children's, moved.
fn shift_rects(w: u32, by: (i32, i32)) {
    add(w + W_RECT, by);
    children(w).for_each(|k| shift_rects(k, by));
}

fn place_of(w: u32) -> (i32, i32) {
    (int(w + W_PLACE), int(w + W_PLACE + 4))
}

/// A window with all in it, moved.
fn shift(w: u32, by: (i32, i32)) {
    add(w + W_PLACE, by);
    shift_rects(w, by);
}

/// The windows in `w` (not `w`) and their places.
fn places(w: u32, depth: u32, out: &mut Vec<Placed>) {
    for window in children(w) {
        let place = place_of(window);
        out.push(Placed { window, place });
        if depth < 6 {
            places(window, depth + 1, out);
        }
    }
}

/// What a window and the windows shown in it cover (a dialog's pieces may lie outside its own
/// rectangle): left, top, right, bottom.
fn extent(w: u32, depth: u32) -> Option<(i32, i32, i32, i32)> {
    let (x, y, width, height) = rect(w);
    let own = (width > 0 && height > 0).then_some((x, y, x + width, y + height));
    if depth >= 8 {
        return own;
    }
    let shown = children(w).filter(|&k| is_shown(k));
    let all = own
        .into_iter()
        .chain(shown.filter_map(|k| extent(k, depth + 1)));
    all.reduce(|a, b| (a.0.min(b.0), a.1.min(b.1), a.2.max(b.2), a.3.max(b.3)))
}

/// The pointer over a dialog or the HUD (where they are drawn) is where the game has them.
fn pointer_map(x: i32, y: i32) -> (i32, i32) {
    *POINTER.get() = (x, y);
    let within = |(left, top, right, bottom): (i32, i32, i32, i32), x: i32, y: i32| {
        (left..right).contains(&x) && (top..bottom).contains(&y)
    };
    *POINTER_IN_HUD.get() = false;
    // Dialogs first: they are drawn over the HUD (the settings book's closing tab hangs over it).
    let by = DESKTOP.get().by;
    let (dx, dy) = (x - by.0, y - by.1);
    let mut shown = dialogs().into_iter().filter(|&w| is_shown(w));
    if shown.any(|w| extent(w, 0).is_some_and(|e| within(e, dx, dy))) {
        return (dx, dy);
    }
    if on_hud(x, y) {
        *POINTER_IN_HUD.get() = true;
        return (x, y - HUD.get().down);
    }
    chart::pointer_map(x, y).unwrap_or((x, y))
}

/// Something of the HUD is drawn at (x, y) on the screen.
pub fn on_hud(x: i32, y: i32) -> bool {
    let hud = HUD.get();
    hud.part != 0 && is_shown(hud.part) && split::covers(hud.part, x, y - hud.down)
}

/// The world shows through the HUD's part where nothing of it is drawn.
fn open_hud() -> bool {
    HUD.get().down != 0 || split::on()
}

/// `w` is the HUD's part, and the world shows through it.
pub fn is_open_hud(w: u32) -> bool {
    w == HUD.get().part && open_hud()
}

guest_fns! {
    /// A dialog is drawn moved, and so is the HUD's part; the strategic map larger.
    ///
    /// What the game places in it meanwhile, from the stock layout's screen coordinates less its
    /// parent's rectangle, which is moved then, is moved back by as much afterwards. One the game
    /// has just taken out of hiding (the view of a building in the wheel) is placed right.
    fn tree_draw(c) {
        let w = c.r[ECX];
        if chart::is_map(w) {
            original(c, TREE_DRAW);
            return chart::drawn(w);
        }
        let Some(by) = moved(w) else {
            return original(c, TREE_DRAW);
        };
        shift(w, by);
        let mut placed = Vec::new();
        places(w, 0, &mut placed);
        DRAWS.get().push(Draw { window: w, by, placed });
        original(c, TREE_DRAW);
        let placed = DRAWS.get().pop().map(|d| d.placed).unwrap_or_default();
        shift(w, (-by.0, -by.1));
        for p in placed {
            let (x, y) = place_of(p.window);
            if (x, y) != p.place && x != HIDDEN_AT && p.place.0 != HIDDEN_AT {
                let dx = if x == p.place.0 { 0 } else { by.0 };
                let dy = if y == p.place.1 { 0 } else { by.1 };
                add(p.window + W_PLACE, (dx, dy));
                place(p.window);
            }
        }
    }

    /// A gauge changes while the HUD is drawn: its place is right only where the layout has the
    /// HUD, so the HUD is there meanwhile. (Moved back afterwards as above, the gauge would stick
    /// out of its frame in the picture being drawn.)
    fn gauge_set(c) {
        let gauge = arg(c, 0);
        let draw = DRAWS.get().last().filter(|d| with_parents(gauge).any(|w| w == d.window));
        let Some((window, by)) = draw.map(|d| (d.window, d.by)) else {
            return original(c, GAUGE_SET);
        };
        shift(window, (-by.0, -by.1));
        original(c, GAUGE_SET);
        shift(window, by);
        let placed = DRAWS.get().iter_mut().flat_map(|d| &mut d.placed);
        for p in placed.filter(|p| p.window == gauge) {
            p.place = place_of(gauge);
        }
    }

    /// The HUD is not where the pointer is unless it is over something of the HUD as drawn.
    fn hit_test(c) {
        let hud = HUD.get();
        if open_hud()
            && !*POINTER_IN_HUD.get()
            && with_parents(c.r[ECX]).any(|k| k == hud.part)
        {
            return ret(c, 0, 2);
        }
        original(c, HIT_TEST);
    }
}

pub fn register() {
    input::set_pointer_map(pointer_map);
    hook(TREE_DRAW, tree_draw);
    hook(HIT_TEST, hit_test);
    hook(GAUGE_SET, gauge_set);
}
