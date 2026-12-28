// SPDX-License-Identifier: MIT
//! A rectangle of the screen through a table of colours (the shade behind a text box, a greyed
//! button), on all cores: on a large screen one took milliseconds.

use rc_platform::parallel;
use rc_runtime::cpu::{Cpu, EAX, EBP, EBX, EDI, ESP};
use rc_runtime::dispatch::on_point;
use rc_runtime::mem::{ld16, ld32, slice};

/// The routine has clipped the rectangle and is about to go through its 16-bit pixels.
const PIXELS: u32 = 0x004f_fd32;

/// Rows a core takes at a time.
const BAND: u32 = 32;

/// Shades the rectangle and leaves the routine no rows.
unsafe extern "C" fn shade(c: *mut Cpu) {
    let r = &mut (*c).r;
    let (rows, columns) = (r[EAX], ld32(r[ESP] + 0x30));
    let (top, left) = (r[EBX], r[EDI]);
    if rows == 0 || columns == 0 {
        return;
    }
    let table = ld32(r[ESP] + 0x10);
    let surface = r[EBP];
    let width = i32::from(ld16(surface + 4) as i16) as u32;
    let start = ld32(surface + 9);
    r[EAX] = 0;
    parallel::run(rows.div_ceil(BAND) as usize, &|band| {
        let first = band as u32 * BAND;
        for y in first..rows.min(first + BAND) {
            let at = width.wrapping_mul(top.wrapping_add(y)).wrapping_add(left);
            let at = start.wrapping_add(at.wrapping_mul(2));
            // SAFETY: a row of the rectangle, which is on the surface; no other core has it.
            let row: &mut [u8] = unsafe { slice(at, 2 * columns as usize) };
            for p in row.as_chunks_mut::<2>().0 {
                let v = u32::from(u16::from_le_bytes(*p));
                *p = ld16(table.wrapping_add(2 * v)).to_le_bytes();
            }
        }
    });
}

pub fn register() {
    on_point(PIXELS, shade);
}
