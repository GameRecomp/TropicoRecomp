# Tropico 2: what it took to run

Tropico 2 (`Tropico2.exe`, GOG 2.1.0.14) is translated and run by the same
program as Tropico. Its patches:
widescreen ([tropico2-resolution.md](tropico2-resolution.md)), scrolling
by dragging the map ([tropico2-scroll.md](tropico2-scroll.md)), and the
menu's entry, full screen and text fields ([tropico2-options.md](tropico2-options.md)),
and faults of the game ([ORIGINAL-BUGS.md](../ORIGINAL-BUGS.md)).

## Finding the code without relocations

The executable has no relocations, so nothing says which words are
pointers. `rc-discover` finds about 95.6% of `.text` as code anyway:

- Candidates for functions: frame set-ups (`push ebp; mov ebp, esp`) after
  padding or a return; words in the data sections and immediate operands
  that land on such a plausible start (vtables, callbacks, `push offset`).
  Each is decoded speculatively and kept only if it decodes cleanly.
- Junk is rejected: decodes with instructions no Win32 program contains
  (port I/O, BCD arithmetic, far transfers, segment loads), and decodes that
  call or jump into the middle of code already decoded where the
  instruction before runs straight on into it (they would split a real
  function, and turn its loops into endless chains of tail calls).
- Candidates are tried first believing only code whose calls go to known or
  plausible starts, so real functions are in place before looser decodes
  run into them; a gap that does not begin like a function tries its first
  plausible start first.
- Switch bounds are followed through frame locals (`cmp [ebp-d], n`, as
  unoptimised code keeps them) and through registers holding constants
  (the CRT's `memmove`).

The manifest lists the CRT's two tables indexed from -4, as for Tropico 1.

## The lifter: flags across calls

The CRT's `sqrt` calls a helper that classifies its argument with a compare
and branches on the flags after the helper returns. Lifted functions now
store the flags at every return and read them back after every call (in
all three back ends); before, every square root went the wrong way and the
island generator never finished.

## New API

- kernel32: initialisation files, events, mutexes and waits on the
  cooperative threads (and `ExitThread`, suspended threads), file mappings,
  the date; VERSION.dll (the file's own version resource); ole32 (no
  classes: the DirectPlay lobby is not there).
- user32: rectangles, `RegisterClassExA`, `SendMessageA`,
  `GetSystemMetrics` and the like.
- Miles: whole sounds on samples, from a file image or raw PCM, with loop
  counts and end callbacks; the newer driver and volume calls.
- Direct3D 7 on DirectDraw's surfaces with a software rasteriser
  (`hle/rust/ddraw/d3d.rs`). The game draws its world as pre-transformed, textured
  triangle strips; two fast paths take nearly every pixel (a texel copied,
  and a 16-bit texture times an interpolated colour, blended by source
  alpha, its texels' channels from a table made once per format).
  Drawing is deferred: each draw's triangles are queued with the state it
  was made in, and the queue is drawn when anything needs the pixels (a
  surface is locked, copied, shown or released, the target cleared), in
  bands of rows on all cores; each band draws every triangle in its order,
  so the picture is the same as drawn on one core. A row's pixels inside a
  triangle are found first (one run, as each edge function steps one way),
  then coloured without the edge tests. In game, at 1920x1080 on 8 cores,
  the world is a queue of about 3,400 quads covering the screen two to
  three times, and the game shows about 19 pictures a second. With a hardware renderer (not offscreen; `RC_GPU`) the graphics hardware
  draws a queue that it
  can draw as the rasteriser would (one texture by points, wrapped or
  clamped, times the vertex colour or not, blended by alpha or not; draws
  that show nothing are left out) into the target's picture there, which
  stays there: the target's pixels become a key colour (`WORLD_KEY`)
  that shows it. A frame is made of the world there (filled in the colour
  the whole surface was filled with, then the world drawn), then the 2D
  interface copied and written onto the pixels here (about 40 copies and
  13 locks, which only write a few small spots); the copy of the whole back
  buffer onto the primary surface copies the picture there too, and the
  frame is shown as the picture with the pixels here over it where they
  are not the key. Nothing comes back from the hardware, except where the
  pixels are needed whole: a copy of part of such a surface, a DC, a flip,
  a queue drawn here (when new textures are made, after a zoom, one can
  hold a texture the hardware cannot draw), a screenshot. A queue for the
  hardware over what was written has that laid onto the picture first (below). The textures are kept
  there, checked against a sum of their texels once a queue and made anew
  when it differs. It differs from the
  rasteriser in single pixels at tiles' edges. At 1920x1080 (in a virtual
  machine, virgl) a pass takes about 27 ms (28 ms of the processor)
  instead of 45 (208 ms).
  Two things keep a frame at 2560x1440 at about 13 ms there (28 before):
  the pixels here that lie over the picture are compared with what the
  hardware has of them, in tiles of 128x32 on all cores, and only the parts
  that differ are converted and sent (`ddraw/over.rs`); and textures of up to
  256x256 whose coordinates stay within them share a few large ones
  (`d3d/atlas.rs`, each with its edge pixels repeated around it), so that a
  queue takes a few draw calls instead of one for nearly every quad (2,255).
  Texels at tiles' borders differ from separate textures' by rounding (0.2 %
  of the pixels). Not known: whether the game ever reads its back
  buffer through a lock (it locks it through one function, `0x008b5085`,
  without saying); it would read the key colour.

## Zoomed out

Twice zoomed out at 2560x1440 a frame is some 20,000 draws of two triangles, with a few hundred textures. So the queue keeps
each state (settings and textures) once, however many draws are made in it, and what the hardware needs to know of it is
worked out once as well; a draw in the state of the one before is added to that. The settings are only looked at again when
the game has set one to another value. There are more than 4,096 surfaces then, which was the limit: the game ended.

## The time, asked for a thousand times a frame

`0x0040e1c0` runs once a frame: it goes through the list of all pictures kept and frees those not used for long, for at
most 20 ms, and looks at the performance counter after each one. The runtime took so many readings for a wait by spinning
and slept a millisecond after every 50, until the 20 ms were over: half of a frame at 2560x1440. Now only readings that go
on without a pause for 6 ms are a wait (`runtime/rust/thread.rs`, `poll`). On the virtual clock there are no such rests, so
**how fast a game is has to be measured with `RC_CLOCK=real`**.

## The borders between kinds of ground

A tile of another kind of ground is drawn over the first with two textures: the ground, and a mask of the same size
(64 x 64) whose alpha fades it out. The vertices have one set of coordinates (format `0x1c4`), and the game never sets
the second stage's coordinate set, whose default is the second one. By the letter of Direct3D the mask is then read at
(0, 0) all over: hard, jagged tiles. The masks are made for the tile's own coordinates, so a set
the vertices do not have is now read as their last one (`d3d/vertex.rs`). On the graphics hardware the ground and its mask
are put together into one texture (`d3d/hardware.rs`).

## What has been seen working

On the virtual clock, with scripted input: the intro movies; the main menu;
a sandbox game (island and game settings, the captain, the running game,
its months passing; 25,000 frames, into the next year, without a fault;
the map scrolled with the arrow keys); the build menu and placing a building; saving and
loading a game; the settings book; the tutorial; a campaign episode. On the
real clock the same new game. `tools/run-scenario tropico2 newgame`
replays a new game exactly (the movies turned off through `INI_SET`).

## What made a frame slow with a building chosen

The wheel in the HUD shows a chosen building or person: the game draws the world again there, over
the HUD it has just copied onto the same surface. The hardware renderer read the whole picture back
for that, put the HUD into it and sent all of it again, in every frame: at 2560x1440 44 ms of 52.
Now only what was written where the second drawing goes is laid onto the picture first
(`lay_written` in `hle/rust/ddraw/d3d/hardware.rs`): 8 ms of 15 (one run each on the same machine).
Also, the game empties the small textures of its people with `Blt` between its draws, and each
time all that was queued was drawn (three to seven times a frame); now that happens only when the
surface takes part in the queue.

## The whole screen, three times a frame

The game clears its picture, draws the bar at the bottom, and copies all of it to the primary surface, where it is compared
with what was shown last (`ddraw/over.rs`). Each went over the whole screen, some 40 MB a frame at 2560x1440, though most
of it is only the key colour. The game also locks the whole surface about 13 times a frame to write its texts, without
saying where. So the copy looks once which tiles of 128x32 are empty (`ddraw/empty.rs`), and clearing, copying and
comparing leave out those that were and still are. That took the Windows part of a frame from 5.7 to 4.9 ms at 2560x1440
and from 11.6 to 8.0 at 3840x2160 (a new game, Intel Iris Plus 655 through virgl). A temporary build compared the result with
the whole picture in 1,400 frames and seven changes of size: no pixel differed.

These passes run on four cores at most: they wait for the memory, so more are no faster, and one that another program
takes away holds up all.

## The frame rate display measured itself

The game makes 35,000 calls of Direct3D and Windows a frame, 146,000 seen from afar (it sets every state before every
draw). The extended frame rate display read the system's clock twice for each, and counted most of that as "Windows
layer": at 2560x1440 a frame took 13 ms with it and 9 without. It now reads the processor's counter
(`runtime/rust/timing.rs`). Compare speeds with the display off all the same.
