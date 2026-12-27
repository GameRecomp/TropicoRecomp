// SPDX-License-Identifier: MIT
//! A resolution of the user's choosing (the setting `resolution`, the player's choice in a
//! browser, or the options page) in the game's slot for its largest one, which is otherwise
//! 1600x1200.
//!
//! The resolution slider of the options page has a stop for each of the game's four smaller slots
//! and then one for each size slot 4 may take (common sizes from 1360x768 to 3840x2160, the
//! game's own 1600x1200 among them, and the one from the settings); its label gives the aspect
//! ratio. A stop beyond the fourth puts its size into slot 4 and changes to it, once the slider
//! has stayed there for two seconds.
//!
//! Ported from the Tropico resolution patch (MIT, github.com/mulgrath/tropico-resolution-patch),
//! whose reverse-engineering notes found every address used here; that patch changes the game in
//! memory, this one at lift time and through the runtime. What the game does at each place is in
//! docs/notes/tropico1-resolution.md.
//!
//! The interface's art for the new size is made from the 1600x1200 set by `art.rs`, before the
//! game reads any.

use std::path::Path;

use rc_hle::api::{self, Global, arg, ret};
use rc_hle::ddraw::{rc_ddraw_extra_mode, rc_ddraw_mode};
use rc_hle::user32::input::add_pump_hook;
use rc_runtime::clock::peek_ms;
use rc_runtime::cpu::{Cpu, EAX, EBP, ECX, EDX, ESI, ESP};
use rc_runtime::dispatch::{hook, on_point};
use rc_runtime::hostfs;
use rc_runtime::imports::call_guest;
use rc_runtime::mem::{ld16, ld32, slice, st16, st32};
use rc_runtime::process::PATCH_VARS;

use super::lang::{self, Text};
use super::later;
use super::{
    ADD_WIDGET, APPLY_VIDEO, Next, SETTINGS, W_NUMBER, W_RECT, W_RECT_COPY, art, interface,
    keeping_cpu, ldf, next_or_original, original, vtext,
};

type Size = (u32, u32);

/// The game's table of resolutions: five { width, height } dwords; slot 4 is the largest. The
/// code that maps a mode back to its slot compares against slot 4's numbers, which the manifest's
/// operands make it read from here.
const SLOTS: u32 = 0x005a_0fa0;
const SLOT4: u32 = SLOTS + 4 * 8;
pub const STOCK: Size = (1600, 1200);

pub fn slot_size(slot: u32) -> Size {
    (ld32(SLOTS + 8 * slot), ld32(SLOTS + 8 * slot + 4))
}

/// The extent of the world (twice the screen, in its virtual units), which the world's bounds are
/// clamped to: patch variables the manifest's operands load in place of the stock 3200 x 2400.
const VAR_WORLD_W: u32 = PATCH_VARS;
const VAR_WORLD_H: u32 = PATCH_VARS + 0x04;

/// The painter of an image (the world's among others), entered with the image in ecx; the world's
/// own call returns to `WORLD_CALL`.
const PAINTER: u32 = 0x0052_6220;
const WORLD_CALL: u32 = 0x0050_b15b;
/// The image's width and height in pixels.
const IMG_W: u32 = 0x10;
const IMG_H: u32 = 0x14;
/// Before the image: its view's width and height in the virtual 3200 x 2400 screen (16-bit).
const IMG_VIRT_W: u32 = 0x6b;
const IMG_VIRT_H: u32 = 0x69;

/// Where the constructor of a movie widget has copied its record's flags (into the widget, in
/// esi): "scale the movie to the widget" and "size the widget to the movie".
const MOVIE_FLAGS_SET: u32 = 0x0053_0a51;
const MOVIE_SCALED: u32 = 0x7a;
const MOVIE_SIZES_WIDGET: u32 = 0x7e;

/// The colours of the text markup's [Cn] tags (RGB555 words). The HUD's readouts (treasury, Swiss
/// account, population, and the date after them) use entry 2, a grey that is hard to read on the
/// art made for other sizes: white instead.
const TEXT_COLOURS: u32 = 0x0059_4fe8;
const WHITE: u16 = 0x7fff;
const GREY: u16 = 0x6318;

/// The resolution slot in the video settings. The routine that applies them does nothing when
/// asked for what they already say, so the slot is made to differ when slot 4 itself has changed
/// size.
const VS_SLOT: u32 = 0x18;
/// An argument of that routine: leave the setting.
const KEEP: u32 = u32::MAX;

struct State {
    /// The chosen resolution, if it is not the game's own.
    mode: Option<Size>,
    /// The text colours are the ones expected.
    colours_ok: bool,
    /// The whole screen is marked for drawing until then, and was last.
    redraw_until: u64,
    last_redraw: u64,
    /// The resolution follows the window.
    follow: bool,
    /// What the window asks for, and since when.
    want: Option<(Size, u64)>,
    last_look: u64,
    /// The slider's sizes for slot 4, in its order.
    sizes: Vec<Size>,
    /// The stop the slider was moved to, and when.
    pending: Option<(u32, u64)>,
}

static STATE: Global<State> = Global::new(State {
    mode: None,
    colours_ok: false,
    redraw_until: 0,
    last_redraw: 0,
    follow: false,
    want: None,
    last_look: 0,
    sizes: Vec::new(),
    pending: None,
});

/// Whether slot 4 may be this size. The stock widths: a slot is found by its width, so they must
/// stay unique.
fn usable(w: i32, h: i32) -> bool {
    if w % 4 != 0 {
        eprintln!("resolution {w}x{h}: the width must be a multiple of 4");
        return false;
    }
    if w <= 1280 || w > 4096 || !(480..=3072).contains(&h) {
        eprintln!(
            "resolution {w}x{h}: must be wider than 1280 (the game's own slots keep their widths) \
             and at most 4096x3072"
        );
        return false;
    }
    true
}

pub fn display_mode() -> Size {
    let (mut w, mut h) = (0, 0);
    rc_ddraw_mode(&mut w, &mut h);
    (w, h)
}

/// The chosen resolution if the display is at it now (the game may be at one of its own).
fn at_mode() -> Option<Size> {
    STATE.get().mode.filter(|&m| m == display_mode())
}

/// The screen is drawn from rectangles marked for drawing (`INVALIDATE`: fastcall, left and top
/// in ecx and edx, then right, bottom and a layer on the stack, in pixels, cut to the screen's
/// size at `SCREEN_W` and `SCREEN_H`). When the game changes to the chosen resolution it marks
/// only what the world covered at the stock size, and the rest of the world stays black until
/// something there is drawn again. So for a second after the world has been given the screen's
/// size, the whole screen is marked every 50 ms, from the message loop.
const INVALIDATE: u32 = 0x004e_6e40;
pub const SCREEN_W: u32 = 0x0060_c18c;
pub const SCREEN_H: u32 = 0x0060_c18e;

pub fn want_redraw() {
    STATE.get().redraw_until = peek_ms() + 1000;
}

unsafe fn redraw(c: *mut Cpu) {
    let s = STATE.get();
    let now = peek_ms();
    if now >= s.redraw_until || now - s.last_redraw < 50 || at_mode().is_none() {
        return;
    }
    s.last_redraw = now;
    let (w, h) = (ld16(SCREEN_W) as i16, ld16(SCREEN_H) as i16);
    if w <= 0 || h <= 0 {
        return;
    }
    keeping_cpu(c, |c| {
        c.r[ECX] = 0;
        c.r[EDX] = 0;
        call_guest(c, INVALIDATE, &[w as u32 - 1, h as u32 - 1, 0]);
    });
}

/// The world's image is sized for the stock slot 4 when it is made: at the chosen resolution,
/// give the painter the screen's size and the whole virtual screen as the view, for the world's
/// own call (the small detail view in a corner goes through the same painter, and is left alone
/// by its size).
unsafe extern "C" fn painter(c: *mut Cpu) {
    let img = (*c).r[ECX];
    if let Some((w, h)) = at_mode().filter(|_| ld32((*c).r[ESP]) == WORLD_CALL) {
        let image_w = ld32(img + IMG_W);
        if image_w >= (w / 2).min(1600) {
            if (image_w, ld32(img + IMG_H)) != (w, h) {
                want_redraw();
            }
            st32(img + IMG_W, w);
            st32(img + IMG_H, h);
            let (vw, vh) = interface::virtual_screen().unwrap_or((3200, 2400));
            st16(img - IMG_VIRT_W, vw as u16);
            st16(img - IMG_VIRT_H, vh as u16);
        }
    }
    later::painting(|| original(c, PAINTER));
}

/// The world's painter draws the objects of the map whose place is within the screen and a margin
/// around it: 575 pixels beside it and 880 below it at the nearest zoom, halved for each step out
/// (it has just put them at `OBJ_MARGIN_X` and `OBJ_MARGIN_Y`, at `OBJECT_MARGINS`). An object's
/// place is near the middle of its foot, and the margin was less than half of the widest
/// buildings: a house still partly on the screen at its right edge was not drawn. The margins are
/// doubled.
const OBJECT_MARGINS: u32 = 0x0052_6444;
const OBJ_MARGIN_X: u32 = 0x0061_3b88;
const OBJ_MARGIN_Y: u32 = 0x0061_4124;

unsafe extern "C" fn object_margins(_: *mut Cpu) {
    for margin in [OBJ_MARGIN_X, OBJ_MARGIN_Y] {
        st32(margin, ld32(margin).wrapping_mul(2));
    }
}

/// The movie in the HUD's bottom-right panel (the one widget with the virtual rectangle 2572,1481
/// 560x560) is copied 1:1 into its panel; its movie is made for the stock sizes. So are the
/// dancers of the credits (1240x1240, at several places), made for 640x480: larger, their widget
/// was drawn from memory beyond the movie, which crashed the game. Scale them to the widget
/// instead.
unsafe extern "C" fn movie_flags(c: *mut Cpu) {
    let w = (*c).r[ESI];
    let rect = [0, 2, 4, 6].map(|i| ld16(w + W_RECT + i));
    if rect == [2572, 1481, 560, 560] || is_dancer(w) {
        st32(w + MOVIE_SCALED, 1);
        st32(w + MOVIE_SIZES_WIDGET, 0);
    }
}

unsafe fn is_dancer(w: u32) -> bool {
    [4, 6].map(|i| ld16(w + W_RECT + i)) == [1240, 1240]
}

/// The scaler has the movie's frame copied into the widget's own image: only what the last frame
/// changed, unless it has none yet (eax is 0). A frame that was skipped left bits of a dancer
/// behind; all of the frame is copied instead.
const MOVIE_COPY: u32 = 0x0053_1ec2;

unsafe extern "C" fn movie_copy(c: *mut Cpu) {
    let c = &mut *c;
    if is_dancer(c.r[EBP]) {
        c.r[EAX] = 0;
    }
}

/// The movie scaler draws the part of a movie widget that is to be drawn from the part of the
/// movie under it. It divides the part's left, right and bottom by the widget's scale (widget /
/// movie: the x scale in st(1), the y scale, a float, in its frame) but its top, at `MOVIE_PART`,
/// by the x scale too; and it steps through the movie by the movie part's size over the whole
/// widget's size less one (`MP_STEP_W`, `MP_STEP_H`) where it draws the part's (`MP_PART_W`,
/// `MP_PART_H`). Drawing a whole widget, or at the same scale both ways, that is the same, and
/// the game draws movies at their own size; scaled up to another shape (the window's size), a
/// part drawn alone, such as the band behind the loading screen's text, showed a squeezed strip
/// from the wrong rows. Before the top's division, st(0) is made top * x / y, so that it comes
/// out divided by the y scale, and the steps are taken over the part's size.
const MOVIE_PART: u32 = 0x0053_1fcb;
/// From esp.
const MP_Y_SCALE: u32 = 0x38;
const MP_STEP_W: u32 = 0x4c;
const MP_STEP_H: u32 = 0x40;
const MP_PART_W: u32 = 0x1c;
const MP_PART_H: u32 = 0x20;

unsafe extern "C" fn movie_part(c: *mut Cpu) {
    let c = &mut *c;
    let frame = c.r[ESP];
    let (xs, ys) = (c.st_get(1), ldf(frame + MP_Y_SCALE));
    if ys > 0.0 && xs > 0.0 {
        c.st_set(0, c.st_get(0) * xs / f64::from(ys));
    }
    for (part, step) in [(MP_PART_W, MP_STEP_W), (MP_PART_H, MP_STEP_H)] {
        let size = ld32(frame + part);
        if size as i32 > 0 {
            st32(frame + step, size - 1);
        }
    }
}

// ---- the resolution following the window ----

/// The resolution for the size of the window (or the screen) now: divided by the settings' scales
/// (how large a pixel of the game is shown, 1 when it is "as large as fits", and the window's
/// divisor), a multiple of 4 wide, wider than the game's own 1280. (Not
/// `rc_platform::game_size`, whose limits are not this slot's.)
fn from_area() -> Size {
    let d = rc_platform::display_get();
    let (mut w, mut h) = if d.game_w == -2 {
        rc_platform::screen_size()
    } else {
        rc_platform::area()
    };
    let divisor = d.scale.max(1) * d.game_scale.max(10);
    (w, h) = (w * 10 / divisor, h * 10 / divisor);
    if w < 1 || h < 1 {
        (w, h) = (1600, 900);
    }
    if w <= 1280 {
        // Too narrow for the game's largest slot: as small as it may be, at the window's shape;
        // the window shows it smaller.
        (w, h) = (1284, h * 1284 / w);
    }
    if w > 4096 {
        (w, h) = (4096, h * 4096 / w);
    }
    ((w & !3) as u32, h.clamp(480, 3072) as u32)
}

/// Has a set of art for this size in the user folder, or none for 0 x 0. Whether its files
/// changed.
pub fn make_art(set: &art::Set, size: Size) -> bool {
    let (Some(game), Some(user)) = (api::game_dir(), api::user_dir()) else {
        return false;
    };
    let (game, user) = (hostfs::path(game), hostfs::path(user));
    let log = |m: &str| eprintln!("{m}");
    art::make(set, &game, &user, Path::new("Tropico.EXE"), size, log)
}

/// Makes a size slot 4's: the table, the world's extent, what DirectDraw offers, the art and the
/// readouts' colour. The game's own 1600x1200 (or none) gives slot 4 back to the game.
fn set_mode(size: Option<Size>) {
    let size = size.filter(|&s| s != STOCK);
    let s = STATE.get();
    s.mode = size;
    let (w, h) = size.unwrap_or((0, 0));
    rc_ddraw_extra_mode(w, h);
    // (The menus are drawn at slot 4 too where it follows the window, and the game's own set for
    // it has no menus: one is made for a window of 1600x1200 as well.)
    let art = if s.follow { size.or(Some(STOCK)) } else { size };
    make_art(&art::SCREEN, art.unwrap_or((0, 0)));
    if s.colours_ok {
        st16(TEXT_COLOURS + 4, if size.is_some() { WHITE } else { GREY });
    }
    let (w, h) = size.unwrap_or(STOCK);
    st32(SLOT4, w);
    st32(SLOT4 + 4, h);
    set_world(None);
}

/// The extent of the world: twice slot 4, or this where the virtual screen is another
/// (`interface`).
pub fn set_world(extent: Option<Size>) {
    let (w, h) = slot_size(4);
    let (w, h) = extent.unwrap_or((2 * w, 2 * h));
    st32(VAR_WORLD_W, w);
    st32(VAR_WORLD_H, h);
}

/// The game lists the loose files of data\ once, at start, and reads every other file from its
/// archives: art made or removed later would not be seen, and a listed file's size is the one it
/// had then. The list is singly linked from `LOOSE_FILES`, nodes of 0x14 bytes { name hash, open
/// handle, size, name, next } from the game's allocator; `LOOSE_CACHED` and `LOOSE_CACHED_INDEX`
/// remember the last node found by its place (a file is known by its place in the list).
/// `LIST_LOOSE` lists data\ again in front of the list; nothing in the game calls it.
const LOOSE_FILES: u32 = 0x0061_380c;
const LOOSE_CACHED: u32 = 0x0061_3810;
const LOOSE_CACHED_INDEX: u32 = 0x005a_12d4;
const LIST_LOOSE: u32 = 0x004e_f840;
const LOOSE_NAME: u32 = 0x0c;
const LOOSE_NEXT: u32 = 0x10;
/// Fastcall: block, tag; one more on the stack.
const GAME_FREE: u32 = 0x004e_5800;
const GAME_TAG: u32 = 0x005a_ffa4;

/// While playing, after the art has changed: the list made again, as at start. (Called from the
/// message loop, when no file of the game is being read.)
pub unsafe fn relist_loose(c: *mut Cpu) {
    keeping_cpu(c, |c| {
        let mut node = ld32(LOOSE_FILES);
        while node != 0 {
            let (next, name) = (ld32(node + LOOSE_NEXT), ld32(node + LOOSE_NAME));
            st32(LOOSE_FILES, next);
            for block in [name, node] {
                c.r[ECX] = block;
                c.r[EDX] = GAME_TAG;
                call_guest(c, GAME_FREE, &[0]);
            }
            node = next;
        }
        st32(LOOSE_CACHED, 0);
        st32(LOOSE_CACHED_INDEX, 0xffff_fffe);
        call_guest(c, LIST_LOOSE, &[]);
    });
}

// ---- the options page's resolution slider ----
//
// The slider shows the slot in effect, and the page's handler of its changes (`OPTIONS_CHANGED`:
// fastcall, the message in ecx with the widget's number at +4, the new stop in edx) asks the
// routine that applies video settings for that slot. The page sets the slider from the slot in
// edx just before `SLIDER_SET`, and its label, "W x H" of the slot, has just been formatted into
// `LABEL_TEXT` at `LABEL_MADE`.

const W_TYPE: u32 = 0x06;
const TYPE_LABEL: u16 = 2;
const TYPE_SLIDER: u16 = 0x0200;
/// A slider's number of stops.
const SLIDER_STOPS: u32 = 0xba;
const RESOLUTION_SLIDER: u16 = 0x1ea4;
const RESOLUTION_LABEL: u16 = 0x1ea5;
const OPTIONS_CHANGED: u32 = 0x0049_1280;
const SLIDER_SET: u32 = 0x0049_0cab;
const LABEL_MADE: u32 = 0x0049_0c83;
const LABEL_TEXT: u32 = 0x0060_a83c;

/// The game's state on the setup screen of the main menu, where the handler refuses to change the
/// resolution (it says so).
const GAME_STATE: u32 = 0x005d_6af0;
const SETUP_SCREEN: u32 = 0xb;

/// Sizes slot 4 may take, the browser player's choices and the game's own 1600x1200: wider than
/// the game's 1280 (its four smaller slots keep their widths), widths a multiple of 4. The one
/// from the settings joins them, and the last stop is the window's size.
const COMMON: [Size; 11] = [
    (1360, 768),
    (1400, 1050),
    (1440, 900),
    (1600, 900),
    STOCK,
    (1680, 1050),
    (1920, 1080),
    (1920, 1200),
    (2560, 1440),
    (2560, 1600),
    (3840, 2160),
];

static NEXT_ADD_WIDGET: Next = Global::new(None);

/// The slider's stops: the game's four smaller slots, the sizes, and this, the window's size.
fn window_stop() -> u32 {
    4 + STATE.get().sizes.len() as u32
}

/// The slider's stop for a slot: the slot itself below 4, else slot 4's size among the sizes, or
/// the window's.
fn stop_of(slot: u32) -> u32 {
    let s = STATE.get();
    if s.follow {
        return window_stop();
    }
    if slot < 4 {
        return slot;
    }
    let size = slot_size(4);
    4 + s.sizes.iter().position(|&s| s == size).unwrap_or(0) as u32
}

/// The size a stop stands for, and whether it is the window's.
fn stop_size(stop: u32) -> (Size, bool) {
    if stop < 4 {
        return (slot_size(stop), false);
    }
    match STATE.get().sizes.get(stop as usize - 4) {
        Some(&size) => (size, false),
        None => (from_area(), true),
    }
}

/// The slot in effect.
pub fn slot_now() -> Option<u32> {
    let settings = ld32(SETTINGS);
    (settings != 0).then(|| ld32(settings + VS_SLOT))
}

/// "16:9" and the like: the common names for what is near them (1360x768 is not quite 16:9,
/// 3440x1440 not quite 21:9), else the reduced ratio.
fn aspect_name((w, h): Size) -> String {
    const NAMES: [Size; 6] = [(4, 3), (5, 4), (16, 9), (16, 10), (21, 9), (3, 2)];
    for (x, y) in NAMES {
        let ratio = f64::from(w) * f64::from(y) / (f64::from(h) * f64::from(x));
        if ratio > 0.985 && ratio < 1.025 {
            return format!("{x}:{y}");
        }
    }
    let (mut a, mut b) = (w, h);
    while b != 0 {
        (a, b) = (b, a % b);
    }
    let gcd = a.max(1);
    format!("{}:{}", w / gcd, h / gcd)
}

/// The page's three sliders (sound, music, resolution) and the labels to their right, which give
/// their values. The labels are made wider, into the sliders, for the resolution's aspect ratio.
const SLIDERS: [u16; 3] = [0x1e81, 0x1e83, RESOLUTION_SLIDER];
const VALUES: [u16; 3] = [0x1e82, 0x1e84, RESOLUTION_LABEL];
const LABEL_WIDER: i16 = 300;

/// Moves a widget's left edge by `dx` and makes it `dw` wider, in page units.
fn widen(w: u32, dx: i16, dw: i16) {
    for rect in [w + W_RECT, w + W_RECT_COPY] {
        st16(rect, ld16(rect).wrapping_add_signed(dx));
        st16(rect + 4, ld16(rect + 4).wrapping_add_signed(dw));
    }
}

/// A page's widget is added: the resolution slider gets its stops, and the sliders' labels room.
unsafe extern "C" fn add_widget(c: *mut Cpu) {
    let w = arg(&*c, 0);
    let (number, kind) = (ld16(w + W_NUMBER), ld16(w + W_TYPE));
    if kind == TYPE_SLIDER && SLIDERS.contains(&number) {
        widen(w, 0, -LABEL_WIDER);
        if number == RESOLUTION_SLIDER {
            st32(w + SLIDER_STOPS, window_stop() + 1);
        }
    } else if kind == TYPE_LABEL && VALUES.contains(&number) {
        widen(w, -LABEL_WIDER, LABEL_WIDER);
    }
    next_or_original(c, &NEXT_ADD_WIDGET, ADD_WIDGET);
}

unsafe extern "C" fn slider_set(c: *mut Cpu) {
    (*c).r[EDX] = stop_of((*c).r[EDX]);
}

/// The label of a stop: "WxH (aspect)", or "(window)" for the window's size, in the game's
/// language. (Without the spaces around the x of the game's own label, so that it keeps to one
/// line.)
unsafe fn label_text(size: Size, window: bool) {
    let mut text = format!("{}x{} (", size.0, size.1).into_bytes();
    if window {
        text.extend(lang::tr(Text::Window));
    } else {
        text.extend(aspect_name(size).bytes());
    }
    text.extend(b")\0");
    slice(LABEL_TEXT, text.len()).copy_from_slice(&text);
}

/// The label "W x H" of the slot in effect, made again with the aspect.
unsafe extern "C" fn label_made(_: *mut Cpu) {
    let slot = slot_now().unwrap_or(0);
    if slot <= 4 {
        label_text(slot_size(slot), STATE.get().follow && slot == 4);
    }
}

/// Keeps the choice in the settings: -1 x -1 for the window, 0 x 0 for the game's own.
fn store((w, h): (i32, i32)) {
    let mut d = rc_platform::display_get();
    (d.game_w, d.game_h) = (w, h);
    rc_platform::display(&d);
    rc_platform::display_store();
}

/// The options page (null when it is closed), and how the page sets a widget's text (thiscall on
/// the page: the message, the widget, the text, 0) and fills itself from the settings in effect.
const OPTIONS_PAGE: u32 = 0x005f_8014;
const PAGE_MESSAGE: u32 = 0x004e_8520;
const SET_TEXT: u32 = 0x71;
const FILL_PAGE: u32 = 0x0049_0a60;
/// Nonzero while the page fills itself.
const PAGE_FILLING: u32 = 0x005f_801c;

/// A stop is taken once the slider has kept it for so long, so that dragging it does not change
/// the resolution at every stop on the way; until then the label shows the stop.
const SETTLE_MS: u64 = 2000;

/// The slider has moved. On the setup screen the game refuses any change (it says so), and
/// nothing is changed here either; nor while the page sets the slider itself (the handler does
/// nothing then).
unsafe extern "C" fn options_changed(c: *mut Cpu) {
    let message = (*c).r[ECX];
    if message == 0
        || ld16(message + W_NUMBER) != RESOLUTION_SLIDER
        || ld32(GAME_STATE) == SETUP_SCREEN
        || ld32(PAGE_FILLING) != 0
    {
        return original(c, OPTIONS_CHANGED);
    }
    let stop = (*c).r[EDX];
    // (None: back where it is, or the page setting the slider.)
    let moved = stop != stop_of(slot_now().unwrap_or(0));
    STATE.get().pending = moved.then(|| (stop, peek_ms()));
    let page = ld32(OPTIONS_PAGE);
    if page != 0 {
        let (size, window) = stop_size(stop);
        label_text(size, window);
        keeping_cpu(c, |c| {
            c.r[ECX] = page;
            let args = [SET_TEXT, RESOLUTION_LABEL.into(), LABEL_TEXT, 0];
            call_guest(c, PAGE_MESSAGE, &args);
        });
    }
    ret(&mut *c, 0, 0); // as the handler returns
}

/// Asks the routine that applies video settings for a slot.
unsafe fn apply_slot(c: &mut Cpu, slot: u32) {
    c.r[ECX] = KEEP;
    c.r[EDX] = KEEP;
    call_guest(c, APPLY_VIDEO, &[KEEP, slot, KEEP]);
}

/// From the message loop: a stop the slider has kept is taken. A stop beyond the fourth is slot 4
/// at its size, or at the window's (which slot 4 then follows); one of the first four leaves the
/// window's size for the game's own sizes.
unsafe fn take_stop(c: *mut Cpu) {
    let s = STATE.get();
    let Some((stop, _)) = s.pending.filter(|p| peek_ms() - p.1 >= SETTLE_MS) else {
        return;
    };
    s.pending = None;
    let settings = ld32(SETTINGS);
    if settings == 0 {
        return;
    }
    let (size, window) = stop_size(stop);
    let slot = stop.min(4);
    let mut resized = false;
    if stop < 4 {
        if s.follow {
            s.follow = false;
            set_mode(None);
            relist_loose(c);
            store((0, 0));
        }
    } else if window != s.follow || size != slot_size(4) {
        s.follow = window;
        set_mode(Some(size));
        relist_loose(c);
        store(if window {
            (-1, -1)
        } else {
            STATE
                .get()
                .mode
                .map_or((0, 0), |(w, h)| (w as i32, h as i32))
        });
        resized = true;
    }
    let note = if window { " (the window's)" } else { "" };
    eprintln!(
        "resolution: {}x{}{note} from the options page",
        size.0, size.1
    );
    // The routine does nothing when asked for the slot in effect.
    let forced = resized && ld32(settings + VS_SLOT) == slot;
    if forced {
        st32(settings + VS_SLOT, 3);
    }
    keeping_cpu(c, |c| {
        apply_slot(c, slot);
        if forced && ld32(settings + VS_SLOT) != slot {
            st32(settings + VS_SLOT, slot); // (it failed: still that slot)
        }
        if ld32(OPTIONS_PAGE) != 0 {
            call_guest(c, FILL_PAGE, &[]);
        }
    });
    want_redraw();
}

/// While slot 4 follows the window, every resolution the game asks for is slot 4's.
unsafe extern "C" fn apply_video(c: *mut Cpu) {
    let slot = (*c).r[ESP] + 8;
    if STATE.get().follow && ld32(slot) < 4 {
        st32(slot, 4);
    }
    original(c, APPLY_VIDEO);
}

/// From the message loop, while slot 4 follows the window: when the window has kept a new size
/// for half a second, the game changes to it.
unsafe fn watch_window(c: *mut Cpu) {
    let s = STATE.get();
    let now = peek_ms();
    if !s.follow || now - s.last_look < 100 {
        return;
    }
    s.last_look = now;
    // (Slot 4's size, not the chosen one: a window of 1600x1200 is the game's own.)
    let (size, current) = (from_area(), slot_size(4));
    if size == current {
        s.want = None;
        return;
    }
    match s.want {
        Some((want, since)) if want == size => {
            if now - since < 500 {
                return;
            }
        }
        _ => {
            s.want = Some((size, now));
            return;
        }
    }
    let showing = display_mode() == current;
    eprintln!("resolution: the window asks for {}x{}", size.0, size.1);
    set_mode(Some(size));
    relist_loose(c);
    STATE.get().want = None;
    if !showing {
        return; // (the game is between modes; it will take slot 4 next)
    }
    let settings = ld32(SETTINGS);
    if settings != 0 {
        st32(settings + VS_SLOT, 3);
    }
    keeping_cpu(c, |c| apply_slot(c, 4));
}

/// From the message loop.
unsafe extern "C" fn pump(c: *mut Cpu) {
    watch_window(c);
    take_stop(c);
    redraw(c);
}

pub fn register() {
    let d = rc_platform::display_get();
    let s = STATE.get();
    s.sizes = COMMON.to_vec();
    if d.game_w < 0 {
        s.follow = true;
        s.mode = Some(from_area());
    } else if d.game_w != 0 && d.game_h != 0 && usable(d.game_w, d.game_h) {
        let size = (d.game_w as u32, d.game_h as u32);
        s.mode = Some(size).filter(|&s| s != STOCK);
        if let Err(place) = s.sizes.binary_search(&size) {
            s.sizes.insert(place, size);
        }
    }
    let (w, h) = s.mode.unwrap_or((0, 0));
    rc_ddraw_extra_mode(w, h);
    if s.mode.is_some() {
        let note = if s.follow {
            ", following the window"
        } else {
            ""
        };
        eprintln!("resolution: {w}x{h} in the game's largest slot{note}");
    }
    vtext::register();
    hook(PAINTER, painter);
    on_point(MOVIE_FLAGS_SET, movie_flags);
    on_point(MOVIE_COPY, movie_copy);
    on_point(MOVIE_PART, movie_part);
    on_point(OBJECT_MARGINS, object_margins);
    hook(APPLY_VIDEO, apply_video);
    add_pump_hook(pump);
    *NEXT_ADD_WIDGET.get() = hook(ADD_WIDGET, add_widget);
    on_point(SLIDER_SET, slider_set);
    on_point(LABEL_MADE, label_made);
    hook(OPTIONS_CHANGED, options_changed);
}

pub fn loaded() {
    let s = STATE.get();
    s.colours_ok = ld16(TEXT_COLOURS) == WHITE && ld16(TEXT_COLOURS + 4) == GREY;
    set_mode(s.mode);
}
