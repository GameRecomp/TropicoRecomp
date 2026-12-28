// SPDX-License-Identifier: MIT
//! Direct3D 7 (IDirect3D7, IDirect3DDevice7, IDirect3DVertexBuffer7) on DirectDraw's surfaces: a
//! device draws into its render target, a surface in guest memory, with a software rasteriser
//! ([`raster`]) of the fixed-function pipeline, or with the graphics hardware ([`hardware`]);
//! textures are DirectDraw surfaces too. Draws wait in a queue ([`queue`]).
//!
//! The device offers itself as the one hardware device ("Direct3D HAL").
//!
//! The state here is touched by guest threads only, which run one at a time. DirectDraw's
//! objects are behind their lock, which is taken for a moment each time ([`surface`],
//! [`with_surface`]) and never held while drawing.

mod atlas;
mod format;
mod hardware;
mod queue;
mod raster;
#[cfg(test)]
mod raster_tests;
mod vertex;

use super::blit::Surface;
use super::{add_ref, display, Kind, COM, DDERR_INVALIDPARAMS};
use crate::api::*;
use format::{from_argb, raw_put, Format};
use queue::Vertices;
use rc_runtime::{imports, process};
use vertex::{ldf, Layout, Matrix, IDENTITY};

pub use hardware::{clear_picture, resolve};
pub use queue::{flush, flush_for};

pub const DIRECT3D_METHODS: [&str; 8] = [
    "QueryInterface",
    "AddRef",
    "Release",
    "EnumDevices",
    "CreateDevice",
    "CreateVertexBuffer",
    "EnumZBufferFormats",
    "EvictManagedTextures",
];
pub const DEVICE_METHODS: [&str; 49] = [
    "QueryInterface",
    "AddRef",
    "Release",
    "GetCaps",
    "EnumTextureFormats",
    "BeginScene",
    "EndScene",
    "GetDirect3D",
    "SetRenderTarget",
    "GetRenderTarget",
    "Clear",
    "SetTransform",
    "GetTransform",
    "SetViewport",
    "MultiplyTransform",
    "GetViewport",
    "SetMaterial",
    "GetMaterial",
    "SetLight",
    "GetLight",
    "SetRenderState",
    "GetRenderState",
    "BeginStateBlock",
    "EndStateBlock",
    "PreLoad",
    "DrawPrimitive",
    "DrawIndexedPrimitive",
    "SetClipStatus",
    "GetClipStatus",
    "DrawPrimitiveStrided",
    "DrawIndexedPrimitiveStrided",
    "DrawPrimitiveVB",
    "DrawIndexedPrimitiveVB",
    "ComputeSphereVisibility",
    "GetTexture",
    "SetTexture",
    "GetTextureStageState",
    "SetTextureStageState",
    "ValidateDevice",
    "ApplyStateBlock",
    "CaptureStateBlock",
    "DeleteStateBlock",
    "CreateStateBlock",
    "Load",
    "LightEnable",
    "GetLightEnable",
    "SetClipPlane",
    "GetClipPlane",
    "GetInfo",
];
pub const VERTEX_BUFFER_METHODS: [&str; 9] = [
    "QueryInterface",
    "AddRef",
    "Release",
    "Lock",
    "Unlock",
    "ProcessVertices",
    "GetVertexBufferDesc",
    "Optimize",
    "ProcessVerticesStrided",
];

const D3D_OK: u32 = 0;
const DEVICES: usize = 8;
const VERTEX_BUFFERS: usize = 1024;
const STATES: usize = 256;
const STAGES: usize = 8;
const STAGE_STATES: usize = 32;

#[derive(Clone, Copy, Default)]
struct Viewport {
    x: u32,
    y: u32,
    w: u32,
    h: u32,
    min_z: f32,
    max_z: f32,
}

struct Device {
    /// In DirectDraw's table; 0 once released.
    object: usize,
    /// What the game calls it by.
    interface: u32,
    /// The render target's surface object.
    target: usize,
    /// By D3DRENDERSTATETYPE.
    states: [u32; STATES],
    /// By D3DTEXTURESTAGESTATETYPE.
    stages: [[u32; STAGE_STATES]; STAGES],
    /// Surface objects.
    textures: [usize; STAGES],
    world: Matrix,
    view: Matrix,
    projection: Matrix,
    viewport: Viewport,
    /// Something drawing depends on, but for the textures, was set to another value.
    changed: bool,
    /// The queue last drawn into (its number), and what it had that was set.
    setting: (u32, usize),
}

/// Vertices in guest memory, of one format.
struct VertexBuffer {
    /// In DirectDraw's table.
    object: usize,
    fvf: u32,
    count: u32,
    start: u32,
    caps: u32,
}

static DEVICE_LIST: Global<Vec<Device>> = Global::new(Vec::new());
static BUFFERS: Global<Vec<VertexBuffer>> = Global::new(Vec::new());

/// Surface object `o`, if it is one.
fn surface(o: usize) -> Option<Surface> {
    let mut d = display();
    d.at(o).filter(|x| x.kind == Kind::Surface).map(|x| x.s)
}

/// Change surface object `o`, if it is one.
fn with_surface(o: usize, change: impl FnOnce(&mut Surface)) {
    if let Some(x) = display().at(o).filter(|x| x.kind == Kind::Surface) {
        change(&mut x.s);
    }
}

/// A new object and its guest interface.
fn new_object(kind: Kind) -> (usize, u32) {
    let mut d = display();
    let o = d.new_object(kind);
    (o, d.interface(o, 7))
}

/// The object behind a guest interface.
fn object(p: u32) -> usize {
    ld32(p + 4) as usize
}

fn guest_interface(o: usize) -> u32 {
    if o == 0 {
        return 0;
    }
    display().interface(o, 7)
}

/// One reference less: how many are left, and whether this was the last.
fn drop_ref(p: u32) -> (u32, bool) {
    display().at(object(p)).map_or((0, false), |x| {
        let had = x.refs;
        x.refs = had.saturating_sub(1);
        (x.refs, had == 1)
    })
}

fn device(this: u32) -> &'static mut Device {
    // Called tens of thousands of times a frame.
    let devices = DEVICE_LIST.get();
    if let Some(i) = devices.iter().position(|d| d.interface == this) {
        return &mut devices[i];
    }
    let o = display().this(this, Kind::Device);
    let found = devices.iter_mut().find(|d| d.object == o);
    found.unwrap_or_else(|| fatal(&format!("Direct3D: no device for object {o}")))
}

fn buffer(o: usize) -> Option<&'static VertexBuffer> {
    BUFFERS.get().iter().find(|b| b.object == o)
}

fn stf(a: u32, f: f32) {
    st32(a, f.to_bits());
}

fn put(p: u32, values: &[u32]) {
    for (i, &v) in values.iter().enumerate() {
        st32(p + 4 * i as u32, v);
    }
}

/// A new IDirect3D7: its guest interface.
pub fn create() -> u32 {
    new_object(Kind::Direct3D).1
}

/// The hardware device's GUID (IID_IDirect3DHALDevice).
const HAL: [u8; 16] = [
    0xe0, 0x3d, 0xe6, 0x84, 0xaa, 0x46, 0xcf, 0x11, 0x81, 0x6f, 0x00, 0x00, 0xc0, 0x20, 0x15, 0x6e,
];

/// D3DPRIMCAPS: what the rasteriser does.
const PRIMITIVE_CAPS: [u32; 14] = [
    56,
    0x2 | 0x10 | 0x20 | 0x40,         // misc: mask Z, cull none, CW, CCW
    0x1 | 0x10 | 0x80 | 0x10000,      // raster: dither, Z test, fog vertex, Z bias
    0xff,                             // Z compare: all
    0x1fff,                           // source blend: all
    0x1fff,                           // destination blend: all
    0xff,                             // alpha compare: all
    0x1 | 0x2 | 0x8 | 0x200 | 0x4000, // shade: colour flat, Gouraud, ..., alpha
    0x1 | 0x2 | 0x4 | 0x8 | 0x40, // texture: perspective, pow2, alpha, transparency, square only
    0x1 | 0x2 | 0x100 | 0x200 | 0x10000 | 0x20000, // filter: nearest, linear, min/mag point/linear
    0xff,                         // texture blend
    0x1 | 0x2 | 0x4 | 0x8,        // address: wrap, mirror, clamp, border
    0,
    0,
];

/// D3DDEVICEDESC7.
fn put_device_desc(d: u32) {
    bytes(d, 236).fill(0);
    st32(
        d,
        0x1 | 0x10 | 0x40 | 0x100 | 0x200 | 0x400 | 0x800 | 0x2000 | 0x80000,
    );
    put(d + 4, &PRIMITIVE_CAPS);
    put(d + 60, &PRIMITIVE_CAPS);
    st32(d + 116, 0x400 | 0x800 | 0x100); // render depths: 16, 32, 24 bits
    st32(d + 120, 0x400); // z-buffer: 16 bits
    put(d + 124, &[1, 1, 2048, 2048, 2048, 2048, 1]);
    for (at, v) in [(152, -2048.0), (156, -2048.0), (160, 2048.0), (164, 2048.0)] {
        stf(d + at, v);
    }
    st32(d + 176, 8); // FVF: 8 texture coordinate sets
    st32(d + 180, 0x3ff_ffff); // texture ops: all
    st16(d + 184, 8);
    st16(d + 186, 8);
    st32(d + 188, 8);
    stf(d + 192, 1e10);
    bytes(d + 196, 16).copy_from_slice(&HAL);
}

/// Texture formats: RGB 565, ARGB 1555, ARGB 4444, ARGB 8888 (bits; red, green, blue, alpha).
const TEXTURE_FORMATS: [[u32; 5]; 4] = [
    [16, 0xf800, 0x07e0, 0x001f, 0],
    [16, 0x7c00, 0x03e0, 0x001f, 0x8000],
    [16, 0x0f00, 0x00f0, 0x000f, 0xf000],
    [32, 0xff0000, 0x00ff00, 0x0000ff, 0xff00_0000],
];

impl Device {
    fn new((object, interface): (usize, u32), target: usize, s: &Surface) -> Device {
        let mut states = [0; STATES];
        // The defaults that matter.
        for (state, v) in [
            (7, 1),   // ZENABLE
            (8, 3),   // FILLMODE solid
            (9, 2),   // SHADEMODE Gouraud
            (14, 1),  // ZWRITEENABLE
            (19, 2),  // SRCBLEND one
            (20, 1),  // DESTBLEND zero
            (22, 3),  // CULLMODE CCW
            (23, 4),  // ZFUNC less-equal
            (25, 8),  // ALPHAFUNC always
            (137, 1), // LIGHTING
        ] {
            states[state] = v;
        }
        let stages = std::array::from_fn(|i| {
            let mut s = [0; STAGE_STATES];
            s[1] = if i == 0 { 4 } else { 1 }; // COLOROP modulate / disable
            s[2] = 2; // COLORARG1 texture
            s[3] = 1; // COLORARG2 current
            s[4] = if i == 0 { 2 } else { 1 }; // ALPHAOP select arg 1 / disable
            s[5] = 2;
            s[6] = 1;
            s[11] = i as u32; // TEXCOORDINDEX
            s[16] = 1; // MAGFILTER point
            s[17] = 1; // MINFILTER point
            s
        });
        Device {
            object,
            interface,
            target,
            states,
            stages,
            textures: [0; STAGES],
            world: IDENTITY,
            view: IDENTITY,
            projection: IDENTITY,
            viewport: Viewport {
                w: s.w,
                h: s.h,
                max_z: 1.0,
                ..Viewport::default()
            },
            changed: true,
            setting: (0, 0),
        }
    }

    /// By D3DTRANSFORMSTATETYPE.
    fn matrix(&mut self, which: u32) -> Option<&mut Matrix> {
        match which {
            1 => Some(&mut self.world),
            2 => Some(&mut self.view),
            3 => Some(&mut self.projection),
            _ => None,
        }
    }

    fn stage_state(&mut self, stage: u32, state: u32) -> Option<&mut u32> {
        self.stages.get_mut(stage as usize)?.get_mut(state as usize)
    }

    /// Draw vertices of a buffer, from its vertex `first` on.
    fn draw_buffer(
        &mut self,
        kind: u32,
        vb: u32,
        first: u32,
        count: u32,
        indices: Option<(u32, u32)>,
    ) {
        if let Some(b) = buffer(object(vb)) {
            let stride = Layout::of(b.fvf).stride;
            let vertices = Vertices {
                fvf: b.fvf,
                start: b.start.wrapping_add(first.wrapping_mul(stride)),
                count,
                indices,
            };
            self.draw(kind, &vertices);
        }
    }
}

/// Fill rectangles of a surface (none: all of it) with a colour.
fn clear_target(s: &Surface, count: u32, rects: u32, argb: u32) {
    let v = Format::of(s).pack(from_argb(argb));
    let (w, h) = (s.w as i32, s.h as i32);
    for i in 0..count.max(1) {
        let [l, t, r, b] = if count != 0 {
            [0, 4, 8, 12].map(|at| ld32(rects + 16 * i + at) as i32)
        } else {
            [0, 0, w, h]
        };
        for y in t.max(0)..b.min(h) {
            // SAFETY: the rectangle is clipped to the surface.
            unsafe {
                let row = mem::base().add((s.pixels + y as u32 * s.pitch) as usize);
                for x in l.max(0)..r.min(w) {
                    raw_put(row, s.bpp, x as usize, v);
                }
            }
        }
    }
}

/// The indices of an indexed draw; a null pointer means none.
fn indexed(at: u32, count: u32) -> Option<(u32, u32)> {
    (at != 0).then_some((at, count))
}

stdcall! {
    // ---- IDirect3D7 ----
    fn release_direct3d(c, this) {
        drop_ref(this).0
    }
    fn enum_devices(cpu, _this, callback, context) {
        let desc = vm::heap_alloc(0, 236, true);
        put_device_desc(desc);
        let description = process::alloc_str(b"Direct3D HAL");
        let name = process::alloc_str(b"Direct3D HAL");
        imports::call_guest(cpu, callback, &[description, name, desc, context]);
        D3D_OK
    }
    fn enum_z_buffer_formats(cpu, _this, _device, callback, context) {
        let format = vm::heap_alloc(0, 32, true);
        st32(format, 32);
        st32(format + 4, 0x400); // DDPF_ZBUFFER
        st32(format + 12, 16);
        st32(format + 20, 0xffff);
        imports::call_guest(cpu, callback, &[format, context]);
        D3D_OK
    }
    fn create_device(c, _this, _class, target, out) {
        let target = object(target);
        let devices = DEVICE_LIST.get();
        let released = devices.iter().position(|d| d.object == 0);
        let (Some(s), true) = (surface(target), released.is_some() || devices.len() < DEVICES) else {
            st32(out, 0);
            return DDERR_INVALIDPARAMS;
        };
        let (o, interface) = new_object(Kind::Device);
        let d = Device::new((o, interface), target, &s);
        match released {
            Some(i) => devices[i] = d,
            None => devices.push(d),
        }
        if trace(c"d3d") {
            eprintln!("[d3d] device on a {}x{} surface", s.w, s.h);
        }
        st32(out, interface);
        D3D_OK
    }

    // ---- IDirect3DDevice7 ----
    /// A device released for the last time gives its slot back.
    fn release_device(c, this) {
        flush();
        let (refs, last) = drop_ref(this);
        if last {
            let o = object(this);
            for d in DEVICE_LIST.get().iter_mut().filter(|d| d.object == o) {
                (d.object, d.interface) = (0, 0);
            }
        }
        refs
    }
    fn device_get_caps(c, _this, desc) {
        put_device_desc(desc);
        D3D_OK
    }
    fn enum_texture_formats(cpu, this, callback, context) {
        device(this);
        let format = vm::heap_alloc(0, 32, true);
        for [bpp, r, g, b, a] in TEXTURE_FORMATS {
            // DDPF_RGB, DDPF_ALPHAPIXELS.
            let flags = 0x40 | u32::from(a != 0);
            put(format, &[32, flags, 0, bpp, r, g, b, a]);
            if imports::call_guest(cpu, callback, &[format, context]) == 0 {
                break;
            }
        }
        D3D_OK
    }
    fn scene(c, this) {
        device(this);
        D3D_OK
    }
    fn set_render_target(c, this, target, _flags) {
        let d = device(this);
        let target = object(target);
        if surface(target).is_some() {
            d.target = target;
            d.changed = true;
        }
        D3D_OK
    }
    fn get_render_target(c, this, out) {
        st32(out, guest_interface(device(this).target));
        D3D_OK
    }
    fn clear(c, this, count, rects, flags, colour, _z, _stencil) {
        let d = device(this);
        flush();
        // D3DCLEAR_TARGET.
        if let Some(s) = surface(d.target).filter(|_| flags & 1 != 0) {
            clear_target(&s, count, rects, colour);
        }
        D3D_OK
    }
    fn set_transform(c, this, which, from) {
        if let Some(m) = device(this).matrix(which) {
            *m = std::array::from_fn(|i| ldf(from + 4 * i as u32));
        }
        D3D_OK
    }
    fn get_transform(c, this, which, out) {
        let m = device(this).matrix(which).map_or(IDENTITY, |m| *m);
        put(out, &m.map(f32::to_bits));
        D3D_OK
    }
    fn set_viewport(c, this, from) {
        let d = device(this);
        d.changed = true;
        d.viewport = Viewport {
            x: ld32(from),
            y: ld32(from + 4),
            w: ld32(from + 8),
            h: ld32(from + 12),
            min_z: ldf(from + 16),
            max_z: ldf(from + 20),
        };
        D3D_OK
    }
    fn get_viewport(c, this, out) {
        let v = device(this).viewport;
        put(out, &[v.x, v.y, v.w, v.h, v.min_z.to_bits(), v.max_z.to_bits()]);
        D3D_OK
    }
    fn set_render_state(c, this, state, v) {
        let d = device(this);
        if let Some(s) = d.states.get_mut(state as usize) {
            d.changed |= *s != v;
            *s = v;
        }
        D3D_OK
    }
    fn get_render_state(c, this, state, out) {
        st32(out, device(this).states.get(state as usize).copied().unwrap_or(0));
        D3D_OK
    }
    fn set_texture(c, this, stage, texture) {
        if let Some(t) = device(this).textures.get_mut(stage as usize) {
            *t = if texture != 0 { object(texture) } else { 0 };
        }
        D3D_OK
    }
    fn get_texture(c, this, stage, out) {
        let t = device(this).textures.get(stage as usize).copied().unwrap_or(0);
        st32(out, guest_interface(t));
        D3D_OK
    }
    fn set_texture_stage_state(c, this, stage, state, v) {
        let d = device(this);
        if let Some(s) = d.stage_state(stage, state).filter(|s| **s != v) {
            *s = v;
            d.changed = true;
        }
        D3D_OK
    }
    fn get_texture_stage_state(c, this, stage, state, out) {
        st32(out, device(this).stage_state(stage, state).map_or(0, |s| *s));
        D3D_OK
    }
    fn validate_device(c, _this, passes) {
        if passes != 0 {
            st32(passes, 1);
        }
        D3D_OK
    }
    fn draw_primitive(c, this, kind, fvf, start, count, _flags) {
        device(this).draw(kind, &Vertices { fvf, start, count, indices: None });
        D3D_OK
    }
    fn draw_indexed_primitive(c, this, kind, fvf, start, count, at, n, _flags) {
        let indices = indexed(at, n);
        device(this).draw(kind, &Vertices { fvf, start, count, indices });
        D3D_OK
    }
    fn draw_primitive_vb(c, this, kind, vb, first, count, _flags) {
        device(this).draw_buffer(kind, vb, first, count, None);
        D3D_OK
    }
    fn draw_indexed_primitive_vb(c, this, kind, vb, first, count, at, n, _flags) {
        device(this).draw_buffer(kind, vb, first, count, indexed(at, n));
        D3D_OK
    }

    // ---- nothing to do ----
    fn ok1(c, _this) { D3D_OK }
    fn ok2(c, _this, _a) { D3D_OK }
    fn ok3(c, _this, _a, _b) { D3D_OK }

    // ---- IDirect3DVertexBuffer7 ----
    fn create_vertex_buffer(c, _this, desc, out, _flags) {
        let (caps, fvf, count) = (ld32(desc + 4), ld32(desc + 8), ld32(desc + 12));
        let buffers = BUFFERS.get();
        let start = if buffers.len() < VERTEX_BUFFERS && count != 0 {
            vm::heap_alloc(0, count.wrapping_mul(Layout::of(fvf).stride), true)
        } else {
            0
        };
        if start == 0 {
            st32(out, 0);
            return DDERR_INVALIDPARAMS;
        }
        let (object, interface) = new_object(Kind::VertexBuffer);
        buffers.push(VertexBuffer { object, fvf, count, start, caps });
        st32(out, interface);
        D3D_OK
    }
    fn release_vertex_buffer(c, this) {
        let (refs, last) = drop_ref(this);
        let buffers = BUFFERS.get();
        let o = object(this);
        if let Some(i) = buffers.iter().position(|b| last && b.object == o) {
            vm::heap_free(buffers.swap_remove(i).start);
        }
        refs
    }
    fn lock_vertex_buffer(c, this, _flags, start, size) {
        let o = display().this(this, Kind::VertexBuffer);
        let Some(b) = buffer(o) else {
            return DDERR_INVALIDPARAMS;
        };
        if start != 0 {
            st32(start, b.start);
        }
        if size != 0 {
            st32(size, b.count.wrapping_mul(Layout::of(b.fvf).stride));
        }
        D3D_OK
    }
    fn get_vertex_buffer_desc(c, this, desc) {
        let o = display().this(this, Kind::VertexBuffer);
        if let Some(b) = buffer(o).filter(|_| desc != 0) {
            put(desc + 4, &[b.caps, b.fvf, b.count]);
        }
        D3D_OK
    }
}

pub fn register() {
    let define = |interface: &str, methods: &[(&str, GuestFn)]| {
        for &(method, f) in methods {
            crate::api::register(COM, &[(&format!("{interface}::{method}"), f)]);
        }
    };
    define(
        "IDirect3D7",
        &[
            ("AddRef", add_ref),
            ("Release", release_direct3d),
            ("EnumDevices", enum_devices),
            ("CreateDevice", create_device),
            ("CreateVertexBuffer", create_vertex_buffer),
            ("EnumZBufferFormats", enum_z_buffer_formats),
            ("EvictManagedTextures", ok1),
        ],
    );
    define(
        "IDirect3DDevice7",
        &[
            ("AddRef", add_ref),
            ("Release", release_device),
            ("GetCaps", device_get_caps),
            ("EnumTextureFormats", enum_texture_formats),
            ("BeginScene", scene),
            ("EndScene", scene),
            ("SetRenderTarget", set_render_target),
            ("GetRenderTarget", get_render_target),
            ("Clear", clear),
            ("SetTransform", set_transform),
            ("GetTransform", get_transform),
            ("SetViewport", set_viewport),
            ("GetViewport", get_viewport),
            ("SetMaterial", ok2),
            ("SetLight", ok3),
            ("LightEnable", ok3),
            ("SetRenderState", set_render_state),
            ("GetRenderState", get_render_state),
            ("PreLoad", ok2),
            ("DrawPrimitive", draw_primitive),
            ("DrawIndexedPrimitive", draw_indexed_primitive),
            ("DrawPrimitiveVB", draw_primitive_vb),
            ("DrawIndexedPrimitiveVB", draw_indexed_primitive_vb),
            ("GetTexture", get_texture),
            ("SetTexture", set_texture),
            ("GetTextureStageState", get_texture_stage_state),
            ("SetTextureStageState", set_texture_stage_state),
            ("ValidateDevice", validate_device),
        ],
    );
    define(
        "IDirect3DVertexBuffer7",
        &[
            ("AddRef", add_ref),
            ("Release", release_vertex_buffer),
            ("Lock", lock_vertex_buffer),
            ("Unlock", ok1),
            ("GetVertexBufferDesc", get_vertex_buffer_desc),
            ("Optimize", ok3),
        ],
    );
}
