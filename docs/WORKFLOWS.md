# Workflows

How the recurring jobs are done.

## Set up a working copy

```sh
git config core.hooksPath tools/hooks     # once per clone; enables the guardrails
cargo build --release                     # the program `tropico` and the tool `recomp`
cargo test
tools/audit                               # repository rules
```

Needed: Rust (rustup; `rust-toolchain.toml` picks the version) and SDL3, SDL3_ttf and SDL3_mixer as
pkg-config finds them, or `--features tropico/vendored`, which builds them from their sources (then CMake and,
on Linux, the packages of `tools/ci-linux-deps`). On Linux also the Liberation fonts (`fonts-liberation`) or DejaVu.

## Supplying the game files

The game never enters git. `orig/` is ignored and the hooks refuse it. Put your GOG installers there, and
unpack them for work on the recompiler and for the scenarios:

```sh
recomp=target/release/recomp
$recomp identify orig/                                         # what is known, by SHA-256
$recomp extract --dest orig/t1/app orig/setup_tropico_2.1.0.14.exe
$recomp extract --dest orig/t2/app orig/setup_tropico2_2.1.0.14.exe
$recomp list orig/setup_tropico_2.1.0.14.exe                    # just list the files
```

Every file is checked against the hash the installer stores, every executable against `games/<id>/game.toml`. A
different hash is a different build: it needs its own entry there (`recomp info FILE` prints the facts), and the
tools refuse it until then.

## Finding and lifting the code

```sh
$recomp discover -v orig/t1/app/Tropico.EXE        # code map + coverage report (generated/)
$recomp lift orig/t1/app                           # native code for this machine (generated/)
$recomp lift --native wasm,arm64-linux orig/t1/app/Tropico.EXE
```

The program does the same by itself on a game's first start and keeps the result in `<home>/code/`, keyed by its
own build and the binaries' hashes. `<home>` is the per-user folder (`TROPICO_HOME` overrides it).

An "indirect transfer to 0x…, which is not a lifted function" names an address discovery missed: find out why; fix
discovery if it is a class of miss, else add it to `[binary.discover] seeds` with a comment.

## Changing the lifter

```sh
cargo run --release -p rc-difftest                         # every form, on the real CPU and as lifted code
cargo run --release -p rc-difftest -- --only shld --states 200
cargo run --release -p rc-difftest -- --coverage orig/t1/app/Tropico.EXE
```

It needs an x86 Linux host, `rustup target add i686-unknown-linux-gnu` and, for the WebAssembly back end, emcc and
node (emsdk). Write or extend the cases first (`recomp/crates/rc-difftest/src/cases.rs`) and watch them fail. Then
run the scenarios.

## Running a game

```sh
target/release/tropico                             # the start screen
target/release/tropico add PATH                    # an installer, a zip or an installed folder
target/release/tropico tropico2                    # play an added game
target/release/tropico --game-dir orig/t1/app [--user-dir DIR]
target/release/tropico --check --game-dir orig/t1/app    # imports the HLE layer lacks
RC_TRACE=imports,files target/release/tropico …    # every API call and file
```

`RC_TRACE` also takes `messages`, `ddraw`, `gdi`, `sound`, `exports` and `threads`. `RC_GPU=0` or `1` decides whether
Tropico 2's world is drawn by the graphics card (default: where SDL's renderer is not in software).

### Scenarios

```sh
tools/run-scenario tropico1 boot          # also menu, submenu, newgame; tropico2 newgame
```

Scenarios are `games/<id>/scenarios/<name>.conf`: `STOP_AT` (the import that marks success) or `FRAMES`, `INPUT` (a
frame-keyed script beside it), `SCREENSHOT` (a frame to compare), `TOLERANCE` and `TIMEOUT`. They run headless on
the virtual clock, so they replay exactly. The runner keeps the sequence of API calls and the screenshot in
`build/scenarios/` and compares them with the accepted ones; `--accept` makes a run the reference. Both come from
running the game and stay out of the repository.

By hand: `RC_INPUT=script.txt` (lines `FRAME move X Y`, `FRAME down|up BUTTON`, `FRAME key|keyup VK`, `FRAME area W H`,
`FRAME menu`), `RC_SCREENSHOT=300:a.bmp,600:b.bmp`, `RC_FRAMES=N`, `RC_CLOCK=virtual`, and `RC_UI_SCRIPT=ui.txt` for the
program's own menus (`N click X Y`, `N key escape|enter`, `N shot FILE`; those after
`open K` for the K-th time a menu opens only). `SDL_VIDEO_DRIVER=offscreen` shows nothing.

## Settings

`config.json` in the program's folder, written on the first start and by the settings menu (F12). The environment
overrides it for one run: `RC_RESOLUTION` (`window x1.5`, `screen`, `1920x1080`, `off` for the game's own),
`RC_INTERFACE` (50 to 100), `RC_FULLSCREEN`, `RC_SCALE`, `RC_PIXELS` (the filter), `RC_FPS`, `RC_HARDWARE_CURSOR`,
`RC_CURSOR_SIZE`, `RC_SHOW_FPS` (`yes`, `extended`).

## Debugging wrong behaviour

A crash or fatal error of a player's run is in `crash.log` in the folder of the settings (the last one only), with the
last events and the stack. On Unix that includes an abort in a library or the graphics driver.

In order of cost: compare the import trace with a known-good run; log at a patch point of the function in question;
run it in the difftest; run your own copy of the game on Windows or under Wine with API tracing, as an aid only.
Record what was learned in `docs/notes/`, as addresses and our own words. No disassembly listings, no decompiled bodies.

## Measuring speed

- With `RC_CLOCK=virtual` a run repeats exactly, but there are no rests: how fast a game is shows only with
  `RC_CLOCK=real`. Compare two builds on the same scene, one after the other, with nothing else running: other work on
  the cores doubles the times. `RC_FPS=max` lifts the frame limit.
- `RC_SHOW_FPS=extended` shows where the time goes. It costs about a millisecond a frame in Tropico 2.
- `SDL_VIDEO_DRIVER=offscreen` draws in software unless `RC_GPU=1`. Without a window the driver is hardly ever told to
  start, so its time is not that of a real one.
- Measure at 1920x1080, 2560x1440 and 3840x2160 (`RC_OUTPUT_SIZE=WxH`): much of the time goes by the pixels.
- `RC_PROFILE=FILE` names the translated functions for `perf`.

## Adding an HLE function

Read the public documentation, write the behaviour the game needs with its error codes, test it without the game.
What the documentation does not state goes to `docs/notes/`. Never copy code from Wine, ReactOS or any other
implementation.

## Other systems

| System | Build |
|--------|-------|
| Linux, Windows, macOS | `cargo build --profile dist -p tropico --features vendored` on that system (`programs.yml`) |
| Android | `tools/build-android out.apk` (SDK, NDK, JDK, cargo-ndk) |
| iOS | `tools/build-ios out.ipa` on a Mac (Xcode, librsvg): the app without a game, for the web page |
| Browser | `tools/build-web SITE` (emsdk, wasm-bindgen 0.2.130); serve SITE with any static server |

`cargo check -p tropico --target T --features rc-platform/no-link` type-checks another system's code without its
libraries.

`platforms.json` says which systems the page offers. A game added in the browser can be downloaded from its card as a
program with the game in it: the page takes the system's program from the site (`downloads/`), translates the game's
code for it, and puts the game from the browser's storage beside it (`rc_convert::package`). The code is named by the
program's version and revision, so both must be built from the same clean checkout. The hosted site serves only our
tools; a translated game is never uploaded.
In the iPhone app the code goes into the program itself, into a section it keeps free for that (`rc_convert::macho`,
`ROOM` in `app/src/code.rs`); whoever installs the IPA signs it. Without a game it is of no use, so neither the page's
list of programs nor a release has it.

## Releases

1. Set the version in `Cargo.toml` (`workspace.package.version`) and update `CHANGELOG.md`.
2. Run the scenarios, the difftest and `tools/audit`.
3. Push a tag `vX.Y.Z`: `release.yml` builds every system (`programs.yml`) and makes the GitHub release.

`ci.yml` runs on every push to `main` and on pull requests. A push to `main` also runs `pages.yml`: the program for
every system, then the page with the browser version and those programs. Both can be started by hand too (Actions,
"Run workflow").

## Commits

Small commits, one purpose each, `area: what changed`. The body says why, and for changes to the lifter or for speed
gives the numbers. The rules on game material, personal data, SPDX identifiers and attribution are in
[CONTRIBUTING.md](../CONTRIBUTING.md); the hooks check them. Fix the commit rather than bypass a hook.
What slips through must be removed from history before the branch is pushed.
