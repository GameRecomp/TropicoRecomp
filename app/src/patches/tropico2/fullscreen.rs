// SPDX-License-Identifier: MIT
//! The full screen is the host's (the SDL window, the page in a browser; always on a phone).
//!
//! The game's own windowed mode (the preference FullScreen of Tropico2.ini) fails here: with
//! FullScreen=0 the game stops at the start, unable to set its first screen mode. So the game
//! always stays in its full-screen mode:
//!
//! - its toggle of the two toggles the host's full screen, and its setting, instead; any other
//!   call for a window gets the game's full screen (the check box for it is off the settings'
//!   graphics page: `resolution/pages.rs`);
//! - the start-up reads the preference when it makes the game's window: it is made 1 first, so
//!   that a Tropico2.ini saved with FullScreen=0 starts as well.
//!
//! See docs/notes/tropico2-options.md.

use rc_hle::api::{ld32, ret, st32};
use rc_runtime::cpu::ESP;
use rc_runtime::dispatch::on_point;

use super::{guest_fns, hook, original};

/// The preference's value.
const FULLSCREEN: u32 = 0x009b_7c24;
/// Go full screen (thiscall, two arguments it does not read), and go into a window (thiscall:
/// width and height, 0 for the current).
const GO_FULL: u32 = 0x008d_1130;
const GO_WINDOWED: u32 = 0x008d_11d0;
const START_READ: u32 = 0x008d_0d0d;

/// The toggle's calls, by where they return to.
const TOGGLE_FULL: u32 = 0x0086_755e;
const TOGGLE_WINDOWED: u32 = 0x0086_756f;

fn toggle() {
    if rc_platform::PHONE {
        return;
    }
    let mut d = rc_platform::display_get();
    d.fullscreen = !d.fullscreen;
    rc_platform::display(&d);
    rc_platform::display_store();
}

guest_fns! {
    fn go_full(c) {
        if ld32(c.r[ESP]) == TOGGLE_FULL {
            toggle();
            return ret(c, 1, 2);
        }
        original(c, GO_FULL);
    }

    fn go_windowed(c) {
        if ld32(c.r[ESP]) == TOGGLE_WINDOWED {
            toggle();
            return ret(c, 1, 2);
        }
        // The game's full screen instead, which is called the same way.
        original(c, GO_FULL);
    }

    fn start_read(_c) {
        st32(FULLSCREEN, 1);
    }
}

pub fn register() {
    hook(GO_FULL, go_full);
    hook(GO_WINDOWED, go_windowed);
    on_point(START_READ, start_read);
}
