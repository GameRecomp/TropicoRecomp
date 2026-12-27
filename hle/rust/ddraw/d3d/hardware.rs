// SPDX-License-Identifier: MIT
//! Drawing with the graphics hardware.
//!
//! A queue the hardware can draw as the rasteriser would (one texture, sampled by points, wrapped
//! or clamped, times the vertex colour or not, perhaps with a second one as its mask, blended by
//! alpha or not, into RGB565, with the same vertices) is drawn there, into the target's picture
//! on the hardware, and stays there: the target's pixels become [`WORLD_KEY`],
//! which show that picture when the frame is shown, and what is copied or written onto them later
//! (the game's 2D interface) lies over it. Nothing comes back, unless something needs the pixels
//! whole ([`resolve`]). The textures are kept there, made anew when their texels have changed;
//! one with a mask is put together with it, as both are read at the same places.
//! Differences from the rasteriser are in rounding only.

use std::collections::BTreeMap;

use super::format::EXPAND;
use super::queue::{Draw, Queue};
use super::raster::{culled, edge, mul8, AlphaFrom, ColourFrom, Texture, CLAMP};
use super::{surface, with_surface};
use crate::api::{bytes, Global};
use crate::ddraw::blit::{sum_of, Surface, WORLD_KEY};
use rc_platform::{self as platform, parallel, Vertex as GpuVertex};

/// Below this many pixels (the triangles' boxes) a queue onto a target with no world on the
/// hardware is drawn here (a menu's few quads).
const LEAST_PIXELS: f32 = 200_000.0;

/// Where a texture's alpha is from on the hardware.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Alpha {
    Texels,
    /// Opaque but where colour-keyed.
    Opaque,
    /// The texels', times that of a mask: the texture of this surface object.
    Masked(usize),
}

/// A texture kept on the hardware, and what it was made of.
#[derive(Clone, Copy, Default, PartialEq)]
struct Made {
    address: [u32; 2],
    size: (i32, i32),
    key: Option<u32>,
    /// Of the texels.
    sum: [u64; 2],
}

#[derive(Clone, Copy, Default)]
struct Kept {
    /// The platform's, 0 for none.
    id: u32,
    made: Made,
    /// The queue they were last found the same in.
    checked: u32,
}

struct Hardware {
    /// Queues drawn there, counted.
    queues: u32,
    /// By surface object.
    textures: BTreeMap<(usize, Alpha), Kept>,
    /// A picture's pixels on their way there or back.
    argb: Vec<u32>,
    corners: Vec<GpuVertex>,
}

static HARDWARE: Global<Hardware> = Global::new(Hardware {
    queues: 0,
    textures: BTreeMap::new(),
    argb: Vec::new(),
    corners: Vec::new(),
});

fn row_of(t: &Texture, y: i32) -> &[u8] {
    let at = t.address + y as u32 * t.pixels.pitch as u32;
    bytes(at, 2 * t.pixels.w as usize)
}

/// A sum of a texture's texels: the game also writes into a texture it locked long before (no
/// new version), so what the hardware has is checked against it once a queue.
fn texel_sum(t: &Texture) -> u64 {
    sum_of((0..t.pixels.h).map(|y| row_of(t, y)))
}

/// A plan's texture on the hardware: 0 if there is none.
fn texture_of(hw: &mut Hardware, plan: &Plan) -> u32 {
    let (t, mask) = (plan.texture, plan.mask);
    let alpha = match mask {
        Some(m) => Alpha::Masked(m.object),
        None if plan.opaque => Alpha::Opaque,
        None => Alpha::Texels,
    };
    let kept = hw.textures.entry((t.object, alpha)).or_default();
    let (w, h) = (t.pixels.w, t.pixels.h);
    let mut made = Made {
        address: [t.address, mask.map_or(0, |m| m.address)],
        size: (w, h),
        key: t.key,
        sum: kept.made.sum,
    };
    if kept.id != 0 && kept.checked == hw.queues && kept.made == made {
        return kept.id;
    }
    kept.checked = hw.queues;
    made.sum = [texel_sum(t), mask.map_or(0, texel_sum)];
    if kept.id != 0 && kept.made == made {
        return kept.id;
    }
    let Some(texels) = t.texels else {
        return 0;
    };
    platform::gpu_free(kept.id);
    let mut argb = Vec::with_capacity(w as usize * h as usize);
    for y in 0..h {
        argb.extend(row_of(t, y).as_chunks::<2>().0.iter().map(|&raw| {
            let raw = u16::from_le_bytes(raw);
            if t.key == Some(raw.into()) {
                return 0;
            }
            let [r, g, b, a] = texels[usize::from(raw)].to_le_bytes();
            u32::from_le_bytes([b, g, r, if plan.opaque { 255 } else { a }])
        }));
        if let Some((m, texels)) = mask.and_then(|m| Some((m, m.texels?))) {
            let row = &mut argb[(y * w) as usize..];
            for (c, &raw) in row.iter_mut().zip(row_of(m, y).as_chunks::<2>().0) {
                let mask = texels[usize::from(u16::from_le_bytes(raw))] >> 24;
                let a = mul8((*c >> 24) as i32, mask as i32) as u32;
                *c = *c & 0xff_ffff | a << 24;
            }
        }
    }
    kept.id = platform::gpu_texture(&argb, w, h, w as usize);
    kept.made = made;
    kept.id
}

/// How the hardware draws a draw.
struct Plan<'a> {
    texture: &'a Texture,
    /// The texture is opaque but where colour-keyed, whatever its alpha.
    opaque: bool,
    /// Whether the vertices' colour and alpha count, or white and opaque.
    colour: bool,
    alpha: bool,
    /// What the texture's alpha is multiplied by.
    mask: Option<&'a Texture>,
}

/// Whether, and how, the hardware draws a draw as the rasteriser would.
fn plan<'a>(queue: &Queue, d: &'a Draw) -> Option<Plan<'a>> {
    let s = &d.state;
    let plain = s.format.is_565() && s.z.is_none() && s.alpha_test.is_none();
    if !plain || s.blend.is_some_and(|b| b != (5, 6)) {
        return None;
    }
    let blended = s.blend.is_some();
    let (texture, colour, alpha, mask) = if let Some((stage, texture)) = s.only_texture() {
        // An unblended draw may have other alphas than the common.
        (texture, stage.colour_from()?, stage.alpha_from(), None)
    } else {
        let (texture, mask) = s.masked(&queue.triangles[d.triangles.clone()])?;
        mask.texels?;
        let both = (ColourFrom::Both, Some(AlphaFrom::Both));
        (texture, both.0, both.1, Some(mask))
    };
    if texture.texels.is_none() || texture.linear {
        return None;
    }
    if blended && alpha.is_none() {
        return None;
    }
    let (w, h) = (texture.pixels.w, texture.pixels.h);
    let pow2 = w & (w - 1) == 0 && h & (h - 1) == 0;
    // Not mirrored, bordered, or wrapped and not a power of two.
    let fits = |mode| mode == CLAMP || (mode <= 1 && pow2);
    (fits(texture.au) && fits(texture.av)).then_some(Plan {
        texture,
        // Also when blended by the colour's alpha alone.
        opaque: !blended || alpha == Some(AlphaFrom::Vertex),
        colour: colour == ColourFrom::Both,
        alpha: blended && matches!(alpha, Some(AlphaFrom::Vertex | AlphaFrom::Both)),
        mask: mask.filter(|_| blended),
    })
}

/// Whether the queue can be drawn by the hardware.
fn can(queue: &Queue, target: usize, t: &Surface) -> bool {
    if (queue.pixels < LEAST_PIXELS && !t.world) || !platform::gpu_ready() {
        return false;
    }
    let (mut top, mut bottom) = (t.h as f32, 0f32);
    for d in &queue.draws {
        if d.target != target || plan(queue, d).is_none() {
            return false;
        }
        for [a, b, c] in &queue.triangles[d.triangles.clone()] {
            for v in [a, b, c] {
                top = if v.y < top { v.y } else { top };
                bottom = if v.y > bottom { v.y } else { bottom };
            }
            if a.rhw != b.rhw || a.rhw != c.rhw {
                return false; // in perspective
            }
        }
    }
    let first = (top.floor() as i32).max(0);
    let end = (bottom.ceil() as i32).saturating_add(1).min(t.h as i32);
    first < end && t.pixels != 0
}

/// Do `work` for each row of a 16-bit surface and of a buffer as large, on all cores.
fn each_row(s: &Surface, argb: &mut Vec<u32>, work: impl Fn(&mut [u16], &mut [u32]) + Sync) {
    struct Buffer(*mut u32);
    // SAFETY: each run works on rows of its own.
    unsafe impl Sync for Buffer {}
    impl Buffer {
        fn row(&self, at: usize) -> *mut u32 {
            // SAFETY: the caller's row is inside the buffer.
            unsafe { self.0.add(at) }
        }
    }
    const RUNS: usize = 16;
    let (w, h) = (s.w as usize, s.h as usize);
    if argb.len() < w * h {
        argb.resize(w * h, 0);
    }
    let buffer = Buffer(argb.as_mut_ptr());
    let per = h.div_ceil(RUNS);
    parallel::run(RUNS, &|i| {
        for y in (i * per).min(h)..((i + 1) * per).min(h) {
            let row = bytes(s.pixels + y as u32 * s.pitch, 2 * w);
            // SAFETY: the surface's row (from an aligned allocation, its pitch a multiple of
            // four) and the buffer's, which only this run uses.
            unsafe {
                let pixels = std::slice::from_raw_parts_mut(row.as_mut_ptr().cast::<u16>(), w);
                work(pixels, std::slice::from_raw_parts_mut(buffer.row(y * w), w));
            }
        }
    });
}

/// An RGB565 pixel as 0x00RRGGBB.
fn widened(p: u32) -> u32 {
    let of = |bits: usize, v: u32| u32::from(EXPAND[bits][v as usize]);
    of(5, p >> 11 & 31) << 16 | of(6, p >> 5 & 63) << 8 | of(5, p & 31)
}

/// The queue drawn by the hardware; false (nothing drawn) if it could not be.
pub fn draw(queue: &Queue) -> bool {
    let target = queue.draws[0].target;
    let Some(mut t) = surface(target) else {
        return false;
    };
    if !can(queue, target, &t) {
        return false;
    }
    let hw = HARDWARE.get();
    hw.queues = hw.queues.wrapping_add(1);
    if t.picture == 0 {
        t.picture = platform::gpu_picture(t.w as i32, t.h as i32);
        if t.picture == 0 {
            return false;
        }
        with_surface(target, |s| s.picture = t.picture);
    }
    let keep = t.world && t.version == t.world_version;
    if !keep && t.world {
        // Written on since its world was drawn.
        resolve_with(hw, target);
        match surface(target) {
            Some(now) => t = now,
            None => return false,
        }
    }
    let begun = if keep {
        platform::gpu_begin(t.picture, &[], 0, 0..0)
    } else if t.version == t.fill_version {
        let begun = platform::gpu_begin(t.picture, &[], 0, 0..0);
        if begun {
            platform::gpu_clear(widened(t.fill_colour));
        }
        begun
    } else {
        each_row(&t, &mut hw.argb, |pixels, out| {
            for (o, p) in out.iter_mut().zip(pixels) {
                *o = 0xff00_0000 | widened((*p).into());
            }
        });
        platform::gpu_begin(t.picture, &hw.argb, t.w as usize, 0..t.h as i32)
    };
    if !begun {
        return false;
    }
    let mut batch = Batch::default();
    for d in &queue.draws {
        draw_one(hw, queue, d, &mut batch);
    }
    batch.draw(&mut hw.corners);
    platform::gpu_done();
    if !keep {
        each_row(&t, &mut hw.argb, |pixels, _| pixels.fill(WORLD_KEY));
    }
    with_surface(target, |s| {
        s.changed();
        s.world = true;
        s.world_version = s.version;
    });
    true
}

/// Triangles drawn at once: those of draws one after the other that differ in nothing else.
#[derive(Clone, Copy, Default, PartialEq)]
struct Batch {
    texture: u32,
    wrap: (bool, bool),
    clip: (i32, i32, i32, i32),
}

impl Batch {
    fn draw(&self, corners: &mut Vec<GpuVertex>) {
        if !corners.is_empty() {
            platform::gpu_draw(self.texture, self.wrap, self.clip, corners);
            corners.clear();
        }
    }
}

fn draw_one(hw: &mut Hardware, queue: &Queue, d: &Draw, batch: &mut Batch) {
    let s = &d.state;
    let Some(plan) = plan(queue, d) else {
        return;
    };
    let [x0, y0, x1, y1] = s.clip();
    if x1 <= x0 || y1 <= y0 {
        return;
    }
    let next = Batch {
        texture: texture_of(hw, &plan),
        wrap: (plan.texture.au != CLAMP, plan.texture.av != CLAMP),
        clip: (x0, y0, x1 - x0, y1 - y0),
    };
    if next.texture == 0 {
        return;
    }
    if next != *batch {
        batch.draw(&mut hw.corners);
        *batch = next;
    }
    for t in &queue.triangles[d.triangles.clone()] {
        let area = edge(&t[0], &t[1], t[2].x, t[2].y);
        if culled(s.cull, area) {
            continue;
        }
        for v in t {
            let from = if s.flat { &t[0] } else { v };
            let [r, g, b, a] = from.diffuse.map(|c| c / 255.0);
            let [r, g, b] = if plan.colour { [r, g, b] } else { [1.0; 3] };
            hw.corners.push(GpuVertex {
                // Pixel centres are at whole coordinates in Direct3D 7, at halves on the
                // hardware.
                x: v.x + 0.5,
                y: v.y + 0.5,
                r,
                g,
                b,
                a: if plan.alpha { a } else { 1.0 },
                u: v.u[0],
                v: v.v[0],
            });
        }
    }
}

/// The pixels of surface `o` made whole again from its picture on the hardware (nothing if it
/// has none).
pub fn resolve(o: usize) {
    resolve_with(HARDWARE.get(), o);
}

fn resolve_with(hw: &mut Hardware, o: usize) {
    let Some(s) = surface(o).filter(|s| s.world) else {
        return;
    };
    with_surface(o, |s| s.world = false);
    let size = s.w as usize * s.h as usize;
    if hw.argb.len() < size {
        hw.argb.resize(size, 0);
    }
    if !platform::gpu_read(s.picture, &mut hw.argb, s.w as usize) {
        return;
    }
    each_row(&s, &mut hw.argb, |pixels, from| {
        for (p, c) in pixels.iter_mut().zip(from) {
            if *p == WORLD_KEY {
                *p = ((*c >> 19 & 31) << 11 | (*c >> 10 & 63) << 5 | (*c >> 3 & 31)) as u16;
            }
        }
    });
    with_surface(o, Surface::changed);
}
