# Tropico 1: drawing the ground and the sprites

What `app/src/patches/tropico1/ground.rs` and `sprite.rs` do and why. Addresses are in `Tropico.EXE` (GOG 2.1.0.14).

Tropico draws the island itself, pixel by pixel, into a 16-bit surface. At 1920 x 1080 a few of its routines took most
of a frame's time. They are written anew, to the same pixels, and entered in the place of the game's (`hooks` in
`game.toml`).

## The ground

- `0x00545120` draws a tile, a four-sided piece with a corner at the top, left, right and bottom; `0x00546e00` a
  triangle, of three corners in any order. Neither has arguments: corners, texture steps, clip rectangle and the screen
  are globals, named at the top of `ground.rs`.
- Along the left and right edge the place, the brightness and (one edge) the texture's coordinates go on by a step a row,
  in 16.16 fixed point. In a row the coordinates' steps are globals; the brightness goes from one edge's to the other's.
- `0x00544610` and `0x00546060` are the same two for a piece whose corners are equally bright, or that is not to be
  shaded: the table is taken for the first corner's brightness, and nothing is worked out along the rows.
- `0x0051fb30` (the palette in `ecx`, one argument) gives the table from brightness and texel to a pixel.
- With `[0x00616388]` set a piece is drawn only where a mask has a texel (the soft borders between kinds of ground); its
  texels are then reached through a table of 16-bit places. With `[0x0061638c]` a triangle leaves out texel 0.
- With `[0x00613c30]` set a triangle's rows go from right to left. The routine then turns the signs of the texture's steps
  round in the globals and leaves them so.
- The first row of a piece is not drawn, unless another corner is in it.

## The sprites

`0x00538ba0`: the sprite in `ecx`, the surface in `edx`, nine arguments (place, whether to clip, the rectangle, palette,
colour). A sprite is rows of runs, each begun by a byte:

| Byte | Run |
|---|---|
| `00` | The row ends |
| `01`-`7f` | That many palette numbers |
| `80`-`9f` | What is on the surface goes through one of four tables (bits 3 and 4); length in bits 0 to 2 |
| `a0`-`af` | An opacity for each pixel, all in the one colour (shadows); length in bits 0 to 3 |
| `b0`-`bf` | Pairs of a palette number and an opacity; length in bits 0 to 3 |
| `c0`-`ff` | Transparent, length in bits 0 to 5; length 0 ends the sprite |

A length of 0 in `80` to `bf` is in the next byte.
A row starts with its length in bytes, in one byte, or two if the first has its highest bit.

Two things look like slips of the routine and are kept, as they are seen on the screen:

- Runs in one colour, where that is black (0): the colour is not worked out, and what was in the variables' places is
  taken: the sprite's place, or the colour of the last pixel with its own opacity.
- An opacity of 0 in such a run is as good as opaque.

Three more routines draw the same sprites, with the same arguments, and are done here too:

| Routine | Draws |
|---|---|
| `0x00535c60` | Every other pixel, as on a chessboard (buildings under construction, yellow; the one being placed) |
| `0x00537e70` | At a half, a quarter ... of the size (zoomed out) |
| `0x00534e80` | Both |

Only the format the runtime offers (5-6-5, no alpha) is done here; for others the game's routine is called.

## On all cores

`later.rs`. `0x00526220` paints a view of the world: the ground, tile by tile, and what stands on it, then the grid and the
marks over it. While it runs, the pieces of ground and the sprites are only noted down, each with all it needs (corners,
clip rectangle, places of texture and palette). They are then drawn in tiles (below) or bands of rows, on all cores; each
draws its part of the pieces in their order, so that every pixel comes out as from one after the other.

What is noted has to be drawn before anybody else touches the pixels, or a texture goes. So these routines have it
drawn first:

- All others that the painter can reach and that store pixels or read them: sprites scaled or mirrored, the other kinds
  of ground, the filling of the view, the grid. They were found by going through all the calls from the painter.
- The column of the island's edge (`0x00523064`), when one is really drawn.

Memory freed while the painter runs (`0x0054e74b`) is freed after what is noted has been drawn. The painter frees something
for each building under construction, and drawing at each of those left little to do at once. For the same reason only the
first drawing of a frame goes through the tiles (below): a second one would find and leave them half covered.

With `[0x00616448]` set the painter looks for what is under the mouse, and reads a pixel after each piece: nothing is noted
then.

## Only what changed

`tiles.rs`. The game paints the whole view for every frame, though little of it changes; at 3840x2160 that is 13,000 pieces.
So the picture is kept in tiles of 128x64, and one is drawn only if it is not what it was. It is known by a sum of its
pieces in their order: the places of their corners in the tile, and the contents of texture, table of lights (of the
brightnesses used), palette and runs. The tiles lie on the island (`0x00613c2c`, `0x006145b0`: where that begins on the
screen), so they stay the same as the view moves; only those at its edges are drawn then, and those with somebody walking.
A tile that the ground does not cover whole is drawn every time, straight onto the screen: what is under it is not known.

A sprite's runs are looked through once (`Shape` in `sprite.rs`) for where its rows begin, so that a tile or a band
does not go through all rows above it. If one sprite has runs in one colour and in many, a run can take the colour of an
earlier one, and all are gone through.

The picture's way to the window is the same (`hle/rust/ddraw/over.rs`): of tiles of 128x32, only those that differ from
the texture's are converted and sent. When the view moves, the graphics card first moves those tiles that are only
elsewhere; `tiles.rs` says how far, and each is compared with where it would come from, so a wrong word does no harm.

`shade.rs` does the rectangle behind a text box (`0x004ff890`, from `0x004ffd32` on) on all cores.

Each time costs the waking of the other cores, so it matters how often it happens: while the two routines for equally
bright pieces were still the game's, a view was drawn in 30 parts, and little was gained. Now it is two or three.

## How it was compared

A temporary build ran the game's routine and ours for every call, from the same screen, and compared all rows the piece
can reach: 1.7 million calls in a new game at 1920 x 1080, with scrolling, none different. Triangles with
`[0x0061638c]` and sprites with `[0x00613080]` set did not come up. Pictures at each zoom and with the map turned
are the same as those from before.

For the bands, a temporary build noted a checksum of the surface after each painting, once with every piece drawn at
once and by the game's own two routines for equally bright pieces, once as it is now: 14,810 paintings in four runs (new
game, scrolling, all zooms, highest speed, map turned), none different.
