# Tropico 1: resolutions beyond the game's own

What `app/src/patches/tropico1/resolution.rs` changes and why. Every address was
found by the [Tropico resolution patch](https://github.com/mulgrath/tropico-resolution-patch)
(MIT), whose `dev/FINDINGS.md` records how; this page describes what the game
does at each place in our own words. That patch changes the game in memory as
it runs; here the same changes are made when the game is lifted (the
manifest's `[patch]`) and through the runtime (`app/src/patches/`). Addresses are in
`Tropico.EXE` of the GOG release 2.1.0.14.

## The resolutions the game knows

The game keeps five resolutions in a table of `{ width, height }` dwords at
`0x005a0fa0`: 640x480, 800x600, 1024x768, 1280x1024 and 1600x1200 (slot 4).
The table cannot grow; a new resolution has to take a slot. Slot 4 is the one
to take: it is the largest, and the stock widths must stay unique, because
the game finds a mode's slot by its width.

- It offers only the slots narrower than the desktop (`GetDeviceCaps`
  `HORZRES`). Our desktop is 2048 wide, larger than any slot.
- It also asks DirectDraw whether the mode exists: our DirectDraw lists the
  chosen resolution beside its own.
- A comparison chain at `0x0052d15a` maps a mode back to its slot with the
  numbers 1600 and 1200 written into the code. The manifest's operands make
  those two comparisons read slot 4 from the table instead, so the table alone
  decides (and at the stock size nothing changes).

## The world

- The world's extent is clamped to twice the screen in virtual units, 3200 x
  2400, by constants at `0x0046b146`, `0x0046b150`, `0x0046b167` and
  `0x0046b172`. They are read from the patch variables at `0x0001f000` and
  `0x0001f004`, which hold twice slot 4.
- The image the world is painted into is sized for the stock slot 4 when it
  is made. The painter at `0x00526220` takes the image in `ecx`; the world's
  own call returns to `0x0050b15b`. At the chosen resolution the wrapper sets
  the image's pixel width and height (`+0x10`, `+0x14`) to the screen's and
  its view (`-0x6b`, `-0x69`, 16-bit) to the whole virtual screen, 3200 x 2400.
  The small detail view in a corner is painted through the same call; it is
  told apart by its width (less than half the screen).
- The screen is drawn from rectangles marked for drawing: `0x004e6e40`
  (fastcall: left and top in `ecx` and `edx`, then right, bottom and a layer
  on the stack, in pixels, cut to the screen's size, the 16-bit words at
  `0x0060c18c` and `0x0060c18e`; `0x004e6dd0` is the same in virtual units).
  After a change to the chosen resolution the game marks only what the world
  covered at the stock size, and the rest stayed black (beside and above the
  HUD) until something there was drawn again. When the wrapper gives the
  world the screen's size, and after a change while playing, the
  whole screen is marked every 50 ms for a second, from the message loop.

- The world's painter draws the map's objects whose place is within the
  screen and a margin around it: 575 pixels beside it and 880 below it at
  the nearest zoom, halved for each step out, put at `0x00613b88` and
  `0x00614124` just before `0x00526444`. An object's place is near the
  middle of its foot, and the margin was less than half of the widest
  buildings: a building still partly on screen at the right edge was not
  drawn (the palace with some ten pixels of it left). A patch point there
  doubles both margins.

## Movies

- The movie blit clamps its destination to the source size (two `jl` at
  `0x00532065` and `0x00532075`): made unconditional jumps, a movie may be
  drawn larger than it is.
- The movie in the HUD's bottom-right panel is a widget whose record says
  "copy 1:1" and "size the widget to the movie". Its constructor copies those
  flags to `+0x7a` and `+0x7e`; at `0x00530a51`, just after, a patch point sets
  them to "scale to the widget" and "keep the widget's size" for that one
  widget (the virtual rectangle 2572,1481 560x560), and for the credits'
  dancers (1240x1240).
- The scaler (in `0x00531990`) draws the part of a movie widget that is to be
  drawn from the part of the movie under it. It divides the part's left,
  right and bottom by the widget's scale (widget / movie: the x scale in
  `st(1)`, the y scale, a float, at `[esp+0x38]`), but its top by the x scale
  too, and it steps through the movie by the movie part's size over the
  whole widget's size less one (`[esp+0x4c]`, `[esp+0x40]`) instead of the
  part's (`[esp+0x1c]`, `[esp+0x20]`). Drawing a whole widget, or at the same
  scale both ways, that is the same, and the game itself draws movies at
  their own size. Scaled up to another shape (the window's size), the band
  behind the loading screen's text (a part of the widget showing the last
  frame of `s_f2o.bik`) showed a squeezed strip from the wrong rows. At
  `0x00531fcb`, before the top's division, a patch point makes `st(0)` top
  times x / y, so that it comes out divided by the y scale, and puts the
  part's size less one into the two divisors.

## The art

The HUD and the menus are drawn from art made for each of the five stock
sizes, picked by the file's extension (slot 4's is `.i16`); a loose file in
`data\` is found before the one in the archives. `art.rs` drives the
Tropico resolution patch's art generator (`app/src/patches/tropico1/artgen.rs`),
which rescales the 1600x1200 set to the chosen size, its fonts by height/1080
(drawn from a larger size of the same face where there is one), and writes
it to `data/` in the user directory. A set is made once per resolution and
set of archives (the marker `data/ARTSET-MODE.txt`) and removed when no
resolution is chosen (`data/ARTSET-MANIFEST.txt`). It takes about 0.3 s
natively and 4 s in a browser.

The game lists the loose files of `data\` only once, at start (`0x004eec70`,
before it opens the archives), in a list at `0x0061380c` of 0x14-byte nodes
{ hash of the name, open handle, size, name, next }; a file is known by its
place in it, and the last one found that way is remembered at `0x00613810`
(its place at `0x005a12d4`). Art made or removed while the game runs would
not be seen (the HUD was then drawn from the archive's 1600x1200 pieces), so
after the art changes the patch frees the list's nodes with the game's own
allocator (`0x004e5800`, as its cleanup at `0x004ef01a` does), forgets the
remembered node, and calls `0x004ef840`, which nothing in the game calls
and which lists `data\` again.

The HUD's readouts (treasury, Swiss account, population, date) use colour 2
of the text markup's `[Cn]` table at `0x00594fe8`, a grey that is hard to
read on the rescaled art: it is made white (`0x7fff`).

## Rotated labels

The tabs of the options book and of the yearbook, and the building panel's
labels, are text turned on its side. The drawer (`0x004526d0`, reached
through a jump at `0x00402ba3`; its 17th argument is the rotation, 1 and 3
on the side) turns its box into pixels correctly, makes an image for the
text with width and height swapped, and calls the text renderer
(`0x00453ef0`, the call at `0x00450f8f`) to lay the text out in it, passing
the box as (0, 0, height, width) in virtual units. The renderer turns a
width into pixels with the screen's x scale (`0x005a0ffc`) and a height with
its y scale (`0x005a1004`), so the label's height, a length along the
screen's y axis, is scaled as an x length. At 4:3 the scales are equal;
away from it the text is laid out in a box of the wrong size and placed
off its tab: at 16:9 it hangs out, at 20:9 (phones) or 21:9 (ultrawide) it
is cut off.

`app/src/patches/tropico1/vtext.rs` wraps the drawer to know when the text is on
its side, and at the call (a patch point) gives those two arguments in the
units the renderer reads them in (height times ys/xs, width times xs/ys).
The box then has the image's size in pixels at every aspect. The Tropico
resolution patch found the error and moved the box by numbers measured at
16:9; correcting the box's size instead holds at every aspect.

## Following the window

With `resolution = window` (config.json; "This window's size" in the browser
player) slot 4 is the size the game is shown in (`rc_platform::area`: the window,
the screen in full screen, the page in a browser) divided by the scale, and
the game plays everything there:

- The routine that applies video settings, `0x00515450` (fastcall: two
  settings in `ecx` and `edx`, then on the stack another, the resolution slot
  and the windowed flag; -1 keeps a setting), is wrapped: a request for slots
  0 to 3 becomes slot 4, so the menus too are drawn at it, from the art the
  generator makes for them.
- From the message loop, when the window has kept a new size for half a
  second, slot 4 takes it (with new art) and the routine is called for slot 4.
  It does nothing when asked for the settings already in effect (it compares
  them with the video settings at `[0x00612fec]`, the slot at `+0x18`), so
  that slot is first made to differ.

A window too narrow for slot 4 (1280 or less after the scale) gets the
smallest width slot 4 may have, at the window's shape, shown smaller.

## Choosing it

The resolution is chosen in the settings menu; the options page's slider for
it (widget `0x1ea4`, with the slot as its position) is off the page
([tropico1-options.md](tropico1-options.md)). The menu's choices are all the
window's size, divided. When slot 4 did not follow the window before (one of
the game's own sizes was set), it does from then on, and the game changes to
it at once; on the setup screen of the main menu (the game's state at
`0x005d6af0` is `0xb`), which has a size of its own, with the next game.

## The limits

- Wider than 1280 (the stock widths must stay unique, and slot 4 is the
  largest), at most 4096x3072.
- A width that is a multiple of 4: rows are not padded.
