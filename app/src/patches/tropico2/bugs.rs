// SPDX-License-Identifier: MIT
//! Faults of the original game that are corrected; `docs/ORIGINAL-BUGS.md` lists them, and those
//! that are not.
//!
//! *The demographics overflow.* The right page of the island's log shows three groups of people,
//! each with a title, and below them the list of traits to look at them by. A group is given up to
//! a third of the page, without its title: with three large groups nothing is left for the list,
//! and the last group runs over the page's end. The people of a group stand closer the less room
//! it has: so what the groups will take is worked out first, as the game does it, and if too
//! little is left for the list, the large ones get less.
//!
//! *Old news in the island's log.* The first building of a kind is worth entries in the log: what
//! can be made, built or decreed now. A loaded game adds its buildings one by one through the same
//! function, after it has read the log, so each load wrote these entries once more, with the day
//! of the save. A building that is loaded is no longer news.

use std::sync::atomic::{AtomicBool, AtomicI32, Ordering::Relaxed};

use rc_hle::api::{Cpu, ld32, ret, st32};
use rc_runtime::cpu::{EAX, ECX};
use rc_runtime::dispatch::on_point;

use super::{
    W_HEIGHT, W_NAME, W_WIDTH, call, call_method, children, guest_fns, hook, int, name, original,
    preserving,
};

/// The page is laid out (a method of the page, without arguments).
const LAY_OUT: u32 = 0x005c_2f90;
/// What it begins with: the page's frame is laid out (a method too).
const LAY_OUT_FRAME: u32 = 0x005b_b760;
/// There: `eax` is the most a group may take, a third of the page's height.
const GROUP_ROOM: u32 = 0x005c_380c;
/// The window in the page that holds what it shows.
const CONTENT: u32 = 0x3d8;
/// The groups' people (begin, end). It is emptied by the layout; without it there is none.
const P_GROUPS: u32 = 0x4a0;
/// The list of traits, and a group's title; any other window there is a group.
const LIST: u32 = name(b"tert");
const TITLE: u32 = name(b"text");
/// The least height of the list: three or four lines, as large as its letters are.
const LIST_ROOM: i32 = 64;

/// The people of a group are put into rows as its window's size allows (cdecl: the window), and
/// how many rows it is; the height of so many rows with nobody pushed together (cdecl).
const PUT_IN_ROWS: u32 = 0x0069_5750;
const G_ROWS: u32 = 0x08;
const ROWS_HEIGHT: u32 = 0x0069_56b0;
/// A window becomes as large as its text (a method: two margins).
const FIT_TEXT: u32 = 0x008e_0a10;
/// A window has a new size (a method: width, height).
const RESIZED: u32 = 0x14;

/// The entries for the first building of a kind are written into the log (a method of the island:
/// the kind).
const ANNOUNCE: u32 = 0x0088_7850;
/// A building read from a saved game is about to be added to the island, and has been.
const LOADED_ADD: u32 = 0x0045_e747;
const LOADED_ADDED: u32 = 0x0045_e74c;

/// A building read from a saved game is being added.
static LOADED: AtomicBool = AtomicBool::new(false);

/// The most a group may take in the layout that runs.
static ROOM: AtomicI32 = AtomicI32::new(i32::MAX);

/// The room for a group with which groups of these heights leave `missing` more.
fn room_for(groups: &[i32], missing: i32) -> i32 {
    let spared = |room: i32| -> i32 { groups.iter().map(|&h| (h - room).max(0)).sum() };
    let most = groups.iter().copied().max().unwrap_or(0);
    (1..=most)
        .rev()
        .find(|&room| spared(room) >= missing)
        .unwrap_or(most)
}

/// The height the game will give the group in window `w`.
fn group_height(c: &mut Cpu, w: u32, width: i32, most: i32) -> i32 {
    st32(w + W_WIDTH, width as u32);
    st32(w + W_HEIGHT, most as u32);
    call_method(c, w, RESIZED, &[width as u32, most as u32]);
    call(c, PUT_IN_ROWS, &[w]);
    most.min(call(c, ROWS_HEIGHT, &[ld32(w + G_ROWS)]) as i32)
}

/// The room for each group, if the list of traits would get too little.
fn room(c: &mut Cpu, page: u32) -> Option<i32> {
    // The page's frame first, as the game does: it gives the content its size.
    c.r[ECX] = page;
    call(c, LAY_OUT_FRAME, &[]);
    let content = page + CONTENT;
    let (width, height) = (int(content + W_WIDTH), int(content + W_HEIGHT));
    let (mut title, mut used, mut has_list) = (0, 0, false);
    let mut groups = Vec::new();
    for w in children(content) {
        match ld32(w + W_NAME) {
            LIST => has_list = true,
            TITLE => {
                c.r[ECX] = w;
                call(c, FIT_TEXT, &[0, 0]);
                title = int(w + W_HEIGHT);
                used += title;
            }
            // A group of nobody is as high as its title; each begins a little into it.
            _ => {
                let group = if children(w).next().is_none() {
                    title
                } else {
                    let group = group_height(c, w, width, height / 3);
                    groups.push(group);
                    group
                };
                used += group - title / 6;
            }
        }
    }
    let missing = LIST_ROOM - (height - used);
    (has_list && missing > 0).then(|| room_for(&groups, missing))
}

guest_fns! {
    fn lay_out(c) {
        let page = c.r[ECX];
        if ld32(page + P_GROUPS) != ld32(page + P_GROUPS + 4)
            && let Some(room) = preserving(c, |c| room(c, page))
        {
            ROOM.store(room, Relaxed);
        }
        original(c, LAY_OUT);
        ROOM.store(i32::MAX, Relaxed);
    }

    fn group_room(c) {
        c.r[EAX] = (c.r[EAX] as i32).min(ROOM.load(Relaxed)) as u32;
    }

    fn announce(c) {
        if LOADED.load(Relaxed) {
            return ret(c, 0, 1);
        }
        original(c, ANNOUNCE);
    }

    fn loaded_add(_c) {
        LOADED.store(true, Relaxed);
    }

    fn loaded_added(_c) {
        LOADED.store(false, Relaxed);
    }
}

pub fn register() {
    hook(LAY_OUT, lay_out);
    on_point(GROUP_ROOM, group_room);
    hook(ANNOUNCE, announce);
    on_point(LOADED_ADD, loaded_add);
    on_point(LOADED_ADDED, loaded_added);
}

#[cfg(test)]
mod tests {
    use super::room_for;

    #[test]
    fn groups_give_way_evenly() {
        // Three large ones share; a small one keeps what it has.
        assert_eq!(room_for(&[140, 140, 140], 90), 110);
        assert_eq!(room_for(&[40, 140, 140], 90), 95);
        assert_eq!(room_for(&[40, 140, 100], 10), 130);
    }
}
