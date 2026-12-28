// SPDX-License-Identifier: MIT
//! Drawing is deferred: each draw's triangles (their vertices transformed) are queued with the
//! state it was made in (kept once for all draws made in it), until anything needs the pixels of a
//! surface that takes part (it is locked, copied, shown or released, or cleared: [`flush_for`],
//! [`flush`]). Then the whole queue is drawn in bands of rows on
//! all cores when there are enough pixels: each band draws every triangle in its order, so every
//! pixel comes out as drawn on one core, one draw after the other.

use super::format::{from_argb, texel_table, Format};
use super::raster::{bounds, Pixels, Stage, State, Texture, Vertex};
use super::vertex::{product, Layout, IDENTITY};
use super::{hardware, surface, with_surface, Device};
use crate::api::*;
use crate::ddraw::blit::Surface;
use rc_platform::parallel;
use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};
use std::ops::Range;

/// Beyond these the queue is drawn before more is added.
const MOST_DRAWS: usize = 65_536;
const MOST_TRIANGLES: usize = 262_144;
/// Below this many pixels (the triangles' boxes) the queue is drawn on one core.
const PARALLEL_PIXELS: f32 = 20_000.0;

/// Triangles drawn one after the other in one state.
pub struct Draw {
    /// The state, in the queue's.
    pub state: usize,
    /// The target's surface object.
    pub target: usize,
    /// Its triangles in the queue's.
    pub triangles: Range<usize>,
    /// No corner is beyond the first texture's edges.
    pub inside: bool,
}

/// All that a [`State`] is made of, but for the textures and the surfaces' own data (no draw is
/// queued any more when that changes): states, those of two stages, viewport and target.
type Setting = ([u32; 13], [[u32; 11]; 2], [u32; 5]);

/// A quick hash of words.
#[derive(Default)]
pub struct Words(u64);

impl Hasher for Words {
    fn write(&mut self, bytes: &[u8]) {
        for word in bytes.chunks(8) {
            let mut w = [0; 8];
            w[..word.len()].copy_from_slice(word);
            self.write_u64(u64::from_le_bytes(w));
        }
    }

    fn write_u64(&mut self, w: u64) {
        self.0 = (self.0.rotate_left(5) ^ w).wrapping_mul(0x517c_c1b7_2722_0a95);
    }

    fn write_usize(&mut self, w: usize) {
        self.write_u64(w as u64);
    }

    fn finish(&self) -> u64 {
        self.0 ^ self.0 >> 32
    }
}

pub struct Queue {
    /// Counts the queues.
    number: u32,
    settings: Vec<Setting>,
    pub states: Vec<State>,
    /// Their clip rectangles.
    clips: Vec<[f32; 4]>,
    /// By the setting and the two textures they are made of.
    known: HashMap<[usize; 3], usize, BuildHasherDefault<Words>>,
    pub draws: Vec<Draw>,
    /// Only those that reach into their draw's clip rectangle.
    pub triangles: Vec<[Vertex; 3]>,
    /// Of the triangles' boxes.
    pub pixels: f32,
    /// A triangle's corners are not all as far away.
    pub perspective: bool,
    /// The corners of the draw being queued, and which of them are behind the eye.
    corners: Vec<Vertex>,
    behind: Vec<bool>,
}

static QUEUE: Global<Queue> = Global::new(Queue {
    number: 1,
    settings: Vec::new(),
    states: Vec::new(),
    clips: Vec::new(),
    known: HashMap::with_hasher(BuildHasherDefault::new()),
    draws: Vec::new(),
    triangles: Vec::new(),
    pixels: 0.0,
    perspective: false,
    corners: Vec::new(),
    behind: Vec::new(),
});

/// Vertices to draw, in guest memory.
pub struct Vertices {
    pub fvf: u32,
    pub start: u32,
    pub count: u32,
    /// 16-bit indices, and how many.
    pub indices: Option<(u32, u32)>,
}

fn pixels_of(s: &Surface) -> Pixels {
    Pixels {
        // SAFETY: an address inside the reservation.
        start: unsafe { mem::base().add(s.pixels as usize) },
        pitch: s.pitch as usize,
        w: s.w as i32,
        h: s.h as i32,
    }
}

impl Device {
    /// What [`Device::state`] reads, but for the textures.
    fn setting(&self) -> Setting {
        const STATES: [usize; 13] = [7, 9, 14, 15, 19, 20, 22, 23, 24, 25, 27, 41, 60];
        const OF_STAGE: [usize; 11] = [1, 2, 3, 4, 5, 6, 12, 13, 14, 16, 17];
        let vp = &self.viewport;
        (
            STATES.map(|i| self.states[i]),
            [0, 1].map(|stage: usize| OF_STAGE.map(|i| self.stages[stage][i])),
            [vp.x, vp.y, vp.w, vp.h, self.target as u32],
        )
    }

    /// The state for a draw: which of the queue's; none if the target has no pixels.
    fn state_in(&mut self, queue: &mut Queue) -> Option<usize> {
        if self.changed || self.setting.0 != queue.number {
            let now = self.setting();
            let known = queue.settings.iter().rposition(|s| *s == now);
            let i = known.unwrap_or_else(|| {
                queue.settings.push(now);
                queue.settings.len() - 1
            });
            self.setting = (queue.number, i);
            self.changed = false;
        }
        let key = [self.setting.1, self.textures[0], self.textures[1]];
        if let Some(&i) = queue.known.get(&key) {
            return Some(i);
        }
        let t = &surface(self.target).filter(|t| t.pixels != 0)?;
        for o in [self.target, t.zbuffer, self.textures[0], self.textures[1]] {
            with_surface(o, |s| s.queued = queue.number);
        }
        let state = self.state(t, surface(t.zbuffer));
        queue.clips.push(state.clip().map(|v| v as f32));
        queue.states.push(state);
        queue.known.insert(key, queue.states.len() - 1);
        Some(queue.states.len() - 1)
    }

    /// The device's state now, for a draw into `t`.
    fn state(&self, t: &Surface, z: Option<Surface>) -> State {
        let rs = &self.states;
        let blend = (rs[27] != 0).then_some(match rs[19] {
            12 => (5, 6), // BOTHSRCALPHA
            13 => (6, 5), // BOTHINVSRCALPHA
            sb => (sb, rs[20]),
        });
        let first = self.stage(0);
        let second = first.and_then(|_| self.stage(1));
        let textured = first.is_some_and(|s| s.texture.is_some());
        let vp = &self.viewport;
        State {
            cull: rs[22],
            viewport: [vp.x, vp.y, vp.w, vp.h].map(|v| v as i32),
            format: Format::of(t),
            target: pixels_of(t),
            z: z.filter(|_| rs[7] != 0).map(|z| pixels_of(&z)),
            stages: [first, second],
            flat: rs[9] == 1,
            z_write: rs[14] != 0,
            z_func: rs[23],
            alpha_test: (rs[15] != 0).then_some((rs[25], (rs[24] & 255) as i32)),
            blend,
            discard_keyed: rs[41] != 0 && textured && blend.is_none(),
            factor: from_argb(rs[60]),
        }
    }

    /// Stage `i`, unless it is disabled (as are the later ones then).
    fn stage(&self, i: usize) -> Option<Stage> {
        let ts = &self.stages[i];
        (ts[1] != 1).then(|| Stage {
            texture: self.texture(i),
            colour_op: ts[1],
            alpha_op: ts[4],
            colour_args: [ts[2], ts[3]],
            alpha_args: [ts[5], ts[6]],
        })
    }

    fn texture(&self, i: usize) -> Option<Texture> {
        let ts = &self.stages[i];
        let object = self.textures[i];
        hardware::resolve(object);
        let s = surface(object).filter(|s| s.w != 0 && s.h != 0 && s.pixels != 0)?;
        let format = Format::of(&s);
        let mode = |of: usize| if ts[of] != 0 { ts[of] } else { ts[12] };
        Some(Texture {
            pixels: pixels_of(&s),
            address: s.pixels,
            object,
            format,
            key: s.key.filter(|_| self.states[41] != 0), // COLORKEYENABLE
            linear: ts[16] == 2 || ts[17] == 2,
            texels: if s.bpp == 16 {
                texel_table(&format)
            } else {
                None
            },
            au: mode(13),
            av: mode(14),
        })
    }

    /// Queue triangles (a D3DPRIMITIVETYPE; points and lines are not drawn).
    pub fn draw(&mut self, kind: u32, vertices: &Vertices) {
        let queue = QUEUE.get();
        if queue.draws.len() >= MOST_DRAWS || queue.triangles.len() >= MOST_TRIANGLES {
            flush();
        }
        let &Vertices {
            fvf,
            start,
            count: vertex_count,
            indices,
        } = vertices;
        if trace(c"d3d") {
            let n = indices.map_or(0, |(_, n)| n);
            eprintln!("[d3d] draw type {kind} fvf {fvf:#x}, {vertex_count} vertices, {n} indices");
        }
        rc_runtime::thread::work();
        let Some(state) = self.state_in(queue) else {
            return;
        };
        let clip = queue.clips[state];
        let layout = Layout::of(fvf);
        let transform = if layout.transformed {
            IDENTITY
        } else {
            product(&product(&self.world, &self.view), &self.projection)
        };
        let count = indices.map_or(vertex_count, |(_, n)| n);
        // All corners first, each once. (Written in place: tens of thousands of draws a frame.)
        let some = count as usize;
        if queue.corners.len() < some {
            queue.corners.resize(some, Vertex::default());
            queue.behind.resize(some, false);
        }
        let read = queue.corners[..some].iter_mut().zip(&mut queue.behind);
        for (k, (v, behind)) in (0..).zip(read) {
            let i = indices.map_or(k, |(at, _)| u32::from(ld16(at.wrapping_add(2 * k))));
            let at = start.wrapping_add(i.wrapping_mul(layout.stride));
            *behind = i >= vertex_count || !layout.load(self, &transform, at, v);
        }
        let (all, behind) = (&queue.corners[..some], &queue.behind[..some]);
        let first = queue.triangles.len();
        let mut inside = true;
        for k in 0..count.saturating_sub(2) {
            let corners = match kind {
                // List.
                4 if k % 3 == 0 => [k, k + 1, k + 2],
                // Strip: every other one turned round.
                5 if k & 1 == 0 => [k, k + 1, k + 2],
                5 => [k, k + 2, k + 1],
                // Fan.
                6 => [0, k + 1, k + 2],
                _ => continue,
            };
            let corners = corners.map(|k| k as usize);
            if corners.iter().any(|&k| behind[k]) {
                continue;
            }
            let triangle = corners.map(|k| &all[k]);
            let [left, top, right, bottom] = bounds(triangle);
            // The game draws beyond the picture's edges too.
            let shows = right >= clip[0] && left < clip[2] && bottom >= clip[1] && top < clip[3];
            if !shows {
                continue;
            }
            inside &= triangle.iter().all(|v| {
                let within = 0.0..=1.0;
                within.contains(&v.u[0]) && within.contains(&v.v[0])
            });
            let [a, b, c] = triangle;
            queue.perspective |= a.rhw != b.rhw || a.rhw != c.rhw;
            queue.triangles.push([*a, *b, *c]);
            queue.pixels += (right - left) * (bottom - top);
        }
        let end = queue.triangles.len();
        if first == end {
            return;
        }
        match queue.draws.last_mut() {
            Some(d) if d.state == state && d.inside == inside => d.triangles.end = end,
            _ => queue.draws.push(Draw {
                state,
                target: self.target,
                triangles: first..end,
                inside,
            }),
        }
    }
}

impl Queue {
    fn draw_band(&self, rows: Range<i32>) {
        for d in &self.draws {
            for t in &self.triangles[d.triangles.clone()] {
                self.states[d.state].triangle(t, rows.clone());
            }
        }
    }

    /// Draw it here, on the processor.
    fn draw(&self) {
        let cores = parallel::workers();
        let rows = self.states.iter().map(|s| s.target.h).max();
        let rows = rows.unwrap_or(0) as usize;
        if cores > 1 && self.pixels >= PARALLEL_PIXELS && rows > 0 && !trace(c"d3dslow") {
            // Several bands per core, so that a core done early takes another.
            let band = rows.div_ceil(cores * 4).max(8);
            parallel::run(rows.div_ceil(band), &|i| {
                self.draw_band((i * band) as i32..((i + 1) * band) as i32);
            });
        } else {
            self.draw_band(0..i32::MAX);
        }
    }
}

/// Draw what is queued if any of these surface objects is in it: before something reads, writes or
/// frees their pixels, or changes them otherwise. (The game empties the textures of its people one
/// by one between its draws, before it writes a new picture into them.)
pub fn flush_for(objects: &[usize]) {
    let number = QUEUE.get().number;
    if objects
        .iter()
        .any(|&o| surface(o).is_some_and(|s| s.queued == number))
    {
        flush();
    }
}

/// Draw what is queued: before anything else reads, writes or frees a surface's pixels. The
/// caller does not hold DirectDraw's display.
pub fn flush() {
    let queue = QUEUE.get();
    // What the states know of the surfaces may be otherwise from here on.
    queue.known.clear();
    queue.settings.clear();
    queue.number = queue.number.wrapping_add(1);
    if !queue.draws.is_empty() && !hardware::draw(queue) {
        // Drawn here, onto the whole pixels of the targets.
        for d in &queue.draws {
            hardware::resolve(d.target);
        }
        queue.draw();
        let mut last = None;
        for d in &queue.draws {
            if last.replace(d.target) != Some(d.target) {
                // No longer as filled, nor as its world left it.
                with_surface(d.target, Surface::changed);
            }
        }
    }
    queue.states.clear();
    queue.clips.clear();
    queue.draws.clear();
    queue.triangles.clear();
    queue.pixels = 0.0;
    queue.perspective = false;
}
