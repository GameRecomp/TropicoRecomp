# The targets

Facts measured on the two executables from the GOG installers
(`setup_tropico_2.1.0.14.exe`, `setup_tropico2_2.1.0.14.exe`), and what each
fact means for the recompilation. First measured with `objdump` and `strings`
on 2026-11-15, then re-derived with our own tools (`recomp info`,
`recomp discover`); where the two differed, this file gives our tools'
numbers.

Only metadata is recorded here: hashes, sizes, addresses, counts and import
names. No code or text from the games.

## Tropico 1: `Tropico.EXE`

| Property | Value |
|---|---|
| Path in the install | `Tropico.EXE` (1,916,928 bytes) |
| SHA-256 | `402432c20b0f664a72dba997dff4bdb10eaaa0dc8ae16ab96debfddf18890432` |
| Format | PE32, i386, Windows GUI subsystem |
| PE timestamp | 2002-07-19 (the last retail patch, with the expansion) |
| Linker | 6.0 (Microsoft Visual C++ 6), CRT linked statically |
| Image base, size | `0x00400000`, `0x243000` |
| Entry point | `0x0054E5FA` (the CRT's start-up) |
| Relocations | **present**: 45,258, all HIGHLOW, in a `0x16DF4`-byte directory |
| Packing or DRM | none visible: plain sections, normal import table |

| Section | VA | Size |
|---|---|---|
| `.text` | `0x00401000` | `0x17A768` (1.5 MiB) |
| `.rdata` | `0x0057C000` | `0x5B73` |
| `.data` | `0x00582000` | `0x2E000` in the file, larger in memory (BSS up to `0x0061F000`) |
| `.idata` | `0x0061F000` | `0x18F8` |
| `.rsrc` | `0x00621000` | `0x7199` |
| `.reloc` | `0x00629000` | `0x19D58` |

### Imports

| DLL | Functions | Notes |
|---|---|---|
| `KERNEL32.dll` | 88 | Heap, files, TLS, critical sections, `VirtualAlloc`, `LoadLibraryA`, `RtlUnwind`, `RaiseException`. **No `CreateThread`.** |
| `USER32.dll` | 47 | One window, message pump (`PeekMessageA`), menus and accelerators, cursor, `ToAscii` keyboard input |
| `GDI32.dll` | 16 | Fonts and text (`CreateFontA`, `TextOutA`, `GetCharABCWidthsA`, `EnumFontFamiliesExA`), bitmaps, palette |
| `mss32.dll` | 23 | Miles Sound System: the "quick" API, streams, file callbacks |
| `binkw32.dll` | 12 | Bink video: open, decode a frame, copy to a buffer, Miles sound hookup. The DLL itself starts a thread and imports 100 functions of its own (KERNEL32, USER32, GDI32, WINMM) |

Loaded at run time through `LoadLibraryA`/`GetProcAddress`: `DDraw.dll`
(`DirectDrawCreate`, `DirectDrawCreateEx`, `DirectDrawEnumerateExA`).

Not imported at all: `ADVAPI32` (no registry), `WSOCK32`/`WS2_32` (no
network), `WINMM`, `DSOUND`, `DINPUT`, `OLE32`.

### Code shape

- **Incremental-link thunk table.** `.text` starts with a table of 1,500
  five-byte `jmp` thunks at `0x00401005`, and the section carries large
  `int3` padding (314,367 bytes, 20% of the section). This is what an
  incrementally linked MSVC build looks like. Each thunk names the start of
  one function.
- x87: about 17,600 instructions (under 5%, from a linear sweep). MMX and
  SSE: a handful of decodings, probably data or CPU detection. No
  hand-written SIMD renderer.
- 44 uses of the `fs:` segment (structured exception handling frames).
- No RTTI class names found.

What `recomp discover` finds (2026-11-15):

| | Count |
|---|---|
| Functions | 4,814, of which 1,510 thunks and 187 import thunks (`jmp [slot]`); 9 never return |
| Instructions | 359,672 |
| Jump tables | 609, of which 153 two-level (a byte table selects the entry) |
| Indirect calls / calls through the import table / other indirect jumps | 2,745 / 445 / 5 |
| Function entries by source | thunk 1,500, thunk target 1,500, direct call 968, gap 559, pointer in data 212, relocated operand 39, cross-function jump 35, entry point 1 |

All 1,550,184 bytes of `.text` are classified: code 76.2%, `int3` padding
20.3%, `nop` and do-nothing alignment instructions 1.3%, jump and index
tables 2.2%, and 13 bytes of valid but unreached code. Every relocation
inside `.text` sits on an instruction operand or a jump-table entry, and
every relocation pointing into `.text` lands on a function entry, a jump
target, a table, or the base of an indexed operand. The whole run takes
under two seconds.

What `recomp lift` makes of it (2026-11-15): all 359,672 instructions
lift, x87 included. The only traps are deliberate: guards of `div`/`idiv`,
`int3` padding, and 16 `int 6` in the C runtime's Pentium FDIV workaround,
where execution must never arrive. (The C this project generated then was
62.2 MB; today native code and WebAssembly are made directly.)

With the game's `binkw32.dll`, which is lifted with it (773 functions,
every byte classified), the program has 5,587 functions. The native back
end compiles all of them to 8.2 MB of x86-64 code in about a second on 16
threads, and in 8 s on one thread as WebAssembly (2026-11-16).

Running (2026-11-16): the recompiled game plays its intro, shows its menus,
and starts a game on a random island; the software renderer draws the
island, its people and the interface at 1024x768 through the HLE
DirectDraw. Headless on one core it presents about 165 frames a second,
menus and intro included.

The instruction forms (iced `Code`s) the lifter models in this executable:
281 that do not branch, all covered by the differential tests.

The 559 "gap" functions are code nothing visibly refers to (probably dead
code the linker kept). They are lifted anyway; it costs little and protects
against a reference discovery missed.

The statically linked CRT has hand-written assembly that analysis has to
treat specially: `memcpy` and `memmove` index jump tables with negative
values (two of them need a manifest override, `games/tropico1/game.toml`),
and the x87 helpers jump into each other's middle.

### Renderers

The executable has a software renderer (the installer's safe-mode launcher
passes `-s`) and a hardware mode. Its text mentions both Direct3D errors and
an OpenGL requirement for hardware mode, yet no OpenGL DLL name appears among
the plain strings. The runtime offers Tropico no Direct3D, so the game uses
its software renderer, whose slow routines are drawn by code of our own
([notes/tropico1-drawing.md](notes/tropico1-drawing.md)).

### Game data (read by the game itself; we do not parse it)

| Where | What |
|---|---|
| `data/*.PK2` (4 files, about 1 GiB) | Main asset archives |
| `data/*.imb`, `data/*.pal` | Images and a palette |
| `data2/*.xdt`, `*.dat`, `*.lng` | Game tables, language text, settings |
| `data2/Miles/` | Miles plug-ins (`.asi`, `.m3d`, `.flt`): proprietary DLLs, not used by us |
| `maps/*.mp2` (45) | Scenario maps |
| `movies/*.bik` (322) | Bink 1 videos |
| `voice/`, music (`.mp3`, 230 files) | Speech and music |
| `games/` | Saved games (empty after install) |

File names appear in mixed case in both the install and the executable
(`data\`, `.\DATA\`, `.PK2`, `.pk2`), so the virtual file system must be
case-insensitive and accept both slash directions.

### What this means

| Fact | Consequence |
|---|---|
| Relocations present | Every absolute address in code and data is known exactly. The hardest problem of x86 static recompilation, telling a pointer from a number, is solved for this binary. Function pointers in data and jump tables are found from fixups, not guessed. |
| Thunk table | 1,500 function entry points for free. Indirect calls through thunk addresses must be dispatchable, so thunks are functions too. |
| No `CreateThread` | The game itself is single-threaded. Only the Bink DLL starts a thread, a polling loop around `Sleep`, which the runtime runs as a cooperative guest thread: no atomics, and the WebAssembly build needs no shared memory. (Miles ran its own threads inside its DLL; our reimplementation owns that.) |
| Five import DLLs, about 190 functions | A small HLE surface. No registry, network or COM activation. |
| DirectDraw software path | A first renderer is a locked 2D surface copied to an SDL3 texture. No 3D API is needed to reach gameplay. |
| MSVC 6 static CRT | A known library with a known layout. Its functions can later be bound to native implementations by signature (heap, string, math), which is both a speed-up and a simplification. |
| Little x87, no SIMD | The lifter's floating point can start simple (host `double` with tracked control word) and be made exact only where tests show a difference. |
| `RtlUnwind`, `RaiseException`, `fs:` frames | Structured exception handling exists and must be modelled at least as far as the CRT start-up and any `try`/`catch` the game really takes. |
| GDI text | The game draws text through Windows fonts. We need a font rasteriser (`SDL3_ttf`) and a freely licensed substitute font with matching metrics, or the user's own fonts. |
| Miles and Bink | Miles is reimplemented on `SDL3_mixer`. Bink is lifted: the user's own `binkw32.dll`, recompiled with the game like its own code and never shipped (a codec is pure computation, and the format is not published under a licence we can use). |

## Tropico 2: `Tropico2.exe`

| Property | Value |
|---|---|
| SHA-256 | `623f22f0766967ae1c6ac793bef671bd89fa33620eacfeb8a68dde3fbe120ec4` |
| Format | PE32, i386, Windows GUI subsystem |
| PE timestamp | 2003-05-15 |
| Linker | 6.0 (Microsoft Visual C++ 6) |
| Image base, size | `0x00400000`, `0x5C8BA6` |
| Relocations | **stripped** (no `.reloc`) |
| `.text` | `0x52DFA7` (5.2 MiB, 3.5 times Tropico 1) |
| `.rdata` / `.data` / `.rsrc` | `0x599B9` / `0x17000` on disk / `0xEBA6` |
| RTTI | present: 876 class type names |

| DLL | Functions |
|---|---|
| `KERNEL32.dll` | 100 |
| `USER32.dll` | 40 |
| `mss32.dll` | 20 |
| `binkw32.dll` | 10 |
| `GDI32.dll` | 6 |
| `VERSION.dll` | 3 |
| `ole32.dll` | 3 |
| `WINMM.dll` | 1 |
| `DDRAW.dll` | 1 (`DirectDrawCreateEx`, DirectDraw 7 and Direct3D 7) |

### What this means

Tropico 2 is the harder target, which is why it comes second:

- **No relocations.** Pointers must be recovered by analysis: instruction
  operands that land in the image, data words that land on function starts,
  vtables located through RTTI. Mistakes are possible, so the tooling needs
  an override manifest and a run-time report for unknown indirect targets.
- **RTTI helps.** 876 classes give vtable locations, which give most
  virtual-method entry points.
- **Different engine** (Frog City, not PopTop), so nothing game-specific
  carries over. Everything generic does: the recompiler, the runtime, the
  kernel32/user32/gdi32 HLE, Miles and Bink.
- **3D through Direct3D 7**: transformed, textured triangles only, drawn by a
  rasteriser of ours or the graphics card ([notes/tropico2.md](notes/tropico2.md)).
- **COM** through `ole32` (three functions): the game runs with the one class
  it asks for refused.
