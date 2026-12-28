# Tropico 1: the options page

What we learned about how the game builds its options page, for the patches
`options.rs` and `fullscreen.rs` in `app/src/patches/tropico1/`: settings that do
nothing on this runtime are off the page, and so are the resolution and the full
screen, which the settings menu has; a box opens that menu. Addresses are in `Tropico.EXE` (GOG 2.1.0.14; the releases
in all five languages have the same executable).

## The page

The options page (the game menu's *Options*, and the setup screen of the main
menu) has, under the volume and resolution sliders, three rows of two
buttons each (3D mode: software or hardware; colour depth: 16 or 8 bit;
sound quality: high or medium) and then two columns of check boxes, the
last of them for reducing "graphics shifting" (a workaround for some 3D
cards of the time).

On this runtime none of these four settings means anything: Direct3D is not
offered (only software 3D works), every frame is converted to 32 bits for
the host whatever depth the game draws in (8 bit only costs quality), the
mixer resamples either way, and the shifting fix is for
hardware 3D only.

## How the page is built

- Texts come from `data2/Tropico.lng`, looked up by number through the
  function at `0x004f1f40` (number in `ecx`) from a table the language
  loader (`0x004f1b70`) builds, held at `0x00613068`.
- The page is a list of widgets that are not described in the executable:
  their text numbers never appear as constants in the code.
- Each widget is added to its page by `0x004e8710`, a method of the page
  (`ecx`) taking the widget as its one stack argument. It is the one place
  every widget of the page passes through.
- A widget keeps the text number of its tooltip in a 16-bit field at offset
  `0x32`, and its place on the page as four 16-bit values (x, y, width,
  height) at `0x0b`, with a second copy at `0x4c`. Positions are in page
  units: rows are 100 units apart.
- A row of buttons has its label ("3D mode", ...) in a widget of its own
  without a tooltip, added just before the row's buttons at the same y. A
  check box draws its own label.

Tooltip numbers of the widgets involved:

| Widgets | Tooltips | y |
|---|---|---|
| resolution: slider (its value's label is widget `0x1ea5`) | 2843 | `0x1fe` |
| 3D mode: software, hardware | 2846, 2848 | `0x294` |
| colour depth: 16 bit, 8 bit | 2851, 2853 | `0x2f8` |
| sound quality: high, medium | 3207, 3209 | `0x35c` |
| check boxes, left: full screen, automatic yearbook, setup videos | 2855, 2865, 3204 | `0x3f2`, `0x456`, `0x4ba` |
| check boxes, right: auto save, grid, clouds | 2863, 2857, 2859 | the same |
| check box: reduce graphics shifting | 3212 | `0x51e` |

## The patch

The wrapper of `0x004e8710` moves the removed widgets (and the label added
just before a removed button at the same height) to x = `0x7000`, off the
page, where they are neither drawn nor under the mouse, and gives the check
boxes new rows from `0x21c` on, 100 units apart: on the left automatic
yearbook, setup videos, "Recomp Options" and "No edge scrolling" (the box for
graphics shifting, `tropico1-scroll.md`; it is 190 units high, for two lines,
where the others are 90, so it is the last), on the right auto save, grid and
clouds.
The widgets stay where the game expects them, so the game's own code that
reads and sets them is untouched.

## How it was found

By looking up which numbers the language file gives these texts, then
logging the text lookups (with the code addresses on the guest stack) while
opening the page, which led to the widget method that looks up a widget's
text and so to the function that adds widgets; then by logging the widgets
it adds. None of that logging is kept.

## The full screen box: "Recomp Options"

The page's "full screen" box is the game's windowed flag, `+0x1c` of the video
settings at `[0x00612fec]` (1: windowed). Windowed, the game draws through
another path (no display mode of its own, a clipper), about twenty places read
the flag, and a settings file with it set makes the start-up (`0x0047c370`)
skip the whole video set-up. `app/src/patches/tropico1/fullscreen.rs` keeps it 0 and
makes the box the way into the settings menu (its text is 2854, its tooltip
2855: [tropico1-texts.md](tropico1-texts.md)):

- The page ticks the box from the flag, read into `edx` at `0x00491124`; at
  `0x00491127` (a patch point) `edx` is made 1, so it is never ticked.
- A click calls the routine that applies video settings, `0x00515450`, from
  `0x00490662` (returning to `0x00490667`), with "windowed" as its third
  stack argument. The wrapper opens the settings menu and asks for the value
  in effect, so the game changes nothing; the page is built again.
- At `0x0047c375` the start-up reads the flag: it is made 0 first.

The start-up's own requests to that routine are left alone: the second one
passes 1 in the same argument, so it is not the windowed flag everywhere.
