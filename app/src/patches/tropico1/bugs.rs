// SPDX-License-Identifier: MIT
//! Faults of the original game that are corrected; `docs/ORIGINAL-BUGS.md` lists them, and those
//! that are not.
//!
//! *An edict's surcharge.* The page of the edicts shows an edict's price times the surcharge (that
//! of a pompous president, or a scenario's). The function that passes an edict multiplies by it
//! twice: once for the amount, and once more as it takes the amount from the treasury. The edicts
//! against one person have functions of their own, which are right.
//!
//! *Meals skipped.* What finds nothing to eat is counted in the statistic behind "your people
//! starve": animals and tourists too. Only a person then complains of hunger: the game asks for that right
//! after counting. The count now asks the same.
//!
//! *A number key leads to a stranger.* Ctrl and a number key remember the person, building or place
//! chosen; the person or building by its place in the game's list. That place is given to another
//! once it is free, and the key then led there. The key now forgets one that is gone.

use rc_runtime::cpu::{Cpu, EBP, ECX, ESI, ESP};
use rc_runtime::dispatch::on_point;
use rc_runtime::imports::call_guest;
use rc_runtime::mem::{ld16, ld32, st8, st32};

use super::keeping_cpu;

/// An edict is paid for: `esi` is the price with the surcharge, about to be multiplied again.
const EDICT_PAID: u32 = 0x0043_dc68;
/// The price without it, on the stack.
const PRICE: u32 = 0x30;

/// A skipped meal is counted: how many (a float) is on top of the stack, `ebp` the unit.
const MEAL_SKIPPED: u32 = 0x004a_a313;
/// Whether a kind of unit is a person: a method of the units, taking the kind.
/// (The jump to it, which is what the game calls: 0x004c6110.)
const IS_PERSON: u32 = 0x0040_1587;
/// The units (a pointer to them).
const UNITS: u32 = 0x005f_21ac;
/// A unit's kind.
const U_KIND: u32 = 0x39;

/// A place in one of the game's lists becomes free: `ecx` is the list, on the stack its number.
const PLACE_FREED: u32 = 0x004f_3880;
/// The buildings (a pointer to them), and where they have their list; the units have theirs first.
const BUILDINGS: u32 = 0x005f_21b0;
const B_LIST: u32 = 0xa4;
/// What the number keys remember: twelve, each whether it is set, a unit and a building.
const KEYS: u32 = 0x005f_1538;
const KEY_COUNT: u32 = 12;
const KEY_SIZE: u32 = 57;
const K_UNIT: u32 = 0x11;
const K_BUILDING: u32 = 0x15;

unsafe extern "C" fn edict_paid(c: *mut Cpu) {
    let c = &mut *c;
    c.r[ESI] = ld32(c.r[ESP] + PRICE);
}

unsafe extern "C" fn meal_skipped(c: *mut Cpu) {
    let kind = ld16((*c).r[EBP] + U_KIND);
    let mut person = false;
    keeping_cpu(c, |c| {
        c.r[ECX] = ld32(UNITS);
        person = call_guest(c, IS_PERSON, &[u32::from(kind)]) != 0;
    });
    if !person {
        st32((*c).r[ESP], 0f32.to_bits());
    }
}

unsafe extern "C" fn place_freed(c: *mut Cpu) {
    let c = &*c;
    let list = c.r[ECX];
    let place = ld32(c.r[ESP] + 4);
    let is_list = |of: u32, at: u32| {
        let all = ld32(of);
        all != 0 && ld32(all + at) == list
    };
    let remembered = if is_list(UNITS, 0) {
        K_UNIT
    } else if is_list(BUILDINGS, B_LIST) {
        K_BUILDING
    } else {
        return;
    };
    for key in (0..KEY_COUNT).map(|i| KEYS + i * KEY_SIZE) {
        if place != 0 && ld32(key + remembered) == place {
            st8(key, 0);
        }
    }
}

pub fn register() {
    on_point(PLACE_FREED, place_freed);
    on_point(EDICT_PAID, edict_paid);
    on_point(MEAL_SKIPPED, meal_skipped);
}
