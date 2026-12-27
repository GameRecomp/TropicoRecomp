// SPDX-License-Identifier: MIT
//! Scrolling the map by dragging it, and scrolling at the screen's edge only where it helps, as
//! for Tropico; see docs/notes/tropico2-scroll.md.
//!
//! - A press of the left button (a finger, a pen) on the world is held back until it either ends
//!   where it began (it is then given to the game: a click) or moves further than a few pixels:
//!   then it drags the world, and the game never sees it. Let go while moving, the world glides
//!   on and slows down.
//! - The game scrolls when the mouse is at the edge of the screen. With a touch screen, where
//!   the pointer stays wherever the last finger left it, that is off; the graphics page's box
//!   that was "Reduced Graphics Shifting" (a switch of the Direct3D device, which means nothing
//!   to the one here) turns it off for the mouse too.
//!
//! The game's own scrolling (the arrow keys, the edge) already goes by the time that passed,
//! whatever the frame rate; it is only made to start and stop softly.

use rc_hle::api::{Cpu, Global, ld8, ld32, ret, st32};
use rc_hle::user32::input;
use rc_platform::{EV_MOUSE_BUTTON, EV_MOUSE_MOVE, Event, SRC_TOUCH};
use rc_runtime::clock::peek_ms;
use rc_runtime::cpu::{ECX, ESP};
use rc_runtime::dispatch::on_point;
use rc_runtime::process::PATCH_VARS;

use super::{
    W_KIDS, W_MOUSE, W_NAME, call, call_method, guest_fns, hook, is_shown, name, original, parent,
    preserving, rect, resolution, with_parents,
};

/// The world's view (class TMapView): its scroll step (thiscall, called every pass) and its
/// scroll by a distance (thiscall: a pointer to the distance, x and y in screen pixels); after a
/// scroll the step has the view drawn again through its method at `MAP_REDRAW`.
const MAP_VTABLE: u32 = 0x0093_a438;
const MAP_STEP: u32 = 0x006c_1d20;
const MAP_SCROLL: u32 = 0x006c_1f80;
const MAP_REDRAW: u32 = 0x18;

/// The game's own scrolling: in the view, the directions (bits, which the table `DIR_OF` turns
/// into one of eight, -1 for none) and the speed (pixels a second).
const V_DIRS: u32 = 0x16c;
const V_SPEED: u32 = 0x170;
const DIR_OF: u32 = 0x0093_a3d0;
/// How far (of 200) each of the eight directions goes right and down for a pixel.
const DIRECTIONS: [(f32, f32); 8] = [
    (0.0, -200.0),
    (179.0, -179.0),
    (200.0, 0.0),
    (179.0, 179.0),
    (0.0, 200.0),
    (-179.0, 179.0),
    (-200.0, 0.0),
    (-179.0, -179.0),
];
/// It reaches its full speed after this long.
const EASE_MS: f32 = 150.0;

/// The edge: the current screen looks at the pointer (thiscall: something, then the pointer's x
/// and y) and starts or stops scrolling in the directions of the edges it is at.
const EDGE_CHECK: u32 = 0x006c_fe00;
const S_WIDTH: u32 = 0x40;
const S_HEIGHT: u32 = 0x44;

/// The box's preference (it was the Direct3D device's "reduced graphics shifting", kept in
/// Tropico2.ini). A click on the box toggles the device too, from `BOX_CLICK_RET`; the device
/// reads the preference at `DEVICE_READS` (compares, with the instruction after each), and reads
/// 0 there.
const NO_EDGE: u32 = 0x009b_68dc;
const DEVICE_TOGGLE: u32 = 0x008b_93f0;
const BOX_CLICK_RET: u32 = 0x006d_31fa;
const DEVICE_READS: [(u32, u32); 4] = [
    (0x008b_9504, 0x008b_950b),
    (0x008b_95b8, 0x008b_95bf),
    (0x008b_9682, 0x008b_9689),
    (0x008b_9bb3, 0x008b_9bba),
];

/// The window in the HUD's wheel that holds the view of what is selected.
const WHEEL_VIEW: u32 = name(b"_cir");

/// The distance to scroll by, in guest memory.
const VAR_DISTANCE: u32 = PATCH_VARS + 0x10;

/// A press held still this long is the game's (a button kept pressed).
const HOLD_MS: u64 = 250;
/// A press becomes a drag beyond this many pixels (of the frame).
const SLOP_MOUSE: i32 = 6;
const SLOP_TOUCH: i32 = 14;
/// Slower than these (pixels a millisecond) nothing starts to glide, and what glides stops.
const GLIDE_FROM: f32 = 0.05;
const GLIDE_TO: f32 = 0.02;

/// The world's view, as its step last saw it, and when.
static MAP: Global<(u32, u64)> = Global::new((0, 0));

/// How the view is moved.
#[derive(Clone, Copy)]
struct Motion {
    gliding: bool,
    /// Pixels a millisecond.
    velocity: (f32, f32),
    last_ms: u64,
    /// To scroll by, at the next chance.
    distance: (f32, f32),
}

static MOTION: Global<Motion> = Global::new(Motion {
    gliding: false,
    velocity: (0.0, 0.0),
    last_ms: 0,
    distance: (0.0, 0.0),
});

/// The game's own scrolling, while it goes on: since when, when it last moved the view, and how
/// fast.
#[derive(Clone, Copy)]
struct Keys {
    since: u64,
    last: u64,
    velocity: (f32, f32),
}

static KEYS: Global<Option<Keys>> = Global::new(None);

fn speed((x, y): (f32, f32)) -> f32 {
    x.abs() + y.abs()
}

fn edge_off() -> bool {
    input::source() == SRC_TOUCH || ld32(NO_EDGE) != 0
}

/// The world's view, while there is one.
fn the_map() -> Option<u32> {
    let (map, seen) = *MAP.get();
    if map == 0 {
        return None;
    }
    if ld32(map) != MAP_VTABLE || peek_ms() - seen > 1000 {
        MAP.get().0 = 0;
        return None;
    }
    Some(map)
}

/// The game's scrolling by the keys or the edge: eased in, by the speed it takes for this step.
fn step_by_keys(c: &mut Cpu, view: u32, full: u32, direction: (f32, f32)) {
    let now = peek_ms();
    let since = match *KEYS.get() {
        Some(keys) => keys.since,
        None => {
            MOTION.get().gliding = false;
            now
        }
    };
    let k = ((now - since) as f32 / EASE_MS).min(1.0);
    let k = k * (2.0 - k); // easing out of the start
    let eased = (full as f32 * k.max(0.05)) as u32;
    let fast = |along: f32| full as f32 * k / 1000.0 * along / 200.0;
    *KEYS.get() = Some(Keys {
        since,
        last: now,
        velocity: (fast(direction.0), fast(direction.1)),
    });
    st32(view + V_SPEED, eased);
    original(c, MAP_STEP);
    if ld32(view + V_SPEED) == eased {
        st32(view + V_SPEED, full);
    }
}

guest_fns! {
    /// The step runs for every map view: the island's, others that are not shown, and the one
    /// in the HUD's wheel, which shows the building or person selected.
    fn map_step(c) {
        let view = c.r[ECX];
        let in_wheel = || with_parents(view).any(|w| ld32(w + W_NAME) == WHEEL_VIEW);
        if !is_shown(view) || in_wheel() {
            return original(c, MAP_STEP);
        }
        *MAP.get() = (view, peek_ms());
        let (bits, full) = (ld32(view + V_DIRS), ld32(view + V_SPEED));
        let direction = (1..16)
            .contains(&bits)
            .then(|| ld32(DIR_OF + 4 * bits) as usize)
            .and_then(|d| DIRECTIONS.get(d));
        if let (Some(&direction), true) = (direction, full != 0) {
            return step_by_keys(c, view, full, direction);
        }
        if let Some(keys) = KEYS.get().take() {
            // It stopped: glide on, from when it last moved the view.
            let m = MOTION.get();
            m.velocity = keys.velocity;
            m.gliding = speed(m.velocity) > GLIDE_FROM;
            m.last_ms = keys.last;
        }
        if MOTION.get().gliding {
            glide(c); // with the game's step, every frame
        }
        original(c, MAP_STEP);
    }
}

/// The window that gets the mouse at (x, y) in `w`, as the game's hit test finds it: in a window
/// that is shown or takes the mouse, its children from the topmost down, then the window itself
/// if it takes the mouse. Dialogs are where they are drawn (further right on a wider screen).
/// The game also asks a window's behaviours, which may turn a point down (a round button's
/// corners): that is left out.
fn window_at(w: u32, x: i32, y: i32, depth: u32) -> Option<u32> {
    // Nothing of the HUD is there (`on_map` has looked).
    if w == 0 || depth > 32 || resolution::is_open_hud(w) {
        return None;
    }
    let (dx, dy) = resolution::drawn_by(w);
    let (left, top, width, height) = rect(w);
    let (left, top) = (left + dx, top + dy);
    if x < left || y < top || x >= left + width || y >= top + height {
        return None;
    }
    let mouse = ld8(w + W_MOUSE) != 0;
    if !mouse && !is_shown(w) {
        return None;
    }
    // The list backwards.
    let head = ld32(w + W_KIDS);
    let mut node = if head != 0 { ld32(head + 4) } else { 0 };
    let mut n = 0;
    while node != 0 && node != head && n < 4096 {
        let found = window_at(ld32(node + 8), x, y, depth + 1);
        if found.is_some() {
            return found;
        }
        node = ld32(node + 4);
        n += 1;
    }
    mouse.then_some(w)
}

/// The pointer is on the world, and nothing is drawn over it there: the window that gets the
/// mouse there is the view's, or its parent's (which takes the mouse for it).
fn on_map(x: i32, y: i32) -> bool {
    let Some(map) = the_map() else {
        return false;
    };
    if resolution::on_hud(x, y) {
        return false;
    }
    let top = with_parents(map).last().unwrap_or(map);
    window_at(top, x, y, 0).is_some_and(|w| w == map || w == parent(map))
}

// ---- dragging ----

/// A press on the world, held back.
#[derive(Clone, Copy)]
struct Press {
    event: Event,
    ms: u64,
    /// The pointer, as last seen.
    at: (i32, i32),
    /// The game has looked for messages since.
    pump_seen: bool,
}

#[derive(Clone, Copy)]
enum Drag {
    Idle,
    Pressed(Press),
    /// The world is dragged; the pointer, as last seen.
    Dragging((i32, i32)),
    /// The press was given to the game, which gets its release as well.
    Passing,
}

static DRAG: Global<Drag> = Global::new(Drag::Idle);

fn deliver_move((x, y): (i32, i32), source: i32) {
    input::deliver(&Event {
        kind: EV_MOUSE_MOVE,
        x,
        y,
        source,
        ..Event::default()
    });
}

/// The pointer has moved the world by (dx, dy).
fn dragged(dx: f32, dy: f32) {
    let now = peek_ms();
    let m = MOTION.get();
    m.distance.0 -= dx;
    m.distance.1 -= dy;
    let dt = (now - m.last_ms) as f32;
    if dt > 0.0 {
        // Smoothed over the last few moves.
        let k = dt / (dt + 30.0);
        m.velocity.0 += (-dx / dt - m.velocity.0) * k;
        m.velocity.1 += (-dy / dt - m.velocity.1) * k;
        m.last_ms = now;
    } else {
        m.velocity.0 -= dx / 16.0 * 0.5;
        m.velocity.1 -= dy / 16.0 * 0.5;
    }
}

fn pressed(e: &Event) -> bool {
    let m = MOTION.get();
    m.gliding = false;
    m.velocity = (0.0, 0.0);
    if !matches!(DRAG.get(), Drag::Idle) || !on_map(e.x, e.y) {
        return false;
    }
    *DRAG.get() = Drag::Pressed(Press {
        event: *e,
        ms: peek_ms(),
        at: (e.x, e.y),
        pump_seen: false,
    });
    true
}

fn moved(e: &Event) -> bool {
    match DRAG.get() {
        // The game keeps the press's place, until it is known what it becomes.
        Drag::Pressed(press) => press.at = (e.x, e.y),
        Drag::Dragging(at) => {
            let (dx, dy) = (e.x - at.0, e.y - at.1);
            *at = (e.x, e.y);
            dragged(dx as f32, dy as f32);
        }
        Drag::Idle | Drag::Passing => return false,
    }
    true
}

fn released(e: &Event) -> bool {
    match std::mem::replace(DRAG.get(), Drag::Idle) {
        Drag::Pressed(press) => {
            // A click: where the press was, then the release.
            input::deliver(&press.event);
            input::deliver(&Event {
                x: press.event.x,
                y: press.event.y,
                ..*e
            });
            true
        }
        Drag::Dragging(_) => {
            // The pointer is where the drag ended.
            deliver_move((e.x, e.y), e.source);
            let now = peek_ms();
            let m = MOTION.get();
            if now - m.last_ms > 80 {
                m.velocity = (0.0, 0.0); // held still before letting go
            }
            m.gliding = speed(m.velocity) > GLIDE_FROM;
            m.last_ms = now;
            true
        }
        Drag::Idle | Drag::Passing => false,
    }
}

fn filter(e: &Event) -> bool {
    match e.kind {
        EV_MOUSE_MOVE => moved(e),
        EV_MOUSE_BUTTON if e.button == 1 && e.down != 0 => pressed(e),
        EV_MOUSE_BUTTON if e.button == 1 => released(e),
        _ => false,
    }
}

fn scroll(c: &mut Cpu, dx: i32, dy: i32) {
    let Some(map) = the_map() else {
        return;
    };
    preserving(c, |c| {
        st32(VAR_DISTANCE, dx as u32);
        st32(VAR_DISTANCE + 4, dy as u32);
        c.r[ECX] = map;
        call(c, MAP_SCROLL, &[VAR_DISTANCE]);
        call_method(c, map, MAP_REDRAW, &[]);
    });
}

/// Moves the view by the glide since it last moved, and by what a drag left.
fn glide(c: &mut Cpu) {
    let m = MOTION.get();
    if m.gliding {
        let now = peek_ms();
        let dt = (now - m.last_ms) as f32;
        if dt > 0.0 {
            m.last_ms = now;
            m.distance.0 += m.velocity.0 * dt;
            m.distance.1 += m.velocity.1 * dt;
            let decay = 0.996f32.powf(dt);
            m.velocity.0 *= decay;
            m.velocity.1 *= decay;
            if speed(m.velocity) < GLIDE_TO || the_map().is_none() {
                m.gliding = false;
            }
        }
    }
    let (dx, dy) = (m.distance.0 as i32, m.distance.1 as i32);
    if dx != 0 || dy != 0 {
        m.distance.0 -= dx as f32;
        m.distance.1 -= dy as f32;
        scroll(c, dx, dy);
    }
}

guest_fns! {
    fn pump(c) {
        if let Drag::Pressed(mut press) = *DRAG.get() {
            let e = press.event;
            let (dx, dy) = (press.at.0 - e.x, press.at.1 - e.y);
            let slop = if e.source == SRC_TOUCH { SLOP_TOUCH } else { SLOP_MOUSE };
            if press.pump_seen && dx * dx + dy * dy > slop * slop {
                *DRAG.get() = Drag::Dragging(press.at);
                let m = MOTION.get();
                m.distance = (-dx as f32, -dy as f32);
                m.velocity = (0.0, 0.0);
                m.last_ms = peek_ms();
            } else if peek_ms() - press.ms >= HOLD_MS {
                *DRAG.get() = Drag::Passing;
                input::deliver(&e);
                if (dx, dy) != (0, 0) {
                    deliver_move(press.at, e.source);
                }
            } else {
                press.pump_seen = true;
                *DRAG.get() = Drag::Pressed(press);
            }
        }
        glide(c);
    }

    // ---- the edge ----

    /// With edge scrolling off, the pointer is in the middle of the screen as far as the edge is
    /// concerned: scrolling that began stops, and none begins.
    fn edge_check(c) {
        if edge_off() {
            let (screen, esp) = (c.r[ECX], c.r[ESP]);
            st32(esp + 8, ld32(screen + S_WIDTH) / 2);
            st32(esp + 12, ld32(screen + S_HEIGHT) / 2);
        }
        original(c, EDGE_CHECK);
    }

    // ---- the box ----

    fn device_toggle(c) {
        if ld32(c.r[ESP]) == BOX_CLICK_RET {
            return ret(c, 1, 0); // the box only sets the preference
        }
        original(c, DEVICE_TOGGLE);
    }

    fn device_read(_c) {
        *PREFERENCE.get() = ld32(NO_EDGE);
        st32(NO_EDGE, 0);
    }

    fn device_read_done(_c) {
        st32(NO_EDGE, *PREFERENCE.get());
    }
}

/// The preference, while the device reads 0.
static PREFERENCE: Global<u32> = Global::new(0);

pub fn register() {
    input::set_filter(filter);
    input::add_pump_hook(pump);
    hook(MAP_STEP, map_step);
    hook(EDGE_CHECK, edge_check);
    hook(DEVICE_TOGGLE, device_toggle);
    for (read, done) in DEVICE_READS {
        on_point(read, device_read);
        on_point(done, device_read_done);
    }
}
