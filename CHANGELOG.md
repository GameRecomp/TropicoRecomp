# Changelog

## 1.0.0 (2026-12-28)

One program for both games, and Rust throughout.

- **One program.** `tropico` starts with a card for Tropico and one for Tropico 2. A game is added from its GOG installer,
  a zip or a folder, and translated on your machine at its first start. The converter page that made a program per game
  is gone; the web page plays the games and can still hand out a game as a program for another system.
- **Several languages** of a game side by side: GOG's English, German, Spanish, French and Italian releases.
- **Settings menu** over the running game (F12, or "Recomp Options" in the games' own menus, in the game's language):
  resolution as a factor of the window or as a size, full screen, size of the games' interface, frame limit (60 at
  first), mouse pointer, skipping the intro, the frame rate shown, on request with where the time goes. The games' own
  options no longer show what is set there.
- **A smaller interface** (50 to 100 %) for more view of the island, and the panel in two parts with the island between
  them (in Tropico always on a wide screen, in Tropico 2 a setting, on at first). In Tropico 2 the largest of the game's
  five sizes that fits is taken.
- **Nothing is stretched any more**: Tropico's menus, setup pages, movies and loading screens keep their shape on a wide
  screen, with black at the sides, and its panel does too. Tropico 2's strategic map is as large as fits.
- **Filters** for enlarging the picture: pixel exact, smooth, bicubic, Lanczos, xBR, FSR, scanlines, CRT.
- **Gamepad**: pointer, clicks, scrolling, wheel and the menu.
- **Screenshots** as PNG (Print or F11), a choice of the pointer's size.
- **Scrolling**: the map can be dragged with the mouse, a finger or a pen, and glides on after a finger or a pen. After the
  arrow keys and at the screen's edge it stops at once. In Tropico 2 the bottom edge scrolls too.
- **Faster**, most of all on large screens. The translated code computes fewer flags, uses vector instructions for MMX,
  and has small functions in place. Tropico's ground and sprites are drawn by our own code, to the same pixels, on all
  cores (in a browser on one), and only where something changed. Tropico 2's world stays on the graphics card, in a few
  draw calls instead of thousands, and what shows only the world is neither cleared, copied nor compared. Sounds are
  decoded as they play. A new game of Tropico 2 takes 7 ms a frame at 1920 x 1080, 10 at 2560 x 1440 and 17 at
  3840 x 2160 (8 cores of a virtual machine with an Intel Iris Plus 655, no window shown). Seen from afar, or late in a
  game, it takes longer.
- **Faults of the original games corrected**, all listed in `docs/ORIGINAL-BUGS.md`. Tropico: an edict's surcharge was
  paid twice; cattle and tourists counted as starving people; a number key led to a stranger after its person had died;
  ships no longer docked after strikes; the yearbook listed upkeep as wages; new buildings paid more than the World Bank
  allows. Tropico 2: with many captives the demographics lost their list; each load wrote old news into the island's log.
- **A crash is written down** in `crash.log` beside the settings, one in the graphics driver too (on Linux and macOS).
- **Fixed in Tropico 2**: sand, grass and water met in hard, jagged tiles; the borders are soft now, as the game means them.
- **Fixed in Tropico 2**: the view of a chosen building was black on large screens, and the map could not be dragged then.
- **Fixed in Tropico 2**: the two gauges at the left no longer jump out of their frame; the game no longer ends when it is
  zoomed out on a large screen; a new resolution waits until an open dialog is closed, which kept the old size's layout.
- **Fixed**: letters such as ä, é or ñ in file names were garbled, as in Tropico 2's list of scenarios.
- **Fixed in Tropico**: the credits crashed at resolutions beyond the game's own.
- **iPhone and iPad** (new): the web page hands you an added game as an app (`.ipa`), with its translated code inside.
  Install it with AltStore or Sideloadly, which sign it with your Apple ID. iOS runs no code made on the device, so
  games cannot be added in the app itself. Saved games are in the app's folder in the Files app.
  **Not yet run on a device.**
- **Systems**: Linux (AppImage), Windows and macOS, each for x86-64 and ARM64, Android, iOS, and the browser. The programs are
  not signed for Windows and macOS. Tested most on Linux and in Firefox; what has run where is in `docs/RUST-PORT.md`.

Saved games stay where they were (`tropicorecomp/tropico1/` and `tropicorecomp/tropico2/` in your data folder). Settings are
now in `config.json`; an old `settings.ini` is not read.
On Android the program is a new app (`io.github.gamerecomp.tropicorecomp`) beside the old ones, not an update of them.

Known: Tropico 2 was reported to crash now and then when the resolution is changed while playing. We could not make it
happen; if it does, `crash.log` helps.

## 0.1.2 and before

The runtime in C, a program per game, and the converter page.
