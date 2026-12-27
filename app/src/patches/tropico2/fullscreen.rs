// SPDX-License-Identifier: MIT
//! The Full Screen check box of the settings' graphics page is the host's full screen (the SDL
//! window, the page in a browser; always on Android, where the box stays ticked).
//!
//! The game's own windowed mode (the preference FullScreen of Tropico2.ini) fails here: with
//! FullScreen=0 the game stops at the start, unable to set its first screen mode. So the game
//! always stays in its full-screen mode, and the box shows the host's state instead:
//!
//! - the box (on the graphics page in the game, and on the settings page of the main menu) asks
//!   for the full screen when ticked and for a window when not; at those calls (known by their
//!   return addresses) the host's full screen, and its setting, follows the box, and the game
//!   changes nothing. The game's toggle of the two toggles the host's. Any other call for a
//!   window gets the game's full screen;
//! - where the pages read the preference to tick the box, it holds the host's state for that
//!   compare;
//! - the start-up reads the preference when it makes the game's window: it is made 1 first, so
//!   that a Tropico2.ini saved with FullScreen=0 starts as well.
//!
//! See docs/notes/tropico2-options.md.

use rc_hle::api::{Global, ld32, ret, st32};
use rc_runtime::clock;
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

/// The box's calls, by where they return to, and the toggle's.
const BOX_FULL: [u32; 2] = [0x006d_2fa3, 0x006d_c0ca];
const BOX_WINDOWED: [u32; 2] = [0x006d_2fb5, 0x006d_c0dc];
const TOGGLE_FULL: u32 = 0x0086_755e;
const TOGGLE_WINDOWED: u32 = 0x0086_756f;

/// The compares that tick the box, and the instructions after them.
const BOX_READ: [(u32, u32); 4] = [
    (0x006d_0601, 0x006d_0608),
    (0x006d_2fb7, 0x006d_2fbe),
    (0x006d_bbee, 0x006d_bbf5),
    (0x006d_c0de, 0x006d_c0e5),
];

/// What a click asked for and when, shown for a while: the page shows the box again right after
/// the click, before a browser has granted its full screen.
static ASKED: Global<Option<(bool, u64)>> = Global::new(None);
const ASKED_MS: u64 = 2000;

fn fullscreen_now() -> bool {
    match *ASKED.get() {
        _ if cfg!(target_os = "android") => true,
        Some((on, at)) if clock::peek_ms() - at < ASKED_MS => on,
        _ => rc_platform::display_get().fullscreen,
    }
}

fn host_fullscreen(on: bool) {
    if cfg!(target_os = "android") {
        return;
    }
    let mut d = rc_platform::display_get();
    d.fullscreen = on;
    rc_platform::display(&d);
    rc_platform::display_store();
    *ASKED.get() = Some((on, clock::peek_ms()));
}

guest_fns! {
    fn go_full(c) {
        let from = ld32(c.r[ESP]);
        if BOX_FULL.contains(&from) || from == TOGGLE_FULL {
            host_fullscreen(true);
            return ret(c, 1, 2);
        }
        original(c, GO_FULL);
    }

    fn go_windowed(c) {
        let from = ld32(c.r[ESP]);
        if BOX_WINDOWED.contains(&from) {
            host_fullscreen(false);
            return ret(c, 1, 2);
        }
        if from == TOGGLE_WINDOWED {
            host_fullscreen(!fullscreen_now());
            return ret(c, 1, 2);
        }
        // The game's full screen instead, which is called the same way.
        original(c, GO_FULL);
    }

    fn read_box(_c) {
        st32(FULLSCREEN, u32::from(fullscreen_now()));
    }

    /// The box is read, or the start-up is about to read.
    fn full(_c) {
        st32(FULLSCREEN, 1);
    }
}

pub fn register() {
    hook(GO_FULL, go_full);
    hook(GO_WINDOWED, go_windowed);
    for (read, done) in BOX_READ {
        on_point(read, read_box);
        on_point(done, full);
    }
    on_point(START_READ, full);
}
