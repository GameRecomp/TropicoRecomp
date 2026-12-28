// SPDX-License-Identifier: MIT
//! Scrolling the map by dragging it, and scrolling at the screen's edge only where it helps (see
//! docs/notes/tropico1-scroll.md).
//!
//! - A press of the left button (a finger, a pen) on the map is held back until it either ends
//!   where it began (it is then given to the game: a click) or moves further than a few pixels:
//!   then it drags the map, and the game never sees it. Let go while moving, the map glides on
//!   and slows down after a finger or a pen; with a mouse it stops at once.
//! - The game scrolls when the mouse is at the edge of the screen. With a touch screen, where the
//!   pointer stays wherever the last finger left it, that is off; the options page's check box
//!   that was the reduction of "graphics shifting" (for hardware 3D, which is not offered here)
//!   turns it off for the mouse too.

use rc_hle::api::{Global, ret};
use rc_hle::user32::input;
use rc_platform::{EV_MOUSE_BUTTON, EV_MOUSE_MOVE, Event, SRC_MOUSE, SRC_TOUCH};
use rc_runtime::clock::peek_ms;
use rc_runtime::cpu::{Cpu, EAX, ECX, EDX, ESI};
use rc_runtime::dispatch::{hook, on_point};
use rc_runtime::imports::call_guest;
use rc_runtime::mem::{ld8, ld16, ld32, slice};
use rc_runtime::process::PATCH_VARS;
use rc_runtime::vm::heap_alloc;

use super::lang::{self, Text};
use super::{SETTINGS, W_NUMBER, keeping_cpu, original};

/// The map's widget (0 when there is no map), and the widget under the mouse. The map's image
/// (its view of the world) is in the widget.
const MAP_WIDGET: u32 = 0x0060_a65c;
const HOVERED: u32 = 0x0060_a694;
const W_IMAGE: u32 = 0x7a;

/// Scroll an image by (dx, dy) screen pixels (ecx the image, edx dx, dy on the stack): what the
/// edge and the arrow keys do.
const SCROLL_BY: u32 = 0x0051_07a0;

/// What an edge's widget does while the mouse is over it (ecx the widget): it scrolls the widget
/// it names by number at `EDGE_TARGET`.
const EDGE_REPEAT: u32 = 0x0051_edc0;
const EDGE_TARGET: u32 = 0x84;

/// The setting for "graphics shifting", a byte: 0 when its box is ticked.
const S_SHIFTING: u32 = 0x97;

/// The text lookup (the number in ecx, the text returned), and the numbers of the check box's
/// label and tooltip.
const TEXT: u32 = 0x004f_1f40;
const TEXT_SHIFTING: u32 = 3211;
const TEXT_SHIFTING_TIP: u32 = 3212;
/// The full screen box's text and tooltip: it opens the settings menu.
const TEXT_FULL_SCREEN: u32 = 2854;
const TEXT_FULL_SCREEN_TIP: u32 = 2855;

/// A press held still this long is the game's (a button kept pressed).
const HOLD_MS: u64 = 250;

/// A press becomes a drag beyond this many pixels (of the frame).
const SLOP_MOUSE: i32 = 6;
const SLOP_TOUCH: i32 = 14;

fn edge_off() -> bool {
    if input::source() == SRC_TOUCH {
        return true;
    }
    let settings = ld32(SETTINGS);
    settings != 0 && ld8(settings + S_SHIFTING) == 0
}

// ---- dragging ----

#[derive(Clone, Copy, PartialEq)]
enum State {
    Idle,
    /// The press is held back.
    Pressed,
    Dragging,
    /// The game has got the press after all.
    Passing,
}

struct Drag {
    state: State,
    /// The press held back, and when.
    held: Event,
    held_ms: u64,
    /// The pointer, as last seen.
    last: (i32, i32),
    /// The game has looked for messages since the press.
    pump_seen: bool,
    /// To scroll by, at the next chance.
    movement: (f32, f32),
    /// Pixels per millisecond, for gliding.
    velocity: (f32, f32),
    /// Of the last drag step or glide.
    last_ms: u64,
    gliding: bool,
}

static DRAG: Global<Drag> = Global::new(Drag {
    state: State::Idle,
    held: Event {
        kind: 0,
        x: 0,
        y: 0,
        button: 0,
        down: 0,
        delta: 0,
        vk: 0,
        scancode: 0,
        extended: 0,
        repeat: 0,
        source: 0,
    },
    held_ms: 0,
    last: (0, 0),
    pump_seen: false,
    movement: (0.0, 0.0),
    velocity: (0.0, 0.0),
    last_ms: 0,
    gliding: false,
});

impl Drag {
    fn slop(&self) -> i32 {
        if self.held.source == SRC_TOUCH {
            SLOP_TOUCH
        } else {
            SLOP_MOUSE
        }
    }

    fn speed(&self) -> f32 {
        self.velocity.0.abs() + self.velocity.1.abs()
    }

    /// Whether the press is held back.
    fn press(&mut self, e: &Event) -> bool {
        self.gliding = false;
        self.velocity = (0.0, 0.0);
        let map = ld32(MAP_WIDGET);
        // With a mouse or a pen the widget under it is known; a finger has only just come down,
        // and is told apart later.
        let on_map = map != 0 && (e.source == SRC_TOUCH || ld32(HOVERED) == map);
        if self.state != State::Idle || !on_map {
            return false;
        }
        self.held = *e;
        self.held_ms = peek_ms();
        self.last = (e.x, e.y);
        self.pump_seen = false;
        self.state = State::Pressed;
        true
    }

    fn drag_to(&mut self, x: i32, y: i32) {
        let now = peek_ms();
        let (dx, dy) = ((x - self.last.0) as f32, (y - self.last.1) as f32);
        self.movement.0 -= dx;
        self.movement.1 -= dy;
        let dt = (now - self.last_ms) as f32;
        let (vx, vy) = &mut self.velocity;
        if dt > 0.0 {
            // Smoothed over the last few moves.
            let k = dt / (dt + 30.0);
            *vx += (-dx / dt - *vx) * k;
            *vy += (-dy / dt - *vy) * k;
            self.last_ms = now;
        } else {
            *vx -= dx / 16.0 * 0.5;
            *vy -= dy / 16.0 * 0.5;
        }
        self.last = (x, y);
    }

    fn glide(&mut self) {
        let now = peek_ms();
        let dt = (now - self.last_ms) as f32;
        if dt <= 0.0 {
            return;
        }
        self.last_ms = now;
        self.movement.0 += self.velocity.0 * dt;
        self.movement.1 += self.velocity.1 * dt;
        let decay = 0.996_f32.powf(dt);
        self.velocity.0 *= decay;
        self.velocity.1 *= decay;
        if self.speed() < 0.02 || ld32(MAP_WIDGET) == 0 {
            self.gliding = false;
        }
    }

    /// The press held back becomes the game's, and the move since.
    fn pass(&mut self) {
        self.state = State::Passing;
        input::deliver(&self.held);
        if self.last != (self.held.x, self.held.y) {
            deliver_move(self.last, self.held.source);
        }
    }

    /// Whether the press held back is a drag, a press for the game, or not known yet.
    fn decide(&mut self) {
        let (dx, dy) = (self.last.0 - self.held.x, self.last.1 - self.held.y);
        if self.pump_seen && dx * dx + dy * dy > self.slop() * self.slop() {
            let map = ld32(MAP_WIDGET);
            if map != 0 && ld32(HOVERED) == map {
                self.state = State::Dragging;
                self.movement = (-dx as f32, -dy as f32);
                self.velocity = (0.0, 0.0);
                self.last_ms = peek_ms();
            } else {
                self.pass(); // not on the map
            }
        } else if peek_ms() - self.held_ms >= HOLD_MS {
            self.pass();
        }
        self.pump_seen = true;
    }

    /// Whether the release is ours.
    fn release(&mut self, e: &Event) -> bool {
        match std::mem::replace(&mut self.state, State::Idle) {
            State::Pressed => {
                // A click: where the press was, then the release.
                input::deliver(&self.held);
                input::deliver(&Event {
                    x: self.held.x,
                    y: self.held.y,
                    ..*e
                });
                true
            }
            State::Dragging => {
                // The pointer is where the drag ended.
                deliver_move((e.x, e.y), e.source);
                if peek_ms() - self.last_ms > 80 {
                    self.velocity = (0.0, 0.0); // held still before letting go
                }
                self.gliding = e.source != SRC_MOUSE && self.speed() > 0.05;
                self.last_ms = peek_ms();
                true
            }
            State::Idle | State::Passing => false,
        }
    }
}

fn deliver_move((x, y): (i32, i32), source: i32) {
    input::deliver(&Event {
        kind: EV_MOUSE_MOVE,
        x,
        y,
        source,
        ..Event::default()
    });
}

fn filter(e: &Event) -> bool {
    let d = DRAG.get();
    match e.kind {
        EV_MOUSE_BUTTON if e.button == 1 && e.down != 0 => d.press(e),
        EV_MOUSE_BUTTON if e.button == 1 => d.release(e),
        EV_MOUSE_MOVE if d.state == State::Pressed => {
            // The game keeps the press's place, until it is known what it is.
            d.last = (e.x, e.y);
            true
        }
        EV_MOUSE_MOVE if d.state == State::Dragging => {
            d.drag_to(e.x, e.y);
            true
        }
        _ => false,
    }
}

unsafe extern "C" fn pump(c: *mut Cpu) {
    let d = DRAG.get();
    if d.state == State::Pressed {
        d.decide();
    }
    if d.gliding {
        d.glide();
    }
    let (dx, dy) = (d.movement.0 as i32, d.movement.1 as i32);
    if dx == 0 && dy == 0 {
        return;
    }
    d.movement.0 -= dx as f32;
    d.movement.1 -= dy as f32;
    let map = ld32(MAP_WIDGET);
    if map != 0 {
        keeping_cpu(c, |c| {
            c.r[ECX] = map + W_IMAGE;
            c.r[EDX] = dx as u32;
            call_guest(c, SCROLL_BY, &[dy as u32]);
        });
    }
}

// ---- the edge ----

/// How far an edge scrolls: the milliseconds since its last step times a rate, a double the game
/// reads from here (the manifest's code: it was a constant 0.75). The game made each step at
/// least 45 ms long and stepped once a frame, so the map scrolled faster the faster the game ran
/// (and in jumps of 45 ms); with no least step, it scrolls by the time that passed, as smoothly
/// as the frames come (a pass within the same millisecond moves nothing, and the time goes on to
/// the next). The map's rate is what it scrolled at 30 frames a second (45 ms of 0.75 every
/// 33 ms); other edges keep the game's 0.75 (they step less often than every 45 ms).
const VAR_EDGE_RATE: u32 = PATCH_VARS + 0x08;
const GAME_RATE: f64 = 0.75;
const MAP_RATE: f64 = 0.75 * 45.0 / (1000.0 / 30.0);

fn set_rate(rate: f64) {
    // SAFETY: the patch variables' page is committed with the process data, before the patches
    // are registered.
    unsafe { slice(VAR_EDGE_RATE, 8) }.copy_from_slice(&rate.to_le_bytes());
}

/// Whether the widget is an edge that scrolls the map.
fn is_map_edge(w: u32) -> bool {
    let map = ld32(MAP_WIDGET);
    map != 0 && ld16(w + EDGE_TARGET) == ld16(map + W_NUMBER)
}

unsafe extern "C" fn edge_repeat(c: *mut Cpu) {
    let of_map = is_map_edge((*c).r[ECX]);
    if of_map && edge_off() {
        return ret(&mut *c, 0, 0);
    }
    set_rate(if of_map { MAP_RATE } else { GAME_RATE });
    original(c, EDGE_REPEAT);
}

/// The mouse over a widget shows the widget's cursor (0 for none): the widget's handler of the
/// mouse has just read it at `CURSOR_ENTER` (in ax, the widget in esi) and puts it up, and on
/// leaving reads it again at `CURSOR_LEAVE` (in ax, the widget in ecx) and puts the cursor before
/// it back. An edge of the map shows an arrow that way; where edge scrolling is off it shows
/// none, and on leaving restores nothing it did not put up.
const CURSOR_ENTER: u32 = 0x0051_f041;
const CURSOR_LEAVE: u32 = 0x0051_f0a6;

/// The edge widget entered without its arrow.
static NO_ARROW: Global<u32> = Global::new(0);

unsafe extern "C" fn cursor_enter(c: *mut Cpu) {
    let c = &mut *c;
    let w = c.r[ESI];
    if c.r[EAX] & 0xffff != 0 && is_map_edge(w) && edge_off() {
        c.r[EAX] &= 0xffff_0000;
        *NO_ARROW.get() = w;
    }
}

unsafe extern "C" fn cursor_leave(c: *mut Cpu) {
    let c = &mut *c;
    if c.r[ECX] == *NO_ARROW.get() {
        c.r[EAX] &= 0xffff_0000;
        *NO_ARROW.get() = 0;
    }
}

// ---- the check boxes' texts ----

/// The texts in guest memory, once asked for.
static GUEST_TEXTS: Global<[[u32; lang::LANGS]; lang::TEXT_COUNT]> =
    Global::new([[0; lang::LANGS]; lang::TEXT_COUNT]);

/// A text of ours for the game; 0 if there is no memory for it.
unsafe fn guest_text(t: Text) -> u32 {
    let at = &mut GUEST_TEXTS.get()[t as usize][lang::lang() as usize];
    if *at == 0 {
        let s = lang::tr(t);
        // (Cleared: the text ends in a NUL.)
        *at = heap_alloc(0, s.len() as u32 + 1, true);
        if *at != 0 {
            slice(*at, s.len()).copy_from_slice(s);
        }
    }
    *at
}

unsafe extern "C" fn text(c: *mut Cpu) {
    let ours = match (*c).r[ECX] {
        TEXT_SHIFTING => guest_text(Text::NoEdgeScroll),
        TEXT_SHIFTING_TIP => guest_text(Text::NoEdgeScrollTip),
        TEXT_FULL_SCREEN => guest_text(Text::RecompOptions),
        TEXT_FULL_SCREEN_TIP => guest_text(Text::RecompOptionsTip),
        _ => 0,
    };
    if ours != 0 {
        return ret(&mut *c, ours, 0);
    }
    original(c, TEXT);
}

pub fn register() {
    input::set_filter(filter);
    input::add_pump_hook(pump);
    hook(EDGE_REPEAT, edge_repeat);
    on_point(CURSOR_ENTER, cursor_enter);
    on_point(CURSOR_LEAVE, cursor_leave);
    set_rate(GAME_RATE);
    hook(TEXT, text);
}
