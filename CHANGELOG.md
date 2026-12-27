# Changelog

## Unreleased

- **Faster**, measured from 1.0.0 in a new game at 1920 x 1080, without a graphics card (its work was done by the
  processor), in milliseconds a frame:

  | | Linux x86-64 | Firefox |
  |---|---|---|
  | Tropico | 32.9 -> 12.3 | 55 -> 29 |
  | Tropico 2 | 30.3 -> 18.3 | 57 -> 37 |
  | Tropico 2, scrolling | 37.5 -> 15.4 | 133 -> 31 |

  Tropico's ground and sprites are drawn by our own code, to the same pixels, and on all cores (here 8; in a browser on
  one): the larger the window, the more it helps. Tropico 2's world stays on the graphics card while the map scrolls, in
  fewer draw calls. Translated code computes fewer flags, and does its floating point itself. Not measured on other
  systems, with a real graphics card, or in a large late game. Games are translated again at their next start.
- **Fixed in Tropico 2**: sand, grass and water met in hard, jagged tiles; the borders are soft now, as the game means them.

## 1.0.0 (2026-12-27)

One program for both games, and Rust throughout.

- **One program.** `tropico` starts with a card for Tropico and one for Tropico 2. A game is added from its GOG installer,
  a zip or a folder, and translated on your machine at its first start. The converter page that made a program per game
  is gone; the web page plays the games and can still hand out a game as a program for another system.
- **Settings menu** over the running game (F12): resolution as a factor of the window or as a size, size of the games'
  interface, frame limit, mouse pointer, skipping the intro, the frame rate shown.
- **A smaller interface** (50 to 100 %) for more view of the island, and the panel in two parts with the island between
  them (in Tropico always on a wide screen, in Tropico 2 a setting). In Tropico 2 the largest of the game's five sizes
  that fits is taken.
- **Nothing is stretched any more**: Tropico's menus, setup pages, movies and loading screens keep their shape on a wide
  screen, with black at the sides, and its panel does too.
- **Filters** for enlarging the picture: pixel exact, smooth, bicubic, Lanczos, xBR, FSR, scanlines, CRT.
- **Gamepad**: pointer, clicks, scrolling, wheel and the menu.
- **Screenshots** as PNG (Print or F11), a choice of the pointer's size.
- **Faster**: vector instructions for MMX, block copies, fewer flags computed, frames shown without a copy.
- **Fixed in Tropico 2**: the view of a chosen building was black on large screens, and the map could not be dragged then.
- **Fixed in Tropico**: the credits crashed at resolutions beyond the game's own.
- Touch works as before.
- **iPhone and iPad** (new): the web page hands you an added game as an app (`.ipa`), with its translated code inside.
  Install it with AltStore or Sideloadly, which sign it with your Apple ID. iOS runs no code made on the device, so
  games cannot be added in the app itself. Saved games are in the app's folder in the Files app.
  **Not yet run on a device.**
- **Systems**: Linux (AppImage), Windows and macOS, each for x86-64 and ARM64, Android, iOS, and the browser. The programs are
  not signed for Windows and macOS. Tested most on Linux and in Firefox; what has run where is in `docs/RUST-PORT.md`.

Saved games stay where they were (`tropicorecomp/tropico1/` and `tropicorecomp/tropico2/` in your data folder). Settings are
now in `config.json`; an old `settings.ini` is not read.
On Android the program is a new app (`io.github.gamerecomp.tropicorecomp`) beside the old ones, not an update of them.

## 0.1.2 and before

The runtime in C, a program per game, and the converter page.
