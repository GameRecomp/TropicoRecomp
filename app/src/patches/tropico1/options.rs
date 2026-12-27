// SPDX-License-Identifier: MIT
//! The options page without the settings that do nothing here (docs/notes/tropico1-options.md
//! has how this was found).
//!
//! The page (in the game's menu, and in the setup screen of the main menu) offers settings that
//! only make sense on a PC of the time: the 3D mode (Direct3D is not offered, so only software
//! works), the colour depth (every frame is converted to 32 bits for the host), the sound quality
//! (the mixer resamples either way) and the reduction of "graphics shifting" (a fix for some 3D
//! cards). Their widgets are taken off the page and the rows of check boxes below them moved up
//! into the space.
//!
//! A widget is known by the text number of its tooltip, a 16-bit field.

use rc_hle::api::{Global, arg};
use rc_runtime::cpu::Cpu;
use rc_runtime::dispatch::hook;
use rc_runtime::mem::{ld16, st16};

use super::{ADD_WIDGET, W_RECT, W_RECT_COPY, original};

const W_TOOLTIP: u32 = 0x32;

/// Tooltips of the widgets taken off the page: the 3D mode's two buttons, the colour depth's two
/// and the sound quality's two. A row of buttons has its label in a widget of its own without a
/// tooltip, added just before the buttons at the same height: it goes too. (A check box draws its
/// own label.)
const REMOVED: [u16; 6] = [2846, 2848, 2851, 2853, 3207, 3209];

/// Tooltips of the check boxes below them: full screen, auto save, automatic yearbook, grid,
/// setup videos, clouds, graphics shifting (now edge scrolling).
const MOVED: [u16; 7] = [2855, 2863, 2865, 2857, 3204, 2859, 3212];

/// How far they move up: from the first check box row to where the 3D mode's row was.
const MOVE_UP: u16 = 0x03f2 - 0x0294;

/// Off the page: neither drawn nor under the mouse.
const OFF_PAGE: u16 = 0x7000;

fn take_off(w: u32) {
    st16(w + W_RECT, OFF_PAGE);
    st16(w + W_RECT_COPY, OFF_PAGE);
}

fn move_up(w: u32) {
    for y in [w + W_RECT + 2, w + W_RECT_COPY + 2] {
        st16(y, ld16(y).wrapping_sub(MOVE_UP));
    }
}

fn y_of(w: u32) -> u16 {
    ld16(w + W_RECT + 2)
}

/// The last widget added without a tooltip: maybe a row's label.
static LAST_LABEL: Global<u32> = Global::new(0);

unsafe extern "C" fn add_widget(c: *mut Cpu) {
    let w = arg(&*c, 0);
    let tooltip = ld16(w + W_TOOLTIP);
    if tooltip == 0 {
        *LAST_LABEL.get() = w;
    } else if REMOVED.contains(&tooltip) {
        let label = *LAST_LABEL.get();
        if label != 0 && y_of(label) == y_of(w) {
            take_off(label);
        }
        take_off(w);
    } else if MOVED.contains(&tooltip) {
        move_up(w);
    }
    original(c, ADD_WIDGET);
}

pub fn register() {
    hook(ADD_WIDGET, add_widget);
}
