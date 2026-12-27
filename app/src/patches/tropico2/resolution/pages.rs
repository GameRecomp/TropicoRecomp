// SPDX-License-Identifier: MIT
//! The settings' graphics page, and the game screen's size.
//!
//! The game screen is the window's size (or the settings' own) divided by a scale: 1x, 1.5x, 2x,
//! 2.5x, 3x, 4x or 5x, as long as that leaves at least 640x480, shown as large as fits. The
//! interface takes the largest of the game's sizes that fits that screen.
//!
//! The resolution, the scale and the full screen are chosen in the settings menu: the page's
//! slider and box for them are hidden once it is built, and what is below the box moves up.
//!
//! The 3D mode's choice ('rend': hardware or software, which here means nothing) is the
//! filter's (nearest or linear): a group of two radio buttons, given a variable of the patch's to
//! show and set instead of the 3D mode's. When a button is chosen, the filter changes at the
//! page's handler of changes, and the handler is made to do nothing more.

use rc_hle::api::{Cpu, ld32, st8, st32};
use rc_platform::scale::Filter;
use rc_runtime::cpu::{EAX, EBP, ECX};
use rc_runtime::dispatch::on_point;
use rc_runtime::process::PATCH_VARS;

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
/// frame); the group's builder a button's text (in eax; the group's name and the button's number
/// are in its frame).
const GROUP_TITLE: u32 = 0x006d_51d7;
const P_NAME: i32 = -0x2c;
const OPTION_TEXT: u32 = 0x006d_656f;
const G_NAME: i32 = 0x0c;
const G_OPTION: i32 = -0x18;
/// The group (in the builder's frame) has been given the variable it shows and sets.
const GROUP_BOUND: u32 = 0x006d_66a1;
const G_GROUP: i32 = -0x14;
const G_VALUE: u32 = 0xc0;
/// The page's handler of changes compares the control's name (in its frame) with 'rend'.
const GROUP_CHANGED: u32 = 0x006d_2e52;
const H_NAME: i32 = -0x6c;

/// A control's text for the status line has just been looked up (in eax), for the group's
/// builder (which called from `HINT_CALLER`) for a button, or the page's (from
/// `PAGE_HINT_CALLERS`) for its other controls; the caller's frame is the builder's.
const OPTION_HINT: u32 = 0x006d_2129;
const HINT_CALLER: u32 = 0x006d_6609;
const PAGE_HINT_CALLERS: [u32; 3] = [0x006d_5298, 0x006d_5360, 0x006d_5375];

const RENDER: u32 = name(b"rend");
/// The resolution's slider, and the full screen's box.
const RESOLUTION: u32 = name(b"reso");
const FULL_SCREEN: u32 = name(b"full");
/// (This box is the scrolling's, but its texts are looked up here too.)
const REDUCED_SHIFTING: u32 = name(b"redu");

/// The filter as the group shows it: 0 nearest, 1 linear.
const VAR_FILTER: u32 = PATCH_VARS;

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

/// Hide the slider with the line above it, and the box, into whose place the rest moves up.
fn without_the_screen(page: u32) {
    let y_of = |w: u32| int(w + W_PLACE + 4);
    let mut all: Vec<u32> = children(page).filter(|&w| is_shown(w)).collect();
    all.sort_by_key(|&w| y_of(w));
    let named = |n: u32| all.iter().position(|&w| ld32(w + W_NAME) == n);
    let (Some(full), Some(slider)) = (named(FULL_SCREEN), named(RESOLUTION)) else {
        return;
    };
    for w in [all[full], all[slider], all[slider.saturating_sub(1)]] {
        st8(w + W_SHOWN, 0);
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

    fn group_title(c) {
        match ld32(local(c, P_NAME)) {
            RENDER => say(c, Text::Filter),
            REDUCED_SHIFTING => say(c, Text::NoEdgeScroll),
            _ => {}
        }
    }

    fn option_hint(c) {
        let ebp = c.r[EBP];
        let (builder, from) = (ld32(ebp), ld32(ebp + 4));
        let within = |offset: i32| ld32(builder.wrapping_add_signed(offset));
        if PAGE_HINT_CALLERS.contains(&from) {
            if within(P_NAME) == REDUCED_SHIFTING {
                say(c, Text::NoEdgeScrollHint);
            }
        } else if from == HINT_CALLER && within(G_NAME) == RENDER {
            let linear = within(G_OPTION) == 1;
            say(c, if linear { Text::LinearHint } else { Text::NearestHint });
        }
    }

    /// The first button: nearest; the second linear.
    fn option_text(c) {
        if ld32(local(c, G_NAME)) == RENDER {
            let linear = ld32(local(c, G_OPTION)) == 1;
            say(c, if linear { Text::Linear } else { Text::Nearest });
        }
    }

    /// (The filters only the settings menu offers all smooth the picture in some way.)
    fn group_bound(c) {
        if ld32(local(c, G_NAME)) == RENDER {
            let sharp = rc_platform::display_get().filter == Filter::Sharp;
            st32(VAR_FILTER, u32::from(!sharp));
            st32(ld32(local(c, G_GROUP)) + G_VALUE, VAR_FILTER);
        }
    }

    fn group_changed(c) {
        let name_at = local(c, H_NAME);
        if ld32(name_at) != RENDER {
            return;
        }
        st32(name_at, 0);
        let mut d = rc_platform::display_get();
        let linear = ld32(VAR_FILTER) == 1;
        if linear != (d.filter != Filter::Sharp) {
            d.filter = if linear { Filter::Smooth } else { Filter::Sharp };
            rc_platform::display(&d);
            rc_platform::display_store();
        }
    }
}

pub fn register() {
    hook(PAGE_LAY_OUT, page_lay_out);
    on_point(GROUP_TITLE, group_title);
    on_point(OPTION_HINT, option_hint);
    on_point(OPTION_TEXT, option_text);
    on_point(GROUP_BOUND, group_bound);
    on_point(GROUP_CHANGED, group_changed);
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
