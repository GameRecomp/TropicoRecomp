// SPDX-License-Identifier: MIT
//! Tropico's patches, each a file of its own.

mod art;
mod artgen;
mod bugs;
mod fullscreen;
mod ground;
mod interface;
mod lang;
mod later;
mod options;
mod preview;
mod resolution;
mod scroll;
mod shade;
mod sprite;
mod textedit;
mod tiles;
mod vtext;

use rc_hle::api::Global;
use rc_runtime::cpu::Cpu;
use rc_runtime::dispatch::{self, GuestFn};
use rc_runtime::log::fatal;
use rc_runtime::mem;

/// Before the executable is loaded. The order matters where two patches wrap the same function:
/// the later one's wrapper runs first and calls the earlier one's.
pub fn register() {
    lang::register();
    options::register();
    resolution::register();
    textedit::register();
    preview::register();
    scroll::register();
    fullscreen::register();
    interface::register();
    ground::register();
    shade::register();
    sprite::register();
    later::register();
    bugs::register();
}

/// Once the game's data is in guest memory.
pub fn loaded() {
    resolution::loaded();
    interface::loaded();
}

/// The wrapper registered for a function before ours, if any.
type Next = Global<Option<GuestFn>>;

/// Runs the game's own function at `addr`, which a hook stands in for.
///
/// # Safety
/// `c` is as the function would be entered with.
unsafe fn original(c: *mut Cpu, addr: u32) {
    match dispatch::lookup_lifted(addr) {
        Some(f) => f(c),
        None => fatal(&format!("patch: no lifted function at {addr:#010x}")),
    }
}

/// As [`original`], but through the wrapper registered before ours.
///
/// # Safety
/// As [`original`].
unsafe fn next_or_original(c: *mut Cpu, next: &Next, addr: u32) {
    match *next.get() {
        Some(f) => f(c),
        None => original(c, addr),
    }
}

/// Runs `f`, which calls functions of the game, and puts the CPU's state back.
///
/// # Safety
/// `c` is the running guest thread's CPU.
unsafe fn keeping_cpu(c: *mut Cpu, f: impl FnOnce(&mut Cpu)) {
    // The state is plain numbers and pointers that nobody owns: a copy of it is good.
    let saved = c.read();
    f(&mut *c);
    c.write(saved);
}

fn ldf(a: u32) -> f32 {
    f32::from_bits(mem::ld32(a))
}

fn stf(a: u32, v: f32) {
    mem::st32(a, v.to_bits());
}

/// Virtual units (the game's 3200 x 2400 screen) to pixels: a float for each axis.
const SCALE_X: u32 = 0x005a_0ffc;
const SCALE_Y: u32 = 0x005a_1004;

/// The function that adds a widget to a page: a method of the page (`ecx`) taking the widget.
const ADD_WIDGET: u32 = 0x004e_8710;
/// A widget's number, and its place on the page (16-bit x, y, width and height), kept twice:
/// the second as first laid out.
const W_NUMBER: u32 = 0x04;
const W_RECT: u32 = 0x0b;
const W_RECT_COPY: u32 = 0x4c;

/// The routine that applies video settings: fastcall, `ecx` and `edx` two of them (-1: keep),
/// then on the stack another, the resolution slot and the windowed flag (-1: keep). Every change
/// of resolution goes through it.
const APPLY_VIDEO: u32 = 0x0051_5450;
/// The settings in effect (a pointer to them).
const SETTINGS: u32 = 0x0061_2fec;
