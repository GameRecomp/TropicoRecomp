// SPDX-License-Identifier: MIT
//! The island preview of the scenario screen at any menu resolution.
//!
//! A scenario's preview is a 172 x 172 image of 16-bit values in its record (0 where there is no
//! island), made for the menus' own 640 x 480: the routine that draws it indexes the image by
//! screen pixel, so in a larger box it reads past the end of each row (the island drawn two or
//! three times side by side) and past the image (noise below). With a resolution of the user's
//! choosing the menus are that large too.
//!
//! At any other size the routine draws the preview at 640 x 480's scale into a buffer of its own,
//! and the patch scales that into the box, as the menus' art is scaled. See
//! docs/notes/tropico1-preview.md.

use rc_hle::api::{Global, arg};
use rc_runtime::cpu::{Cpu, ECX, EDX};
use rc_runtime::dispatch::hook;
use rc_runtime::mem::{ld8, ld16, ld32, st8, st16, st32};
use rc_runtime::vm::heap_alloc;

use super::{SCALE_X, SCALE_Y, ldf, original, stf};

/// The routine: the scenario's record in ecx, the box's x in edx and y, width and height on the
/// stack, in the virtual 3200 x 2400 screen.
const DRAW_PREVIEW: u32 = 0x0044_da90;
/// The image's place in the record.
const IMAGE: u32 = 0x4bc;
const IMAGE_PITCH: u32 = 0x158;
const IMAGE_SIZE: i32 = 172;

/// The screen buffer (an unaligned pointer) and its pitch in pixels (16-bit), whether the clip
/// rectangle is used and the rectangle, and whether the screen has 8 bits per pixel.
const SCREEN: u32 = 0x0060_c191;
const SCREEN_PITCH: u32 = 0x0060_c18c;
const CLIPPING: u32 = 0x0061_2fb8;
const CLIP_LEFT: u32 = 0x0060_bc3c;
const CLIP_RIGHT: u32 = 0x0060_bc08;
const CLIP_TOP: u32 = 0x0060_bc38;
const CLIP_BOTTOM: u32 = 0x0060_bc04;
const EIGHT_BIT: u32 = 0x005a_0f88;

/// The menus' own scale.
const MENU: f32 = 640.0 / 3200.0;

/// Virtual units in pixels as the game makes them (truncating).
fn px(v: i32, scale: f32) -> i32 {
    (f64::from(v) * f64::from(scale)) as i32
}

/// A picture in guest memory.
#[derive(Clone, Copy)]
struct Pixels {
    at: u32,
    pitch: i32,
    /// Bytes per pixel, 1 or 2.
    bpp: i32,
}

impl Pixels {
    fn address(self, x: i32, y: i32) -> u32 {
        self.at.wrapping_add_signed((y * self.pitch + x) * self.bpp)
    }

    /// Copies the pixel at (x, y) from `from`'s at (fx, fy).
    fn copy(self, (x, y): (i32, i32), from: Pixels, (fx, fy): (i32, i32)) {
        let (to, from) = (self.address(x, y), from.address(fx, fy));
        if self.bpp == 1 {
            st8(to, ld8(from));
        } else {
            st16(to, ld16(from));
        }
    }
}

/// The buffer the preview is drawn into and its size, kept.
static BUFFER: Global<(u32, u32)> = Global::new((0, 0));

fn buffer(need: u32) -> Option<u32> {
    let (at, size) = BUFFER.get();
    if need > *size {
        *at = heap_alloc(0, need, true);
        *size = if *at != 0 { need } else { 0 };
    }
    (*at != 0).then_some(*at)
}

unsafe extern "C" fn draw_preview(c: *mut Cpu) {
    let record = (*c).r[ECX];
    let (x, y) = ((*c).r[EDX] as i32, arg(&*c, 0) as i32);
    let (w, h) = (arg(&*c, 1) as i32, arg(&*c, 2) as i32);
    let (sx, sy) = (ldf(SCALE_X), ldf(SCALE_Y));
    let (sw, sh) = (px(w, MENU), px(h, MENU));
    let (dx, dy, dw, dh) = (px(x, sx), px(y, sy), px(w, sx), px(h, sy));
    let bpp = if ld32(EIGHT_BIT) != 0 { 1 } else { 2 };
    let fits = (1..=IMAGE_SIZE).contains(&sw) && (1..=IMAGE_SIZE).contains(&sh);
    let small = if record == 0 || (sx == MENU && sy == MENU) || !fits || dw <= 0 || dh <= 0 {
        None
    } else {
        buffer((sw * sh * bpp) as u32)
    };
    let Some(small) = small else {
        return original(c, DRAW_PREVIEW);
    };
    let (screen, pitch) = (ld32(SCREEN), ld16(SCREEN_PITCH));
    let clipping = ld32(CLIPPING);
    let src = Pixels {
        at: small,
        pitch: sw,
        bpp,
    };
    let dst = Pixels {
        at: screen,
        pitch: pitch.into(),
        bpp,
    };

    // The preview is blended with what is under it: the buffer starts as the box's background, at
    // the buffer's scale.
    for iy in 0..sh {
        for ix in 0..sw {
            src.copy((ix, iy), dst, (dx + ix * dw / sw, dy + iy * dh / sh));
        }
    }

    // The game draws it at 640 x 480's scale into the buffer: the screen is made the buffer,
    // placed so that the box's corner is its first pixel, without clipping.
    stf(SCALE_X, MENU);
    stf(SCALE_Y, MENU);
    st32(SCREEN, src.address(-px(x, MENU), -px(y, MENU)));
    st16(SCREEN_PITCH, sw as u16);
    st32(CLIPPING, 0);
    original(c, DRAW_PREVIEW);
    stf(SCALE_X, sx);
    stf(SCALE_Y, sy);
    st32(SCREEN, screen);
    st16(SCREEN_PITCH, pitch);
    st32(CLIPPING, clipping);

    // Then scaled into the box, where the image has island.
    let (mut left, mut right, mut top, mut bottom) = (dx, dx + dw - 1, dy, dy + dh - 1);
    if clipping != 0 {
        left = left.max(ld32(CLIP_LEFT) as i32);
        right = right.min(ld32(CLIP_RIGHT) as i32);
        top = top.max(ld32(CLIP_TOP) as i32);
        bottom = bottom.min(ld32(CLIP_BOTTOM) as i32);
    }
    for qy in top..=bottom {
        let iy = (qy - dy) * sh / dh;
        for qx in left..=right {
            let ix = (qx - dx) * sw / dw;
            if ld16(record + IMAGE + iy as u32 * IMAGE_PITCH + ix as u32 * 2) != 0 {
                dst.copy((qx, qy), src, (ix, iy));
            }
        }
    }
}

pub fn register() {
    hook(DRAW_PREVIEW, draw_preview);
}
