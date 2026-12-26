// SPDX-License-Identifier: MIT
//! High-level emulation of what the games import, one module per DLL.

#[macro_use]
pub mod api;
mod host;

pub mod ddraw;
pub mod frames;
pub mod gdi32;
pub mod kernel32;
pub mod mss32;
pub mod user32;
pub mod winmm;

pub use rc_runtime as runtime;

/// Make every DLL's functions available to the program.
pub fn rc_hle_all() {
    winmm::rc_hle_winmm();
    mss32::rc_hle_mss32();
    ddraw::rc_hle_ddraw();
    kernel32::rc_hle_kernel32();
    user32::rc_hle_user32();
    gdi32::rc_hle_gdi32();
}
