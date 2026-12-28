// SPDX-License-Identifier: MIT
//! Vertices in guest memory: where each part is, and their transformation.

use super::raster::Vertex;
use super::Device;
use crate::api::ld32;

pub type Matrix = [f32; 16];

pub const IDENTITY: Matrix = {
    let mut m = [0.0; 16];
    m[0] = 1.0;
    m[5] = 1.0;
    m[10] = 1.0;
    m[15] = 1.0;
    m
};

pub fn ldf(a: u32) -> f32 {
    f32::from_bits(ld32(a))
}

/// Where each part of a vertex is, by its flexible vertex format.
#[derive(Default, Debug, PartialEq)]
pub struct Layout {
    pub stride: u32,
    /// Already transformed: with 1/w behind the position.
    pub transformed: bool,
    diffuse: Option<u32>,
    textures: u32,
    texture: [u32; 8],
}

impl Layout {
    pub fn of(fvf: u32) -> Layout {
        let position = fvf & 0x00e;
        let transformed = position == 0x004;
        let floats = match position {
            0x004 => 4,
            0x002 => 3,
            // XYZBn: n weights.
            _ => 3 + position.wrapping_sub(0x004) / 2,
        };
        let mut at = floats.wrapping_mul(4);
        if fvf & 0x010 != 0 {
            at += 12; // normal
        }
        if fvf & 0x020 != 0 {
            at += 4; // point size / reserved
        }
        let diffuse = (fvf & 0x040 != 0).then_some(at);
        if diffuse.is_some() {
            at += 4;
        }
        if fvf & 0x080 != 0 {
            at += 4; // specular
        }
        let textures = (fvf >> 8) & 0xf;
        let mut texture = [0; 8];
        for (i, t) in texture.iter_mut().enumerate().take(textures as usize) {
            *t = at;
            at += 4 * match (fvf >> (16 + 2 * i)) & 3 {
                0 => 2,
                1 => 3,
                2 => 4,
                _ => 1,
            };
        }
        Layout {
            stride: at,
            transformed,
            diffuse,
            textures,
            texture,
        }
    }

    /// Read and transform the vertex at `a` into `v`; false if it is behind the eye.
    #[inline]
    pub fn load(&self, d: &Device, transform: &Matrix, a: u32, v: &mut Vertex) -> bool {
        let position = [0, 4, 8].map(|at| ldf(a.wrapping_add(at)));
        if self.transformed {
            [v.x, v.y, v.z] = position;
            v.rhw = ldf(a.wrapping_add(12));
        } else {
            let [x, y, z, w] = apply(transform, [position[0], position[1], position[2], 1.0]);
            if w <= 1e-6 {
                return false;
            }
            let over = 1.0 / w;
            let vp = &d.viewport;
            v.x = vp.x as f32 + (1.0 + x * over) * 0.5 * vp.w as f32;
            v.y = vp.y as f32 + (1.0 - y * over) * 0.5 * vp.h as f32;
            v.z = vp.min_z + z * over * (vp.max_z - vp.min_z);
            v.rhw = over;
        }
        let colour = self.diffuse.map_or(u32::MAX, |at| ld32(a.wrapping_add(at)));
        v.diffuse = super::format::from_argb(colour).map(|c| c as f32);
        for t in 0..2 {
            // A set the vertices do not have is read as their last one. Tropico 2 counts on it: it
            // draws the soft borders between kinds of ground with a mask as the second texture
            // and one set of coordinates, and never says which set the mask is to use.
            (v.u[t], v.v[t]) = match self.textures.checked_sub(1) {
                Some(last) => {
                    let set = (d.stages[t][11] & 7).min(last);
                    let at = a.wrapping_add(self.texture[set as usize]);
                    (ldf(at), ldf(at.wrapping_add(4)))
                }
                None => (0.0, 0.0),
            };
        }
        true
    }
}

fn apply(m: &Matrix, v: [f32; 4]) -> [f32; 4] {
    [0, 1, 2, 3].map(|c| v[0] * m[c] + v[1] * m[4 + c] + v[2] * m[8 + c] + v[3] * m[12 + c])
}

pub fn product(a: &Matrix, b: &Matrix) -> Matrix {
    std::array::from_fn(|i| {
        let (r, c) = (i & !3, i & 3);
        a[r] * b[c] + a[r + 1] * b[4 + c] + a[r + 2] * b[8 + c] + a[r + 3] * b[12 + c]
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parts_of_a_vertex() {
        // Transformed, diffuse, specular, one texture: what 2D is drawn with.
        let l = Layout::of(0x1c4);
        assert_eq!((l.stride, l.diffuse, l.textures), (32, Some(16), 1));
        assert!(l.transformed);
        assert_eq!(l.texture[0], 24);
        // Position, normal, two textures, the first of three floats.
        let l = Layout::of(0x0001_0212);
        assert_eq!((l.stride, l.diffuse, l.textures), (44, None, 2));
        assert_eq!(l.texture[..2], [24, 36]);
    }

    #[test]
    fn product_with_the_identity() {
        let m: Matrix = std::array::from_fn(|i| i as f32);
        assert_eq!(product(&m, &IDENTITY), m);
        assert_eq!(product(&IDENTITY, &m), m);
        assert_eq!(apply(&m, [0.0, 0.0, 0.0, 1.0]), [12.0, 13.0, 14.0, 15.0]);
    }
}
