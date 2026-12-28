# Tropico 2: the menu's entry, full screen, and text fields

What `app/src/patches/tropico2/menu.rs`, `fullscreen.rs` and `textedit.rs`
change and why. Addresses are in `Tropico2.exe` (GOG 2.1.0.14).

## "Recomp Options" in the game's menu

The menu (Esc) is a window (vtable `0x0093a5b4`) with five buttons as
members, each `0xc4` bytes: `+0xec` quit, `+0x1b0` save, `+0x274` resume,
`+0x338` load, `+0x3fc` settings.

- The constructor, `0x006c4600`, makes each button (`0x008dc9b0`, then the
  vtable `0x0093496c`), gives it its name and place (`0x008dd820`), picture
  and style, and a behaviour (`0x008ea680`) that is put into the window's
  list at `+0x6c`. The patch makes a sixth on the game's heap the same way,
  and destroys it before the menu's destructor (`0x006c5550`).
- `0x006c2f70` lays the menu out by the names, from the interface's data.
  After its last button (`0x006c3164`) the patch lays its own out with the
  first one's name, second from the top, and spreads the six evenly between
  the first and the last.
- `0x006c3170` is told of clicks (`'clic'` and the button). For the new one
  the settings menu is opened (as by F12) and the game's closed as by Esc
  (`0x008d8d40` with `'resu'`): left open, it would keep its size when the
  game screen changes.

The panel's picture is black where its buttons are in the stock layout. With
the buttons elsewhere that showed as black stripes, and the shadows painted
around those places stayed. So after the panel has drawn itself (`0x008dffb0`)
its rows are drawn again, moved: each button gets those of the nearest old
place, with the shadow above and below it, and what is left between them gets
plain ones.

## Full screen

`FullScreen` in `Tropico2.ini` is a preference whose value is at
`0x009b7c24`. The game's windowed mode does not work here: with
`FullScreen=0` the game stops at the start ("Failed trying to set screen
set to 640 x 480 x 16 bpp"). Its two switches:

- `0x008d1130` (thiscall, two arguments it does not read): the full screen
  (a display mode of the first kind, a popup window); sets the preference
  to 1.
- `0x008d11d0` (thiscall: width and height, 0 for the current): a window
  of that size (the second kind of mode); sets it to 0.

The settings' graphics page has a box for it, which the patch hides, as the
settings menu has the full screen ([tropico2-resolution.md](tropico2-resolution.md)).
`0x00867540` toggles between the two.

So the game always stays in its full screen: the toggle switches the host's
(`fullscreen` in config.json) and does nothing else; any other call for a
window gets the game's full screen; and the start-up, which reads the
preference first when it makes the game's window (`0x008d0d0d`), finds 1, so
that an ini file saved with `FullScreen=0` starts too.

An older settings page (`0x006dbba0`, with a box and a slider of its own) is
only made when the interface's data lacks the book's; the GOG release has it.

## Text fields

A text field (a new pirate king's name, a saved game's) is a window with
an edit behaviour: class `BFilterEditText` (vtable `0x0093924c`), its
window at `+0x08`, made by the dialogs that ask for a name
(`0x006a0319`, `0x006bcb72`). Behaviours are attached to their window by
`0x008eb180` and detached by `0x008eb670` (methods of every behaviour). The
dialog's field is typed into at once, and the behaviour is detached when
the dialog closes. Keys come to it as messages (`'kydn'`, `'char'`,
`'kyup'`) through the focus of the dialog's window (`+0xd8` of a `TWindow`).

So the field is typed into while its behaviour is attached and its window
shown; `textedit.rs` tells the host its rectangle (where it is drawn,
`tropico2_drawn_by`), for an on-screen keyboard (`rc_plat_text_input`).

Unlike Tropico's ([tropico1-textedit.md](tropico1-textedit.md)), a click on
OK while a name is typed works: the dialog saves under that name.
