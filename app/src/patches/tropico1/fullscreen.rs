// SPDX-License-Identifier: MIT
//! The options page's full screen check box opens the settings menu ("Recomp Options"; the full
//! screen is a setting there), and the game's own windowed mode stays off.
//!
//! That mode (a flag in its video settings: 1 windowed) draws through a different path that this
//! runtime does not need, and about twenty places in the game read the flag; a settings file with
//! it set even makes the game skip its whole video set-up at start. So the game always sees 0:
//!
//! - at `BOX_READ` the page has just read the flag (into edx) to tick the box: it never is;
//! - a click on the box asks the routine that applies video settings for a full screen, from the
//!   call that returns to `BOX_CLICK_RETURN`: the menu is opened, and the routine asked for the
//!   value in effect, so that the game changes nothing; the page is then built again, the box not
//!   ticked;
//! - at `START_READ` the start-up reads the flag from the settings file: a file saved by a
//!   version that let the game go windowed has 1 there, which would make the game skip its video
//!   set-up; it is made 0 first.
//!
//! The box's place is given by `options.rs`, its texts by `scroll.rs`. Registered after the other
//! patches: it wraps a function `resolution.rs` wraps too.

use rc_hle::api::Global;
use rc_runtime::cpu::{Cpu, EDX, ESP};
use rc_runtime::dispatch::{hook, on_point};
use rc_runtime::mem::{ld32, st32};

use super::{APPLY_VIDEO, Next, SETTINGS, next_or_original};

const VS_WINDOWED: u32 = 0x1c;
const BOX_READ: u32 = 0x0049_1127;
const START_READ: u32 = 0x0047_c375;
const BOX_CLICK_RETURN: u32 = 0x0049_0667;

static NEXT_APPLY: Next = Global::new(None);

unsafe extern "C" fn box_read(c: *mut Cpu) {
    (*c).r[EDX] = 1;
}

unsafe extern "C" fn start_read(_: *mut Cpu) {
    let settings = ld32(SETTINGS);
    if settings != 0 {
        st32(settings + VS_WINDOWED, 0);
    }
}

unsafe extern "C" fn apply_video(c: *mut Cpu) {
    let esp = (*c).r[ESP];
    if ld32(esp) == BOX_CLICK_RETURN {
        rc_platform::request_menu();
        let settings = ld32(SETTINGS);
        let in_effect = if settings != 0 {
            ld32(settings + VS_WINDOWED)
        } else {
            0
        };
        st32(esp + 12, in_effect);
    }
    next_or_original(c, &NEXT_APPLY, APPLY_VIDEO);
}

pub fn register() {
    on_point(BOX_READ, box_read);
    on_point(START_READ, start_read);
    *NEXT_APPLY.get() = hook(APPLY_VIDEO, apply_video);
}
