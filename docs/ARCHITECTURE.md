# Architecture

How the project is put together. Terms: the **guest** is the original 32-bit x86 Windows program, the **host**
whatever we run on. **Lifting** is translating the guest's machine code ahead of time. **HLE** (high-level
emulation) is answering a guest's Windows call with our own implementation of it.

## Principles

1. **No game code or data in the repository.** Inputs live in `orig/`, outputs in `generated/`, `build/` and
   `target/`; git ignores all four.
2. **Exact first, fast second.** Lifted code does what the original does. An optimisation needs a measurement and
   a test.
3. **Deterministic.** The same executable and tool version give the same output, whatever the thread count.
4. **No emulation in the product.** No interpreter. Every reachable guest instruction is lifted ahead of time, on
   the player's machine; the runtime only maps the result as executable memory.
5. **Generic core, thin game layer.** Nothing in `recomp/`, `runtime/` or `hle/` knows about Tropico. What belongs
   to a game is its manifest (`games/<id>/`) and its patches (`app/src/patches/<id>/`).

## Overview

```
 your game files          on the player's machine (rc-convert)                    one program (app/, `tropico`)
 ───────────────          ──────────────────────────────────────────              ──────────────────────────────
 GOG installer ─┐
 zip            ├─ add ─► install ─► load ─► discover ─► lift ─► Cranelift ─────► + runtime/ + hle/ + platform/
 installed dir ─┘         rc-media   rc-pe   rc-discover rc-x86  (browser:        games by SHA-256, patches
                                      ▲                           WebAssembly)
                               games/<id>/game.toml (hashes, hints, patches)
```

An executable and its lifted DLLs are translated on the game's first start; the result is cached.

## The recompiler (recomp/crates)

| Crate | Job |
|---|---|
| `rc-manifest` | `games/*/game.toml`: files by SHA-256, hints for discovery, the patches' addresses |
| `rc-media` | Reads the GOG installers (Inno Setup 5.5.0, own LZMA decoder) and zips; every file is checked |
| `rc-pe` | Parses the PE: sections, imports, exports, relocations, resources |
| `rc-discover` | The code map: functions, blocks, jump tables, data |
| `rc-x86`, `rc-ir` | Instructions (decoded by `iced-x86`) to the intermediate representation |
| `rc-emit-native` | IR to x86-64 and ARM64 machine code with Cranelift, one position-independent blob per target |
| `rc-emit-wasm` | IR to a WebAssembly module, for the browser |
| `rc-convert` | The whole way from a medium to translated code; packs a game into the program for another system |
| `rc-cli` | The command `recomp` |
| `rc-web` | The web page and its worker |
| `rc-difftest`, `-harness` | Every instruction form on the real CPU in 32-bit mode against its lifted form, native and WebAssembly |

**Discovery** works by recursive descent from the entry point, exports, manifest seeds and, where there are any,
relocations (Tropico 1 has them; Tropico 2 has none, so constants that point into code are tried speculatively, in
transactions that roll back on implausible code). Then vtables, exception tables and the gaps between known code.
A pointer that blocks other code is dropped in a second pass, unless it starts where functions do: Tropico 2 has
tables of constructors that nothing else names.

**Lifting** turns each instruction into IR statements and one terminator. Flags are computed only where something
reads them, compares are fused with their branches,
functions of up to 32 instructions are put in place of the calls to them (`rc-ir/src/inline.rs`), `rep movs`/`rep stos` work on blocks. x87 runs on host doubles,
the frequent operations in place, the others through a call of the runtime; MMX registers live in vector registers. An instruction nobody modelled becomes a trap that names it, not a build
failure.

**Lifted DLLs.** Bink (`binkw32.dll`) is not reimplemented: the user's copy is lifted with the executable. Its own
imports go to the HLE modules like the executable's.

### Patches

Patches change behaviour, never the game's files. Their addresses are listed under `[binary.patch]` in the manifest,
their code is in `app/src/patches/<id>/`, one file per subject, and how each was found is in `docs/notes/`.

- `hooks`: every call of the function goes through the dispatcher, where a wrapper is registered
  (`dispatch::hook`); it is entered as the function would be and calls the lifted original.
- `points`: code of ours runs before the instruction (`dispatch::on_point`), on the registers and flags.
- `operands`: a constant of an instruction becomes a load from guest memory: the game's data, or the patch variables
  at `process::PATCH_VARS`.
- `code`: instruction bytes replaced, length for length, before discovery.
- The game's data is changed once it is in guest memory (`loaded`).

## The runtime (runtime/)

| Guest address | What |
|---|---|
| `0x00010000` | process data: command line, module path, environment; the patch variables at `0x0001f000` |
| `0x00110000` | the main thread's stack, 1 MiB |
| `0x00400000` | the executable, at its preferred base |
| up to `0x7f000000` | `VirtualAlloc` and the heap, first fit in 64 KiB granules |
| `0x30000000` | a lifted DLL at its preferred base (`binkw32.dll`) |
| `0x7ffde000`, `0x7ffdf000` | thread information block (`fs`) and a minimal PEB |
| `0xf0000000` up | reserved import addresses, never mapped |

- **Guest memory** is one 4 GiB reservation; a guest address is an offset from its base.
- **The heap** is deterministic: the same calls give the same addresses, so runs can be repeated.
- **Dispatch**: direct calls are calls. Indirect ones go through the table of the lifted code and the import
  addresses. An unknown target or a trap is fatal, with address and registers, in a message box.
- **Threads** of the guest run cooperatively, one at a time, each on a fiber (on macOS and Android a host thread that
  runs only while it holds a baton; in the browser JSPI). A thread gives way in `Sleep`, the message pump and the clock.
- **Rest**: a program that waits by spinning rests now and then on the real clock.
- **Crashes** (`fault.rs`, `log.rs`): a fault, a panic or, on Unix, an abort in a library is written to `crash.log` with
  the last events and the stack; then the program ends as it would have.
- **Where the time goes** (`timing.rs`): the game, our Windows replacement, the graphics card and its driver, showing
  the frame, waiting. The extended frame rate display shows it.
- **Clock**: `RC_CLOCK=virtual` makes time advance by 100 µs per reading and by what `Sleep` asks for. Scripted runs
  use it; sound then counts as played by that clock too.

## The Windows replacement (hle/)

`kernel32`, `user32`, `gdi32`, `ddraw` (with Direct3D 7), `mss32` (Miles), `winmm`, `ole32`, `version`: what the two
games import. Written from public documentation and observation; no code of Wine, ReactOS or SDKs.

- **DirectDraw** keeps surfaces in guest memory. Beside the games' display modes it lists the ones a patch asks for.
- **Direct3D 7** (Tropico 2's world: pre-transformed, textured triangles) draws with a software rasteriser on all
  cores, or with the graphics card through SDL's renderer; then the world stays there and the 2D interface is laid
  over it. Small textures share a large one, so that a frame takes a few draw calls (`d3d/atlas.rs`). Of the surface
  over the world only the tiles that changed are sent (`over.rs`), and tiles that show nothing but the world are not
  cleared, copied or compared (`empty.rs`).
- **Frames**: a copy to the primary surface counts as a frame, but is shown when the program next looks for messages,
  since games copy each changed part by itself. A frame equal to the last is not drawn again.
- **Miles** plays through SDL3_mixer.
- `frames.rs` runs input scripts and takes screenshots.

## The platform layer (platform/)

On SDL3: window, input (mouse, keyboard, gamepad, touch), text, sound, the settings (`config.json`), and the menus
(egui, drawn with SDL's renderer). Nothing above it calls SDL. The picture may be scaled by filters (shaders for
OpenGL and OpenGL ES, and through SDL's GPU renderer for Vulkan, Metal and Direct3D 12). `draw3d.rs` is what Direct3D needs of the graphics card, `parallel.rs` shares work
among the cores, all of them for drawing, four for passes over a picture's memory.

A finger is a mouse with one button: it presses where it lies still or lifts, a second finger pinches the wheel.

## The program (app/)

`tropico` holds both games' titles, icons, manifests and patches, but no game. It starts with the start screen, adds a
game from its installer, a zip or a folder into the user's folder (files that installs share are stored once),
translates it and plays it. Installs, translated code and settings are in `tropicorecomp/tropico/` of the user's data
folder, saved games in `tropicorecomp/tropico1/` and `tropicorecomp/tropico2/`.

## The browser

`rc-web` is the page and its worker: the worker adds a game, stores it in the origin's private file system and
compiles its code to WebAssembly. The player is `tropico` built for Emscripten; it links the game's module into its
memory and function table and reads the files in blocks (`runtime/web/library_rc.js`). `tools/build-web` assembles the
site. The page can also pack a stored game into the program for Windows, Linux, Android or iOS. Nothing is uploaded.

## Repository layout

```
app/                 the program: start screen, library, start of a game, patches
android/             manifest and activity of the Android app (tools/build-android; iOS: tools/build-ios)
docs/                this, PLAN, TARGETS, RESEARCH, WORKFLOWS, RUST-PORT, ORIGINAL-BUGS, notes/
games/               one directory per game: game.toml, scenarios/
hle/                 the Windows replacement
platform/            SDL3: window, input, sound, text, settings, menus
recomp/crates/       the recompiler, its command, the difftest and the web page
runtime/             guest memory, CPU state, dispatcher, loader, threads
tools/               audit, git hooks, build and test scripts, icons
web/                 the page's HTML, CSS and start script
.github/workflows/   CI, the programs for each system, releases, the web page
```
