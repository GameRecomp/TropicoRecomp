// SPDX-License-Identifier: MIT
//! Text fields: while a name is typed (a new pirate king's, a saved game's), the host is told
//! where the field is, so that it may show its on-screen keyboard (on Android, in a phone's
//! browser) and keep the field in sight.
//!
//! A text field is a window with an edit behaviour. Behaviours are attached to their window and
//! detached by two methods every behaviour has (thiscall); the game makes an edit behaviour only
//! for a field that is typed into right away (the dialogs that ask for a name), and detaches it
//! when the dialog closes. So the field is typed into while its behaviour is attached and its
//! window shown, and its place is the window's rectangle, where the wide-screen patch draws it.
//! See docs/notes/tropico2-options.md.

use rc_hle::api::{Global, ld32};
use rc_hle::user32::input;
use rc_runtime::cpu::ECX;

use super::{guest_fns, hook, is_shown, original, rect, resolution, with_parents};

/// The class of edit behaviours (BFilterEditText).
const EDIT_VTABLE: u32 = 0x0093_924c;
const BEHAVIOUR_ATTACH: u32 = 0x008e_b180;
const BEHAVIOUR_DETACH: u32 = 0x008e_b670;
/// In a behaviour: the window it is for.
const B_WINDOW: u32 = 0x08;

/// More edit behaviours than this are not kept.
const FIELDS: usize = 8;

/// The edit behaviours attached, oldest first.
static FIELDS_ATTACHED: Global<Vec<u32>> = Global::new(Vec::new());
/// The field the host was told of.
static TOLD: Global<Option<(i32, i32, i32, i32)>> = Global::new(None);

fn forget(behaviour: u32) {
    FIELDS_ATTACHED.get().retain(|&b| b != behaviour);
}

/// The window of the field typed into: of the latest behaviour whose window, and those it is
/// in, are shown.
fn field() -> Option<u32> {
    // Some may have gone without being detached.
    let fields = FIELDS_ATTACHED.get();
    fields.retain(|&b| ld32(b) == EDIT_VTABLE);
    let mut windows = fields.iter().rev().map(|&b| ld32(b + B_WINDOW));
    windows.find(|&w| w != 0 && with_parents(w).all(is_shown))
}

guest_fns! {
    fn attach(c) {
        let b = c.r[ECX];
        if ld32(b) == EDIT_VTABLE {
            forget(b);
            let fields = FIELDS_ATTACHED.get();
            if fields.len() == FIELDS {
                fields.remove(0);
            }
            fields.push(b);
        }
        original(c, BEHAVIOUR_ATTACH);
    }

    fn detach(c) {
        forget(c.r[ECX]);
        original(c, BEHAVIOUR_DETACH);
    }

    /// Looked at from the message loop: the field typed into, if any.
    fn pump(_c) {
        let now = field().map(|w| {
            let (dx, dy) = resolution::drawn_by(w);
            let (x, y, width, height) = rect(w);
            (x + dx, y + dy, width, height)
        });
        let told = TOLD.get();
        if now == *told {
            return;
        }
        *told = now;
        match now {
            Some((x, y, w, h)) => eprintln!("textedit: a field typed into at {x},{y} {w}x{h}"),
            None => eprintln!("textedit: no field typed into"),
        }
        rc_platform::text_input(now);
    }
}

pub fn register() {
    hook(BEHAVIOUR_ATTACH, attach);
    hook(BEHAVIOUR_DETACH, detach);
    input::add_pump_hook(pump);
}
