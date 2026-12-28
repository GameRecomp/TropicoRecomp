// SPDX-License-Identifier: MIT
//! A resolution of the user's choosing (the setting `resolution`, from the settings menu or the
//! player's choice in a browser) in the game's slot for its largest one, which is otherwise
//! 1600x1200.
//!
//! Ported from the Tropico resolution patch (MIT, github.com/mulgrath/tropico-resolution-patch),
//! whose reverse-engineering notes found every address used here; that patch changes the game in
//! memory, this one at lift time and through the runtime. What the game does at each place is in
//! docs/notes/tropico1-resolution.md.
//!
//! The interface's art for the new size is made from the 1600x1200 set by `art.rs`, before the
//! game reads any.

use std::path::Path;

use rc_hle::api::{self, Global};
use rc_hle::ddraw::{rc_ddraw_extra_mode, rc_ddraw_mode};
use rc_hle::user32::input::add_pump_hook;
use rc_runtime::clock::peek_ms;
use rc_runtime::cpu::{Cpu, EAX, EBP, ECX, EDX, ESI, ESP};
use rc_runtime::dispatch::{hook, on_point};
use rc_runtime::hostfs;
use rc_runtime::imports::call_guest;
use rc_runtime::mem::{ld16, ld32, st16, st32};
use rc_runtime::process::PATCH_VARS;

use super::later;
use super::{APPLY_VIDEO, SETTINGS, W_RECT, art, interface, keeping_cpu, ldf, original, vtext};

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
    /// The resolution follows the window, and does so only since the settings menu changed it.
    follow: bool,
    begun: bool,
    /// What the window asks for, and since when.
    want: Option<(Size, u64)>,
    last_look: u64,
}

static STATE: Global<State> = Global::new(State {
    mode: None,
    colours_ok: false,
    redraw_until: 0,
    last_redraw: 0,
    follow: false,
    begun: false,
    want: None,
    last_look: 0,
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
    later::painting(c, || original(c, PAINTER));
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

/// The game's state on the setup screen of the main menu, where it does not change the resolution.
const GAME_STATE: u32 = 0x005d_6af0;
const SETUP_SCREEN: u32 = 0xb;

/// The slot in effect.
pub fn slot_now() -> Option<u32> {
    let settings = ld32(SETTINGS);
    (settings != 0).then(|| ld32(settings + VS_SLOT))
}

/// Asks the routine that applies video settings for a slot.
unsafe fn apply_slot(c: &mut Cpu, slot: u32) {
    c.r[ECX] = KEEP;
    c.r[EDX] = KEEP;
    call_guest(c, APPLY_VIDEO, &[KEEP, slot, KEEP]);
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
    if now - s.last_look < 100 {
        return;
    }
    s.last_look = now;
    // (The settings menu's choices are all the window's size, divided.)
    if !s.follow && rc_platform::display_get().game_w < 0 {
        (s.follow, s.begun) = (true, true);
    }
    if !s.follow {
        return;
    }
    // (Slot 4's size, not the chosen one: a window of 1600x1200 is the game's own.)
    let (size, current) = (from_area(), slot_size(4));
    if size == current && !s.begun {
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
    // (Just begun, the game may be at one of its own sizes; the setup screen keeps its own.)
    let begun = std::mem::take(&mut s.begun) && ld32(GAME_STATE) != SETUP_SCREEN;
    let showing = display_mode() == current || begun;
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
    redraw(c);
}

pub fn register() {
    let d = rc_platform::display_get();
    let s = STATE.get();
    if d.game_w < 0 {
        s.follow = true;
        s.mode = Some(from_area());
    } else if d.game_w != 0 && d.game_h != 0 && usable(d.game_w, d.game_h) {
        let size = (d.game_w as u32, d.game_h as u32);
        s.mode = Some(size).filter(|&s| s != STOCK);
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
}

pub fn loaded() {
    let s = STATE.get();
    s.colours_ok = ld16(TEXT_COLOURS) == WHITE && ld16(TEXT_COLOURS + 4) == GREY;
    set_mode(s.mode);
}
