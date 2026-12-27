# Tropico 1: the size and the shape of the interface

What `app/src/patches/tropico1/interface.rs` changes and why: a smaller
interface on the island (the setting `interface`, 50 to 100 %), and one that
keeps its shape on a wide screen (`split_hud`). Addresses are in `Tropico.EXE`
of the GOG release 2.1.0.14.

## Units and pixels

- Pages, widgets and the mouse are in units of a virtual screen of 3200 x 2400.
  Four floats turn them into pixels and back: `0x005a0ffc` and `0x005a0ff8`
  across, `0x005a1004` and `0x005a1000` down. Only `0x00514e60`, which takes a
  video mode, computes them, from the size of the slot in effect.
- With a layout of ours both axes have one factor: the largest with which
  3200 x 2400 fits the screen, times the interface's size. The virtual screen is
  then as many units as the screen has room for (6096 x 3429 for 1920x1080 at
  70 %). At 100 %, with the panel in one part, nothing is changed.
- Pictures are not scaled when drawn. The set of art for a slot is told by two
  digits in the files' names (`0x005a12d8`, a string for each slot). While the
  layout is on they all point to `17`, a set of `art.rs` beside the screen's,
  made for the size 3200 x 2400 units have. `0x004ef300` reads all loaded
  pictures again, `0x004ef470` works out the fonts' measures.
- That set has to be complete, as the game has no files of its own to fall back
  on. One piece, the glass gauge of a person's page, is an animation with frames
  behind the end of the regular regions, and is made by a function of its own.

## When

- `0x00435610` enters one of the game's states: 1 is the island, 11 the setup
  screen. The layout is on in state 1 only; the menus keep the whole screen.
- The settings are compared from the message loop, so a change in the settings
  menu applies while playing: everything that is loaded is moved by the
  difference between the layouts.

## Where things go

- A page is loaded from its file by `0x004e87c0`, with its place as arguments;
  drawing, clicks and the marking for drawing all add the page's place. So the
  pages of what is selected (`bldgdtl`, `unitdtl`, `addbldge`, `info`, `edict`,
  `bp*`) are moved as a whole with the right part of the panel, and every other
  one by half of what the screen is larger. `filerq` is centred by the game.
- The HUD (`mainwin`, `vertbutt`, `tutorial`) fills the screen. Its widgets are
  moved one by one as they are added (`0x004e8710`): those of the panel left of
  x = 1060 go down, the others down and to the right; the strips that scroll at
  the edges stay on them; the status line is under the right part alone.
- The panel's picture (widget 333) is drawn twice by `0x00502660`, cut at
  x = 1070, once at each side.
- The pages of what is selected reach over the post left of that cut; they are
  cut there too (`0x004e80d0` draws a page, `0x004e81a0` its marked parts, for
  each of which `0x004e7150` sets the clipping).
- The tutorial's red circle (widget 21000) is a picture as large as the screen
  whose sprites have the circle in different places. It is moved as the part of
  the panel under the sprite's middle.

## The island

- `0x004f4aa0` fits the view into a rectangle from the table at `0x005a7500`
  (five sizes for each slot): the whole screen while the layout is on. The
  widgets of the view (253) and of the area behind it (268) get the virtual
  screen's size, and so does the view in `resolution.rs`'s painter.
- `0x0052bab0` tells whether a point is on a widget. The view is now under the
  panel as well; where the panel's picture has something (`0x0052b750`), the
  view is not hit.

## Numbers in the code

- A page is dragged within 3199 x 2399 (`0x004e868b` to `0x004e86aa`), and the
  short message over the island has a fixed box (`0x004e6cbf` to `0x004e6d46`,
  and as floats at `0x0057dbc8`). The manifest's operands read them from the
  patch variables from `0x0001f010`.
- Scrolling with the right button turns units into pixels by two constants of
  its own (`0x0057d380`, `0x0057d370`); they are set for the layout's factor.
