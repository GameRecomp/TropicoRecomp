// SPDX-License-Identifier: MIT
//! The HUD in two parts (the setting `split_hud`): its blocks in the screen's bottom corners,
//! the world to see between them, and only the planks at the bottom, which hold the status
//! line, from one to the other.
//!
//! The bar is arranged as always; what fills it between the blocks (the rail, the balustrade)
//! is just not drawn. While a panel is open, it is drawn as wide as the panel, with a rail over
//! it and a post to its right, both of the bar's own art. The pointer is on the HUD only where
//! something of it is drawn ([`covers`]).

use rc_hle::api::{Cpu, EAX, ld32, ret};

use super::super::{W_NAME, children, is_shown, name, parent, rect};
use super::hud::{self, Copy, How, Moved};

/// The pieces between the blocks: the rail's flat left piece, its rising middle and its right
/// end, and the balustrade, which is the grid behind a panel.
const RAIL: u32 = name(b"bal0");
const RAIL_RISING: u32 = name(b"bac0");
const RAIL_END: u32 = name(b"bar0");
const BALUSTRADE: u32 = name(b"bak0");
/// The right block's left piece, whose edge is a post.
const WHEEL: u32 = name(b"whel");
const PANEL: u32 = name(b"_deb");

/// The post's width, for an interface 1280 pixels wide.
const POST: u32 = 7;
/// And how far, and how high, the cornice stands out from it.
const CORNICE: u32 = 14;

/// The bar whose piece `w` is, when it is to be drawn in two parts.
fn bar_of(w: u32) -> Option<Moved> {
    split_bar().filter(|b| b.window == parent(w))
}

/// The bar, when it is to be drawn in two parts: the setting, and room between them.
fn split_bar() -> Option<Moved> {
    let bar = hud::moved().filter(|_| rc_platform::display_get().split_hud)?;
    (bar.by > bar.scaled(2 * CORNICE)).then_some(bar)
}

pub fn on() -> bool {
    split_bar().is_some()
}

impl Moved {
    /// Pixels for an interface 1280 pixels wide, for this one.
    fn scaled(&self, pixels: u32) -> u32 {
        (self.own * pixels).div_ceil(1280)
    }
}

fn piece(bar: &Moved, named: u32) -> Option<u32> {
    children(bar.window).find(|&k| ld32(k + W_NAME) == named)
}

/// Where the panel that is open ends, if one is.
fn panel_end(bar: &Moved) -> Option<i32> {
    children(bar.window).find(|&k| ld32(k + W_NAME) == PANEL && is_shown(k))?;
    let grid = piece(bar, BALUSTRADE)?;
    Some(rect(grid).0 + hud::picture_width(grid)? as i32)
}

/// Draw a piece of the bar the way it is in two parts; false for one drawn as always.
pub fn draw(c: &mut Cpu, w: u32) -> bool {
    let named = ld32(w + W_NAME);
    if !matches!(named, RAIL | RAIL_RISING | RAIL_END | BALUSTRADE | WHEEL) {
        return false;
    }
    let Some(bar) = bar_of(w) else {
        return false;
    };
    let (x, y, width, height) = rect(w);
    let end = panel_end(&bar);
    match (named, end) {
        (RAIL, Some(end)) => {
            let (piece, total) = (hud::picture_width(w).unwrap_or(0), (end - x) as u32);
            hud::draw_wider(c, w, How::Column, piece, total);
        }
        (BALUSTRADE, Some(end)) => {
            let whole = Copy {
                width: (end - x) as u32,
                ..Copy::default()
            };
            hud::draw_copies(c, w, &[whole]);
        }
        (WHEEL, Some(end)) => {
            // The post beside the panel, from the rail's top down.
            let top = piece(&bar, RAIL).map_or(y, |r| rect(r).1);
            let wide = bar.scaled(POST);
            let edge = Copy {
                width: wide,
                down: (top - y) as u32,
                instead: Some((end, top, wide as i32, y + height - top)),
                ..Copy::default()
            };
            hud::draw_copies(c, w, &[Copy::whole(), edge]);
        }
        (RAIL_END, _) => {
            // Only the end of the right block's cornice, which is in this picture.
            let size = bar.scaled(CORNICE);
            let side = size as i32;
            let corner = Copy {
                from: width as u32 - size,
                width: size,
                instead: Some((x + width - side, y, side, side)),
                ..Copy::default()
            };
            hud::draw_copies(c, w, &[corner]);
        }
        (WHEEL, None) => return false,
        _ => {
            let eax = c.r[EAX];
            ret(c, eax, 2);
        }
    }
    true
}

/// The rectangle a piece of the bar covers as drawn: left, top, right, bottom.
fn drawn(w: u32) -> Option<(i32, i32, i32, i32)> {
    let (x, y, width, height) = rect(w);
    let right = match ld32(w + W_NAME) {
        RAIL | BALUSTRADE | RAIL_RISING | RAIL_END => match bar_of(w) {
            Some(bar) if matches!(ld32(w + W_NAME), RAIL | BALUSTRADE) => {
                panel_end(&bar)? + bar.scaled(POST) as i32
            }
            Some(_) => return None,
            None => x + width,
        },
        _ => x + width,
    };
    Some((x, y, right, y + height))
}

/// Whether something of the HUD's part, or of a window in it, is drawn at (x, y) (where the game
/// has the HUD). The windows that only hold others do not count.
pub fn covers(w: u32, x: i32, y: i32) -> bool {
    children(w).filter(|&k| is_shown(k)).any(|k| {
        let own = hud::moved().is_none_or(|b| b.window != k)
            && drawn(k).is_some_and(|(l, t, r, b)| (l..r).contains(&x) && (t..b).contains(&y));
        own || covers(k, x, y)
    })
}
