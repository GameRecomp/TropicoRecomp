// SPDX-License-Identifier: MIT
//! The rasteriser: triangles through the texture stages into a surface.
//!
//! Pixel centres are at whole coordinates, as in Direct3D 7 (not at +0.5, as from Direct3D 10
//! on): the game puts its 2D quads at half pixels (a 256-texel tile from y 240.5 to 496.5) so
//! that each covers whole rows (241 to 496) and samples each texel at its middle. With centres at
//! +0.5 a row lands on the edge between two tiles at v = 0, where rounding takes texel row -1,
//! the last one by wrapping: a line across the screen.

use super::format::{raw_at, raw_put, Channel, Colour, Format, Texels, CLEAR, EXPAND, WHITE};
use crate::api::trace;
use std::ops::Range;

/// A vertex after transformation: screen position, depth, 1/w, colour and up to two texture
/// coordinate sets.
#[derive(Clone, Copy, Default)]
pub struct Vertex {
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub rhw: f32,
    /// Red, green, blue, alpha: 0..255.
    pub diffuse: [f32; 4],
    pub u: [f32; 2],
    pub v: [f32; 2],
}

/// Rows of pixels in guest memory.
#[derive(Clone, Copy)]
pub struct Pixels {
    pub start: *mut u8,
    pub pitch: usize,
    pub w: i32,
    pub h: i32,
}

// SAFETY: guest memory, which stays where it is; the bands drawn at once write rows of their own.
unsafe impl Send for Pixels {}
unsafe impl Sync for Pixels {}

impl Pixels {
    /// # Safety
    /// The surface must have row `y`.
    #[inline(always)]
    unsafe fn row(&self, y: i32) -> *mut u8 {
        self.start.add(y as usize * self.pitch)
    }
}

/// A stage's texture.
#[derive(Clone, Copy)]
pub struct Texture {
    pub pixels: Pixels,
    /// Where they are in guest memory.
    pub address: u32,
    /// Its surface object.
    pub object: usize,
    pub format: Format,
    pub key: Option<u32>,
    pub linear: bool,
    /// Its channels, if it has 16 bits and there was a table left.
    pub texels: Option<&'static Texels>,
    /// Address modes.
    pub au: u32,
    pub av: u32,
}

/// A texture stage that takes part.
#[derive(Clone, Copy)]
pub struct Stage {
    pub texture: Option<Texture>,
    pub colour_op: u32,
    pub alpha_op: u32,
    pub colour_args: [u32; 2],
    pub alpha_args: [u32; 2],
}

/// What a draw needs per pixel, worked out once: the device's state when it was made.
#[derive(Clone)]
pub struct State {
    pub cull: u32,
    /// The viewport: x, y, width, height.
    pub viewport: [i32; 4],
    pub format: Format,
    pub target: Pixels,
    pub z: Option<Pixels>,
    pub stages: [Option<Stage>; 2],
    pub flat: bool,
    pub z_write: bool,
    pub z_func: u32,
    /// Alpha test: function and reference.
    pub alpha_test: Option<(u32, i32)>,
    /// Source and destination factor.
    pub blend: Option<(u32, u32)>,
    /// Colour-keyed texels are not drawn.
    pub discard_keyed: bool,
    pub factor: Colour,
}

/// Truncation as the processor does it: what does not fit is `i32::MIN` there (Rust's `as`
/// saturates, which also costs more).
#[inline(always)]
fn trunc(x: f32) -> i32 {
    #[cfg(target_arch = "x86_64")]
    // SAFETY: SSE is part of x86-64.
    unsafe {
        use std::arch::x86_64::{_mm_cvttss_si32, _mm_set_ss};
        _mm_cvttss_si32(_mm_set_ss(x))
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        x as i32
    }
}

/// `floor` as an integer, without a library call.
#[inline(always)]
fn ifloor(x: f32) -> i32 {
    let i = trunc(x);
    i.wrapping_sub((x < i as f32) as i32)
}

pub const CLAMP: u32 = 3;

/// A texel coordinate by the address mode; always 0 to n - 1.
#[inline(always)]
fn address(i: i32, n: i32, mode: u32) -> i32 {
    if mode <= 1 && n & (n - 1) == 0 {
        return i & (n - 1); // wrap, a power of two
    }
    match mode {
        // Clamp and border.
        CLAMP | 4 => i.clamp(0, n - 1),
        // Mirror.
        2 => {
            let p = i.rem_euclid(2 * n);
            if p < n {
                p
            } else {
                2 * n - 1 - p
            }
        }
        _ => i.rem_euclid(n),
    }
}

impl Texture {
    /// The raw texel nearest to whole coordinates.
    #[inline(always)]
    fn raw(&self, x: i32, y: i32) -> u32 {
        let p = &self.pixels;
        let (x, y) = (address(x, p.w, self.au), address(y, p.h, self.av));
        // SAFETY: `address` keeps both inside the texture.
        unsafe { raw_at(p.row(y), self.format.bpp, x as usize) }
    }

    #[inline(always)]
    fn texel(&self, x: i32, y: i32) -> Colour {
        let raw = self.raw(x, y);
        if self.key == Some(raw) {
            return CLEAR;
        }
        self.format.unpack(raw)
    }

    #[inline(always)]
    fn sample(&self, u: f32, v: f32) -> Colour {
        let (w, h) = (self.pixels.w as f32, self.pixels.h as f32);
        if !self.linear {
            return self.texel(ifloor(u * w), ifloor(v * h));
        }
        self.bilinear(u * w - 0.5, v * h - 0.5)
    }

    /// Colours weighted by alpha, so that keyed texels do not bleed theirs.
    fn bilinear(&self, u: f32, v: f32) -> Colour {
        let (x0, y0) = (ifloor(u), ifloor(v));
        let ax = trunc((u - x0 as f32) * 256.0);
        let ay = trunc((v - y0 as f32) * 256.0);
        let mut sum = [0i32; 3];
        let mut a = 0i32;
        for k in 0..4 {
            let (right, below) = (k & 1, k >> 1);
            let c = self.texel(x0.wrapping_add(right), y0.wrapping_add(below));
            let wx = if right != 0 {
                ax
            } else {
                256i32.wrapping_sub(ax)
            };
            let wy = if below != 0 {
                ay
            } else {
                256i32.wrapping_sub(ay)
            };
            // The weight is of 65536; with the alpha, of 256 * 255.
            let weight = (wx.wrapping_mul(wy) / 256).wrapping_mul(c[3]);
            for (s, c) in sum.iter_mut().zip(c) {
                *s = s.wrapping_add(c.wrapping_mul(weight));
            }
            a = a.wrapping_add(weight);
        }
        if a <= 0 {
            return CLEAR;
        }
        [sum[0] / a, sum[1] / a, sum[2] / a, (a / 256).min(255)]
    }
}

#[inline(always)]
fn mul8(a: i32, b: i32) -> i32 {
    (a * b + 127) / 255
}

#[inline(always)]
fn clamp8(x: i32) -> i32 {
    x.clamp(0, 255)
}

/// What the arguments of a stage may name.
struct Inputs {
    diffuse: Colour,
    current: Colour,
    texture: Colour,
    factor: Colour,
}

impl Inputs {
    #[inline(always)]
    fn argument(&self, a: u32) -> Colour {
        let mut c = match a & 0xf {
            0 => self.diffuse,
            2 => self.texture,
            3 => self.factor,
            _ => self.current,
        };
        // Complement.
        if a & 0x10 != 0 {
            c = c.map(|x| 255 - x);
        }
        // Alpha replicate.
        if a & 0x20 != 0 {
            c = [c[3]; 4];
        }
        c
    }

    /// A stage's operation (D3DTEXTUREOP) on one channel.
    #[inline(always)]
    fn operate(&self, op: u32, a: i32, b: i32) -> i32 {
        let mix = |by: i32| mul8(a, by) + mul8(b, 255 - by);
        match op {
            2 => a,                           // SELECTARG1
            3 => b,                           // SELECTARG2
            4 => mul8(a, b),                  // MODULATE
            5 => clamp8(2 * mul8(a, b)),      // MODULATE2X
            6 => clamp8(4 * mul8(a, b)),      // MODULATE4X
            7 => clamp8(a + b),               // ADD
            8 => clamp8(a + b - 128),         // ADDSIGNED
            9 => clamp8(2 * (a + b - 128)),   // ADDSIGNED2X
            10 => clamp8(a - b),              // SUBTRACT
            11 => clamp8(a + b - mul8(a, b)), // ADDSMOOTH
            12 => mix(self.diffuse[3]),       // BLENDDIFFUSEALPHA
            13 => mix(self.texture[3]),       // BLENDTEXTUREALPHA
            16 => mix(self.current[3]),       // BLENDCURRENTALPHA
            _ => mul8(a, b),
        }
    }
}

/// D3DCMPFUNC.
#[inline(always)]
fn compare(f: u32, a: i32, with: i32) -> bool {
    match f {
        1 => false,
        2 => a < with,
        3 => a == with,
        4 => a <= with,
        5 => a > with,
        6 => a != with,
        7 => a >= with,
        _ => true,
    }
}

/// D3DBLEND.
#[inline(always)]
fn blend_factor(f: u32, src: Colour, dst: Colour) -> Colour {
    match f {
        1 => CLEAR,
        3 => src,
        4 => src.map(|x| 255 - x),
        5 => [src[3]; 4],
        6 => [255 - src[3]; 4],
        7 => [dst[3]; 4],
        8 => [255 - dst[3]; 4],
        9 => dst,
        10 => dst.map(|x| 255 - x),
        11 => {
            let f = src[3].min(255 - dst[3]);
            [f, f, f, 255]
        }
        _ => WHITE,
    }
}

/// Where the first stage takes a fragment's colour from, in the cases drawn faster.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum ColourFrom {
    Texture,
    /// The texture times the vertex colour.
    Both,
}

/// Where it takes the alpha from, in those cases.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum AlphaFrom {
    Texture,
    Vertex,
    Both,
}

impl Stage {
    fn colour_is_texture(&self) -> bool {
        self.colour_op == 2 && self.colour_args[0] & 0x3f == 2
    }

    fn colour_is_both(&self) -> bool {
        let [a, b] = self.colour_args.map(|a| a & 0x3f);
        self.colour_op == 4 && (a == 2 && b <= 1 || b == 2 && a <= 1)
    }

    pub fn colour_from(&self) -> Option<ColourFrom> {
        if self.colour_is_texture() {
            Some(ColourFrom::Texture)
        } else if self.colour_is_both() {
            Some(ColourFrom::Both)
        } else {
            None
        }
    }

    pub fn alpha_from(&self) -> Option<AlphaFrom> {
        let [a, b] = self.alpha_args.map(|a| a & 0x3f);
        match self.alpha_op {
            2 if a == 2 => Some(AlphaFrom::Texture),
            3 if b == 2 => Some(AlphaFrom::Texture),
            2 if a <= 1 => Some(AlphaFrom::Vertex),
            3 if b <= 1 => Some(AlphaFrom::Vertex),
            4 if a == 2 && b <= 1 || b == 2 && a <= 1 => Some(AlphaFrom::Both),
            1 => Some(AlphaFrom::Vertex), // DISABLE: the colour's
            _ => None,
        }
    }
}

/// (b - a) x (p - a): positive where p is on the inner side of an edge.
#[inline(always)]
pub fn edge(a: &Vertex, b: &Vertex, x: f32, y: f32) -> f32 {
    (b.x - a.x) * (y - a.y) - (b.y - a.y) * (x - a.x)
}

/// Whether a pixel exactly on edge a->b belongs to the triangle: on a left or a bottom edge, for
/// the winding used below, so that of two triangles sharing an edge one has it.
fn owns(a: &Vertex, b: &Vertex) -> bool {
    b.y < a.y || (b.y == a.y && b.x < a.x)
}

/// Whether culling leaves a triangle of this (doubled, signed) area out: D3DCULL_CW, D3DCULL_CCW
/// (y down: clockwise has positive area).
pub fn culled(cull: u32, area: f32) -> bool {
    area == 0.0 || (cull == 2 && area > 0.0) || (cull == 3 && area < 0.0)
}

/// The box around a triangle: left, top, right, bottom.
pub fn bounds([a, b, c]: &[Vertex; 3]) -> [f32; 4] {
    [
        a.x.min(b.x.min(c.x)),
        a.y.min(b.y.min(c.y)),
        a.x.max(b.x.max(c.x)),
        a.y.max(b.y.max(c.y)),
    ]
}

/// A triangle set up: its corners in positive winding, and the pixels it may cover.
struct Setup<'a> {
    v: [&'a Vertex; 3],
    /// Whether a pixel exactly on the edge across from each corner belongs to it.
    own: [bool; 3],
    /// How the edge functions step per pixel to the right.
    d: [f32; 3],
    /// One over the area.
    inv: f32,
    /// First and last pixel of a row, and the rows.
    x0: i32,
    x1: i32,
    rows: Range<i32>,
}

impl Setup<'_> {
    /// The edge functions at the first pixel of row `y`.
    #[inline(always)]
    fn edges(&self, y: i32) -> [f32; 3] {
        let [v0, v1, v2] = self.v;
        let (px, py) = (self.x0 as f32, y as f32);
        [
            edge(v1, v2, px, py),
            edge(v2, v0, px, py),
            edge(v0, v1, px, py),
        ]
    }

    #[inline(always)]
    fn inside(&self, w: &[f32; 3]) -> bool {
        let [o0, o1, o2] = self.own;
        !(w[0] < 0.0
            || w[1] < 0.0
            || w[2] < 0.0
            || (w[0] == 0.0 && !o0)
            || (w[1] == 0.0 && !o1)
            || (w[2] == 0.0 && !o2))
    }

    #[inline(always)]
    fn step(&self, w: &mut [f32; 3]) {
        w[0] += self.d[0];
        w[1] += self.d[1];
        w[2] += self.d[2];
    }

    /// What the corners have, weighted by `w`.
    #[inline(always)]
    fn weigh(&self, w: &[f32; 3], of: impl Fn(&Vertex) -> f32) -> f32 {
        let [v0, v1, v2] = self.v;
        w[0] * of(v0) + w[1] * of(v1) + w[2] * of(v2)
    }

    /// The pixels of a row the three edge functions can all be non-negative at, one wider each
    /// side (the pixel test stays): from `w` at the first pixel. None if there are none.
    fn span(&self, w: &[f32; 3]) -> Option<(i32, i32)> {
        let (x0, x1) = (self.x0 as f32, self.x1 as f32);
        let (mut l, mut h) = (x0, x1);
        for (w, d) in w.iter().zip(self.d) {
            if d > 0.0 {
                let at = x0 - w / d;
                l = if at > l { at } else { l };
            } else if d < 0.0 {
                let at = x0 - w / d;
                h = if at < h { at } else { h };
            } else if *w < 0.0 {
                return None;
            }
        }
        let lo = trunc(l.floor()).wrapping_sub(1).max(self.x0);
        let hi = trunc(h.ceil()).wrapping_add(1).min(self.x1);
        (lo <= hi).then_some((lo, hi))
    }
}

impl State {
    /// The rectangle a draw is clipped to (its viewport in its target): left, top, right, bottom.
    pub fn clip(&self) -> [i32; 4] {
        let [x, y, w, h] = self.viewport;
        [
            x.max(0),
            y.max(0),
            x.wrapping_add(w).min(self.target.w),
            y.wrapping_add(h).min(self.target.h),
        ]
    }

    /// The first stage's texture, if the stage takes part and has one.
    pub fn only_texture(&self) -> Option<(&Stage, &Texture)> {
        match &self.stages {
            [Some(s), None] => Some((s, s.texture.as_ref()?)),
            _ => None,
        }
    }

    /// The first stage and its texture, and the alpha (0 to 255) the second multiplies by: for a
    /// texture whose alpha is multiplied by a second one's, where all corners read that at the
    /// same place. Tropico 2 draws the ground's transitions so, with vertices that have one set
    /// of coordinates only: its second stage reads at (0, 0).
    pub fn masked(&self, triangles: &[[Vertex; 3]]) -> Option<(&Stage, &Texture, i32)> {
        let [Some(g), Some(m)] = &self.stages else {
            return None;
        };
        let args = |of: [u32; 2]| {
            let [a, b] = of.map(|a| a & 0x3f);
            (a.min(b), a.max(b))
        };
        // The texture plus a factor of nothing; the vertex colour times that; the alphas of
        // both textures and of the vertex.
        let common = g.colour_op == 7
            && args(g.colour_args) == (2, 3)
            && self.factor[..3] == [0; 3]
            && g.alpha_from() == Some(AlphaFrom::Both)
            && m.colour_op == 4
            && args(m.colour_args) == (0, 1)
            && m.alpha_op == 4
            && args(m.alpha_args) == (1, 2);
        let (texture, mask) = (g.texture.as_ref()?, m.texture.as_ref()?);
        let first = triangles.first()?;
        let at = (first[0].u[1], first[0].v[1]);
        let still = common && triangles.iter().flatten().all(|v| (v.u[1], v.v[1]) == at);
        still.then(|| (g, texture, mask.sample(at.0, at.1)[3]))
    }

    /// Whether these triangles leave every pixel as it is, being transparent all over.
    pub fn transparent(&self, triangles: &[[Vertex; 3]]) -> bool {
        self.blend == Some((5, 6))
            && self.z.is_none()
            && self
                .masked(triangles)
                .is_some_and(|(_, _, alpha)| alpha == 0)
    }

    /// The colour of a fragment through the texture stages.
    #[inline(always)]
    fn shade(&self, diffuse: Colour, u: [f32; 2], v: [f32; 2]) -> Colour {
        let mut current = diffuse;
        for (i, stage) in self.stages.iter().enumerate() {
            let Some(g) = stage else {
                break;
            };
            let texture = g.texture.as_ref().map_or(WHITE, |t| t.sample(u[i], v[i]));
            let inputs = Inputs {
                diffuse,
                current,
                texture,
                factor: self.factor,
            };
            let [a, b] = g.colour_args.map(|a| inputs.argument(a));
            let mut out = [0, 1, 2, 3].map(|k| match k {
                3 => current[3],
                k => inputs.operate(g.colour_op, a[k], b[k]),
            });
            if g.alpha_op != 1 {
                let [a, b] = g.alpha_args.map(|a| inputs.argument(a)[3]);
                out[3] = inputs.operate(g.alpha_op, a, b);
            }
            current = out;
        }
        current
    }

    /// Test a fragment's depth, blend it and put it into the target.
    ///
    /// # Safety
    /// The target must have the pixel, `row` be its row.
    #[inline(always)]
    unsafe fn pixel(&self, row: *mut u8, x: i32, y: i32, depth: f32, mut c: Colour) {
        if let Some(z) = &self.z {
            let zp = z.row(y).add(2 * x as usize).cast::<u16>();
            let depth = depth.clamp(0.0, 1.0);
            let new = trunc(depth * 65535.0);
            if !compare(self.z_func, new, zp.read_unaligned().into()) {
                return;
            }
            if self.z_write {
                zp.write_unaligned(new as u16);
            }
        }
        let bpp = self.format.bpp;
        if let Some((sb, db)) = self.blend {
            let dst = self.format.unpack(raw_at(row, bpp, x as usize));
            let fs = blend_factor(sb, c, dst);
            let fd = blend_factor(db, c, dst);
            c = [0, 1, 2, 3].map(|k| clamp8(mul8(c[k], fs[k]) + mul8(dst[k], fd[k])));
        }
        raw_put(row, bpp, x as usize, self.format.pack(c));
    }

    /// A triangle, of the rows `band` only (bands drawn on several cores at once come out as the
    /// whole drawn on one).
    pub fn triangle(&self, corners: &[Vertex; 3], band: Range<i32>) {
        let [v0, mut v1, mut v2] = corners.each_ref();
        let mut area = edge(v0, v1, v2.x, v2.y);
        if culled(self.cull, area) {
            return;
        }
        if area < 0.0 {
            (v1, v2) = (v2, v1);
            area = -area;
        }
        let [cx0, cy0, cx1, cy1] = self.clip();
        let [left, top, right, bottom] = bounds(corners);
        let x0 = trunc(left.ceil()).max(cx0);
        let x1 = trunc(right.floor()).min(cx1 - 1);
        let y0 = trunc(top.ceil()).max(cy0).max(band.start);
        let y1 = trunc(bottom.floor()).min(cy1 - 1).min(band.end - 1);
        if x0 > x1 || y0 > y1 {
            return;
        }
        let s = Setup {
            v: [v0, v1, v2],
            own: [owns(v1, v2), owns(v2, v0), owns(v0, v1)],
            d: [-(v2.y - v1.y), -(v0.y - v2.y), -(v1.y - v0.y)],
            inv: 1.0 / area,
            x0,
            x1,
            rows: y0..y1 + 1,
        };
        // With one 1/w (drawn flat, as 2D is) texture coordinates are affine: they step by
        // constants.
        let affine = v0.rhw == v1.rhw && v0.rhw == v2.rhw;
        let same_colour = v0.diffuse == v1.diffuse && v0.diffuse == v2.diffuse;
        if affine && self.alpha_test.is_none() && self.z.is_none() {
            if let Some((stage, texture)) = self.only_texture().filter(|(_, t)| !t.linear) {
                if self.copies(stage, texture, same_colour.then_some(&v0.diffuse)) {
                    return self.copy(&s, texture);
                }
                let quick = matches!(self.blend, None | Some((5, 6))) && self.format.is_565();
                if let (true, Some(texels), Some(colour), Some(alpha)) = (
                    quick,
                    texture.texels,
                    stage.colour_from(),
                    stage.alpha_from(),
                ) {
                    return self.quick(&s, texture, texels, colour, alpha);
                }
            }
        }
        if trace(c"d3dslow") {
            self.log_slow(area, affine, same_colour, &v0.diffuse);
        }
        self.any(&s, affine, same_colour);
    }

    /// Whether the texel itself is drawn, unchanged: a texture in the target's format times
    /// white (or selected alone), nothing else.
    fn copies(&self, g: &Stage, t: &Texture, colour: Option<&[f32; 4]>) -> bool {
        let white = colour.is_some_and(|c| c[..3].iter().all(|&c| trunc(c) == 255));
        self.blend.is_none()
            && t.format.bpp == 16
            && t.format == self.format
            && (g.colour_is_texture() || (g.colour_is_both() && white))
            && (1..=4).contains(&g.alpha_op)
    }

    fn copy(&self, s: &Setup, t: &Texture) {
        let (tw, th) = (t.pixels.w as f32, t.pixels.h as f32);
        let du = s.weigh(&s.d, |v| v.u[0]) * s.inv;
        let dv = s.weigh(&s.d, |v| v.v[0]) * s.inv;
        for y in s.rows.clone() {
            let mut w = s.edges(y);
            let mut u = s.weigh(&w, |v| v.u[0]) * s.inv;
            let mut v = s.weigh(&w, |v| v.v[0]) * s.inv;
            let Some((lo, hi)) = s.span(&w) else {
                continue;
            };
            // SAFETY: the rows are clipped to the target.
            let row = unsafe { self.target.row(y) }.cast::<u16>();
            let k = (lo - s.x0) as f32;
            for (w, d) in w.iter_mut().zip(s.d) {
                *w += d * k;
            }
            u += du * k;
            v += dv * k;
            for x in lo..=hi {
                if s.inside(&w) {
                    let raw = t.raw(ifloor(u * tw), ifloor(v * th));
                    if t.key != Some(raw) {
                        // SAFETY: as are the columns.
                        unsafe { row.add(x as usize).write_unaligned(raw as u16) };
                    }
                }
                s.step(&mut w);
                u += du;
                v += dv;
            }
        }
    }

    /// One 16-bit texture, sampled by points, times the vertex colour (or alone), its alpha from
    /// the texture and the colour as the stage says, blended by that alpha (or not), into
    /// RGB565: what the game draws almost everything with. The colour steps across a row in
    /// 16.16.
    fn quick(&self, s: &Setup, t: &Texture, texels: &Texels, colour: ColourFrom, alpha: AlphaFrom) {
        let (tw, th) = (t.pixels.w, t.pixels.h);
        let wraps = t.au <= 1 && t.av <= 1 && tw & (tw - 1) == 0 && th & (th - 1) == 0;
        // The common way through is compiled by itself, without the tests per pixel.
        match (wraps, self.blend.is_some()) {
            (true, true) => self.quick_rows::<true, true>(s, t, texels, colour, alpha),
            (true, false) => self.quick_rows::<true, false>(s, t, texels, colour, alpha),
            (false, true) => self.quick_rows::<false, true>(s, t, texels, colour, alpha),
            (false, false) => self.quick_rows::<false, false>(s, t, texels, colour, alpha),
        }
    }

    #[inline(always)]
    fn quick_rows<const WRAPS: bool, const BLENDS: bool>(
        &self,
        s: &Setup,
        t: &Texture,
        texels: &Texels,
        colour: ColourFrom,
        alpha: AlphaFrom,
    ) {
        let (tw, th) = (t.pixels.w, t.pixels.h);
        let (width, height) = (tw as f32, th as f32);
        let du = s.weigh(&s.d, |v| v.u[0]) * s.inv;
        let dv = s.weigh(&s.d, |v| v.v[0]) * s.inv;
        let fixed = |x: f32| trunc(x * 65536.0);
        // Colour steps per pixel to the right, 16.16.
        let channels = [0, 1, 2, 3];
        let dcol = channels.map(|k| {
            if self.flat {
                0
            } else {
                fixed(s.weigh(&s.d, |v| v.diffuse[k]) * s.inv)
            }
        });
        for y in s.rows.clone() {
            let mut w = s.edges(y);
            let mut u = s.weigh(&w, |v| v.u[0]) * s.inv;
            let mut v = s.weigh(&w, |v| v.v[0]) * s.inv;
            let Some((lo, hi)) = s.span(&w) else {
                continue;
            };
            let skipped = lo - s.x0;
            let mut col = channels.map(|k| {
                let c = if self.flat {
                    s.v[0].diffuse[k]
                } else {
                    s.weigh(&w, |v| v.diffuse[k]) * s.inv
                };
                fixed(c)
                    .wrapping_add(32768)
                    .wrapping_add(dcol[k].wrapping_mul(skipped))
            });
            let k = skipped as f32;
            for (w, d) in w.iter_mut().zip(s.d) {
                *w += d * k;
            }
            u += du * k;
            v += dv * k;
            // The pixels of the row inside: one run (each edge function steps one way, so each
            // test, once passed or failed, stays so), found first; the rest steps only the
            // coordinates.
            let mut from = lo;
            while from <= hi && !s.inside(&w) {
                from += 1;
                s.step(&mut w);
                u += du;
                v += dv;
                for (c, d) in col.iter_mut().zip(dcol) {
                    *c = c.wrapping_add(d);
                }
            }
            let mut to = from;
            while to <= hi && s.inside(&w) {
                to += 1;
                s.step(&mut w);
            }
            // SAFETY: the run is clipped to the target.
            let run = unsafe {
                let row = self.target.row(y).cast::<u16>();
                debug_assert!(row.is_aligned());
                std::slice::from_raw_parts_mut(row.add(from as usize), (to - from) as usize)
            };
            for pixel in run {
                let (tx, ty) = (ifloor(u * width), ifloor(v * height));
                let level = |k: usize| clamp8(col[k] >> 16) as u32;
                let vertex = [level(0), level(1), level(2), level(3)];
                u += du;
                v += dv;
                for (c, d) in col.iter_mut().zip(dcol) {
                    *c = c.wrapping_add(d);
                }
                let (tx, ty) = if WRAPS {
                    (tx & (tw - 1), ty & (th - 1))
                } else {
                    (address(tx, tw, t.au), address(ty, th, t.av))
                };
                // SAFETY: inside the texture.
                let raw = unsafe { raw_at(t.pixels.row(ty), 16, tx as usize) };
                if t.key == Some(raw) {
                    continue; // none drawn, nor blended
                }
                let times = |a: u32, b: u32| (a * b + 127) / 255;
                let [mut r, mut g, mut b, a] =
                    texels[raw as usize & 0xffff].to_le_bytes().map(u32::from);
                if colour == ColourFrom::Both {
                    r = times(r, vertex[0]);
                    g = times(g, vertex[1]);
                    b = times(b, vertex[2]);
                }
                if BLENDS {
                    let a = match alpha {
                        AlphaFrom::Texture => a,
                        AlphaFrom::Vertex => vertex[3],
                        AlphaFrom::Both => times(a, vertex[3]),
                    };
                    if a == 0 {
                        continue;
                    }
                    if a < 255 {
                        let under = usize::from(*pixel);
                        let mix = |c: u32, d: u8| (c * a + u32::from(d) * (255 - a) + 127) / 255;
                        r = mix(r, EXPAND[5][under >> 11]);
                        g = mix(g, EXPAND[6][(under >> 5) & 63]);
                        b = mix(b, EXPAND[5][under & 31]);
                    }
                }
                *pixel = ((r >> 3) << 11 | (g >> 2) << 5 | (b >> 3)) as u16;
            }
        }
    }

    /// Any triangle, pixel by pixel.
    fn any(&self, s: &Setup, affine: bool, same_colour: bool) {
        let textured = self.stages[0].is_some_and(|s| s.texture.is_some())
            || self.stages[1].is_some_and(|s| s.texture.is_some());
        let constant = s.v[0].diffuse.map(trunc);
        for y in s.rows.clone() {
            // SAFETY: the rows are clipped to the target.
            let row = unsafe { self.target.row(y) };
            let mut edges = s.edges(y);
            for x in s.x0..=s.x1 {
                let w = edges;
                s.step(&mut edges);
                if !s.inside(&w) {
                    continue;
                }
                let b = w.map(|w| w * s.inv);
                let depth = s.weigh(&b, |v| v.z);
                let diffuse = if self.flat || same_colour {
                    constant
                } else {
                    [0, 1, 2, 3].map(|k| trunc(s.weigh(&b, |v| v.diffuse[k]) + 0.5))
                };
                let (mut u, mut v) = ([0.0; 2], [0.0; 2]);
                if textured && affine {
                    u = [0, 1].map(|i| s.weigh(&b, |v| v.u[i]));
                    v = [0, 1].map(|i| s.weigh(&b, |v| v.v[i]));
                } else if textured {
                    // Perspective-correct texture coordinates.
                    let q = [0, 1, 2].map(|k| b[k] * s.v[k].rhw);
                    let sum = q[0] + q[1] + q[2];
                    let over = if sum != 0.0 { 1.0 / sum } else { 0.0 };
                    u = [0, 1].map(|i| s.weigh(&q, |v| v.u[i]) * over);
                    v = [0, 1].map(|i| s.weigh(&q, |v| v.v[i]) * over);
                }
                let c = self.shade(diffuse, u, v);
                if self
                    .alpha_test
                    .is_some_and(|(f, with)| !compare(f, c[3], with))
                {
                    continue;
                }
                if self.discard_keyed && c[3] <= 0 {
                    continue;
                }
                // SAFETY: the columns are clipped as well.
                unsafe { self.pixel(row, x, y, depth, c) };
            }
        }
    }

    /// With `RC_TRACE=d3dslow`: what was not drawn by the faster ways.
    fn log_slow(&self, area: f32, affine: bool, same_colour: bool, colour: &[f32; 4]) {
        let (sb, db) = self.blend.unwrap_or_default();
        let first = self.stages[0];
        let [c1, c2] = first.map_or([0; 2], |s| s.colour_args);
        let [a1, a2] = first.map_or([0; 2], |s| s.alpha_args);
        let texture = first.and_then(|s| s.texture);
        let format = texture.map(|t| t.format).unwrap_or_default();
        let Channel { bits, .. } = format.channels[3];
        let [r, g, b, a] = colour.map(trunc);
        eprintln!(
            "[d3dslow] {} blend {} {sb}/{db} at {} st0 {}:{c1},{c2}/{}:{a1},{a2} bpp {} a{bits} \
             lin {} st1 {} aff {} same {} col {a:02x}{r:02x}{g:02x}{b:02x}",
            trunc(area / 2.0),
            self.blend.is_some() as u8,
            self.alpha_test.is_some() as u8,
            first.map_or(0, |s| s.colour_op),
            first.map_or(0, |s| s.alpha_op),
            format.bpp,
            texture.is_some_and(|t| t.linear) as u8,
            self.stages[1].is_some() as u8,
            affine as u8,
            same_colour as u8,
        );
    }
}
