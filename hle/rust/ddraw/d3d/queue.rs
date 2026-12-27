// SPDX-License-Identifier: MIT
//! Drawing is deferred: each draw's triangles (their vertices transformed) are queued with the
//! state it was made in, until anything needs the pixels (a surface is locked, copied, shown or
//! released, the target cleared: [`flush`]). Then the whole queue is drawn in bands of rows on
//! all cores when there are enough pixels: each band draws every triangle in its order, so every
//! pixel comes out as drawn on one core, one draw after the other.

use super::format::{from_argb, texel_table, Format};
use super::raster::{bounds, Pixels, Stage, State, Texture, Vertex};
use super::vertex::{product, Layout};
use super::{hardware, surface, with_surface, Device};
use crate::api::*;
use crate::ddraw::blit::Surface;
use rc_platform::parallel;
use std::ops::Range;

/// Beyond these the queue is drawn before more is added.
const MOST_DRAWS: usize = 8192;
const MOST_TRIANGLES: usize = 262_144;
/// Below this many pixels (the triangles' boxes) the queue is drawn on one core.
const PARALLEL_PIXELS: f32 = 20_000.0;

pub struct Draw {
    pub state: State,
    /// The target's surface object.
    pub target: usize,
    /// Its triangles in the queue's.
    pub triangles: Range<usize>,
}

pub struct Queue {
    pub draws: Vec<Draw>,
    pub triangles: Vec<[Vertex; 3]>,
    /// Of the triangles' boxes.
    pub pixels: f32,
}

static QUEUE: Global<Queue> = Global::new(Queue {
    draws: Vec::new(),
    triangles: Vec::new(),
    pixels: 0.0,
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
    pub fn draw(&self, kind: u32, vertices: &Vertices) {
        let Some(t) = surface(self.target).filter(|t| t.pixels != 0) else {
            return;
        };
        if QUEUE.get().draws.len() >= MOST_DRAWS || QUEUE.get().triangles.len() >= MOST_TRIANGLES {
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
        let state = self.state(&t, surface(t.zbuffer));
        let layout = Layout::of(fvf);
        let transform = product(&product(&self.world, &self.view), &self.projection);
        let load = |k: u32| {
            let i = match indices {
                Some((at, _)) => {
                    let i = u32::from(ld16(at.wrapping_add(2 * k)));
                    if i >= vertex_count {
                        return None;
                    }
                    i
                }
                None => k,
            };
            let at = start.wrapping_add(i.wrapping_mul(layout.stride));
            layout.load(self, &transform, at)
        };
        let queue = QUEUE.get();
        let first = queue.triangles.len();
        let count = indices.map_or(vertex_count, |(_, n)| n);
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
            let [Some(a), Some(b), Some(c)] = corners.map(load) else {
                continue;
            };
            let triangle = [a, b, c];
            let [left, top, right, bottom] = bounds(&triangle);
            queue.triangles.push(triangle);
            queue.pixels += (right - left) * (bottom - top);
        }
        let triangles = first..queue.triangles.len();
        if !triangles.is_empty() {
            queue.draws.push(Draw {
                state,
                target: self.target,
                triangles,
            });
        }
    }
}

impl Draw {
    /// Whether it can change a pixel: any of its triangles reaches into its clip rectangle, and
    /// is not transparent.
    fn shows(&self, triangles: &[[Vertex; 3]]) -> bool {
        let triangles = &triangles[self.triangles.clone()];
        let [x0, y0, x1, y1] = self.state.clip().map(|v| v as f32);
        let within = triangles.iter().any(|t| {
            let [left, top, right, bottom] = bounds(t);
            right >= x0 && left < x1 && bottom >= y0 && top < y1
        });
        within && !self.state.transparent(triangles)
    }
}

impl Queue {
    fn draw_band(&self, rows: Range<i32>) {
        for d in &self.draws {
            for t in &self.triangles[d.triangles.clone()] {
                d.state.triangle(t, rows.clone());
            }
        }
    }

    /// Draw it here, on the processor.
    fn draw(&self) {
        let cores = parallel::workers();
        let rows = self.draws.iter().map(|d| d.state.target.h).max();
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

/// Draw what is queued: before anything else reads, writes or frees a surface's pixels. The
/// caller does not hold DirectDraw's display.
pub fn flush() {
    let queue = QUEUE.get();
    if queue.draws.is_empty() {
        return;
    }
    // The game draws beyond the picture's edges too. Were that all, what is on the hardware can
    // stay there.
    let Queue {
        draws, triangles, ..
    } = queue;
    draws.retain(|d| d.shows(triangles));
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
    queue.draws.clear();
    queue.triangles.clear();
    queue.pixels = 0.0;
}
