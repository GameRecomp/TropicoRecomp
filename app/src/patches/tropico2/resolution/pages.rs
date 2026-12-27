// SPDX-License-Identifier: MIT
//! The settings' pages: the scale and its filter.
//!
//! The game screen is the window's size (or the settings' own) divided by a scale: 1x, 1.5x, 2x,
//! 2.5x, 3x, 4x or 5x, those that leave at least 640x480, shown as large as fits. The interface
//! takes the largest of the game's sizes that fits that screen. The resolution's slider becomes
//! the scale's, the 3D mode's choice the filter's (nearest or linear).
//!
//! The slider has five stops (pin windows at fixed places, its track drawn with five notches);
//! it offers at most five scales, spread over them, and a stop between them takes the nearest
//! scale. The page keeps the slider's value, which the game takes for the interface size. The
//! patch gives the slider the stop of the scale in effect, and where the game takes it, changes
//! to the scale itself and leaves the game the size in effect, so that it changes nothing more;
//! then the stop is shown again.
//!
//! The 3D mode's choice ('rend': hardware or software, which here means nothing) is a group of
//! two radio buttons, given a variable of the patch's to show and set instead of the 3D mode's.
//! When a button is chosen, the filter changes at the page's handler of changes, and the handler
//! is made to do nothing more.

use rc_hle::api::{Cpu, Global, cstr, ld32, st32};
use rc_platform::scale::Filter;
use rc_runtime::cpu::{EAX, EBP};
use rc_runtime::dispatch::on_point;
use rc_runtime::process::PATCH_VARS;

use super::super::lang::{Text, guest_string, guest_text};
use super::super::{guest_fns, local, name};
use super::reshape;
use super::sizes::{SIZE_SETTING, height_in_shape};

/// Where the graphics page (in the game) has set its slider's value from the size in effect (the
/// page in eax), where it takes the value to change to that size, and where it has, keeping the
/// size in effect there and about to show it (the page in the frame); and the main menu's
/// settings page the same.
const GAME_PAGE_SET: u32 = 0x006d_0629;
const GAME_PAGE_TAKE: u32 = 0x006d_2c98;
const GAME_PAGE_TAKEN: u32 = 0x006d_2cd5;
const GAME_PAGE_AT: i32 = -0x1e8;
const GAME_PAGE_VALUE: u32 = 0x89c;
const MENU_PAGE_SET: u32 = 0x006d_bbde;
const MENU_PAGE_TAKE: u32 = 0x006d_bfa4;
const MENU_PAGE_TAKEN: u32 = 0x006d_bfd2;
const MENU_PAGE_AT: i32 = -0x6c;
const MENU_PAGE_VALUE: u32 = 0x2b8;

/// The slider's value text, under it: the game has just looked it up (in eax) among the texts of
/// the options, by the slider's stop.
const LABEL_TEXT: u32 = 0x006d_9adc;
const OWN_LABELS: [&[u8]; 5] = [
    b"640x480",
    b"800x600",
    b"1024x768",
    b"1280x1024",
    b"1600x1200",
];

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
const RESOLUTION: u32 = name(b"reso");
/// (This box is the scrolling's, but its texts are looked up here too.)
const REDUCED_SHIFTING: u32 = name(b"redu");

/// The filter as the group shows it: 0 nearest, 1 linear.
const VAR_FILTER: u32 = PATCH_VARS;

/// The scales, in tenths.
const SCALES: [u32; 7] = [10, 15, 20, 25, 30, 40, 50];
/// The slider's stops, and the scales left out first when more fit.
const STOPS: usize = 5;
const LEFT_OUT: [u32; 2] = [15, 25];

/// The slider's texts, in guest memory, made when shown.
static LABELS: Global<[u32; STOPS]> = Global::new([0; STOPS]);

pub fn forget_labels() {
    *LABELS.get() = [0; STOPS];
}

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

/// A scale the slider offers, and its stop.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Offer {
    scale: u32,
    stop: u32,
}

/// The scales that leave at least the smallest size of a window or screen (a shape narrower
/// than 4:3 counts as 4:3), spread over the stops.
fn offers(base: Option<(u32, u32)>) -> Vec<Offer> {
    let fits = |scale: u32| {
        base.is_some_and(|(w, h)| {
            let (sw, sh) = scaled((w, height_in_shape((w, h))), scale);
            sw >= 640 && sh >= 480
        })
    };
    let mut scales: Vec<u32> = SCALES.into_iter().filter(|&s| fits(s)).collect();
    if scales.is_empty() {
        scales.push(10);
    }
    for out in LEFT_OUT {
        if scales.len() > STOPS {
            scales.retain(|&s| s != out);
        }
    }
    let last = scales.len() as u32 - 1;
    let stop = |k: u32| (k * (STOPS as u32 - 1) + last / 2).checked_div(last);
    let offers = scales.into_iter().zip(0..).map(|(scale, k)| Offer {
        scale,
        stop: stop(k).unwrap_or(0),
    });
    offers.collect()
}

/// The scale in effect: the one chosen, or the largest offered below it.
fn in_effect(offers: &[Offer], chosen: u32) -> Offer {
    let fitting = offers.iter().rev().find(|o| o.scale <= chosen);
    *fitting.unwrap_or(&offers[0])
}

fn offer_now() -> Offer {
    let chosen = rc_platform::display_get().game_scale.max(10) as u32;
    in_effect(&offers(base_size()), chosen)
}

/// The game screen wanted; `None` for the game's own.
pub fn shape_now() -> Option<(u32, u32)> {
    let base = base_size().filter(|_| wide())?;
    Some(scaled(base, offer_now().scale))
}

/// Keep a scale chosen on the page in the settings. The picture is then shown as large as fits
/// (a whole-number scale of the settings' would show it at that).
fn choose(scale: u32) {
    let mut d = rc_platform::display_get();
    d.game_scale = scale as i32;
    d.scale = 0;
    rc_platform::display(&d);
    rc_platform::display_store();
}

fn page_set(value_at: u32) {
    if wide() {
        st32(value_at, offer_now().stop);
        forget_labels();
    }
}

/// The stop to show once the game has taken the value.
static TAKEN: Global<Option<u32>> = Global::new(None);

fn page_take(c: &mut Cpu, value_at: u32) {
    if !wide() {
        return;
    }
    let value = ld32(value_at) as i32;
    let offers = offers(base_size());
    let nearest = offers.iter().min_by_key(|o| (o.stop as i32 - value).abs());
    let Some(&Offer { scale, stop }) = nearest else {
        return;
    };
    *TAKEN.get() = Some(stop);
    if scale != offer_now().scale {
        choose(scale);
        reshape(c, shape_now());
    }
    // The game changes to the size in effect: nothing.
    st32(value_at, ld32(SIZE_SETTING));
}

fn page_taken(value_at: u32) {
    if let Some(stop) = TAKEN.get().take() {
        st32(value_at, stop);
    }
}

fn game_page_value(c: &Cpu) -> u32 {
    ld32(local(c, GAME_PAGE_AT)) + GAME_PAGE_VALUE
}

fn menu_page_value(c: &Cpu) -> u32 {
    ld32(local(c, MENU_PAGE_AT)) + MENU_PAGE_VALUE
}

/// Give the game another text than the one it has just looked up.
fn say(c: &mut Cpu, text: Text) {
    let text = guest_text(text);
    if text != 0 {
        c.r[EAX] = text;
    }
}

/// "1.5x (1280x720)": a scale and the game screen's size at it.
fn label((w, h): (u32, u32), scale: u32) -> String {
    let (w, h) = scaled((w, h), scale);
    let times = f64::from(scale) / 10.0;
    format!("{times}x ({}x{h})", w & !3)
}

guest_fns! {
    fn game_page_set(c) {
        page_set(c.r[EAX] + GAME_PAGE_VALUE);
    }

    fn game_page_take(c) {
        let at = game_page_value(c);
        page_take(c, at);
    }

    fn game_page_taken(c) {
        page_taken(game_page_value(c));
    }

    fn menu_page_set(c) {
        page_set(c.r[EAX] + MENU_PAGE_VALUE);
    }

    fn menu_page_take(c) {
        let at = menu_page_value(c);
        page_take(c, at);
    }

    fn menu_page_taken(c) {
        page_taken(menu_page_value(c));
    }

    /// The game's own text, a size, becomes the scale at that stop.
    fn label_text(c) {
        let Some(base) = base_size().filter(|_| wide()) else {
            return;
        };
        let text = cstr(c.r[EAX]).unwrap_or_default();
        let Some(stop) = OWN_LABELS.iter().position(|&l| l == text) else {
            return;
        };
        let Some(offer) = offers(Some(base)).into_iter().find(|o| o.stop == stop as u32) else {
            return;
        };
        let made = &mut LABELS.get()[stop];
        if *made == 0 {
            *made = guest_string(&label(base, offer.scale));
        }
        if *made != 0 {
            c.r[EAX] = *made;
        }
    }

    fn group_title(c) {
        match ld32(local(c, P_NAME)) {
            RENDER => say(c, Text::Filter),
            RESOLUTION if wide() => say(c, Text::Scale),
            REDUCED_SHIFTING => say(c, Text::NoEdgeScroll),
            _ => {}
        }
    }

    fn option_hint(c) {
        let ebp = c.r[EBP];
        let (builder, from) = (ld32(ebp), ld32(ebp + 4));
        let within = |offset: i32| ld32(builder.wrapping_add_signed(offset));
        if PAGE_HINT_CALLERS.contains(&from) {
            match within(P_NAME) {
                REDUCED_SHIFTING => say(c, Text::NoEdgeScrollHint),
                RESOLUTION if wide() => say(c, Text::ScaleHint),
                _ => {}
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
    on_point(LABEL_TEXT, label_text);
    on_point(GROUP_TITLE, group_title);
    on_point(OPTION_HINT, option_hint);
    on_point(OPTION_TEXT, option_text);
    on_point(GROUP_BOUND, group_bound);
    on_point(GROUP_CHANGED, group_changed);
    on_point(GAME_PAGE_SET, game_page_set);
    on_point(GAME_PAGE_TAKE, game_page_take);
    on_point(GAME_PAGE_TAKEN, game_page_taken);
    on_point(MENU_PAGE_SET, menu_page_set);
    on_point(MENU_PAGE_TAKE, menu_page_take);
    on_point(MENU_PAGE_TAKEN, menu_page_taken);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(w: u32, h: u32) -> Vec<(u32, u32)> {
        let offers = offers(Some((w, h))).into_iter();
        offers.map(|o| (o.scale, o.stop)).collect()
    }

    #[test]
    fn scales_offered() {
        assert_eq!(at(1920, 1080), [(10, 0), (15, 2), (20, 4)]);
        assert_eq!(
            at(2560, 1440),
            [(10, 0), (15, 1), (20, 2), (25, 3), (30, 4)]
        );
        assert_eq!(
            at(3840, 2160),
            [(10, 0), (20, 1), (25, 2), (30, 3), (40, 4)]
        );
        assert_eq!(at(640, 480), [(10, 0)]);
        assert_eq!(at(320, 200), [(10, 0)]);
    }

    #[test]
    fn a_scale_that_does_not_fit() {
        let offers = offers(Some((1920, 1080)));
        assert_eq!(in_effect(&offers, 40).scale, 20);
        assert_eq!(in_effect(&offers, 18).scale, 15);
    }

    #[test]
    fn labels() {
        assert_eq!(label((1920, 1080), 15), "1.5x (1280x720)");
        assert_eq!(label((2560, 1440), 30), "3x (852x480)");
    }
}
