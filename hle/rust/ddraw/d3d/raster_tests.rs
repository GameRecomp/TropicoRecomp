// SPDX-License-Identifier: MIT
//! The rasteriser's rules, on small pictures in the host's memory.

use super::format::{texel_table, Channel, Format};
use super::raster::{Pixels, Stage, State, Texture, Vertex};

const RGB565: [u32; 4] = [0xf800, 0x07e0, 0x001f, 0];
const ARGB4444: [u32; 4] = [0x0f00, 0x00f0, 0x000f, 0xf000];

struct Picture {
    data: Vec<u16>,
    w: usize,
}

impl Picture {
    fn new(w: usize, h: usize, fill: u16) -> Picture {
        Picture {
            data: vec![fill; w * h],
            w,
        }
    }

    fn pixels(&mut self) -> Pixels {
        Pixels {
            start: self.data.as_mut_ptr().cast(),
            pitch: 2 * self.w,
            w: self.w as i32,
            h: (self.data.len() / self.w) as i32,
        }
    }
}

fn format(masks: [u32; 4]) -> Format {
    Format {
        channels: masks.map(Channel::of),
        bpp: 16,
    }
}

fn state(target: &mut Picture) -> State {
    let target = target.pixels();
    State {
        cull: 1,
        viewport: [0, 0, target.w, target.h],
        format: format(RGB565),
        target,
        z: None,
        stages: [None; 2],
        flat: false,
        z_write: true,
        z_func: 4,
        alpha_test: None,
        blend: None,
        discard_keyed: false,
        factor: [255; 4],
    }
}

/// The texture times the vertex colour, both in colour and alpha.
fn modulated(texture: &mut Picture, masks: [u32; 4]) -> Stage {
    let format = format(masks);
    Stage {
        texture: Some(Texture {
            pixels: texture.pixels(),
            address: 0,
            object: 0,
            format,
            key: None,
            linear: false,
            texels: texel_table(&format),
            au: 1,
            av: 1,
        }),
        colour_op: 4,
        alpha_op: 4,
        colour_args: [2, 0],
        alpha_args: [2, 0],
    }
}

fn at(x: f32, y: f32, diffuse: [f32; 4]) -> Vertex {
    Vertex {
        x,
        y,
        rhw: 1.0,
        diffuse,
        ..Vertex::default()
    }
}

/// A rectangle of two triangles, the texture once across it.
fn quad(l: f32, t: f32, r: f32, b: f32, diffuse: [f32; 4]) -> [[Vertex; 3]; 2] {
    let corner = |right: bool, below: bool| {
        let mut v = at(
            if right { r } else { l },
            if below { b } else { t },
            diffuse,
        );
        v.u[0] = right as u8 as f32;
        v.v[0] = below as u8 as f32;
        v
    };
    let (a, b, c, d) = (
        corner(false, false),
        corner(true, false),
        corner(false, true),
        corner(true, true),
    );
    [[a, b, c], [c, b, d]]
}

fn draw(s: &State, triangles: &[[Vertex; 3]]) {
    for t in triangles {
        s.triangle(t, 0..i32::MAX);
    }
}

const ADD: Option<(u32, u32)> = Some((2, 2));

#[test]
fn shared_edges_are_drawn_once() {
    // Triangles around a point, on whole coordinates and between: added up, each pixel of the
    // square is drawn exactly once.
    for middle in [(4.0, 4.0), (3.0, 5.0), (3.5, 4.25)] {
        let mut p = Picture::new(9, 9, 0);
        let mut s = state(&mut p);
        s.blend = ADD;
        let one = [0.0, 0.0, 8.0, 255.0];
        let m = at(middle.0, middle.1, one);
        let c = [(0.0, 0.0), (8.0, 0.0), (8.0, 8.0), (0.0, 8.0)].map(|(x, y)| at(x, y, one));
        for i in 0..4 {
            draw(&s, &[[c[i], c[(i + 1) % 4], m]]);
        }
        for (i, &v) in p.data.iter().enumerate() {
            // The left and the bottom edge belong to it.
            let inside = i % 9 < 8 && i / 9 > 0;
            assert_eq!(v, inside as u16, "pixel {i} around {middle:?}");
        }
    }
}

#[test]
fn half_pixel_quads_cover_whole_rows() {
    // Centres at whole coordinates: -0.5 to 3.5 is pixels 0 to 3, each texel once.
    let mut texture = Picture::new(4, 4, 0);
    for (i, t) in texture.data.iter_mut().enumerate() {
        *t = i as u16 * 0x0821;
    }
    let mut p = Picture::new(6, 6, 0xffff);
    let mut s = state(&mut p);
    s.stages[0] = Some(modulated(&mut texture, RGB565));
    draw(&s, &quad(-0.5, -0.5, 3.5, 3.5, [255.0; 4]));
    for y in 0..6 {
        for x in 0..6 {
            let want = if x < 4 && y < 4 {
                texture.data[4 * y + x]
            } else {
                0xffff
            };
            assert_eq!(p.data[6 * y + x], want, "{x}, {y}");
        }
    }
}

#[test]
fn culling_goes_by_the_winding() {
    let clockwise = [
        at(0.0, 0.0, [255.0; 4]),
        at(4.0, 0.0, [255.0; 4]),
        at(0.0, 4.0, [255.0; 4]),
    ];
    let mut turned = clockwise;
    turned.swap(1, 2);
    for (cull, triangle, drawn) in [
        (1, clockwise, true),
        (1, turned, true),
        (2, clockwise, false),
        (2, turned, true),
        (3, clockwise, true),
        (3, turned, false),
    ] {
        let mut p = Picture::new(4, 4, 0);
        let mut s = state(&mut p);
        s.cull = cull;
        draw(&s, &[triangle]);
        assert_eq!(p.data[4 + 1] != 0, drawn, "cull {cull}");
    }
}

#[test]
fn blending_by_alpha() {
    // The quick way and the general one (an alpha test everything passes) agree.
    let mut texture = Picture::new(1, 1, 0x8f00); // red, alpha 8/15
    for test in [None, Some((8, 0))] {
        let mut p = Picture::new(4, 4, 0x001f);
        let mut s = state(&mut p);
        s.stages[0] = Some(modulated(&mut texture, ARGB4444));
        s.blend = Some((5, 6));
        s.alpha_test = test;
        draw(&s, &quad(-0.5, -0.5, 3.5, 3.5, [255.0; 4]));
        // 136 of red, 119 of blue.
        assert!(p.data.iter().all(|&v| v == 17 << 11 | 14), "{test:?}");
    }
}

#[test]
fn alpha_test_compares_with_the_reference() {
    for (function, drawn) in [
        (1, [false, false, false]), // never
        (2, [true, false, false]),  // less
        (3, [false, true, false]),  // equal
        (4, [true, true, false]),   // less or equal
        (5, [false, false, true]),  // greater
        (6, [true, false, true]),   // not equal
        (7, [false, true, true]),   // greater or equal
        (8, [true, true, true]),    // always
    ] {
        for (alpha, drawn) in [99.0, 100.0, 101.0].into_iter().zip(drawn) {
            let mut p = Picture::new(2, 2, 0);
            let mut s = state(&mut p);
            s.alpha_test = Some((function, 100));
            draw(
                &s,
                &quad(-0.5, -0.5, 1.5, 1.5, [255.0, 255.0, 255.0, alpha]),
            );
            assert_eq!(p.data[0] != 0, drawn, "function {function}, alpha {alpha}");
        }
    }
}

#[test]
fn depth_is_tested_and_written() {
    let mut p = Picture::new(2, 2, 0);
    let mut depths = Picture::new(2, 2, 0x8000);
    let mut s = state(&mut p);
    s.z = Some(depths.pixels());
    let at_depth = |z: f32, colour: [f32; 4]| {
        quad(-0.5, -0.5, 1.5, 1.5, colour).map(|t| t.map(|v| Vertex { z, ..v }))
    };
    let (red, blue) = ([255.0, 0.0, 0.0, 255.0], [0.0, 0.0, 255.0, 255.0]);
    draw(&s, &at_depth(0.75, red));
    assert_eq!((p.data[0], depths.data[0]), (0, 0x8000), "behind");
    draw(&s, &at_depth(0.25, red));
    assert_eq!((p.data[0], depths.data[0]), (0xf800, 16383), "in front");
    s.z_write = false;
    draw(&s, &at_depth(0.0, blue));
    assert_eq!((p.data[0], depths.data[0]), (0x001f, 16383), "not written");
}

#[test]
fn keyed_texels_are_left_out() {
    let mut texture = Picture::new(2, 1, 0xf81f);
    texture.data[1] = 0x07e0;
    // Copied, times a colour, and by the general way.
    for (colour, test, want) in [
        (255.0, None, 63 << 5),
        (128.0, None, 32 << 5),
        (255.0, Some((8, 0)), 63 << 5),
    ] {
        let mut p = Picture::new(2, 1, 0x1234);
        let mut s = state(&mut p);
        let mut stage = modulated(&mut texture, RGB565);
        stage.texture.as_mut().unwrap().key = Some(0xf81f);
        s.stages[0] = Some(stage);
        s.discard_keyed = true;
        s.alpha_test = test;
        draw(&s, &quad(-0.5, -0.5, 1.5, 0.5, [colour; 4]));
        assert_eq!(p.data, [0x1234, want], "{colour} {test:?}");
    }
}

#[test]
fn bands_make_the_whole() {
    let mut texture = Picture::new(8, 8, 0);
    for (i, t) in texture.data.iter_mut().enumerate() {
        *t = (i * 1021) as u16;
    }
    let corners = [
        ((1.3, 0.2), [255.0, 0.0, 40.0, 200.0], (0.0, 0.0)),
        ((61.0, 23.7), [0.0, 255.0, 90.0, 20.0], (3.0, 0.4)),
        ((17.5, 63.0), [30.0, 60.0, 255.0, 255.0], (0.3, 2.0)),
    ];
    let triangle = corners.map(|((x, y), diffuse, (u, v))| Vertex {
        u: [u, 0.0],
        v: [v, 0.0],
        ..at(x, y, diffuse)
    });
    for linear in [false, true] {
        let [whole, banded] = [64, 5].map(|rows| {
            let mut p = Picture::new(64, 64, 0x39e7);
            let mut s = state(&mut p);
            let mut stage = modulated(&mut texture, ARGB4444);
            stage.texture.as_mut().unwrap().linear = linear;
            s.stages[0] = Some(stage);
            s.blend = Some((5, 6));
            for from in (0..64).step_by(rows) {
                s.triangle(&triangle, from..from + rows as i32);
            }
            p.data
        });
        assert!(whole == banded);
        assert!(whole.iter().any(|&v| v != 0x39e7));
    }
}

#[test]
fn channels_of_masks() {
    let f = format(RGB565);
    assert!(f.is_565());
    assert_eq!(f.unpack(0xffff), [255; 4]);
    assert_eq!(f.unpack(0x8410), [132, 130, 132, 255]);
    assert_eq!(f.pack([255, 0, 255, 0]), 0xf81f);
    // Of ten bits the top eight count.
    let wide = Channel::of(0x3ff0);
    assert_eq!((wide.shift, wide.bits), (6, 8));
}

#[test]
fn a_texture_and_its_mask() {
    // The borders between kinds of ground in Tropico 2: a second texture's alpha, read at the
    // same places as the first.
    let mut p = Picture::new(4, 4, 0x1234);
    let mut texture = Picture::new(2, 2, 0xffff);
    let mut mask = Picture::new(2, 2, 0x0fff);
    mask.data[1] = 0xffff;
    let mut s = state(&mut p);
    s.blend = Some((5, 6));
    s.factor = [0; 4];
    let mut first = modulated(&mut texture, ARGB4444);
    first.colour_op = 7;
    first.colour_args = [2, 3];
    let mut second = modulated(&mut mask, ARGB4444);
    second.colour_args = [1, 0];
    second.alpha_args = [2, 1];
    s.stages = [Some(first), Some(second)];
    let mut both = quad(-0.5, -0.5, 3.5, 3.5, [255.0; 4]);
    for v in both.iter_mut().flatten() {
        (v.u[1], v.v[1]) = (v.u[0], v.v[0]);
    }
    assert!(s.masked(&both).is_some());
    draw(&s, &both);
    // The mask's one opaque texel is the top right one.
    for (i, &v) in p.data.iter().enumerate() {
        let seen = i % 4 >= 2 && i / 4 < 2;
        assert_eq!(v, if seen { 0xffff } else { 0x1234 }, "pixel {i}");
    }
    both[1][2].u[1] = 7.0;
    assert!(s.masked(&both).is_none());
}
