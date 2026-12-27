// SPDX-License-Identifier: MIT
//! Rotated labels at any aspect ratio (a resolution of the user's choosing, `resolution.rs`): the
//! tabs of the options book and of the yearbook, and other text drawn turned on its side. Nothing
//! changes at 4:3.
//!
//! The rotated-text drawer (`DRAWER`) turns its box into pixels correctly and makes an image for
//! the text with width and height swapped. Then it has the text renderer lay the text out in that
//! image (the call at `RENDER`), passing the box as (0, 0, height, width) in virtual units. The
//! renderer turns a width into pixels with the x scale and a height with the y scale, so the
//! label's height, a length along the screen's y axis, is scaled as an x length (and its width as
//! a y length). At 4:3 the two scales are the same; away from it the text is laid out in a box of
//! the wrong size: at 16:9 a label hangs out of its tab, on a phone (20:9) or an ultrawide screen
//! (21:9) it is cut off.
//!
//! For a label turned on its side, those two arguments are given in the units the renderer reads
//! them in (height * ys / xs, width * xs / ys), so the box is the image's size in pixels at every
//! aspect. (The Tropico resolution patch, MIT, found the error and measured corrections for 16:9;
//! this removes the error instead.)

use rc_hle::api::Global;
use rc_runtime::cpu::{Cpu, ESP};
use rc_runtime::dispatch::{hook, on_point};
use rc_runtime::mem::{ld32, st32};

use super::{SCALE_X, SCALE_Y, ldf, original};

const DRAWER: u32 = 0x0045_26d0;
/// The call to the text renderer.
const RENDER: u32 = 0x0045_0f8f;

/// The drawer's rotation, its 17th argument: 1 and 3 turn the text on its side.
const ARG_ROTATION: u32 = 4 * 17;

/// The current drawing turns its text on its side.
static SIDEWAYS: Global<bool> = Global::new(false);

unsafe extern "C" fn drawer(c: *mut Cpu) {
    let rotation = ld32((*c).r[ESP] + ARG_ROTATION);
    let outer = std::mem::replace(SIDEWAYS.get(), matches!(rotation, 1 | 3));
    original(c, DRAWER);
    *SIDEWAYS.get() = outer;
}

/// At the call: the renderer's arguments from esp, its box's width (the label's height) the fifth
/// and height the sixth.
unsafe extern "C" fn render(c: *mut Cpu) {
    let (xs, ys) = (ldf(SCALE_X), ldf(SCALE_Y));
    if !*SIDEWAYS.get() || xs == ys || xs <= 0.0 || ys <= 0.0 {
        return;
    }
    let scale = |a: u32, k: f32| {
        let v = ld32(a) as i32 as f32 * k;
        let rounded = if v < 0.0 { v - 0.5 } else { v + 0.5 };
        st32(a, rounded as i32 as u32);
    };
    let esp = (*c).r[ESP];
    scale(esp + 16, ys / xs);
    scale(esp + 20, xs / ys);
}

pub fn register() {
    hook(DRAWER, drawer);
    on_point(RENDER, render);
}
