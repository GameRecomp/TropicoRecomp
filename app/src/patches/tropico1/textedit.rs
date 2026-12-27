// SPDX-License-Identifier: MIT
//! Clicking out of a text field: while a name is edited (a saved game's, for one), the field runs
//! a loop of its own that takes keys only. Enter ends it, keeping the text, and Esc, restoring
//! it; every mouse event is thrown away, so a click on the dialog's OK did nothing until Enter.
//!
//! Here a left click in that loop ends the editing as Enter would, and is put back at the front
//! of the game's input queue: the dialog then gets it as if the field had not been there (OK
//! saves, Cancel cancels).
//!
//! While a field is edited, the host is told where it is (`rc_platform::text_input`), so that it
//! may show its on-screen keyboard (on Android, in a phone's browser) and keep the field in
//! sight. The editing is the function at `TEXT_EDIT` (thiscall, the field), which returns when it
//! ends. A field's place is in virtual units (3200 x 2400), within its page.
//!
//! The field's loop reads an event into its frame and, at `TEXT_EVENT_READ`, compares the type
//! with 7 (a key down): the event is at esp+0x24, its key's character at +8 and +0xc of it. The
//! input queue is the one the window procedure fills: see docs/notes/tropico1-textedit.md.

use rc_hle::api::Global;
use rc_runtime::cpu::{Cpu, ECX, ESP};
use rc_runtime::dispatch::{hook, on_point};
use rc_runtime::mem::{ld16, ld32, slice, st32};

use super::{Next, SCALE_X, SCALE_Y, W_RECT, ldf, next_or_original};

const TEXT_EVENT_READ: u32 = 0x0050_3a11;
const TEXT_EDIT: u32 = 0x0050_3760;

/// The field's page, and the page's place on the screen.
const F_PAGE: u32 = 0x5a;
const P_X: u32 = 0x11;
const P_Y: u32 = 0x15;

/// The game's input queue: `QUEUE_MAX` events of nine dwords, oldest first, `QUEUE_COUNT` of them
/// in use.
const QUEUE: u32 = 0x0061_b230;
const QUEUE_COUNT: u32 = 0x0061_b668;
const QUEUE_MAX: u32 = 30;
const EVENT_SIZE: usize = 36;

const EV_LBUTTON_DOWN: u32 = 2;
const EV_KEY_DOWN: u32 = 7;
const CHAR_ENTER: u32 = 0x0d;

unsafe extern "C" fn event_read(c: *mut Cpu) {
    let event = (*c).r[ESP] + 0x24;
    if ld32(event) != EV_LBUTTON_DOWN {
        return;
    }
    // The click again, first in the queue (the button's release, if it has come, is behind it).
    let n = ld32(QUEUE_COUNT).min(QUEUE_MAX - 1);
    let used = n as usize * EVENT_SIZE;
    let queue = slice(QUEUE, used + EVENT_SIZE);
    queue.copy_within(..used, EVENT_SIZE);
    queue[..EVENT_SIZE].copy_from_slice(slice(event, EVENT_SIZE));
    st32(QUEUE_COUNT, n + 1);
    // And Enter for the field.
    st32(event, EV_KEY_DOWN);
    st32(event + 8, CHAR_ENTER);
    st32(event + 12, CHAR_ENTER);
}

static NEXT_EDIT: Next = Global::new(None);

unsafe extern "C" fn text_edit(c: *mut Cpu) {
    let field = (*c).r[ECX];
    let page = ld32(field + F_PAGE);
    let origin = |a: u32| if page != 0 { ld32(page + a) as i32 } else { 0 };
    let part = |i: u32| i32::from(ld16(field + W_RECT + 2 * i) as i16);
    let (xs, ys) = (ldf(SCALE_X), ldf(SCALE_Y));
    let pixels = |v: i32, scale: f32| (v as f32 * scale) as i32;
    let x = pixels(part(0).wrapping_add(origin(P_X)), xs);
    let y = pixels(part(1).wrapping_add(origin(P_Y)), ys);
    let (w, h) = (pixels(part(2), xs), pixels(part(3), ys));
    eprintln!("textedit: a field typed into at {x},{y} {w}x{h}");
    rc_platform::text_input(Some((x, y, w, h)));
    next_or_original(c, &NEXT_EDIT, TEXT_EDIT);
    eprintln!("textedit: no field typed into");
    rc_platform::text_input(None);
}

pub fn register() {
    on_point(TEXT_EVENT_READ, event_read);
    *NEXT_EDIT.get() = hook(TEXT_EDIT, text_edit);
}
