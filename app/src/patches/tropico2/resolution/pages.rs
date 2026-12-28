// SPDX-License-Identifier: MIT
//! The settings' graphics page, and the game screen's size.
//!
//! The game screen is the window's size (or the settings' own) divided by a scale: 1x, 1.5x, 2x,
//! 2.5x, 3x, 4x or 5x, as long as that leaves at least 640x480, shown as large as fits. The
//! interface takes the largest of the game's sizes that fits that screen.
//!
//! The resolution, the scale, the filter and the full screen are chosen in the settings menu: the
//! page's controls for them (the filter's was the 3D mode, hardware or software, which here
//! means nothing) are hidden once it is built, and what is below the box moves up.

use rc_hle::api::{Cpu, ld32, st8, st32};
use rc_runtime::cpu::{EAX, EBP, ECX};
use rc_runtime::dispatch::on_point;

use super::super::lang::{Text, guest_text};
use super::super::{
    W_NAME, W_PLACE, W_SHOWN, children, guest_fns, hook, int, is_shown, local, name, original,
};
use super::hud::place;
use super::sizes::height_in_shape;

/// The book lays out the page it shows (thiscall, no arguments); the page's window in the book.
const PAGE_LAY_OUT: u32 = 0x006d_a010;
const BOOK_PAGE: u32 = 0x3fc;

/// The page's builder has just looked up a control's title (in eax; the control's name is in its
/// frame).
const TITLE: u32 = 0x006d_51d7;
const P_NAME: i32 = -0x2c;
/// A control's text for the status line has just been looked up (in eax), for the page's builder
/// (which called from one of `HINT_CALLERS`); the caller's frame is the builder's.
const HINT: u32 = 0x006d_2129;
const HINT_CALLERS: [u32; 3] = [0x006d_5298, 0x006d_5360, 0x006d_5375];

/// The resolution's slider, the 3D mode's choice, and the full screen's box.
const RESOLUTION: u32 = name(b"reso");
const RENDER: u32 = name(b"rend");
const FULL_SCREEN: u32 = name(b"full");
/// (This box is the scrolling's, but its texts are looked up here too.)
const REDUCED_SHIFTING: u32 = name(b"redu");

/// The scales, in tenths.
const SCALES: [u32; 7] = [10, 15, 20, 25, 30, 40, 50];
/// The settings give a game screen other than the game's own.
pub fn wide() -> bool {
    let d = rc_platform::display_get();
    d.game_w < 0 || (d.game_w > 0 && d.game_h > 0)
}

/// It is the window's size or the screen's.
pub fn follows() -> bool {
    rc_platform::display_get().game_w < 0
}

/// How large the interface is to be, in per cent of the largest that fits.
pub fn interface() -> u32 {
    rc_platform::display_get().interface.clamp(50, 100) as u32
}

/// The size the game screen is a scale of.
fn base_size() -> Option<(u32, u32)> {
    let d = rc_platform::display_get();
    let (w, h) = match d.game_w {
        -2 => rc_platform::screen_size(),
        ..0 => rc_platform::area(),
        w => (w, d.game_h),
    };
    (w > 0 && h > 0).then_some((w as u32, h as u32))
}

fn scaled((w, h): (u32, u32), scale: u32) -> (u32, u32) {
    (w * 10 / scale, h * 10 / scale)
}

/// The scale in effect for a window or screen of this size: the one chosen, or the largest below
/// it that leaves at least the smallest size (a shape narrower than 4:3 counts as 4:3).
fn scale_for((w, h): (u32, u32), chosen: u32) -> u32 {
    let fits = |scale: u32| {
        let (sw, sh) = scaled((w, height_in_shape((w, h))), scale);
        scale <= chosen && sw >= 640 && sh >= 480
    };
    SCALES.into_iter().rev().find(|&s| fits(s)).unwrap_or(10)
}

/// The game screen wanted; `None` for the game's own.
pub fn shape_now() -> Option<(u32, u32)> {
    let base = base_size().filter(|_| wide())?;
    let chosen = rc_platform::display_get().game_scale.max(10) as u32;
    Some(scaled(base, scale_for(base, chosen)))
}

/// Give the game another text than the one it has just looked up.
fn say(c: &mut Cpu, text: Text) {
    let text = guest_text(text);
    if text != 0 {
        c.r[EAX] = text;
    }
}

/// Hide the slider and the 3D mode with the lines above them, and the box, into whose place the
/// rest moves up.
fn without_the_screen(page: u32) {
    let y_of = |w: u32| int(w + W_PLACE + 4);
    let mut all: Vec<u32> = children(page).filter(|&w| is_shown(w)).collect();
    all.sort_by_key(|&w| y_of(w));
    let named = |n: u32| all.iter().position(|&w| ld32(w + W_NAME) == n);
    let Some(full) = named(FULL_SCREEN) else {
        return;
    };
    st8(all[full] + W_SHOWN, 0);
    for at in [RENDER, RESOLUTION].into_iter().filter_map(named) {
        for w in [all[at], all[at.saturating_sub(1)]] {
            st8(w + W_SHOWN, 0);
        }
    }
    let by = all
        .get(full + 1)
        .map_or(0, |&next| y_of(next) - y_of(all[full]));
    for &w in &all[full + 1..] {
        st32(w + W_PLACE + 4, (y_of(w) - by) as u32);
        place(w);
    }
}

guest_fns! {
    fn page_lay_out(c) {
        let book = c.r[ECX];
        original(c, PAGE_LAY_OUT);
        without_the_screen(book + BOOK_PAGE);
    }

    fn title(c) {
        if ld32(local(c, P_NAME)) == REDUCED_SHIFTING {
            say(c, Text::NoEdgeScroll);
        }
    }

    fn hint(c) {
        let ebp = c.r[EBP];
        let (builder, from) = (ld32(ebp), ld32(ebp + 4));
        if HINT_CALLERS.contains(&from)
            && ld32(builder.wrapping_add_signed(P_NAME)) == REDUCED_SHIFTING
        {
            say(c, Text::NoEdgeScrollHint);
        }
    }
}

pub fn register() {
    hook(PAGE_LAY_OUT, page_lay_out);
    on_point(TITLE, title);
    on_point(HINT, hint);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_scale_that_does_not_fit() {
        assert_eq!(scale_for((1920, 1080), 40), 20);
        assert_eq!(scale_for((1920, 1080), 18), 15);
        assert_eq!(scale_for((2560, 1440), 30), 30);
        assert_eq!(scale_for((640, 480), 15), 10);
        assert_eq!(scale_for((320, 200), 10), 10);
    }
}
