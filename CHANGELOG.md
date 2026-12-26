# Changelog

## 1.0.0

One program for both games, and Rust throughout.

- **One program.** `tropico` starts with a card for Tropico and one for Tropico 2. A game is added from its GOG installer,
  a zip or a folder, and translated on your machine at its first start. The converter page that made a program per game
  is gone; the web page plays the games and can still hand out a game as a program for another system.
- **Settings menu** over the running game (F12): resolution as a factor of the window or as a size, size of the games'
  interface, frame limit, mouse pointer, skipping the intro, the frame rate shown.
- **Filters** for enlarging the picture: pixel exact, smooth, bicubic, Lanczos, xBR, FSR, scanlines, CRT.
- **Gamepad**: pointer, clicks, scrolling, wheel and the menu.
- **Screenshots** as PNG (Print or F11), a choice of the pointer's size.
- **Faster**: vector instructions for MMX, block copies, fewer flags computed, frames shown without a copy.
- Touch works as before.

Saved games stay where they were (`tropicorecomp/tropico1/` and `tropicorecomp/tropico2/` in your data folder). Settings are
now in `config.json`; an old `settings.ini` is not read.

## 0.1.2 and before

The runtime in C, a program per game, and the converter page.
