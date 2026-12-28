# Tropico 1: scrolling the map

What `app/src/patches/tropico1/scroll.rs` changes and why (issue #1). Addresses are
in `Tropico.EXE` (GOG 2.1.0.14).

## How the game scrolls

- The map is a widget (`[0x0060a65c]`, 0 while there is no map); its view of
  the world, an image, is at `+0x7a` of it, with the view's position at
  `+0x08` (x) and `+0x0c` (y) in screen pixels at the current zoom.
- `0x005107a0` scrolls an image by (dx, dy) screen pixels: the image in
  `ecx`, dx in `edx`, dy on the stack. It ends in `0x005107c0`, which keeps
  the view on the island. The game calls it through the pointer at
  `0x0060a640`.
- The edges of the screen are invisible widgets. While the mouse is over
  one, `0x0051edc0` (the widget in `ecx`) has the widget it names by number
  at `+0x84` (the map) scroll in its direction, through `0x0050b340`, the
  map's handler, at a speed that grows the longer the mouse stays.
- The widget under the mouse is at `0x0060a694`.

They were found with memory snapshots (gdb) taken while the mouse rested at
the edge and in the middle, and watchpoints on what changed.

## Dragging

The runtime gives every pointer event its source: mouse, touch or pen (SDL
marks the mouse events it makes from a finger or a pen), and lets a patch
filter the input before the game gets it (`set_filter` and `deliver` in
`hle/rust/user32/input.rs`).

A press of the left button is held back when there is a map and the press
is on it: with a mouse or a pen, when the map is the widget under it; with
a finger, always, as the game has not yet seen where it came down. Then:

- released before moving further than 6 pixels (14 for a finger): the game
  gets the press and the release, a click;
- moved further, on the map: it drags the map (`0x005107a0` with the
  pointer's movement, from the message pump), and the game sees neither the
  press nor the moves, only the pointer where the drag ended;
- moved further, not on the map (with a finger, known only now), or held
  still for a quarter of a second: the game gets the press and goes on from
  there, so sliders and buttons held down work as before.

A finger or a pen that lets go while moving leaves the map gliding on at the drag's
speed, slowing down (0.4% per millisecond), until the next press. With a
mouse it stops at once.

## Edge scrolling

`0x0051edc0` does nothing for the map's edges when the last pointer event
came from a finger (the pointer stays where a finger left it, often at an
edge), or when the options page's box "No edge scrolling" is ticked.

The edges show an arrow while the mouse is over them: a widget's cursor
(`+0x7a`, 0 for none) is read when the mouse enters it (`0x0051f03d`, the
widget in `esi`) and put up, and read again when it leaves (`0x0051f0a0`,
the widget in `ecx`) to put the cursor before it back. Where edge scrolling
is off, the map's edges read as having none (patch points just after both
reads), on leaving only if they did on entering.

That box was the reduction of "graphics shifting", a fix for hardware 3D,
which is not offered here. Its widget (`0x1eaa`) stays on the page, moved up
under the other check boxes; the page ticks it when the settings' byte at
`+0x97` is 0 and toggles that byte itself, and the game keeps it in its
settings file. The text lookup (`0x004f1f40`, the number in `ecx`) gives our
label and tooltip for its texts 3211 and 3212, in the game's language
(`lang.rs`).

## The speed at the edge

While the mouse is at an edge, `0x0051edc0` runs on every pass of the
game's loop (the edge's repeat interval at `+0x80` is 0). Each pass it takes
the milliseconds since its last step (`+0x98`), at least 45 (and at most 400,
800 after eight seconds), times the rate 0.75 (the double at `0x0057c340`),
and has the map's view scroll by that many virtual units (through the map
widget's method `0x0050b340`). The least of 45 ms was made for machines that
took longer than that for a pass: with faster passes the map scrolled 45 ms
worth each pass, faster the faster the game ran, and in jumps.

The manifest's code makes the least 0 and has the rate read from the patch
variable at `0x0001f008`. For the map's edges `scroll.rs` puts there
0.75 x 45 / 33.3 (about one virtual unit a millisecond, about 680 pixels a
second at 1024 wide): the speed the map had when the game showed 30 frames a
second, as it did on a 60 Hz screen, where the game's two copies to the
screen each pass each waited for the display. Other widgets that repeat
while the mouse is over them keep 0.75 (they step less often than every
45 ms, so the least never mattered). The map now scrolls by the time that
passed, in steps as small as the frames come, at the same speed whatever
the frame rate.
