// SPDX-License-Identifier: MIT
//! "Recomp Options" in the game's own menu (Esc, "Game Options"): a button that opens the
//! settings menu, as F12 does.
//!
//! The menu is a window whose five buttons are members of it. Its constructor makes them, a
//! function lays them out from the game's data, and one handles the clicks. The patch makes a
//! sixth the way the constructor makes the first, lays it out as that one, and spreads the six
//! evenly between the first and the last. It goes before the menu does.
//!
//! The panel's picture is black where its buttons were, with their shadows around that. Each button
//! that has moved gets those rows of the picture that the nearest of the old places has, with its
//! shadow; together they cover the old places. (See docs/notes/tropico2-options.md.)

use rc_hle::api::{Cpu, Global, arg, ld8, ld32, ret, st32};
use rc_runtime::cpu::{EAX, ECX};
use rc_runtime::dispatch::on_point;
use rc_runtime::process::PATCH_VARS;

use super::lang::{Text, guest_text};
use super::resolution::{Rows, place};
use super::{
    W_HEIGHT, W_PLACE, W_WIDTH, call, call_method, guest_fns, hook, int, local, name, original,
    preserving,
};

/// The menu's constructor and destructor (thiscall, no arguments), and its handler of messages
/// (thiscall: the message, and the button).
const MENU_NEW: u32 = 0x006c_4600;
const MENU_GONE: u32 = 0x006c_5550;
const MENU_MESSAGE: u32 = 0x006c_3170;
/// The layout has just laid out the last button; the menu and the layout's data are in its frame.
const LAID_OUT: u32 = 0x006c_3164;
const F_MENU: i32 = -0x44;
const F_DATA: i32 = -0x04;

/// The buttons in the menu, from the top; the new one comes second.
const SETTINGS: u32 = 0x3fc;
const LOAD: u32 = 0x338;
const SAVE: u32 = 0x1b0;
const QUIT: u32 = 0x0ec;
const RESUME: u32 = 0x274;

/// Ends a dialog with a result (thiscall).
const END: u32 = 0x008d_8d40;

const ALLOCATE: u32 = 0x008a_6290;
const FREE: u32 = 0x008a_6285;
/// A window's constructor and destructor; a text window's vtable and size.
const WINDOW_NEW: u32 = 0x008d_c9b0;
const WINDOW_GONE: u32 = 0x008d_ce40;
const TEXT_WINDOW: u32 = 0x0093_496c;
const TEXT_WINDOW_SIZE: u32 = 0xc4;
/// Methods of a window: its name, place, size, two flags, parent and two more; how its text is
/// set (font, colours, alignment); its text's colour under the mouse; its text.
const SET_UP: u32 = 0x008d_d820;
const SET_STYLE: u32 = 0x008e_3a80;
const SET_COLOUR: u32 = 0x0058_ed20;
const SET_TEXT: u32 = 0x008e_4010;
/// The behaviour of a button: its constructor, its window, and its method for a window that is on
/// the desktop.
const BUTTON_NEW: u32 = 0x008e_a680;
const BUTTON_SIZE: u32 = 0x10;
const B_WINDOW: u32 = 0x08;
const B_START: u32 = 0x04;
/// A window's list of behaviours; the list's first place (into its argument), and how one is put
/// in at a place (the new place's, the place, and where the behaviour's address is).
const W_BEHAVIOURS: u32 = 0x6c;
const LIST_BEGIN: u32 = 0x008b_a070;
const LIST_INSERT: u32 = 0x0059_7500;
/// A window's method that gives the desktop it is in, and whether that one runs.
const DESKTOP_OF: u32 = 0x5c;
const D_RUNS: u32 = 0xd0;
/// Three words in guest memory for the list's functions.
const VAR_LIST: u32 = PATCH_VARS + 0x30;
/// Lay a window out by its name (cdecl: the window, the data, and two more).
const LAY_OUT: u32 = 0x0069_14f0;

/// As the constructor has them for the first button: its picture and font, and how many pictures
/// it has side by side and below each other.
const PICTURE: u32 = 0x0099_3b98;
const FONT: u32 = 0x0099_1288;
const W_PICTURE: u32 = 0x54;
const W_PICTURES: u32 = 0x60;

/// The menu, and the button made for it.
static MADE: Global<(u32, u32)> = Global::new((0, 0));

/// What is drawn over the panel's picture.
static MENDED: Global<Vec<Rows>> = Global::new(Vec::new());

/// The rows for the buttons that moved, `height` high, with a button's shadow: a quarter of its
/// height to the right and down, and a little of it to the left and up. `old` and `new` are the
/// buttons' tops, and `columns` those of a button.
fn mend(old: &[i32], new: &[i32], height: i32, (left, right): (i32, i32)) -> Vec<Rows> {
    let (near, far) = (height / 12 + 1, height / 4 + 1);
    let nearest = |y: i32| old.iter().copied().min_by_key(|o| (o - y).abs());
    let rows = |&y: &i32| {
        Some(Rows {
            from: nearest(y)? - near,
            to: y - near,
            count: near + height + far,
            columns: (left - near, right + far),
        })
    };
    new.iter().filter_map(rows).collect()
}

/// What is to be drawn over the picture of window `w` (nothing, if it is not the menu).
pub fn mended(w: u32) -> &'static [Rows] {
    match made_for(w) {
        Some(_) => MENDED.get(),
        None => &[],
    }
}

fn method(c: &mut Cpu, object: u32, f: u32, args: &[u32]) -> u32 {
    c.r[ECX] = object;
    call(c, f, args)
}

/// The button made for `menu`.
fn made_for(menu: u32) -> Option<u32> {
    let &(of, button) = &*MADE.get();
    (button != 0 && of == menu).then_some(button)
}

/// Give a window a behaviour, as the game's code does (it has no function for it).
fn attach(c: &mut Cpu, behaviour: u32, window: u32) {
    let (at, item, new) = (VAR_LIST, VAR_LIST + 4, VAR_LIST + 8);
    st32(item, behaviour);
    method(c, window + W_BEHAVIOURS, LIST_BEGIN, &[at]);
    let insert = [new, ld32(at), item];
    method(c, window + W_BEHAVIOURS, LIST_INSERT, &insert);
    st32(behaviour + B_WINDOW, window);
    let desktop = call_method(c, window, DESKTOP_OF, &[]);
    if desktop != 0 && ld8(desktop + D_RUNS) != 0 {
        call_method(c, behaviour, B_START, &[]);
    }
}

fn make(c: &mut Cpu, menu: u32) {
    let button = call(c, ALLOCATE, &[TEXT_WINDOW_SIZE]);
    if button == 0 {
        return;
    }
    method(c, button, WINDOW_NEW, &[]);
    st32(button, TEXT_WINDOW);
    // (The first button's name, by which it is laid out like it.)
    let set_up = [name(b"but1"), 0x2d, 0x31, 0xb4, 0x21, 1, 1, menu, 0, 0];
    method(c, button, SET_UP, &set_up);
    st32(button + W_PICTURES, 3);
    st32(button + W_PICTURES + 4, 1);
    st32(button + W_PICTURE, PICTURE);
    method(c, button, SET_STYLE, &[FONT, 0, 0x0b, 0, 0x875]);
    method(c, button, SET_COLOUR, &[0x2f_bdfc]);
    let behaviour = call(c, ALLOCATE, &[BUTTON_SIZE]);
    if behaviour != 0 {
        method(c, behaviour, BUTTON_NEW, &[0]);
        attach(c, behaviour, button);
    }
    *MADE.get() = (menu, button);
}

guest_fns! {
    fn menu_new(c) {
        let menu = c.r[ECX];
        original(c, MENU_NEW);
        preserving(c, |c| make(c, menu));
    }

    fn menu_gone(c) {
        let menu = c.r[ECX];
        if let Some(button) = made_for(menu) {
            *MADE.get() = (0, 0);
            preserving(c, |c| {
                method(c, button, WINDOW_GONE, &[]);
                call(c, FREE, &[button]);
            });
        }
        original(c, MENU_GONE);
    }

    fn laid_out(c) {
        let menu = ld32(local(c, F_MENU));
        let Some(button) = made_for(menu) else {
            return;
        };
        let data = local(c, F_DATA);
        preserving(c, |c| {
            call(c, LAY_OUT, &[button, data, 1, 0]);
            let text = guest_text(Text::RecompOptions);
            if text != 0 {
                method(c, button, SET_TEXT, &[text, 1]);
            }
        });
        let all = [menu + SETTINGS, button, menu + LOAD, menu + SAVE, menu + QUIT, menu + RESUME];
        let y_of = |w: u32| int(w + W_PLACE + 4);
        let old = [SETTINGS, LOAD, SAVE, QUIT, RESUME].map(|b| y_of(menu + b));
        // (The first and the last stay where they are.)
        let new = [0, 1, 2, 3, 4, 5].map(|i| old[0] + (old[4] - old[0]) * i / 5);
        let left = int(menu + QUIT + W_PLACE);
        let columns = (left, left + int(menu + QUIT + W_WIDTH));
        *MENDED.get() = mend(&old, &new[1..5], int(menu + QUIT + W_HEIGHT), columns);
        st32(button + W_PLACE, ld32(menu + SETTINGS + W_PLACE));
        for (w, y) in all.into_iter().zip(new) {
            st32(w + W_PLACE + 4, y as u32);
            place(w);
        }
    }

    fn menu_message(c) {
        if arg(c, 0) == name(b"clic") && made_for(c.r[ECX]) == Some(arg(c, 1)) {
            // The game's menu is closed, as by Resume: it would keep its size on another screen.
            let menu = c.r[ECX];
            preserving(c, |c| method(c, menu, END, &[name(b"resu")]));
            rc_platform::request_menu();
            let eax = c.r[EAX] & !0xff | 1;
            return ret(c, eax, 2);
        }
        original(c, MENU_MESSAGE);
    }
}

pub fn register() {
    hook(MENU_NEW, menu_new);
    hook(MENU_GONE, menu_gone);
    hook(MENU_MESSAGE, menu_message);
    on_point(LAID_OUT, laid_out);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_old_places_are_covered() {
        // As at 1920 x 1080 and at 640 x 480.
        for (old, height) in [
            ([79, 183, 287, 391, 496], 64),
            ([35, 84, 132, 180, 229], 30),
        ] {
            let new = [1, 2, 3, 4].map(|i| old[0] + (old[4] - old[0]) * i / 5);
            let rows = mend(&old, &new, height, (88, 362));
            let mut covered = rows[0].to;
            for r in &rows {
                assert!(r.to <= covered);
                covered = r.to + r.count;
            }
            // (Shadows and all.)
            assert!(rows[0].to <= old[1] - height / 12 && covered >= old[3] + height * 5 / 4);
        }
    }
}
