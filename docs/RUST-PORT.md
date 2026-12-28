# Rust port

The project was C (runtime, HLE, platform) with a recompiler in Rust that wrote C. In December 2026 it became Rust
throughout, following the sister project [CulturesRecomp](https://github.com/GameRecomp/CulturesRecomp), which
began as a copy of this one and had made the same step between its versions 0.1.0 and 1.0.0.

## Decisions

- Our own code is Rust only. SDL3 stays, through its Rust bindings.
- The games are translated by Cranelift and the WebAssembly back end, on the player's machine. The C emitter goes.
- One program for both games instead of a program per game made by a converter page.
- Touch controls stay as they were here; Cultures' gestures are not taken over.
- The C version (commit `90809b1`, version 0.1.2) is the reference: its scenarios' pictures must come out the same.

## Cultures' commits from 0.1.0 to 1.0.0

Every one was looked at. "Taken" means its state at 1.0.0, merged with what Tropico's C had beyond it.

| Commits | What | Here |
|---|---|---|
| c61b54c, 41b3bbd | Reference runs | `tools/run-scenario` serves; its references are the C version's |
| 276797f | One Cargo workspace | Taken |
| f66ec96, c58eeae | Runtime in Rust | Taken |
| 56fcf32, 2eb08ec, 17e8fbf, bf378e4, 29850b6 | HLE: Miles, kernel32, ole32, VERSION, GDI, user32, winmm … | Taken, with Tropico's differences (no limit on loaded sounds, input hooks for the patches) |
| 4f759db, 03da748 | DirectMusic, DirectPlay | Not needed: neither game imports them |
| f16acd1 | DirectDraw, scripted runs | Taken. Cultures dropped Direct3D there; Tropico 2 needs it, so it is ported here. DirectShow and MPEG are not needed |
| 12ddade, 1a9f371, 8e96aef, 553389f | Map editors | Not applicable |
| 390d164, d6ffeeb, 8b020c4 | One program, start screen, settings menu, gamepad | Taken, without the touch gestures |
| ee24210, 440f9d6, 1ab4b06, 8a68bc4, dd31914, 01a9d1b, b6a1d03, 09c14e0 | Browser player, and packages from the page | Taken; the old converter page goes |
| 9ec797b, a05841e, 20ea69b | Type checks for other systems, the difftest in Rust | Taken |
| fac7807 | A CMake target for VS Code | Not taken: no CMake is left |
| 5b27b23, 28000f1, c9e67ac, bba5d6f | Debug builds, lint, tests | Taken |
| 5b4c978, 0da75c0, b7f9979, 2a92e3e, 81871b4, 5009c74 | Releases, CI, Android build | Taken |
| c5257d9 | Sound on the virtual clock | Was here already |
| 1a0a010, 40a794e, 1a0bbe6, 43afe3e, 676a125, 86f12a5, 781ae3d, 6f3c480, 817346b | Faster translated code, the profiler | Taken |
| 68bae84, 48d8c2d, cd818f6, 37e1e6c | Showing frames faster, 32-bit frames, BitBlt | Taken |
| a5d35c9, ea095be | Cultures' sprite blitters replaced | Not applicable |
| 7ad0480, d67f411 | Several languages of a game, games shipped with the program | Taken |
| d9c167b, 7f42308, 28723c9 | Fixed pictures and movies on a wide screen | Not applicable: Tropico's own patches do this |
| 5141413, 0f4dd82, ccf439d, 012e3ea, e51da2f | Buttons in Cultures' options windows | Not applicable; the menu opens with F12, a gamepad, the start screen, or "Recomp Options" in the games' own menus |
| 9f67919 | Dragging the map | Tropico has its own |
| 6126128, 1be4075, 6cedd78, b6af49e, b06daee, b2b0648, 9e981c8 | Resolution as a factor of the window, interface scale, window's least size | Taken, with an interface size on top ([Tropico](notes/tropico1-interface.md), [Tropico 2](notes/tropico2-resolution.md)) |
| b44788f | Original faults, limits, intro skip, pointer size, screenshots | Intro skip, pointer size and screenshots taken; faults and limits are Cultures'; Tropico's have [a list of their own](ORIGINAL-BUGS.md) |
| 85d686a, 4a3d52d, 0414355, 87e33a0 | Upscaling filters, smoothed pointer, on-screen keyboard, menu languages | Taken |
| 15437dc | Touch and pen gestures | Not taken, by decision |
| a279efe | The wheel's direction | Not applicable: right here already |
| d2a119e, eb33ae0, 824d5e0, 5302a83, a1e9031, 1c698ec, 87de35f, 32551f7, 30379d0 | Documents, merge | Written anew for Tropico |

## What was checked

"The same" means the picture of the scenario's last frame against the C version's, byte for byte.

| Where | What | Result |
|---|---|---|
| Linux, x86-64 | `tropico1` boot, menu, submenu; `tropico2` newgame | Pass, the pictures the same. The API traces differ in harmless calls |
| | `tropico1` newgame | Reaches its end; walkers and clouds differ by about 10,000 pixels. The C program does not repeat its own picture either: whether music plays depends on the sound device |
| | Both games from their installers, the start screen, its settings, intro skip, the AppImage | Work |
| | Interface sizes and the panel in two parts, both games, from 1024x768 to 2560x1440 | Seen in screenshots, clicks by script. At 50 % the smallest texts are hard to read |
| | Full-screen pages of both games (menus, setup, movies, loading screens; Tropico's high scores and credits) at 16:9, Tropico's at 21:9 and 14:13 too | Seen in screenshots: none stretched |
| | `rc-difftest` | 21,360 of 21,360 states agree, translated natively and to WebAssembly |
| Windows, x86-64 | `tropico1` menu, `tropico2` newgame, under Wine | The same. Not run on Windows itself |
| Browser | Firefox: both games added from their installers and played into a new game, the settings over it | Work. Other browsers not tried |
| Linux, ARM64 | `tropico1` menu, emulated | The same |
| | `tropico2` newgame, emulated | Not confirmed: the run ended without a picture, and was not looked into |
| | Tropico 2 at 1920x1080, 2560x1440 and 3840x2160, drawn by an Intel graphics card of the host (virgl); changes of the resolution in play, by script | Work, but for the open point in [PLAN.md](PLAN.md) |
| Android | The package builds and is signed | Not run |
| iOS | Type check; a test writes code into the section and finds it again | Not built or run |
| macOS; Windows on ARM | Type checks | Not built or run |

The runs found faults that no compiler had: a stack too small on Windows and Android, installers' names with doubled
braces, and loops the recompiler had split into functions, which filled a browser's stack.
