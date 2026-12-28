# Tropico 1: the size and the shape of the interface

What `app/src/patches/tropico1/interface.rs` changes and why: a smaller
interface on the island (the setting `interface`, 50 to 100 %), and one that
keeps its shape on a screen that is not 4:3, on the island and in the menus.
Addresses are in `Tropico.EXE`
of the GOG release 2.1.0.14.

## Units and pixels

- Pages, widgets and the mouse are in units of a virtual screen of 3200 x 2400.
  Four floats turn them into pixels and back: `0x005a0ffc` and `0x005a0ff8`
  across, `0x005a1004` and `0x005a1000` down. Only `0x00514e60`, which takes a
  video mode, computes them, from the size of the slot in effect.
- With a layout of ours both axes have one factor: the largest with which
  3200 x 2400 fits the screen, times the interface's size. The virtual screen is
  then as many units as the screen has room for (6096 x 3429 for 1920x1080 at
  70 %). At 100 % on a screen of 5:4 to 4:3 nothing is changed.
- Pictures are not scaled when drawn. The set of art for a slot is told by two
  digits in the files' names (`0x005a12d8`, a string for each slot). While the
  layout is on they all point to a set of `art.rs` beside the screen's, made for
  the size 3200 x 2400 units have: `17` for the island at a smaller size, `18`
  for everything at full size on a screen of another shape. `0x004ef300` reads all loaded
  pictures again, `0x004ef470` works out the fonts' measures.
- That set has to be complete, as the game has no files of its own to fall back
  on. One piece, the glass gauge of a person's page, is an animation with frames
  behind the end of the regular regions, and is made by a function of its own.

## When

- `0x00435610` enters one of the game's states: 1 is the island, 11 the setup
  screen. The interface's size counts in state 1 only; the menus are as large as
  fits.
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
- The game cuts off the fractions of the picture's size and place, each for
  itself. In about every other window size a row or column was missing at the
  bottom or the right, and the world showed there; the last one is drawn once
  more then, moved.
- The pages of what is selected reach over the post left of that cut; they are
  cut there too (`0x004e80d0` draws a page, `0x004e81a0` its marked parts, for
  each of which `0x004e7150` sets the clipping).
- The tutorial's red circle (widget 21000) is a picture as large as the screen
  whose sprites have the circle in different places. It is moved as the part of
  the panel under the sprite's middle.

## Pages that fill the screen

The menus, the setup pages, the movies between them, the loading screen, the
high scores and the credits are pages of 3200 x 2400 at 0,0. They are centred
like any other, and what is beside them stays black.

- `0x004e62d0` draws nothing until the rectangle marked for drawing is the
  whole screen, if `0x0061aec4` asks for that. A centred page never marks all of
  it; when all of the page is marked, the patch marks the screen.
- Some pages draw lines, boxes and texts at fixed places of the screen. The game
  has an origin for drawing (`0x0061308c` turns it on, `0x0060a824` and
  `0x0060a820` in units, `0x0060c1a8` and `0x0060c1a4` in pixels), which it sets
  for a window that is not at 0,0; the patch sets it to the page around those
  functions (`0x00493150`, `0x00495190`, `0x00439b30`) and parts of functions
  (`0x00494aef` to `0x00494ee2`, `0x00462d1d` to its two ends). The links of the
  high scores are widgets made from places of the screen, and are moved at the
  two calls.
- The credits (`0x00439b50`) scroll over the screen's height, so only their x is
  the page's. The logo's y, far below the screen, did not fit 16 bits at large
  sizes, which crashed the game: it is kept just below the screen.
- The credits' dancers are movies of 248 x 248 in widgets of 1240 x 1240 units,
  copied 1:1 with the widget's size, beyond the movie's end at large sizes. They
  are scaled as the panel's movie is
  ([tropico1-resolution.md](tropico1-resolution.md)). The scaler has only the
  blocks copied that the last frame changed, and misses those of skipped frames;
  at `0x00531ec2` it is told to copy all.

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
