// SPDX-License-Identifier: MIT
//! The options page without the settings that do nothing here or are in the settings menu
//! (docs/notes/tropico1-options.md has how this was found).
//!
//! The page (in the game's menu, and in the setup screen of the main menu) offers settings that
//! only make sense on a PC of the time: the 3D mode (Direct3D is not offered, so only software
//! works), the colour depth (every frame is converted to 32 bits for the host), the sound quality
//! (the mixer resamples either way) and the reduction of "graphics shifting" (a fix for some 3D
//! cards). The resolution and the full screen are chosen in the settings menu. Their widgets are
//! taken off the page and the check boxes below them moved up into the space; the full screen's
//! opens the settings menu instead (`fullscreen.rs`).
//!
//! A widget is known by the text number of its tooltip, a 16-bit field.

use rc_hle::api::{Global, arg};
use rc_runtime::cpu::Cpu;
use rc_runtime::dispatch::hook;
use rc_runtime::mem::{ld16, st16};

use super::{ADD_WIDGET, W_NUMBER, W_RECT, W_RECT_COPY, original};

const W_TOOLTIP: u32 = 0x32;

/// Tooltips of the widgets taken off the page: the resolution's slider, the 3D mode's two
/// buttons, the colour depth's two and the sound quality's two. A row has its label in a widget
/// of its own without a tooltip, added just before the others at the same height: it goes too. (A
/// check box draws its own label.)
const REMOVED: [u16; 7] = [2843, 2846, 2848, 2851, 2853, 3207, 3209];

/// The number of the label that gives the slider's value, added after it.
const RESOLUTION_VALUE: u16 = 0x1ea5;

/// The check boxes by their tooltips, and their new heights on the page. On the left the automatic
/// yearbook, setup videos, full screen (now the settings menu) and graphics shifting (now edge
/// scrolling; it is higher than the others, for two lines, and so the last), on the right auto
/// save, grid and clouds.
const BOXES: [(u16, u16); 7] = [
    (2865, ROW),
    (3204, ROW + PITCH),
    (2855, ROW + 2 * PITCH),
    (3212, ROW + 3 * PITCH),
    (2863, ROW),
    (2857, ROW + PITCH),
    (2859, ROW + 2 * PITCH),
];
const ROW: u16 = 0x021c;
const PITCH: u16 = 0x64;

/// Off the page: neither drawn nor under the mouse.
const OFF_PAGE: u16 = 0x7000;

fn take_off(w: u32) {
    st16(w + W_RECT, OFF_PAGE);
    st16(w + W_RECT_COPY, OFF_PAGE);
}

fn y_of(w: u32) -> u16 {
    ld16(w + W_RECT + 2)
}

/// The last widget added without a tooltip: maybe a row's label.
static LAST_LABEL: Global<u32> = Global::new(0);

unsafe extern "C" fn add_widget(c: *mut Cpu) {
    let w = arg(&*c, 0);
    let tooltip = ld16(w + W_TOOLTIP);
    if ld16(w + W_NUMBER) == RESOLUTION_VALUE {
        take_off(w);
    } else if tooltip == 0 {
        *LAST_LABEL.get() = w;
    } else if REMOVED.contains(&tooltip) {
        let label = *LAST_LABEL.get();
        if label != 0 && y_of(label) == y_of(w) {
            take_off(label);
        }
        take_off(w);
    } else if let Some(&(_, y)) = BOXES.iter().find(|b| b.0 == tooltip) {
        for rect in [w + W_RECT, w + W_RECT_COPY] {
            st16(rect + 2, y);
        }
    }
    original(c, ADD_WIDGET);
}

pub fn register() {
    hook(ADD_WIDGET, add_widget);
}
