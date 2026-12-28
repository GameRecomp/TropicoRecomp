// SPDX-License-Identifier: MIT
//! Drawing with the graphics hardware.
//!
//! A queue the hardware can draw as the rasteriser would (one texture, sampled by points, wrapped
//! or clamped, times the vertex colour or not, perhaps with a second one as its mask, blended by
//! alpha or not, into RGB565, with the same vertices) is drawn there, into the target's picture
//! on the hardware, and stays there: the target's pixels become [`WORLD_KEY`],
//! which show that picture when the frame is shown, and what is copied or written onto them later
//! (the game's 2D interface) lies over it. A queue drawn over that has the part it covers laid onto
//! the picture first ([`lay_written`]). Nothing comes back, unless something needs the pixels whole
//! ([`resolve`]). The textures are kept there, made anew when their texels have changed;
//! one with a mask is put together with it, as both are read at the same places. The small ones
//! share a few large ones ([`Atlas`]), so that most of a queue is drawn at once.
//! Differences from the rasteriser are in rounding only.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

use super::atlas::{Atlas, Place};
use super::format::EXPAND;
use super::queue::{Draw, Queue};

use super::raster::{
    bounds, culled, edge, mul8, AlphaFrom, ColourFrom, State, Texture, Vertex, CLAMP,
};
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
    /// The platform's, 0 for none; that of the sheet for one in the atlas.
    id: u32,
    place: Option<Place>,
    made: Made,
    /// The queue they were last found the same in.
    checked: u32,
}

struct Hardware {
    /// Queues drawn there, counted.
    queues: u32,
    /// By surface object; and whether it is in the atlas.
    textures: BTreeMap<(usize, Alpha, bool), Kept>,
    atlas: Atlas,
    /// A picture's pixels on their way there or back.
    argb: Vec<u32>,
    corners: Vec<GpuVertex>,
    /// A texture for the pixels written over a picture, and its size.
    written: (u32, (i32, i32)),
}

static HARDWARE: Global<Hardware> = Global::new(Hardware {
    queues: 0,
    textures: BTreeMap::new(),
    atlas: Atlas::new(),
    argb: Vec::new(),
    corners: Vec::new(),
    written: (0, (0, 0)),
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

/// The sums of the texels of all textures of a queue, by object and address, in order.
struct Sums(Vec<((usize, u32), u64)>);

impl Sums {
    /// Taken on all cores.
    fn of(plans: &[Option<Plan>]) -> Sums {
        /// So many textures at a time.
        const RUN: usize = 32;
        let both = plans
            .iter()
            .flatten()
            .flat_map(|p| [Some(p.texture), p.mask]);
        let mut all: Vec<&Texture> = both.flatten().collect();
        all.sort_unstable_by_key(|t| (t.object, t.address));
        all.dedup_by_key(|t| (t.object, t.address));
        let sums: Vec<AtomicU64> = all.iter().map(|_| AtomicU64::new(0)).collect();
        parallel::run_few(all.len().div_ceil(RUN), &|i| {
            let run = i * RUN..((i + 1) * RUN).min(all.len());
            for (t, sum) in all[run.clone()].iter().zip(&sums[run]) {
                sum.store(texel_sum(t), Relaxed);
            }
        });
        let sums = sums.into_iter().map(AtomicU64::into_inner);
        Sums(
            all.iter()
                .map(|t| (t.object, t.address))
                .zip(sums)
                .collect(),
        )
    }

    fn get(&self, t: &Texture) -> u64 {
        let key = (t.object, t.address);
        let at = self.0.binary_search_by_key(&key, |s| s.0);
        at.map_or(0, |at| self.0[at].1)
    }
}

/// A plan's texture on the hardware, `inside` if no corner is beyond its edges; `None` if it
/// cannot be there.
fn texture_of(hw: &mut Hardware, plan: &Plan, inside: bool, sums: &Sums) -> Option<Kept> {
    let (t, mask) = (plan.texture, plan.mask);
    let alpha = match mask {
        Some(m) => Alpha::Masked(m.object),
        None if plan.opaque => Alpha::Opaque,
        None => Alpha::Texels,
    };
    let (w, h) = (t.pixels.w, t.pixels.h);
    let shared = inside && Atlas::takes((w, h));
    let kept = hw.textures.entry((t.object, alpha, shared)).or_default();
    let mut made = Made {
        address: [t.address, mask.map_or(0, |m| m.address)],
        size: (w, h),
        key: t.key,
        sum: kept.made.sum,
    };
    if kept.id != 0 && kept.checked == hw.queues && kept.made == made {
        return Some(*kept);
    }
    kept.checked = hw.queues;
    made.sum = [sums.get(t), mask.map_or(0, |m| sums.get(m))];
    if kept.id != 0 && kept.made == made {
        return Some(*kept);
    }
    let texels = t.texels?;
    match kept.place.take() {
        Some(place) => hw.atlas.give_back(place, kept.made.size),
        None => platform::gpu_free(kept.id),
    }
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
    kept.place = shared.then(|| hw.atlas.put(&argb, (w, h))).flatten();
    kept.id = match kept.place {
        Some(place) => place.sheet,
        None => platform::gpu_texture(&argb, w, h, w as usize),
    };
    kept.made = made;
    (kept.id != 0).then_some(*kept)
}

/// How the hardware draws what is drawn in a state.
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

/// Whether, and how, the hardware draws in a state as the rasteriser would.
fn plan(s: &State) -> Option<Plan<'_>> {
    let plain = s.format.is_565() && s.z.is_none() && s.alpha_test.is_none();
    if !plain || s.blend.is_some_and(|b| b != (5, 6)) {
        return None;
    }
    let blended = s.blend.is_some();
    let (texture, colour, alpha, mask) = if let Some((stage, texture)) = s.only_texture() {
        // An unblended draw may have other alphas than the common.
        (texture, stage.colour_from()?, stage.alpha_from(), None)
    } else {
        let (texture, mask) = s.masked(&[])?;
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

/// How the hardware draws in each state of the queue, if it can draw all of it.
fn plans<'a>(queue: &'a Queue, target: usize, t: &Surface) -> Option<Vec<Option<Plan<'a>>>> {
    let few = queue.pixels < LEAST_PIXELS && !t.world;
    if few || queue.perspective || t.pixels == 0 || !platform::gpu_ready() {
        return None;
    }
    if queue.draws.iter().any(|d| d.target != target) {
        return None;
    }
    // A state may have nothing drawn in it.
    let plans: Vec<Option<Plan>> = queue.states.iter().map(plan).collect();
    if queue.draws.iter().any(|d| plans[d.state].is_none()) {
        return None;
    }
    // A mask is read where the texture is.
    let masked = queue
        .draws
        .iter()
        .filter(|d| plans[d.state].as_ref().is_some_and(|p| p.mask.is_some()));
    let together = |v: &Vertex| (v.u[0], v.v[0]) == (v.u[1], v.v[1]);
    masked
        .flat_map(|d| &queue.triangles[d.triangles.clone()])
        .flatten()
        .all(together)
        .then_some(plans)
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
    parallel::run_few(RUNS, &|i| {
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

/// Where the queue draws on a surface of this size, at most: left, top, right, bottom.
fn reach(queue: &Queue, (w, h): (i32, i32)) -> (i32, i32, i32, i32) {
    let none = (w, h, 0, 0);
    let boxes = queue.draws.iter().flat_map(|d| {
        let [x0, y0, x1, y1] = queue.states[d.state].clip();
        let triangles = &queue.triangles[d.triangles.clone()];
        triangles
            .iter()
            .map(|t| bounds(t.each_ref()))
            .map(move |[l, t, r, b]| {
                let (l, t) = (l.floor() as i32 - 1, t.floor() as i32 - 1);
                let (r, b) = (r.ceil() as i32 + 2, b.ceil() as i32 + 2);
                (l.max(x0), t.max(y0), r.min(x1), b.min(y1))
            })
    });
    let shown = boxes.filter(|b| b.0 < b.2 && b.1 < b.3);
    let all = shown.fold(none, |a, b| {
        (a.0.min(b.0), a.1.min(b.1), a.2.max(b.2), a.3.max(b.3))
    });
    (all.0.max(0), all.1.max(0), all.2.min(w), all.3.min(h))
}

/// What was written on a surface over its picture on the hardware is drawn there, where the queue
/// draws, and the picture shows there again; false if it could not be.
fn lay_written(hw: &mut Hardware, queue: &Queue, s: &Surface) -> bool {
    let (left, top, right, bottom) = reach(queue, (s.w as i32, s.h as i32));
    let (w, h) = (right - left, bottom - top);
    if w <= 0 || h <= 0 {
        return true;
    }
    let (id, size) = hw.written;
    if size.0 < w || size.1 < h {
        platform::gpu_free(id);
        let size = [size.0.max(w), size.1.max(h)].map(|v| (v + 255) & !255);
        hw.written = (platform::gpu_sheet(size[0], size[1]), (size[0], size[1]));
        if hw.written.0 == 0 {
            hw.written = (0, (0, 0));
            return false;
        }
    }
    let mut argb = Vec::with_capacity(w as usize * h as usize);
    let row = |y: i32| {
        let at = s.pixels + y as u32 * s.pitch + 2 * left as u32;
        bytes(at, 2 * w as usize).as_chunks_mut::<2>().0
    };
    for y in top..bottom {
        argb.extend(row(y).iter().map(|p| match u16::from_le_bytes(*p) {
            WORLD_KEY => 0,
            p => 0xff00_0000 | widened(p.into()),
        }));
    }
    let (id, size) = hw.written;
    platform::gpu_update(id, &argb, (0, 0, w, h));
    if !platform::gpu_begin(s.picture, &[], 0, 0..0) {
        return false;
    }
    let corner = |x: i32, y: i32| GpuVertex {
        x: (left + x) as f32,
        y: (top + y) as f32,
        r: 1.0,
        g: 1.0,
        b: 1.0,
        a: 1.0,
        u: x as f32 / size.0 as f32,
        v: y as f32 / size.1 as f32,
    };
    let [a, b, c, d] = [corner(0, 0), corner(w, 0), corner(w, h), corner(0, h)];
    let corners = [a, b, c, a, c, d];
    platform::gpu_draw(id, (false, false), (left, top, w, h), &corners);
    platform::gpu_done();
    (top..bottom).for_each(|y| row(y).fill(WORLD_KEY.to_le_bytes()));
    true
}

/// The queue drawn by the hardware; false (nothing drawn) if it could not be.
pub fn draw(queue: &Queue) -> bool {
    let target = queue.draws[0].target;
    let Some(mut t) = surface(target) else {
        return false;
    };
    let Some(plans) = plans(queue, target, &t) else {
        return false;
    };
    let hw = HARDWARE.get();
    hw.queues = hw.queues.wrapping_add(1);
    if hw.atlas.renew() {
        hw.textures.retain(|_, kept| kept.place.is_none());
    }
    // All textures first: a sheet that changes between two draws would keep them apart.
    let sums = Sums::of(&plans);
    // For each state, for draws beyond the texture's edges and for others.
    let mut textures = vec![[None; 2]; plans.len()];
    for d in &queue.draws {
        let kept = &mut textures[d.state][usize::from(d.inside)];
        if let (None, Some(plan)) = (&kept, &plans[d.state]) {
            *kept = Some(texture_of(hw, plan, d.inside, &sums));
        }
    }
    if t.picture == 0 {
        t.picture = platform::gpu_picture(t.w as i32, t.h as i32);
        if t.picture == 0 {
            return false;
        }
        with_surface(target, |s| s.picture = t.picture);
    }
    let mut keep = t.world && t.version == t.world_version;
    if !keep && t.world {
        // Written on since its world was drawn: what this draws over goes there first. (Reading
        // all of the picture back took longer than all else: Tropico 2 draws a chosen building
        // again in the HUD, in every frame.)
        clear_picture(target);
        keep = lay_written(hw, queue, &t);
        if !keep {
            resolve_with(hw, target);
        }
        match surface(target) {
            Some(now) => t = now,
            None => return false,
        }
    }
    let filled = (!keep && t.version == t.fill_version).then_some(t.fill_colour);
    let filled = filled.or(t.cleared.filter(|_| keep));
    let begun = if let Some(colour) = filled {
        let begun = platform::gpu_begin(t.picture, &[], 0, 0..0);
        if begun {
            platform::gpu_clear(widened(colour));
        }
        begun
    } else if keep {
        platform::gpu_begin(t.picture, &[], 0, 0..0)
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
        let texture = &textures[d.state][usize::from(d.inside)];
        if let (Some(plan), Some(Some(texture))) = (&plans[d.state], texture) {
            draw_one(hw, queue, d, plan, texture, &mut batch);
        }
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
        s.cleared = None;
        s.by_hardware |= filled.is_some();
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

fn draw_one(
    hw: &mut Hardware,
    queue: &Queue,
    d: &Draw,
    plan: &Plan,
    texture: &Kept,
    batch: &mut Batch,
) {
    let s = &queue.states[d.state];
    let [x0, y0, x1, y1] = s.clip();
    if x1 <= x0 || y1 <= y0 {
        return;
    }
    let next = Batch {
        texture: texture.id,
        wrap: match texture.place {
            Some(_) => (false, false),
            None => (plan.texture.au != CLAMP, plan.texture.av != CLAMP),
        },
        clip: (x0, y0, x1 - x0, y1 - y0),
    };
    // Where the texture's coordinates 0 and 1 are.
    let (at, size) = match texture.place {
        Some(place) => {
            let (w, h) = hw.atlas.size();
            let of = |v: i32, size: i32| v as f32 / size as f32;
            let (tw, th) = texture.made.size;
            ([of(place.x, w), of(place.y, h)], [of(tw, w), of(th, h)])
        }
        None => ([0.0; 2], [1.0; 2]),
    };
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
                u: at[0] + v.u[0] * size[0],
                v: at[1] + v.v[0] * size[1],
            });
        }
    }
}

/// The picture on the hardware of surface `o` filled, if that is still to be done.
pub fn clear_picture(o: usize) {
    let Some(s) = surface(o) else {
        return;
    };
    if let Some(colour) = s.cleared.filter(|_| s.world) {
        if platform::gpu_begin(s.picture, &[], 0, 0..0) {
            platform::gpu_clear(widened(colour));
            platform::gpu_done();
            with_surface(o, |s| s.cleared = None);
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
    with_surface(o, |s| {
        (s.world, s.cleared, s.by_hardware) = (false, None, false)
    });
    if let Some(colour) = s.cleared {
        each_row(&s, &mut hw.argb, |pixels, _| {
            for p in pixels.iter_mut().filter(|p| **p == WORLD_KEY) {
                *p = colour as u16;
            }
        });
        with_surface(o, Surface::changed);
        return;
    }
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
