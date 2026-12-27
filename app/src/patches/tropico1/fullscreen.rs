// SPDX-License-Identifier: MIT
//! The full screen check box of the options page is the host's full screen (the setting
//! `fullscreen`: the window, the page in a browser; always on Android, where the box stays
//! ticked).
//!
//! The game's own windowed mode (a flag in its video settings: 1 windowed) draws through a
//! different path that this runtime does not need, and about twenty places in the game read the
//! flag; a settings file with it set even makes the game skip its whole video set-up at start. So
//! the game always sees 0, and the box shows the host's state instead:
//!
//! - at `BOX_READ` the page has just read the flag (into edx) to tick the box: edx is made the
//!   host's state;
//! - a click on the box asks the routine that applies video settings for "windowed" when the box
//!   is no longer ticked, from the call that returns to `BOX_CLICK_RETURN`: the host's full
//!   screen (and the stored setting) follows the box, and the routine is asked for the value in
//!   effect, so that the game changes nothing; the page is then built again and shows the host's
//!   state (on Android: ticked again);
//! - at `START_READ` the start-up reads the flag from the settings file: a file saved by a
//!   version that let the game go windowed has 1 there, which would make the game skip its video
//!   set-up; it is made 0 first.
//!
//! Registered after the other patches: it wraps a function `resolution.rs` wraps too.

use rc_hle::api::Global;
use rc_runtime::clock::peek_ms;
use rc_runtime::cpu::{Cpu, EDX, ESP};
use rc_runtime::dispatch::{hook, on_point};
use rc_runtime::mem::{ld32, st32};

use super::{APPLY_VIDEO, Next, SETTINGS, next_or_original};

const VS_WINDOWED: u32 = 0x1c;
const BOX_READ: u32 = 0x0049_1127;
const START_READ: u32 = 0x0047_c375;
const BOX_CLICK_RETURN: u32 = 0x0049_0667;

const ANDROID: bool = cfg!(target_os = "android");

static NEXT_APPLY: Next = Global::new(None);

/// What a click asked for and when, shown for a while: the page is rebuilt right after the click,
/// before a browser has granted its full screen.
static WANTED: Global<Option<(bool, u64)>> = Global::new(None);

fn fullscreen_now() -> bool {
    match *WANTED.get() {
        _ if ANDROID => true,
        Some((on, at)) if peek_ms() - at < 2000 => on,
        _ => rc_platform::display_get().fullscreen,
    }
}

unsafe extern "C" fn box_read(c: *mut Cpu) {
    (*c).r[EDX] = u32::from(!fullscreen_now());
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
        // The box's new state: the game asks for "windowed" when it is no longer ticked.
        let on = ld32(esp + 12) == 0;
        if !ANDROID {
            let mut d = rc_platform::display_get();
            d.fullscreen = on;
            rc_platform::display(&d);
            rc_platform::display_store();
            *WANTED.get() = Some((on, peek_ms()));
        }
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
