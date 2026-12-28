// SPDX-License-Identifier: MIT
//! Menus and an interface that keep their shape on a wide screen, and a smaller interface on the
//! island (the setting `interface`). What the game does at each place is in
//! docs/notes/tropico1-interface.md.
//!
//! The game lays everything out on a virtual screen of 3200 x 2400 and turns that into pixels by a
//! factor for each axis. Here both factors are the same, the largest that fits times the
//! interface's size, and the virtual screen is as much larger as that leaves room: what the game
//! places on it is moved to where it belongs there. The HUD's panel is drawn in two parts, in the
//! bottom corners, with the island between them; the panels for what is selected go with the
//! right part, which they lie on, and every other window keeps to the middle. The art comes from a
//! second set in the user folder, made for the size the 3200 x 2400 units have.
//!
//! The menus fill the screen's height, with black beside them. On a screen of 4:3 or 5:4 they keep
//! the game's own layout, and so does the island with an interface of 100 %.

use rc_hle::api::{Global, arg, ld8, ld16, ld32, ret, st16, st32};
use rc_hle::user32::input::add_pump_hook;
use rc_runtime::cpu::{Cpu, EAX, EBP, ECX, EDX, ESP};
use rc_runtime::dispatch::{GuestFn, hook, on_point};
use rc_runtime::imports::call_guest;
use rc_runtime::mem::slice;
use rc_runtime::process::PATCH_VARS;

use super::resolution::{
    self, SCREEN_H, SCREEN_W, STOCK, display_mode, make_art, relist_loose, slot_now, slot_size,
    want_redraw,
};
use super::{
    ADD_WIDGET, Next, SCALE_X, SCALE_Y, W_NUMBER, W_RECT, W_RECT_COPY, art, keeping_cpu,
    next_or_original, original, stf,
};

type Size = (u32, u32);

/// The game's virtual screen.
const WIDTH: i32 = 3200;
const HEIGHT: i32 = 2400;

/// Pixels to virtual units, beside `SCALE_X` and `SCALE_Y`.
const UNITS_X: u32 = 0x005a_0ff8;
const UNITS_Y: u32 = 0x005a_1000;

/// The routine that takes the video settings in effect: it computes the four factors.
const TAKE_MODE: u32 = 0x0051_4e60;

/// Enters one of the game's states (in ecx), after the one before was left: loads its windows.
const ENTER_STATE: u32 = 0x0043_5610;
const ISLAND: u32 = 1;

/// Loads a window from its file: a method of the window with the place and the file's name.
const LOAD_WINDOW: u32 = 0x004e_87c0;
/// The windows on the screen, linked through `WIN_NEXT`; a window's place is kept twice (x, y,
/// width, height), and its widgets are linked through `W_NEXT`.
const WINDOWS: u32 = 0x0060_a668;
const WIN_NEXT: u32 = 0x4d;
const WIN_PLACES: [u32; 2] = [0x01, 0x11];
const WIN_WIDGETS: u32 = 0x61;
const W_NEXT: u32 = 0x62;
const W_WINDOW: u32 = 0x5a;
const W_FLAGS: u32 = 0x2b;
/// A widget's flag: never under the mouse.
const UNTOUCHED: u32 = 0x0001_0000;

/// Fits the view of the island into the part of the screen it has: a row of `VIEWS` (left, top,
/// right and bottom in pixels; five sizes for each resolution slot). -1 in ecx.
const FIT_VIEW: u32 = 0x004f_4aa0;
const VIEWS: u32 = 0x005a_7500;
const SLOTS: u32 = 5;
const VIEW_SIZES: u32 = 5;
/// The widget of the island (none: 0) with its image, and the method of the image that scrolls it
/// by pixels.
const MAP_WIDGET: u32 = 0x004e_5ca0;
const MAP_IMAGE: u32 = 0x7a;
const SCROLL: u32 = 0x0051_07a0;
/// Marks the whole screen for drawing.
const REDRAW_ALL: u32 = 0x004e_7de0;

/// Draws a picture widget (ecx).
const DRAW_PICTURE: u32 = 0x0050_2660;
/// How far a picture is moved from its widget's place (x, y).
const W_OFFSET: u32 = 0x88;
/// A picture widget's image and the number of the picture in it; the sizes of the records.
const W_IMAGE: u32 = 0x66;
const W_PICTURE: u32 = 0x7a;
const PICTURE: u32 = 0x40;
const PART: u32 = 0x1e;
const SPRITE: u32 = 0x15;
/// Whether a point (two arguments, and a third) is on a widget (ecx); and for a widget with a
/// picture whether something of it is drawn there.
const ON_WIDGET: u32 = 0x0052_bab0;
const ON_PICTURE: u32 = 0x0052_b750;

/// What is drawn is cut to this rectangle (the last pixels included) while the flag is set.
const CLIPPED: u32 = 0x0061_2fb8;
const CLIP_LEFT: u32 = 0x0060_bc3c;
const CLIP_TOP: u32 = 0x0060_bc38;
const CLIP_RIGHT: u32 = 0x0060_bc08;
const CLIP_BOTTOM: u32 = 0x0060_bc04;

/// Draws a window (ecx): all of it, or the parts of it marked for drawing, for each of which
/// `NEXT_PART` sets the clipping rectangle (it returns whether there is another).
const DRAW_WINDOW: u32 = 0x004e_80d0;
const DRAW_PARTS: u32 = 0x004e_81a0;
const NEXT_PART: u32 = 0x004e_7150;

/// Draws what is marked for drawing: a list of rectangles (left, top, right and bottom in pixels).
/// While `WANT_WHOLE` is set, after a change of the page, it waits until the first of them is the
/// whole screen.
const DRAW: u32 = 0x004e_62d0;
const MARKED: u32 = 0x0060_a67c;
const WANT_WHOLE: u32 = 0x0061_aec4;

/// The two digits a slot's art has in its files' names: a string for each slot.
const ART_DIGITS: u32 = 0x005a_12d8;
/// Read every picture again, and work out the measures of the fonts that depend on the factors, as
/// after a change of the resolution.
const RELOAD_ART: u32 = 0x004e_f300;
const RELOAD_FONTS: u32 = 0x004e_f470;

/// The right-hand limits of a page dragged or placed by the mouse, and the place of the short
/// message over the island: patch variables in place of the numbers in the code.
const VAR_LAST_X: u32 = PATCH_VARS + 0x10;
const VAR_LAST_Y: u32 = PATCH_VARS + 0x14;
const VAR_MESSAGE: u32 = PATCH_VARS + 0x18;
/// Our art's digits.
const VAR_DIGITS: u32 = PATCH_VARS + 0x28;
/// The message's left, top, right and bottom, and the same as floats for the code that marks it for
/// drawing.
const MESSAGE: [i32; 4] = [312, 669, 2887, 1074];
const MESSAGE_FLOATS: u32 = 0x0057_dbc8;

/// Scrolling with the right button held: how far for a virtual unit, as a part of the screen (two
/// doubles).
const DRAG_RATES: [(u32, i32); 2] = [(0x0057_d380, WIDTH / 2), (0x0057_d370, HEIGHT / 2)];

/// The HUD's widgets that are not simply moved: the island's view, the area it is clicked in, the
/// panel's picture and the status line under it. The strips along the screen's edges are numbered
/// clockwise from the top one.
const VIEW: u16 = 253;
const VIEW_AREA: u16 = 268;
const PANEL: u16 = 333;
const STATUS: u16 = 255;
const EDGES: std::ops::RangeInclusive<u16> = 530..=537;

/// The tutorial's red circle around a part of the panel: a picture as large as the screen, whose
/// sprites have the circle at different places.
const CIRCLE: u16 = 21000;

/// Where the panel's picture is cut in two, and from which height it is the panel's.
const CUT: i32 = 1070;
const PANEL_TOP: i32 = 1380;
/// The status line under the right part alone: its left end and its width.
const STATUS_X: i32 = 1110;
const STATUS_W: i32 = 2050;

#[derive(Clone, Copy, PartialEq, Debug)]
struct Layout {
    screen: Size,
    /// Pixels for a virtual unit.
    scale: f32,
    /// The virtual screen.
    width: i32,
    height: i32,
    /// The art for it.
    set: &'static art::Set,
}

impl Layout {
    /// The layout for a screen: an interface of `percent` of the largest that fits, or `None` for
    /// the game's own.
    fn of(screen: Size, percent: i32) -> Option<Layout> {
        let (w, h) = (f64::from(screen.0), f64::from(screen.1));
        // (5:4 is one of the game's own shapes.)
        let own = (1.25..=4.0 / 3.0).contains(&(w / h));
        if percent >= 100 && own {
            return None;
        }
        let fit = (w / f64::from(WIDTH)).min(h / f64::from(HEIGHT));
        let scale = fit * f64::from(percent) / 100.0;
        // (Not less than the screen: what is at its far edges reaches them.)
        let units = |pixels: f64| (pixels / scale - 1e-6).ceil() as i32;
        Some(Layout {
            screen,
            scale: scale as f32,
            width: units(w),
            height: units(h),
            set: if percent >= 100 {
                &art::WHOLE
            } else {
                &art::ISLAND
            },
        })
    }

    /// The size of the art: that of 3200 x 2400 units.
    fn art(&self) -> Size {
        let pixels = |units: i32| (f64::from(units) * f64::from(self.scale)).round() as u32;
        (pixels(WIDTH), pixels(HEIGHT))
    }

    /// As the game works it out: cut off, not rounded, from more digits than the factor has.
    fn pixels(&self, units: i32) -> i32 {
        (f64::from(units) * f64::from(self.scale)) as i32
    }
}

/// How much larger than the game's the virtual screen is.
fn extra(l: Option<Layout>) -> (i32, i32) {
    l.map_or((0, 0), |l| (l.width - WIDTH, l.height - HEIGHT))
}

/// Where a window goes on a larger virtual screen.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Place {
    /// The windows of the HUD fill the screen; each of their widgets has its own place.
    Hud,
    /// With the right part of the panel.
    Right,
    Middle,
}

impl Place {
    fn of(file: &[u8]) -> Place {
        const HUD: [&[u8]; 3] = [b"mainwin.win", b"vertbutt.win", b"tutorial.win"];
        const PANELS: [&[u8]; 5] = [
            b"bldgdtl.win",
            b"unitdtl.win",
            b"addbldge.win",
            b"info.win",
            b"edict.win",
        ];
        if HUD.contains(&file) {
            Place::Hud
        } else if PANELS.contains(&file) || file.starts_with(b"bp") {
            Place::Right
        } else {
            Place::Middle
        }
    }

    /// How far a window is moved.
    fn offset(self, (x, y): (i32, i32)) -> (i32, i32) {
        match self {
            Place::Hud => (0, 0),
            Place::Right => (x, y),
            Place::Middle => (x / 2, y / 2),
        }
    }
}

struct State {
    on_island: bool,
    layout: Option<Layout>,
    /// The places of the windows loaded so far, by address (which may be used again).
    places: Vec<(u32, Place)>,
    /// What the game's data held: the views and the art's digits.
    views: Vec<u32>,
    digits: Vec<u32>,
    /// Nothing is drawn left of this (in pixels) while a window is drawn.
    draw_from: Option<i32>,
    /// The status line's own place.
    status: Option<[i32; 4]>,
}

static STATE: Global<State> = Global::new(State {
    on_island: false,
    layout: None,
    places: Vec::new(),
    views: Vec::new(),
    digits: Vec::new(),
    draw_from: None,
    status: None,
});

/// The virtual screen while it is not the game's own.
pub fn virtual_screen() -> Option<(i32, i32)> {
    STATE.get().layout.map(|l| (l.width, l.height))
}

/// The layout for the settings and the resolution in effect.
fn wanted() -> Option<Layout> {
    // (The menus fill the screen's height.)
    let percent = if STATE.get().on_island {
        rc_platform::display_get().interface.clamp(50, 100)
    } else {
        100
    };
    Layout::of(slot_size(slot_now()?), percent)
}

fn number(w: u32) -> u16 {
    ld16(w + W_NUMBER)
}

fn rect(w: u32) -> [i32; 4] {
    [0, 2, 4, 6].map(|i| i32::from(ld16(w + W_RECT + i) as i16))
}

fn set_rect(w: u32, r: [i32; 4]) {
    let now = rect(w);
    for (i, (new, old)) in (0u32..).zip(r.into_iter().zip(now)) {
        st16(w + W_RECT + 2 * i, new as u16);
        // (The second has other uses in some kinds of widgets.)
        let copy = w + W_RECT_COPY + 2 * i;
        if ld16(copy) == old as u16 {
            st16(copy, new as u16);
        }
    }
}

fn widgets(window: u32) -> impl Iterator<Item = u32> {
    let link = |w: u32| (w != 0).then_some(w);
    std::iter::successors(link(ld32(window + WIN_WIDGETS)), move |&w| {
        link(ld32(w + W_NEXT))
    })
}

fn windows() -> impl Iterator<Item = u32> {
    let link = |w: u32| (w != 0).then_some(w);
    std::iter::successors(link(ld32(WINDOWS)), move |&w| link(ld32(w + WIN_NEXT)))
}

/// Moves a widget of the HUD from its place in one layout to that in another.
fn move_widget(w: u32, from: Option<Layout>, to: Option<Layout>) {
    let ((fx, fy), (tx, ty)) = (extra(from), extra(to));
    let (dx, dy) = (tx - fx, ty - fy);
    let mut r = rect(w);
    match number(w) {
        VIEW | VIEW_AREA | CIRCLE => {
            r[2] += dx;
            r[3] += dy;
        }
        PANEL => {
            r[1] += dy;
            r[2] = to.map_or(WIDTH, |l| l.width);
        }
        STATUS => {
            let s = STATE.get();
            let own = *s.status.get_or_insert(r);
            r = own;
            if to.is_some() {
                r = [STATUS_X + tx, own[1] + ty, STATUS_W, own[3]];
            }
        }
        n if EDGES.contains(&n) => {
            match n - EDGES.start() {
                1..=3 => r[0] += dx,
                0 | 4 => r[2] += dx,
                _ => {}
            }
            match n - EDGES.start() {
                3..=5 => r[1] += dy,
                2 | 6 => r[3] += dy,
                _ => {}
            }
        }
        _ => {
            // (Both layouts' places are of the same part.)
            let right = r[0] >= CUT - 10 + fx;
            let at = (if right { r[0] - fx } else { r[0] }, r[1] - fy);
            let (x, y) = on_panel_by(at, (dx, dy));
            r[0] += x;
            r[1] += y;
        }
    }
    set_rect(w, r);
}

/// The windows of the HUD fill the virtual screen (a window's own size cuts its texts).
fn fill_screen(window: u32, to: Option<Layout>) {
    let (w, h) = to.map_or((WIDTH, HEIGHT), |l| (l.width, l.height));
    for place in WIN_PLACES {
        st32(window + place + 8, w as u32);
        st32(window + place + 12, h as u32);
    }
}

/// (None for a window not loaded from a file.)
fn place_of(window: u32) -> Option<Place> {
    let places = &STATE.get().places;
    places.iter().find(|p| p.0 == window).map(|p| p.1)
}

fn move_windows(from: Option<Layout>, to: Option<Layout>) {
    for window in windows() {
        let Some(place) = place_of(window) else {
            continue;
        };
        if place == Place::Hud {
            widgets(window).for_each(|w| move_widget(w, from, to));
            fill_screen(window, to);
        } else {
            let (a, b) = (place.offset(extra(from)), place.offset(extra(to)));
            for at in WIN_PLACES {
                st32(
                    window + at,
                    ld32(window + at).wrapping_add_signed(b.0 - a.0),
                );
                st32(
                    window + at + 4,
                    ld32(window + at + 4).wrapping_add_signed(b.1 - a.1),
                );
            }
        }
    }
}

/// The factors, for a layout or as the game computes them.
fn set_factors(l: Option<Layout>) {
    let (x, y) = match (l, slot_now()) {
        (Some(l), _) => (l.scale, l.scale),
        (None, Some(slot)) => {
            let (w, h) = slot_size(slot);
            (w as f32 / WIDTH as f32, h as f32 / HEIGHT as f32)
        }
        _ => return,
    };
    for (to_pixels, to_units, v) in [(SCALE_X, UNITS_X, x), (SCALE_Y, UNITS_Y, y)] {
        stf(to_pixels, v);
        stf(to_units, 1.0 / v);
    }
}

/// What else the game has as numbers: in its data, and in the patch variables the manifest's
/// operands load.
fn set_numbers(l: Option<Layout>) {
    let s = STATE.get();
    let (w, h) = l.map_or((WIDTH, HEIGHT), |l| (l.width, l.height));
    st32(VAR_LAST_X, w as u32 - 1);
    st32(VAR_LAST_Y, h as u32 - 1);
    let (mx, my) = Place::Middle.offset(extra(l));
    for (i, (v, by)) in (0u32..).zip(MESSAGE.into_iter().zip([mx, my, mx, my])) {
        st32(VAR_MESSAGE + 4 * i, (v + by) as u32);
        stf(MESSAGE_FLOATS + 4 * i, (v + by) as f32);
    }
    resolution::set_world(l.map(|l| (l.width as u32, l.height as u32)));
    for (at, stock) in DRAG_RATES {
        let rate = l.map_or(1.0 / f64::from(stock), |l| {
            let pixels = if stock == WIDTH / 2 {
                l.screen.0
            } else {
                l.screen.1
            };
            2.0 * f64::from(l.scale) / f64::from(pixels)
        });
        // SAFETY: a constant in the game's data, which is in memory.
        unsafe { slice(at, 8) }.copy_from_slice(&rate.to_le_bytes());
    }
    if let Some(l) = l {
        st32(VAR_DIGITS, l.set.digits());
    }
    for (i, &d) in (0u32..).zip(&s.digits) {
        st32(ART_DIGITS + 4 * i, if l.is_some() { VAR_DIGITS } else { d });
    }
    // The island's view is the whole screen.
    for (i, &v) in (0u32..).zip(&s.views) {
        let v = l.map_or(v, |l| match i % 4 {
            2 => l.screen.0 - 1,
            3 => l.screen.1 - 1,
            _ => 0,
        });
        st32(VIEWS + 4 * i, v);
    }
}

#[derive(Clone, Copy, PartialEq)]
enum When {
    /// A mode is being set: the game goes on to read its art and to fit the view itself.
    Mode,
    /// A state is entered: its windows are still to be loaded.
    State,
    Playing,
}

/// The game keeps the middle of the view where it is, but takes the size of the view from its
/// table, which for a resolution of the user's choosing is 1600 x 1200's; the image is made as
/// large as the screen when it is drawn (`resolution`), to the right and downwards. By how much
/// the middle is off then.
fn off_centre() -> Option<(i32, i32)> {
    let slot = slot_now()?;
    let (w, h) = slot_size(slot);
    let row = (slot * VIEW_SIZES * 4) as usize;
    let [left, top, right, bottom] = *STATE.get().views.get(row..)?.first_chunk()?;
    if slot != 4 || (w, h) == STOCK {
        return None;
    }
    Some((
        (w as i32 - (right - left + 1) as i32) / 2,
        (h as i32 - (bottom - top + 1) as i32) / 2,
    ))
}

/// Takes the layout for the settings, the state and the resolution now.
unsafe fn arrange(c: *mut Cpu, when: When) {
    let s = STATE.get();
    let (from, to) = (s.layout, wanted());
    if from == to {
        // (The factors were computed again, and the extent of the world set.)
        if when == When::Mode && to.is_some() {
            set_factors(to);
            set_numbers(to);
        }
        return;
    }
    s.layout = to;
    if let Some(l) = to {
        let (w, h) = l.art();
        eprintln!(
            "interface: {w}x{h} pixels of {}x{}, the virtual screen {}x{}",
            l.screen.0, l.screen.1, l.width, l.height
        );
        if make_art(l.set, (w, h)) {
            relist_loose(c);
        }
    } else {
        eprintln!("interface: the game's own layout");
    }
    set_factors(to);
    set_numbers(to);
    move_windows(from, to);
    if when == When::Mode {
        return;
    }
    keeping_cpu(c, |c| {
        if from.map(|l| (l.set, l.art())) != to.map(|l| (l.set, l.art())) {
            call_guest(c, RELOAD_ART, &[]);
            call_guest(c, RELOAD_FONTS, &[]);
        }
        if when == When::Playing {
            c.r[ECX] = u32::MAX;
            call_guest(c, FIT_VIEW, &[]);
            if let (None, Some((x, y))) = (to, off_centre()) {
                c.r[ECX] = call_guest(c, MAP_WIDGET, &[]) + MAP_IMAGE;
                c.r[EDX] = -x as u32;
                call_guest(c, SCROLL, &[-y as u32]);
            }
        }
        call_guest(c, REDRAW_ALL, &[]);
    });
    want_redraw();
}

unsafe extern "C" fn take_mode(c: *mut Cpu) {
    original(c, TAKE_MODE);
    arrange(c, When::Mode);
}

unsafe extern "C" fn enter_state(c: *mut Cpu) {
    STATE.get().on_island = (*c).r[ECX] == ISLAND;
    arrange(c, When::State);
    original(c, ENTER_STATE);
}

/// From the message loop: a change in the settings menu.
unsafe extern "C" fn pump(c: *mut Cpu) {
    // (While the display is at the slot's size, not on the way to another.)
    let shown = slot_now().is_some_and(|s| slot_size(s) == display_mode());
    if shown && wanted() != STATE.get().layout {
        arrange(c, When::Playing);
    }
}

unsafe extern "C" fn load_window(c: *mut Cpu) {
    let window = (*c).r[ECX];
    let name = arg(&*c, 2);
    let file: Vec<u8> = (0..32)
        .map(|i| ld8(name + i).to_ascii_lowercase())
        .take_while(|&b| b != 0)
        .collect();
    let place = Place::of(&file);
    let s = STATE.get();
    s.places.retain(|p| p.0 != window);
    s.places.push((window, place));
    // (The one to choose a file in was centred on the screen by its caller.)
    let (dx, dy) = if file == b"filerq.win" {
        (0, 0)
    } else {
        place.offset(extra(s.layout))
    };
    let args = (*c).r[ESP] + 4;
    for (i, by) in [(0, dx), (1, dy)] {
        st32(args + 4 * i, ld32(args + 4 * i).wrapping_add_signed(by));
    }
    original(c, LOAD_WINDOW);
    let layout = STATE.get().layout;
    if place == Place::Hud && layout.is_some() {
        fill_screen(window, layout);
    }
}

static NEXT_ADD_WIDGET: Next = Global::new(None);

/// A widget is added to a window, at its place in the game's layout.
unsafe extern "C" fn add_widget(c: *mut Cpu) {
    let layout = STATE.get().layout;
    if layout.is_some() && place_of((*c).r[ECX]) == Some(Place::Hud) {
        let w = arg(&*c, 0);
        let [x, y, ..] = rect(w);
        // (What is placed beside a widget already moved is where it belongs.)
        if x < WIDTH && y < HEIGHT {
            move_widget(w, None, layout);
        }
    }
    next_or_original(c, &NEXT_ADD_WIDGET, ADD_WIDGET);
}

/// The view is fitted to the screen; its widget and the area it is clicked in are then as wide as
/// the game's virtual screen (a number in the code): as large as this one. The panel's widget,
/// which has its picture's size since that was read, reaches from edge to edge again.
unsafe extern "C" fn fit_view(c: *mut Cpu) {
    original(c, FIT_VIEW);
    let Some(l) = STATE.get().layout else { return };
    for window in windows().filter(|&w| place_of(w) == Some(Place::Hud)) {
        for w in widgets(window) {
            match number(w) {
                VIEW | VIEW_AREA => set_rect(w, [0, 0, l.width, l.height]),
                CIRCLE => {
                    let [x, y, ..] = rect(w);
                    set_rect(w, [x, y, l.width, l.height]);
                }
                PANEL => {
                    let [x, y, _, h] = rect(w);
                    set_rect(w, [x, y, l.width, h]);
                }
                _ => {}
            }
        }
    }
}

/// How far something at a place of the game's layout is moved with the panel.
fn on_panel_by((x, y): (i32, i32), (dx, dy): (i32, i32)) -> (i32, i32) {
    match (x >= CUT - 10, y >= PANEL_TOP) {
        (_, false) => (0, 0),
        (false, true) => (0, dy),
        (true, true) => (dx, dy),
    }
}

/// The place and the size in pixels of what a picture widget shows: a record of its image for
/// each picture, which leads to a part (the one it says is shown), that to the number of its
/// sprite (the first of a list plus a base), and that to the sprite.
fn sprite_rect(w: u32) -> Option<[i32; 4]> {
    let some = |p: u32| (p != 0).then_some(p);
    let picture = some(ld32(some(ld32(w + W_IMAGE))?))? + PICTURE * u32::from(ld16(w + W_PICTURE));
    let part = some(ld32(picture + 0x1e))? + PART * u32::from(ld8(picture + 4));
    let mut sprite = u32::from(ld8(part + 2));
    if ld8(part + 4) != 1 {
        sprite += u32::from(ld16(some(ld32(part + 0x12))?));
    }
    let at = some(ld32(part + 0x1a))? + SPRITE * sprite;
    Some([0, 2, 4, 6].map(|i| i32::from(ld16(at + i) as i16)))
}

/// The middle of that, in the game's layout.
fn sprite_middle(w: u32, l: Layout) -> Option<(i32, i32)> {
    let [x, y, w, h] = sprite_rect(w)?.map(|v| v as f32);
    let units = |pixels: f32| (pixels / l.scale) as i32;
    Some((units(x + w / 2.0), units(y + h / 2.0)))
}

/// The panel's picture is drawn in two parts: left of `CUT` at its place, the rest moved to the
/// right edge of the screen, each cut to its part. (The game also draws a picture into an image
/// of one pixel, moved there, to find out whether something of it is at a point.)
///
/// Its place and its size are rounded each for itself, so that it may end a pixel or two before
/// the screen's edges: there it is drawn once more, moved by as much.
unsafe extern "C" fn draw_picture(c: *mut Cpu) {
    let w = (*c).r[ECX];
    if let Some(l) = STATE.get().layout.filter(|_| number(w) == CIRCLE) {
        // Where what it is around has moved.
        let (x, y) = (ld16(w + W_RECT), ld16(w + W_RECT + 2));
        let (dx, dy) = sprite_middle(w, l).map_or((0, 0), |at| on_panel_by(at, extra(Some(l))));
        st16(w + W_RECT, x.wrapping_add_signed(dx as i16));
        st16(w + W_RECT + 2, y.wrapping_add_signed(dy as i16));
        original(c, DRAW_PICTURE);
        st16(w + W_RECT, x);
        return st16(w + W_RECT + 2, y);
    }
    let Some(l) = STATE.get().layout.filter(|_| number(w) == PANEL) else {
        return original(c, DRAW_PICTURE);
    };
    let [x, y, ..] = rect(w);
    let gap = l.width - WIDTH;
    let clip = [CLIPPED, CLIP_LEFT, CLIP_TOP, CLIP_RIGHT, CLIP_BOTTOM].map(|a| (a, ld32(a)));
    let last = [SCREEN_W, SCREEN_H].map(|a| i32::from(ld16(a) as i16) - 1);
    let clipped = if clip[0].1 != 0 {
        [1, 2, 3, 4].map(|i| clip[i].1 as i32)
    } else {
        [0, 0, last[0], last[1]]
    };
    let (left_end, right_start) = (l.pixels(x + CUT), l.pixels(x + CUT + gap));
    // Where the picture ends, and by how many units it has to be moved to reach the edge.
    // (As the game works it out: the widget's place, its window's and the picture's offset in
    // units, then the sprite's place in pixels.)
    let window = ld32(w + W_WINDOW);
    let origin = |i: u32| {
        let units = rect(w)[i as usize] + ld32(window + WIN_PLACES[1] + 4 * i) as i32;
        l.pixels(units.wrapping_add(ld32(w + W_OFFSET + 4 * i) as i32))
    };
    let end = sprite_rect(w).map_or(last, |[left, top, width, height]| {
        [
            origin(0) + l.pixels(x + gap) - l.pixels(x) + left + width - 1,
            origin(1) + top + height - 1,
        ]
    });
    let [by_x, by_y] = [0, 1].map(|i| match last[i] - end[i] {
        n @ 1..=3 => (n as f32 / l.scale).ceil() as i32,
        _ => 0,
    });
    let left_part = [0, 0, left_end - 1, last[1]];
    let right_part = [right_start, 0, last[0], last[1]];
    let below = |[left, _, right, bottom]: [i32; 4]| [left, end[1] + 1, right, bottom];
    let beside = [end[0] + 1, 0, last[0], last[1]];
    for (at, down, part, wanted) in [
        (x, 0, left_part, true),
        (x + gap, 0, right_part, true),
        (x, by_y, below(left_part), by_y != 0),
        (x + gap, by_y, below(right_part), by_y != 0),
        (x + gap + by_x, by_y, beside, by_x != 0),
    ] {
        let from = |i: usize| clipped[i].max(part[i]);
        let to = |i: usize| clipped[i].min(part[i]);
        if !wanted || from(0) > to(2) || from(1) > to(3) {
            continue;
        }
        st32(CLIPPED, 1);
        for (a, v) in [
            (CLIP_LEFT, from(0)),
            (CLIP_TOP, from(1)),
            (CLIP_RIGHT, to(2)),
            (CLIP_BOTTOM, to(3)),
        ] {
            st32(a, v as u32);
        }
        st16(w + W_RECT, at as u16);
        st16(w + W_RECT + 2, (y + down) as u16);
        // (Entered as we were: it returns from our call, which `keeping_cpu` takes back.)
        keeping_cpu(c, |c| original(c, DRAW_PICTURE));
    }
    st16(w + W_RECT + 2, y as u16);
    st16(w + W_RECT, x as u16);
    for (a, v) in clip {
        st32(a, v);
    }
    ret(&mut *c, 0, 0);
}

/// Where the right part of the panel begins, for a window on it.
fn right_start(window: u32) -> Option<i32> {
    let l = STATE.get().layout?;
    (place_of(window) == Some(Place::Right)).then(|| l.pixels(CUT + l.width - WIDTH))
}

/// The panels' own pictures reach over the post beside the build buttons, which is drawn in them
/// again: what is left of the panel's right part is left out.
unsafe extern "C" fn draw_window(c: *mut Cpu) {
    let Some(from) = right_start((*c).r[ECX]) else {
        return original(c, DRAW_WINDOW);
    };
    let clip = [CLIPPED, CLIP_LEFT, CLIP_TOP, CLIP_RIGHT, CLIP_BOTTOM].map(|a| (a, ld32(a)));
    if clip[0].1 == 0 {
        let last = |at: u32| u32::from(ld16(at)).wrapping_sub(1);
        st32(CLIPPED, 1);
        st32(CLIP_LEFT, from as u32);
        st32(CLIP_TOP, 0);
        st32(CLIP_RIGHT, last(SCREEN_W));
        st32(CLIP_BOTTOM, last(SCREEN_H));
    }
    original(c, DRAW_WINDOW);
    for (a, v) in clip {
        st32(a, v);
    }
}

unsafe extern "C" fn draw_parts(c: *mut Cpu) {
    STATE.get().draw_from = right_start((*c).r[ECX]);
    original(c, DRAW_PARTS);
    STATE.get().draw_from = None;
}

unsafe extern "C" fn next_part(c: *mut Cpu) {
    let to_clip = arg(&*c, 2) == CLIP_LEFT;
    original(c, NEXT_PART);
    if let Some(from) = STATE.get().draw_from.filter(|_| to_clip)
        && (*c).r[EAX] != 0
        && (ld32(CLIP_LEFT) as i32) < from
    {
        // (Never an empty rectangle: a part left of it all is a column of what is there anyway.)
        st32(CLIP_LEFT, from as u32);
        st32(CLIP_RIGHT, from.max(ld32(CLIP_RIGHT) as i32) as u32);
    }
}

/// A page that fills the game's screen marks that; it is the middle of a larger one here.
unsafe extern "C" fn draw(c: *mut Cpu) {
    if let Some(l) = STATE.get().layout.filter(|_| ld32(WANT_WHOLE) != 0) {
        let first = ld32(MARKED);
        let (x, y) = Place::Middle.offset(extra(Some(l)));
        let side = |i: u32| ld32(first + 4 * i) as i32;
        // (Less a pixel, for the rounding.)
        if first != 0
            && side(0) <= l.pixels(x) + 1
            && side(1) <= l.pixels(y) + 1
            && side(2) >= l.pixels(x + WIDTH) - 2
            && side(3) >= l.pixels(y + HEIGHT) - 2
        {
            keeping_cpu(c, |c| {
                call_guest(c, REDRAW_ALL, &[]);
            });
        }
    }
    original(c, DRAW);
}

/// Parts of the setup and credits pages that draw at places within their page, not of the screen:
/// the lines and headings of two setup pages, and what is behind the credits.
const DRAWN_IN_PAGE: [u32; 3] = [0x0049_3150, 0x0049_5190, 0x0043_9b30];
/// The credits themselves: from the page's left edge, but the y is of the screen.
const CREDITS: u32 = 0x0043_9b50;
/// The logo behind the last of them is drawn, from the first on: its y (the second argument) is
/// then so far down that at a high resolution it is no 16-bit number of pixels, and noise is
/// drawn from memory the logo isn't in, until the game crashes.
const CREDITS_LOGO: u32 = 0x0043_9c0f;
/// The origin the drawing functions subtract from places before they are scaled, while a window
/// that isn't at the screen's corner is drawn; where that window is in pixels they add again.
const ORIGIN_ON: u32 = 0x0061_308c;
const ORIGIN_X: u32 = 0x0060_a824;
const ORIGIN_Y: u32 = 0x0060_a820;

/// Such a part in the function that draws another setup page: its first and last instruction.
const PAGE_LINES: [u32; 2] = [0x0049_4aef, 0x0049_4ee2];
/// And in the one that draws the high scores, before it adds its links (on two ways). Its y (an
/// argument, in the frame of ebp) is of the screen.
const HIGH_SCORES: u32 = 0x0046_2d1d;
const HIGH_SCORES_END: [u32; 2] = [0x0046_31d8, 0x0046_3251];
const HIGH_SCORES_Y: u32 = 0x14;
/// The calls that add them, with places of the page (the second and third argument) where the
/// function takes the screen's; the window is in ecx.
const HIGH_SCORES_LINKS: [u32; 2] = [0x0046_321a, 0x0046_3293];

/// Places are of the page from here on: the origin at its corner. The one it was is returned.
unsafe fn page_origin() -> Option<[u32; 2]> {
    if STATE.get().layout.is_none() || ld32(ORIGIN_ON) == 0 {
        return None;
    }
    let was = [ld32(ORIGIN_X), ld32(ORIGIN_Y)];
    st32(ORIGIN_X, 0);
    st32(ORIGIN_Y, 0);
    Some(was)
}

unsafe fn screen_origin(was: Option<[u32; 2]>) {
    if let Some([x, y]) = was {
        st32(ORIGIN_X, x);
        st32(ORIGIN_Y, y);
    }
}

unsafe fn in_page<const N: usize>(c: *mut Cpu) {
    let was = page_origin();
    original(c, DRAWN_IN_PAGE[N]);
    screen_origin(was);
}

static LINES_ORIGIN: Global<Option<[u32; 2]>> = Global::new(None);

unsafe extern "C" fn page_lines(_: *mut Cpu) {
    *LINES_ORIGIN.get() = page_origin();
}

unsafe extern "C" fn high_scores(c: *mut Cpu) {
    let was = page_origin();
    if let Some([_, dy]) = was {
        let y = (*c).r[EBP] + HIGH_SCORES_Y;
        st32(y, ld32(y).wrapping_sub(dy));
    }
    *LINES_ORIGIN.get() = was;
}

unsafe extern "C" fn high_scores_link(c: *mut Cpu) {
    let (window, x) = ((*c).r[ECX], (*c).r[ESP] + 4);
    for (at, by) in [(x, WIN_PLACES[1]), (x + 4, WIN_PLACES[1] + 4)] {
        st32(at, ld32(at).wrapping_add(ld32(window + by)));
    }
}

unsafe extern "C" fn page_lines_end(_: *mut Cpu) {
    screen_origin(LINES_ORIGIN.get().take());
}

unsafe extern "C" fn in_page_0(c: *mut Cpu) {
    in_page::<0>(c);
}

unsafe extern "C" fn in_page_1(c: *mut Cpu) {
    in_page::<1>(c);
}

unsafe extern "C" fn in_page_2(c: *mut Cpu) {
    in_page::<2>(c);
}

unsafe extern "C" fn credits(c: *mut Cpu) {
    let was = page_origin();
    if let Some([_, y]) = was {
        st32(ORIGIN_Y, y);
    }
    original(c, CREDITS);
    screen_origin(was);
}

/// As the credits scroll, what is right of the middle of the page is marked for drawing: x and y
/// in ecx and edx, the right and the bottom as arguments, all of the page.
const CREDITS_MARKED: u32 = 0x0043_991f;

unsafe extern "C" fn credits_marked(c: *mut Cpu) {
    let c = &mut *c;
    let (dx, dy) = Place::Middle.offset(extra(STATE.get().layout));
    let to = c.r[ESP];
    for (at, by) in [(to, dx), (to + 4, dy)] {
        st32(at, ld32(at).wrapping_add_signed(by));
    }
    c.r[ECX] = c.r[ECX].wrapping_add_signed(dx);
    c.r[EDX] = c.r[EDX].wrapping_add_signed(dy);
}

/// Just below the screen is as good a place for it.
unsafe extern "C" fn credits_logo(c: *mut Cpu) {
    let below = STATE.get().layout.map_or(HEIGHT, |l| l.height) + 100;
    let y = (*c).r[ESP] + 4;
    st32(y, (ld32(y) as i32).min(below) as u32);
}

/// Whether something of the panel's picture is at a point of the virtual screen.
unsafe fn on_panel(c: *mut Cpu, window: u32, x: u32, y: u32) -> bool {
    let Some(panel) = widgets(window).find(|&w| number(w) == PANEL) else {
        return false;
    };
    let mut on = false;
    let flags = ld32(panel + W_FLAGS);
    st32(panel + W_FLAGS, flags & !UNTOUCHED);
    keeping_cpu(c, |c| {
        c.r[ECX] = panel;
        on = call_guest(c, ON_PICTURE, &[x, y]) != 0;
    });
    st32(panel + W_FLAGS, flags);
    on
}

/// The island is not under the mouse where the panel covers it.
unsafe extern "C" fn on_widget(c: *mut Cpu) {
    let w = (*c).r[ECX];
    if STATE.get().layout.is_some() && [VIEW, VIEW_AREA].contains(&number(w)) {
        let (x, y) = (arg(&*c, 0), arg(&*c, 1));
        if on_panel(c, ld32(w + W_WINDOW), x, y) {
            return ret(&mut *c, 0, 3);
        }
    }
    original(c, ON_WIDGET);
}

/// (After `resolution`, whose hook of the added widgets this one calls.)
pub fn register() {
    for (at, f) in [
        (TAKE_MODE, take_mode as GuestFn),
        (ENTER_STATE, enter_state),
        (LOAD_WINDOW, load_window),
        (FIT_VIEW, fit_view),
        (DRAW_PICTURE, draw_picture),
        (ON_WIDGET, on_widget),
        (DRAW_WINDOW, draw_window),
        (DRAW_PARTS, draw_parts),
        (NEXT_PART, next_part),
        (DRAW, draw),
        (DRAWN_IN_PAGE[0], in_page_0),
        (DRAWN_IN_PAGE[1], in_page_1),
        (DRAWN_IN_PAGE[2], in_page_2),
        (CREDITS, credits),
    ] {
        hook(at, f);
    }
    on_point(CREDITS_MARKED, credits_marked);
    on_point(CREDITS_LOGO, credits_logo);
    on_point(PAGE_LINES[0], page_lines);
    on_point(HIGH_SCORES, high_scores);
    for at in HIGH_SCORES_LINKS {
        on_point(at, high_scores_link);
    }
    for end in [PAGE_LINES[1], HIGH_SCORES_END[0], HIGH_SCORES_END[1]] {
        on_point(end, page_lines_end);
    }
    *NEXT_ADD_WIDGET.get() = hook(ADD_WIDGET, add_widget);
    add_pump_hook(pump);
}

/// Once the game's data is in guest memory.
pub fn loaded() {
    let s = STATE.get();
    let dwords = |at: u32, n: u32| (0..n).map(|i| ld32(at + 4 * i)).collect();
    s.views = dwords(VIEWS, SLOTS * VIEW_SIZES * 4);
    s.digits = dwords(ART_DIGITS, SLOTS);
    set_numbers(None);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_whole_interface_on_the_games_own_shapes_is_its_own() {
        assert_eq!(Layout::of((1600, 1200), 100), None);
        assert_eq!(Layout::of((1280, 1024), 100), None);
        assert!(Layout::of((1280, 1024), 90).is_some());
    }

    #[test]
    fn units_are_square_and_fill_the_screen() {
        let l = Layout::of((1920, 1080), 100).unwrap();
        assert_eq!((l.width, l.height), (4267, 2400));
        assert_eq!(l.art(), (1440, 1080));
        let l = Layout::of((1600, 1200), 50).unwrap();
        assert_eq!((l.width, l.height), (6400, 4800));
        assert_eq!(l.art(), (800, 600));
        // Taller than 4:3: the width decides.
        let l = Layout::of((1280, 1024), 80).unwrap();
        assert_eq!((l.width, l.height), (4000, 3200));
    }

    #[test]
    fn windows_go_where_they_belong() {
        let by = (1000, 600);
        assert_eq!(Place::of(b"mainwin.win").offset(by), (0, 0));
        assert_eq!(Place::of(b"unitdtl.win").offset(by), by);
        assert_eq!(Place::of(b"almanac.win").offset(by), (500, 300));
    }
}
