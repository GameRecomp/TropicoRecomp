# Plan

What we are building and what is open. Read [TARGETS.md](TARGETS.md) for the facts this rests on,
[ARCHITECTURE.md](ARCHITECTURE.md) for the design, [RESEARCH.md](RESEARCH.md) for where the ideas come from and
[RUST-PORT.md](RUST-PORT.md) for the rewrite from C.

## Goal

**Tropico** and **Tropico 2: Pirate Cove** (GOG releases) as one native program for Linux, Windows, macOS,
Android and iOS, and in the browser, from the player's own copy.

## Fixed requirements

| Requirement | Consequence |
|---|---|
| The repository never contains copyrighted material | Hooks and an audit enforce it; translated code is never published |
| Commit messages never mention an AI model, vendor or session | A `commit-msg` hook rejects them; no attribution trailers |
| Our own code is Rust | Recompiler, runtime, HLE, platform, program and web page; SDL3 stays, through its Rust bindings |
| Translating must work as WebAssembly | The pipeline crates build for `wasm32`; no external tools in it |
| Every source file carries an SPDX licence identifier | Checked by the hooks and CI |
| GOG releases only | Any other executable hash is refused |

## State

| Part | State |
|---|---|
| Recompiler | Both games lift without unmodelled instructions; every form agrees with the real CPU, native and as WebAssembly |
| Tropico | Movies, menus, random maps and the island run, with sound; any resolution, following the window; six faults of the original corrected |
| Tropico 2 | Movies, menus, campaign and new games on a generated island; any resolution, its interface at five sizes; two faults of the original corrected, a third handled |
| Program | One for both games, with start screen, settings, gamepad and filters |
| Systems | See [RUST-PORT.md](RUST-PORT.md) for what has run where |

## Open

1. A whole game of ten years in Tropico, a campaign of Tropico 2, played by a person on each system.
2. Structured exception handling (`RaiseException`, `RtlUnwind`): no run has needed it, both are fatal.
3. Sound over a whole movie checked for sync.
4. Signing the programs for Windows and macOS (paid certificates).
5. Copies other than GOG's.
6. Tropico 2 was reported to crash now and then when the resolution changes while playing. Some hundred changes by
   script did not make it happen; a `crash.log` is needed.
7. Tropico 2's speed late in a game and seen from afar: it makes 35,000 to 146,000 calls a frame.
8. The faults of the original games that are only reported so far ([ORIGINAL-BUGS.md](ORIGINAL-BUGS.md)); most need a
   saved game.
9. On Linux the game gets file names in UTF-8 instead of Windows-1252 (`collect` in `hle/rust/kernel32/file.rs`): Tropico 2's
   list of scenarios shows letters outside ASCII garbled in German, Spanish and French. The files still open.

## Decisions taken

| Question | Decision |
|---|---|
| Licence | MIT |
| Language | Rust since December 2026; before, the runtime was C and the games were translated to C |
| Back ends | Cranelift and our WebAssembly one; the C emitter went with the C runtime |
| Program | One for both games; it translates a game on the player's machine. Before: a converter page that made a program per game |
| Bink video | Lift the game's own `binkw32.dll`; no FFmpeg |
| Audio | SDL3_mixer under the Miles reimplementation |
| Fonts | The host's: Arial, Times New Roman and Courier New where they exist, else the Liberation fonts, DejaVu or Android's own; the browser player and the iPhone app bring the Liberation fonts |
| iOS | No program may make memory executable there: the web page writes the translated code into a section the program reserves (`__TEXT,__rcode`), and the tool that installs the app signs it. Games come with the app only |
| Touch | As the C version had it: a finger is the left button, two fingers zoom |

## Definition of done, for any change

- Tests for the change exist and pass, with `cargo fmt`, `clippy` and `tools/audit`.
- If the lifter changed: the difftest passes for both back ends.
- If the runtime, the HLE or a patch changed: the scenarios match their references.
- Documentation changed where behaviour changed.
