// SPDX-License-Identifier: MIT
//! Gamepad and touch, from SDL events pushed into its queue (no window, no devices).

use super::*;

fn drain() -> Vec<Event> {
    std::iter::from_fn(poll).collect()
}

fn push(mut ev: SDL_Event) {
    // SAFETY: a whole event, copied by SDL.
    assert!(unsafe { SDL_PushEvent(&mut ev) });
}

fn button(b: SDL_GamepadButton, down: bool) {
    let mut ev = SDL_Event::default();
    ev.gbutton.r#type = if down {
        SDL_EVENT_GAMEPAD_BUTTON_DOWN
    } else {
        SDL_EVENT_GAMEPAD_BUTTON_UP
    };
    ev.gbutton.button = b.0 as u8;
    ev.gbutton.down = down;
    push(ev);
}

fn finger(kind: SDL_EventType, id: u64, x: f32, y: f32) {
    let mut ev = SDL_Event::default();
    ev.tfinger.r#type = kind;
    ev.tfinger.touchID = SDL_TouchID(1);
    ev.tfinger.fingerID = SDL_FingerID(id);
    (ev.tfinger.x, ev.tfinger.y) = (x, y);
    push(ev);
}

/// What SDL makes of a finger: the pointer pressed, moved and lifted.
fn pointer(kind: SDL_EventType, x: f32, y: f32) {
    let mut ev = SDL_Event::default();
    if kind == SDL_EVENT_MOUSE_MOTION {
        ev.motion.r#type = kind;
        ev.motion.which = SDL_TOUCH_MOUSEID;
        (ev.motion.x, ev.motion.y) = (x, y);
    } else {
        ev.button.r#type = kind;
        ev.button.which = SDL_TOUCH_MOUSEID;
        ev.button.button = SDL_BUTTON_LEFT as u8;
        ev.button.down = kind == SDL_EVENT_MOUSE_BUTTON_DOWN;
        (ev.button.x, ev.button.y) = (x, y);
    }
    push(ev);
}

fn mouse() -> Vec<(i32, i32, i32, i32, i32)> {
    drain()
        .iter()
        .map(|e| (e.kind, e.button, e.down, e.x, e.y))
        .collect()
}

#[test]
fn gamepad_and_touch() {
    // SAFETY: SDL's start, with drivers that need no display.
    unsafe {
        SDL_SetHint(SDL_HINT_VIDEO_DRIVER, c"dummy".as_ptr());
        assert!(SDL_Init(SDL_INIT_VIDEO | SDL_INIT_EVENTS));
    }
    drain();

    // Buttons: A clicks, B right-clicks, the shoulders turn the wheel, the pad scrolls.
    button(SDL_GAMEPAD_BUTTON_SOUTH, true);
    button(SDL_GAMEPAD_BUTTON_EAST, true);
    button(SDL_GAMEPAD_BUTTON_RIGHT_SHOULDER, true);
    button(SDL_GAMEPAD_BUTTON_DPAD_LEFT, true);
    let got: Vec<_> = drain()
        .iter()
        .map(|e| (e.kind, e.button, e.delta, e.vk, e.down))
        .collect();
    assert_eq!(
        got,
        [
            (EV_MOUSE_BUTTON, 1, 0, 0, 1),
            (EV_MOUSE_BUTTON, 2, 0, 0, 1),
            (EV_WHEEL, 0, 120, 0, 0),
            (EV_KEY, 0, 0, 0x25, 1),
        ]
    );

    const PRESS: (i32, i32, i32) = (EV_MOUSE_BUTTON, 1, 1);
    const LIFT: (i32, i32, i32) = (EV_MOUSE_BUTTON, 1, 0);
    let at = |e: (i32, i32, i32), x, y| (e.0, e.1, e.2, x, y);
    let moved = |x, y| (EV_MOUSE_MOVE, 0, 0, x, y);

    // A tap clicks.
    pointer(SDL_EVENT_MOUSE_BUTTON_DOWN, 100.0, 80.0);
    pointer(SDL_EVENT_MOUSE_BUTTON_UP, 100.0, 80.0);
    assert_eq!(mouse(), [at(PRESS, 100, 80), at(LIFT, 100, 80)]);

    // Moved: the press, then the moves.
    pointer(SDL_EVENT_MOUSE_BUTTON_DOWN, 100.0, 80.0);
    pointer(SDL_EVENT_MOUSE_MOTION, 105.0, 80.0);
    assert!(mouse().is_empty());
    pointer(SDL_EVENT_MOUSE_MOTION, 130.0, 80.0);
    assert_eq!(mouse(), [at(PRESS, 100, 80), moved(130, 80)]);
    pointer(SDL_EVENT_MOUSE_BUTTON_UP, 130.0, 80.0);
    assert_eq!(mouse(), [at(LIFT, 130, 80)]);

    // Held still: the press comes after a moment.
    pointer(SDL_EVENT_MOUSE_BUTTON_DOWN, 100.0, 80.0);
    assert!(mouse().is_empty());
    std::thread::sleep(std::time::Duration::from_millis(TOUCH_WAIT_MS + 20));
    assert_eq!(mouse(), [at(PRESS, 100, 80)]);
    pointer(SDL_EVENT_MOUSE_BUTTON_UP, 100.0, 80.0);
    assert_eq!(mouse(), [at(LIFT, 100, 80)]);

    // A second finger: the first one's press is no click, and pinching turns the wheel.
    finger(SDL_EVENT_FINGER_DOWN, 1, 0.3, 0.5);
    pointer(SDL_EVENT_MOUSE_BUTTON_DOWN, 100.0, 80.0);
    finger(SDL_EVENT_FINGER_DOWN, 2, 0.4, 0.5);
    let mut pinch = SDL_Event::default();
    pinch.pinch.r#type = SDL_EVENT_PINCH_UPDATE;
    pinch.pinch.scale = 1.6;
    push(pinch);
    let notches: Vec<_> = drain().iter().map(|e| (e.kind, e.delta)).collect();
    assert_eq!(notches, [(EV_WHEEL, 120), (EV_WHEEL, 120)]);
    pointer(SDL_EVENT_MOUSE_BUTTON_UP, 100.0, 80.0);
    for id in 1..=2 {
        finger(SDL_EVENT_FINGER_UP, id, 0.5, 0.5);
    }
    assert!(drain().is_empty());
    assert!(!INPUT.get().menu_wanted);
}
