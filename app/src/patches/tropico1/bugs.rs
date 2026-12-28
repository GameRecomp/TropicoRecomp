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
//!
//! *Upkeep booked as wages.* What wages and what upkeep are booked under goes by the kind of building,
//! with a table for each. For two groups the upkeep's has the heading of the wages: churches, hospitals,
//! schools and banks, and docks, power plants and the like. It is the one after it.
//!
//! *Pay above the limit.* A stingy president, or the World Bank, limits what can be paid. The page of a
//! building offers no more, and the bank lowers what is there; but the first building of a kind starts
//! with that kind's usual pay, whatever the limit. It now starts within it.
//!
//! *Ships no longer dock.* Up to four ships wait for a dock, each with a place that is kept in the dock.
//! One that leaves because the shipping lines go on strike does not give its place back, and nobody
//! else does: with the four gone, no ship comes any more. A place is now free again if the ship that
//! has it is gone or no longer bound for this dock; that also mends saved games.

use rc_runtime::cpu::{Cpu, EBP, ECX, EDI, ESI, ESP};
use rc_runtime::dispatch::on_point;
use rc_runtime::imports::call_guest;
use rc_runtime::mem::{ld8, ld16, ld32, st8, st16, st32};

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

/// A building's upkeep is about to be booked: `edi` is the heading.
const UPKEEP_BOOKED: u32 = 0x0041_5bc5;
/// The headings of wages it takes for upkeep; that of the upkeep is the next.
const WAGES_SERVICES: u32 = 0x26;
const WAGES_INFRASTRUCTURE: u32 = 0x28;

/// A building has got its first pay: it is made, or turned to another use; `esi` is the building.
const PAY_SET: [u32; 3] = [0x0041_0ae8, 0x0041_15ff, 0x0041_819d];
/// A building's monthly pay.
const B_PAY: u32 = 0x52;
/// The most the World Bank allows; 0 if it does not mind.
const BANK_LIMIT: u32 = 0x005f_0c4d;
/// A stingy president's limit, and what says he is one: three numbers, as the game adds them up.
const STINGY_LIMIT: u32 = 25;
const STINGY: [u32; 2] = [0x005b_1288 + 4 * 0x2d, 0x005f_1d97 + 4 * 0x2d];
const PRESIDENT: u32 = 0x005f_21b8;
const P_STINGY: u32 = 0x173 + 4 * 0x2d;

/// A dock is asked whether another ship may wait for it: `ecx` is the dock.
const DOCK_ASKED: u32 = 0x0041_a6d0;
/// The ships that wait for a dock (words, `NOBODY` if free).
const D_WAITING: u32 = 0x16c;
const D_WAITING_COUNT: u32 = 4;
const NOBODY: u32 = 0xffff;
/// A building's own number.
const B_NUMBER: u32 = 0x4e;
/// The buildings a unit is bound for: a ship's dock, and that of the ships of Paradise Island.
const U_BUILDINGS: [u32; 2] = [0x8f, 0x381];
/// Methods of the units: whether a number is given to one, and the unit of a number.
const IS_UNIT: u32 = 0x0040_191a;
const UNIT: u32 = 0x0040_27a2;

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

unsafe extern "C" fn upkeep_booked(c: *mut Cpu) {
    let heading = &mut (*c).r[EDI];
    if matches!(*heading, WAGES_SERVICES | WAGES_INFRASTRUCTURE) {
        *heading += 1;
    }
}

/// The most that can be paid, if there is a limit: the lower of the two, as the page of a building has it.
fn pay_limit() -> Option<u32> {
    let number = |a: u32| f32::from_bits(ld32(a));
    let stingy = number(ld32(PRESIDENT) + P_STINGY) + number(STINGY[0]) + number(STINGY[1]);
    let bank = Some(ld32(BANK_LIMIT)).filter(|&most| most != 0);
    let own = (stingy != 0.0).then_some(STINGY_LIMIT);
    bank.into_iter().chain(own).min()
}

unsafe extern "C" fn pay_set(c: *mut Cpu) {
    let pay = (*c).r[ESI] + B_PAY;
    if let Some(most) = pay_limit()
        && u32::from(ld8(pay)) > most
    {
        st8(pay, most as u8);
    }
}

/// Whether the unit `number` is there and bound for the building `dock`.
fn is_bound_for(c: &mut Cpu, number: u32, dock: u32) -> bool {
    let mut ask = |method: u32| {
        c.r[ECX] = ld32(UNITS);
        // SAFETY: a method of the units, which takes a number.
        unsafe { call_guest(c, method, &[number]) }
    };
    if ask(IS_UNIT) == 0 {
        return false;
    }
    let unit = ask(UNIT);
    let dock = ld32(dock + B_NUMBER);
    unit != 0
        && U_BUILDINGS
            .iter()
            .any(|&at| u32::from(ld16(unit + at)) == dock)
}

unsafe extern "C" fn dock_asked(c: *mut Cpu) {
    let dock = (*c).r[ECX];
    keeping_cpu(c, |c| {
        for place in (0..D_WAITING_COUNT).map(|i| dock + D_WAITING + 2 * i) {
            let ship = u32::from(ld16(place));
            if ship != NOBODY && !is_bound_for(c, ship, dock) {
                st16(place, NOBODY as u16);
            }
        }
    });
}

pub fn register() {
    on_point(DOCK_ASKED, dock_asked);
    for at in PAY_SET {
        on_point(at, pay_set);
    }
    on_point(UPKEEP_BOOKED, upkeep_booked);
    on_point(PLACE_FREED, place_freed);
    on_point(EDICT_PAID, edict_paid);
    on_point(MEAL_SKIPPED, meal_skipped);
}
