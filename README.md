<p align="center">
  <img src="tools/icons/tropico1.svg" width="112" alt="Tropico icon">
  <img src="tools/icons/tropico2.svg" width="112" alt="Tropico 2 icon">
</p>

# TropicoRecomp

**Play your own copy of Tropico or Tropico 2 on today's systems**, as one native program or right in your browser.

TropicoRecomp rebuilds **Tropico** (PopTop Software, 2001) and **Tropico 2: Pirate Cove** (Frog City, 2003) as native
programs, from your own copy: no emulator, no Wine. The games' own code is translated ahead of time ("static
recompilation") and runs on a small replacement for the parts of Windows and DirectX it uses.

> Unofficial fan project, not affiliated with or endorsed by the rights holders.
> This repository contains **no game code and no game data**, and never will: you bring the game.

## The games

| | Game | What you need |
|-|------|---------------|
| <img src="tools/icons/tropico1.svg" width="32" alt=""> | **Tropico** | the GOG installer, English or German (`setup_tropico_2.1.0.14.exe`) |
| <img src="tools/icons/tropico2.svg" width="32" alt=""> | **Tropico 2: Pirate Cove** | the GOG installer, English or German (`setup_tropico2_2.1.0.14.exe`) |

Several languages of a game can be added side by side. GOG's Spanish, French and Italian installers are taken too if
their executables are the same as the English one's, as the German one's are; we have not had them to try.
Other releases are refused: the translation is made for these executables.

## How to play

1. Start the program `tropico`. The start screen shows both games.
2. **Add** a game: its GOG installer, a zip, or an installed folder (also by dropping it onto the window).
3. Press **Play**. The first start translates the game's code and takes a few seconds; later starts do not.

On Linux the program uses the system's fonts (`fonts-liberation` or DejaVu). From a terminal:

```sh
tropico add setup_tropico_2.1.0.14.exe     # add a game
tropico list                               # what was added
tropico tropico1                           # play it
tropico --game-dir /path/to/an/install     # play a folder without adding it
```

### In the browser

The [web page](https://gamerecomp.github.io/TropicoRecomp/) does the same: add your installer and play. The game is
translated and kept in your browser; nothing is uploaded. It needs a browser with WebAssembly stack switching (JSPI):
current Chrome, Edge or Firefox. The page can also hand you a game as a program for Windows, Linux or Android.

**iPhone and iPad:** the web page is the only way, as iOS runs no code made on the device. Add your game there, take
"iPhone, iPad" on its card, and install the `.ipa` with [AltStore](https://altstore.io/) or
[Sideloadly](https://sideloadly.io/). This is new and has not been tried on a device yet.

### Controls

The games keep their own mouse and keyboard controls. The program adds:

| | |
|-|-|
| Settings menu | **F12** |
| Full screen | **Alt+Enter** |
| Screenshot (PNG) | **Print** or **F11** |
| Move the map | drag it with the mouse or a finger |
| Two fingers pinched | zoom |

| Gamepad | |
|-|-|
| Left stick | pointer |
| A / B | left / right click |
| X / Y | space / enter |
| Right stick, d-pad | scroll (arrow keys) |
| Shoulder buttons | mouse wheel |
| Start | Escape |
| Guide, or Start + Back | settings menu |

### Settings

The menu sets the resolution (the window's or the screen's size, larger figures at ×1.5 to ×3, or a fixed size,
widescreen included), the size of the games' interface, how the picture is scaled (pixel exact, smooth, and
filters such as xBR, FSR or CRT), a frame limit and the mouse pointer. They are stored in `config.json`
in the program's folder (Linux `~/.local/share/tropicorecomp/tropico/`, Windows `%APPDATA%\tropicorecomp\tropico\`).
Saved games are in `tropicorecomp/tropico1/` and `tropicorecomp/tropico2/` beside it
(iOS: the app's folder in the Files app).

## For developers

```sh
cargo build --release          # needs Rust and SDL3, SDL3_ttf, SDL3_mixer; or --features tropico/vendored
cargo test
```

| Document | Contents |
|---|---|
| [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) | How it works |
| [docs/WORKFLOWS.md](docs/WORKFLOWS.md) | Building, running, testing, releasing |
| [docs/PLAN.md](docs/PLAN.md) | State, what is open, decisions |
| [docs/RUST-PORT.md](docs/RUST-PORT.md) | The rewrite in Rust and what was checked where |
| [docs/TARGETS.md](docs/TARGETS.md) | What the two executables look like |
| [docs/RESEARCH.md](docs/RESEARCH.md) | Other static recompilation projects |
| [docs/ORIGINAL-BUGS.md](docs/ORIGINAL-BUGS.md) | Faults of the original games and what was done about them |
| [docs/notes/](docs/notes/) | What was found about the games |
| [CONTRIBUTING.md](CONTRIBUTING.md) | The rules, in short |

## Legal

"Tropico" is a trademark of its owner and is used here only to name the games this software works with. The code in
this repository is under the [MIT licence](LICENSE); code of others is named in [THIRD-PARTY.md](THIRD-PARTY.md).
