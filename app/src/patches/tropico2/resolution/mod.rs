// SPDX-License-Identifier: MIT
//! Widescreen and the window's size: the game screen as large as the window (or the chosen
//! resolution) divided by a scale, the interface at the largest of the game's sizes that fits
//! it, or that part of it the settings give the interface.
//!
//! The game offers five screen sizes (640x480 to 1600x1200) and has its interface drawn for
//! each: the art of a size and where every piece goes. The interface keeps its size; the screen
//! around it grows: the world fills the screen, the HUD's bar is drawn across the whole width
//! (its right part at the right edge, its middle repeated) and at the bottom, and dialogs in the
//! middle.
//!
//! - The game turns its screen-size setting (0 to 4) into a width and a height by two functions.
//!   Wrapped, they give the size wanted, or (for a window lower than the size's own) the size's
//!   own height at the wanted shape. DirectDraw offers those modes beside its own. The menus are
//!   640x480 by other means and stay so.
//! - The game looks a size up in the display modes it listed at the start (and, finding none,
//!   steps down through the smaller sizes, at the smallest for ever), so DirectDraw lists them
//!   from the start, and the lookup finds them whatever the size wanted is now.
//! - The HUD's and the world's part of the game screen: [`hud`].
//! - Dialogs in the middle, and the pointer over what is drawn elsewhere: [`dialogs`].
//! - The strategic map as large as fits: [`chart`].
//! - The settings' graphics page has no resolution, full screen and 3D mode; the settings menu
//!   has the first two and the filter: [`pages`].
//!
//! The settings' resolution gives the size wanted: a size, the window's or the screen's,
//! following it, or none for the game's own; `game_scale` the scale and `filter` the filter. What
//! the game does at each place is in docs/notes/tropico2-resolution.md.

mod chart;
mod dialogs;
mod hud;
mod pages;
mod sizes;
mod split;

use rc_hle::api::{Cpu, Global, arg, ld32, ret, st32};
use rc_hle::ddraw::{rc_ddraw_add_mode, rc_ddraw_mode};
use rc_hle::user32::input;
use rc_runtime::clock::peek_ms;

use super::{call, call_method, guest_fns, hook, original, preserving};
use sizes::{SIZE_SETTING, STOCK, changed, setting, size_of};

pub use dialogs::{drawn_by, is_open_hud, on_hud, pointer};
pub use hud::{Rows, place};

/// The setting's width and height (cdecl, the setting as their argument).
const WIDTH_OF: u32 = 0x0086_7480;
const HEIGHT_OF: u32 = 0x0086_74e0;
/// Looks a size up among the display modes listed at the start (thiscall: the list's kind, 1 for
/// full screen; the bits per pixel, the width and the height).
const MODE_LISTED: u32 = 0x008b_91e0;

/// The current screen (cdecl, no arguments: the main menu's or the game's), and its method that
/// changes to a size (thiscall: the size, and whether to save it). It lays the game screen out
/// anew only when the size changed.
const SCREEN_NOW: u32 = 0x006c_f0e0;
const SET_SIZE: u32 = 0x70;

/// The window is looked at this often, and followed when it has kept a size this long.
const LOOK_MS: u64 = 100;
const SETTLED_MS: u64 = 500;

guest_fns! {
    fn width_of(c) {
        match arg(c, 0) as usize {
            slot @ 0..=4 => ret(c, size_of(slot).0, 0),
            _ => original(c, WIDTH_OF),
        }
    }

    fn height_of(c) {
        match arg(c, 0) as usize {
            slot @ 0..=4 => ret(c, size_of(slot).1, 0),
            _ => original(c, HEIGHT_OF),
        }
    }

    /// Any size's width at the shape in effect is there, since DirectDraw takes any mode.
    fn mode_listed(c) {
        let asked = (arg(c, 2), arg(c, 3));
        if (0..STOCK.len()).any(|slot| changed(slot) && size_of(slot) == asked) {
            return ret(c, 1, 4);
        }
        original(c, MODE_LISTED);
    }

    /// From the message loop: when the window has kept another size for half a second, the game
    /// screen follows it (and its interface size, and the scale if it no longer fits); so it
    /// does when the settings menu has changed the resolution or the interface's size. An open
    /// dialog is waited for. Outside the game screen (the
    /// menus), the size setting is kept at the interface size for the game screen.
    fn watch_window(c) {
        let watch = WATCH.get();
        let now = peek_ms();
        if !pages::wide() || now - watch.last_look < LOOK_MS {
            return;
        }
        watch.last_look = now;
        let Some(shape) = pages::shape_now() else {
            watch.pending = None;
            return;
        };
        let wanted = (shape, pages::interface());
        if let Some(slot) = setting() {
            let fitting = sizes::slot_for(shape, wanted.1);
            if mode() != size_of(slot) && sizes::CHANGING_TO.get().is_none() && slot != fitting {
                st32(SIZE_SETTING, fitting as u32);
            }
        }
        if (*sizes::WANTED.get(), *sizes::INTERFACE.get()) == (Some(shape), wanted.1) {
            watch.pending = None;
            return;
        }
        match watch.pending {
            Some((pending, since)) if pending == wanted => {
                // Not under an open dialog (the log, the game's menu): the game changes the art of
                // its whole interface with the size, and lays out only the game screen anew.
                if now - since >= SETTLED_MS && !dialogs::is_one_open() {
                    watch.pending = None;
                    reshape(c, Some(shape));
                }
            }
            _ => watch.pending = Some((wanted, now)),
        }
    }
}

/// A game screen's size, and the interface's in per cent of the largest.
type Wanted = ((u32, u32), u32);

struct Watch {
    last_look: u64,
    /// What is asked for, and since when.
    pending: Option<(Wanted, u64)>,
}

static WATCH: Global<Watch> = Global::new(Watch {
    last_look: 0,
    pending: None,
});

/// The display mode.
fn mode() -> (u32, u32) {
    let (mut w, mut h) = (0, 0);
    rc_ddraw_mode(&mut w, &mut h);
    (w, h)
}

/// Take a game screen of this size (`None` for the game's own) and with it its interface size;
/// while the game screen is shown, change to them. The game's method lays the screen out anew
/// only for another size, so the setting says another one until it is called.
fn reshape(c: &mut Cpu, shape: Option<(u32, u32)>) {
    let slot = setting();
    let mode = mode();
    let showing = slot.is_some_and(|s| mode == size_of(s));
    let interface = pages::interface();
    *sizes::WANTED.get() = shape;
    *sizes::INTERFACE.get() = interface;
    let Some(slot) = slot else {
        return;
    };
    let to = shape.map_or(slot, |s| sizes::slot_for(s, interface));
    let ((w, h), (iw, ih)) = (size_of(to), STOCK[to]);
    rc_runtime::log::event(&format!(
        "widescreen: the game screen at {w}x{h} (the interface at {iw}x{ih})"
    ));
    if !showing {
        st32(SIZE_SETTING, to as u32);
        return;
    }
    if to == slot && mode == size_of(to) {
        return;
    }
    hud::unarrange();
    preserving(c, |c| {
        let screen = call(c, SCREEN_NOW, &[]);
        if screen == 0 {
            return;
        }
        st32(SIZE_SETTING, u32::from(to == 0));
        *sizes::CHANGING_TO.get() = Some(to);
        call_method(c, screen, SET_SIZE, &[to as u32, 0]);
        *sizes::CHANGING_TO.get() = None;
        if ld32(SIZE_SETTING) != to as u32 {
            st32(SIZE_SETTING, slot as u32); // it failed: still that size
        }
    });
}

pub fn register() {
    *sizes::WANTED.get() = pages::shape_now();
    *sizes::INTERFACE.get() = pages::interface();
    for slot in (0..STOCK.len()).filter(|&s| changed(s)) {
        let (w, h) = size_of(slot);
        rc_ddraw_add_mode(w, h);
    }
    hook(WIDTH_OF, width_of);
    hook(HEIGHT_OF, height_of);
    hook(MODE_LISTED, mode_listed);
    hud::register();
    dialogs::register();
    pages::register();
    input::add_pump_hook(watch_window);
    if changed(2) || changed(4) {
        let ((w, h), (lw, lh)) = (size_of(2), size_of(4));
        let following = if pages::follows() {
            ", following the window"
        } else {
            ""
        };
        eprintln!(
            "widescreen: the game screen at {w}x{h} (at the interface size 1024x768; {lw}x{lh} \
             at 1600x1200){following}"
        );
    }
}
