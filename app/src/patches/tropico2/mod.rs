// SPDX-License-Identifier: MIT
//! Tropico 2's patches, each in a file of its own; how each was found is in
//! docs/notes/tropico2-*.md.
//!
//! What they share is here: the ways into the game's code, and its windows as the game keeps
//! them in guest memory.

mod bugs;
mod fullscreen;
mod lang;
mod menu;
mod resolution;
mod scroll;
mod textedit;

use rc_hle::api::{Cpu, GuestFn, fatal, ld8, ld32};
use rc_runtime::{dispatch, imports};

pub fn register() {
    lang::init();
    bugs::register();
    resolution::register();
    textedit::register();
    fullscreen::register();
    scroll::register();
    menu::register();
}

/// Nothing of the game's data is changed ahead: the patches write what they need as it runs.
pub fn loaded() {}

// ---- into the game's code ----

/// Functions the game's code enters: hooks, points and the pump's, on the whole CPU state.
macro_rules! guest_fns {
    ($($(#[$meta:meta])* fn $name:ident($c:ident) $body:block)*) => {$(
        $(#[$meta])*
        unsafe extern "C" fn $name(cpu: *mut ::rc_hle::api::Cpu) {
            // SAFETY: the calling guest thread's CPU, which nothing else uses meanwhile.
            let $c: &mut ::rc_hle::api::Cpu = unsafe { &mut *cpu };
            $body
        }
    )*};
}
use guest_fns;

fn hook(addr: u32, f: GuestFn) {
    dispatch::hook(addr, f);
}

/// Run the game's own function at `addr`, entered as its hook was.
fn original(c: &mut Cpu, addr: u32) {
    match dispatch::lookup_lifted(addr) {
        // SAFETY: the CPU is as the game set it up for this function.
        Some(f) => unsafe { f(c) },
        None => fatal(&format!("no function at {addr:#010x} to patch")),
    }
}

/// Call a function of the game's from a patch; its result.
fn call(c: &mut Cpu, addr: u32, args: &[u32]) -> u32 {
    // SAFETY: the calling guest thread's CPU, and the arguments the function takes.
    unsafe { imports::call_guest(c, addr, args) }
}

/// Call a method of a window's (or another object's) by its place in the vtable.
fn call_method(c: &mut Cpu, object: u32, method: u32, args: &[u32]) -> u32 {
    c.r[rc_runtime::cpu::ECX] = object;
    call(c, ld32(ld32(object) + method), args)
}

/// Run `f`, which calls the game's code, and leave the CPU as it was.
fn preserving<T>(c: &mut Cpu, f: impl FnOnce(&mut Cpu) -> T) -> T {
    // SAFETY: a CPU is plain data, copied out and back.
    let saved = unsafe { std::ptr::read(c) };
    let value = f(c);
    *c = saved;
    value
}

/// The word at `offset` in the frame of the function `c` is in.
fn local(c: &Cpu, offset: i32) -> u32 {
    c.r[rc_runtime::cpu::EBP].wrapping_add_signed(offset)
}

// ---- the game's windows ----

/// A window's name, four letters.
const W_NAME: u32 = 0x04;
/// Its place in its parent (x, y).
const W_PLACE: u32 = 0x30;
/// Its rectangle on the screen (x, y, width, height).
const W_RECT: u32 = 0x38;
const W_WIDTH: u32 = W_RECT + 8;
const W_HEIGHT: u32 = W_RECT + 12;
const W_PARENT: u32 = 0x48;
/// Its children: a list's head node { next, prev, window }, the topmost last.
const W_KIDS: u32 = 0x4c;
/// The low bit: the window is shown.
const W_SHOWN: u32 = 0x50;
/// Not 0: the window takes the mouse.
const W_MOUSE: u32 = 0x51;

const fn name(letters: &[u8; 4]) -> u32 {
    u32::from_be_bytes(*letters)
}

/// The signed number at `a`.
fn int(a: u32) -> i32 {
    ld32(a) as i32
}

fn parent(w: u32) -> u32 {
    ld32(w + W_PARENT)
}

fn is_shown(w: u32) -> bool {
    ld8(w + W_SHOWN) & 1 != 0
}

/// A window's rectangle on the screen: left, top, width, height.
fn rect(w: u32) -> (i32, i32, i32, i32) {
    let at = w + W_RECT;
    (int(at), int(at + 4), int(at + 8), int(at + 12))
}

/// A window, the one it is in, and so on (no further than any real nesting).
fn with_parents(w: u32) -> impl Iterator<Item = u32> {
    let known = |w: u32| (w != 0).then_some(w);
    std::iter::successors(known(w), move |&w| known(parent(w))).take(64)
}

/// The windows in a window, the topmost last. The list is read as it is walked.
fn children(w: u32) -> impl Iterator<Item = u32> {
    let head = ld32(w + W_KIDS);
    let mut node = head;
    std::iter::from_fn(move || {
        if node != 0 {
            node = ld32(node);
        }
        if node == head {
            node = 0;
        }
        (node != 0).then(|| ld32(node + 8))
    })
}
