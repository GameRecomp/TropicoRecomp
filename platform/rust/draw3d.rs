// SPDX-License-Identifier: MIT
//! Triangles drawn by the graphics hardware, for Direct3D: textures, pictures to draw into, and
//! a frame shown over such a picture.

use crate::state::Global;
use crate::video::video;
use rc_runtime::timing::{self, Part};
use sdl3_sys::everything::*;
use std::ffi::CStr;
use std::ptr::{null, null_mut};

/// A corner of a triangle: where, its colour (0 to 1), and where in the texture. Laid out as
/// SDL's.
#[repr(C)]
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct Vertex {
    pub x: f32,
    pub y: f32,
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
    pub u: f32,
    pub v: f32,
}

const _: () = {
    assert!(size_of::<Vertex>() == size_of::<SDL_Vertex>());
    assert!(std::mem::offset_of!(Vertex, r) == std::mem::offset_of!(SDL_Vertex, color));
    assert!(std::mem::offset_of!(Vertex, u) == std::mem::offset_of!(SDL_Vertex, tex_coord));
};

struct Hardware {
    /// Whether it is drawn with, once known.
    ready: Option<bool>,
    /// By id - 1; null for a free one.
    textures: Vec<*mut SDL_Texture>,
    /// The frame shown over a picture, and its size.
    over: *mut SDL_Texture,
    over_size: (i32, i32),
}

static HARDWARE: Global<Hardware> = Global::new(Hardware {
    ready: None,
    textures: Vec::new(),
    over: null_mut(),
    over_size: (0, 0),
});

/// While it lives, the time is the graphics card's (its driver's), not that of the Windows
/// replacement that calls it.
struct Driver(usize);

impl Driver {
    fn new() -> Driver {
        Driver(timing::enter(Part::Graphics as usize))
    }
}

impl Drop for Driver {
    fn drop(&mut self) {
        timing::enter(self.0);
    }
}

/// Whether Direct3D is drawn by the hardware: `RC_GPU=0` or `1` decides; otherwise with a
/// renderer that is not in software, and not offscreen (scripted runs, whose pictures are
/// compared with ones drawn without).
pub fn gpu_ready() -> bool {
    let renderer = video().renderer;
    if renderer.is_null() {
        return false;
    }
    *HARDWARE.get().ready.get_or_insert_with(|| {
        // SAFETY: SDL's names, or null.
        let (name, driver) = unsafe {
            let text = |p: *const std::ffi::c_char| (!p.is_null()).then(|| CStr::from_ptr(p));
            (
                text(SDL_GetRendererName(renderer)),
                text(SDL_GetCurrentVideoDriver()),
            )
        };
        let ready = match std::env::var("RC_GPU") {
            Ok(v) if !v.is_empty() => v.starts_with('1'),
            _ => name.is_some_and(|n| n != c"software") && driver != Some(c"offscreen"),
        };
        if ready {
            let name = name.unwrap_or(c"?").to_string_lossy();
            rc_runtime::log::event(&format!("gpu: Direct3D is drawn by the renderer {name}"));
        }
        ready
    })
}

fn texture(id: u32) -> *mut SDL_Texture {
    let of = |i: u32| HARDWARE.get().textures.get(i as usize).copied();
    id.checked_sub(1).and_then(of).unwrap_or(null_mut())
}

fn size_of_texture(t: *mut SDL_Texture) -> (i32, i32) {
    // SAFETY: a texture of ours.
    unsafe { ((*t).w, (*t).h) }
}

/// Keep a texture: its id.
fn keep(t: *mut SDL_Texture) -> u32 {
    let all = &mut HARDWARE.get().textures;
    let free = all.iter().position(|t| t.is_null());
    let i = free.unwrap_or_else(|| {
        all.push(null_mut());
        all.len() - 1
    });
    all[i] = t;
    i as u32 + 1
}

fn make(access: SDL_TextureAccess, width: i32, height: i32) -> Option<*mut SDL_Texture> {
    // SAFETY: our renderer.
    let t = unsafe {
        SDL_CreateTexture(
            video().renderer,
            SDL_PIXELFORMAT_ARGB8888,
            access,
            width,
            height,
        )
    };
    (!t.is_null()).then_some(t)
}

/// Whether `pixels` holds `height` rows of `width`, `pitch` apart.
fn holds(pixels: &[u32], width: i32, height: i32, pitch: usize) -> bool {
    let (w, h) = (width.max(0) as usize, height.max(0) as usize);
    w <= pitch && (h == 0 || pixels.len() >= (h - 1) * pitch + w)
}

/// A texture of 0xAARRGGBB pixels, `pitch` pixels from row to row: its id, or 0.
pub fn gpu_texture(argb: &[u32], width: i32, height: i32, pitch: usize) -> u32 {
    let _driver = Driver::new();
    if !holds(argb, width, height, pitch) {
        return 0;
    }
    let Some(t) = make(SDL_TEXTUREACCESS_STATIC, width, height) else {
        return 0;
    };
    // SAFETY: a new texture, and that many pixels.
    unsafe {
        SDL_UpdateTexture(t, null(), argb.as_ptr().cast(), pitch as i32 * 4);
        SDL_SetTextureScaleMode(t, SDL_SCALEMODE_NEAREST);
        SDL_SetTextureBlendMode(t, SDL_BLENDMODE_BLEND);
    }
    keep(t)
}

/// The widest and highest a texture can be, as far as known.
pub fn gpu_largest_texture() -> i32 {
    // SAFETY: our renderer.
    let most = unsafe {
        SDL_GetNumberProperty(
            SDL_GetRendererProperties(video().renderer),
            SDL_PROP_RENDERER_MAX_TEXTURE_SIZE_NUMBER,
            0,
        )
    };
    most.clamp(0, i32::MAX.into()) as i32
}

/// A texture to be filled part by part ([`gpu_update`]): its id, or 0.
pub fn gpu_sheet(width: i32, height: i32) -> u32 {
    let Some(t) = make(SDL_TEXTUREACCESS_STATIC, width, height) else {
        return 0;
    };
    // SAFETY: a new texture.
    unsafe {
        SDL_SetTextureScaleMode(t, SDL_SCALEMODE_NEAREST);
        SDL_SetTextureBlendMode(t, SDL_BLENDMODE_BLEND);
    }
    keep(t)
}

/// New pixels (0xAARRGGBB, row after row) for a part (x, y, width, height) of a texture.
pub fn gpu_update(id: u32, argb: &[u32], (x, y, w, h): (i32, i32, i32, i32)) {
    let _driver = Driver::new();
    let t = texture(id);
    if t.is_null() || !holds(argb, w, h, w.max(0) as usize) {
        return;
    }
    let (width, height) = size_of_texture(t);
    if x < 0 || y < 0 || w <= 0 || h <= 0 || x + w > width || y + h > height {
        return;
    }
    let part = SDL_Rect { x, y, w, h };
    // SAFETY: a texture of ours, a part inside it, and the part's pixels.
    unsafe { SDL_UpdateTexture(t, &part, argb.as_ptr().cast(), w * 4) };
}

/// Free a texture or a picture.
pub fn gpu_free(id: u32) {
    let t = texture(id);
    if !t.is_null() {
        HARDWARE.get().textures[id as usize - 1] = null_mut();
        // SAFETY: a texture of ours, no longer known.
        unsafe { SDL_DestroyTexture(t) };
    }
}

/// A picture to draw into: its id, or 0.
pub fn gpu_picture(width: i32, height: i32) -> u32 {
    if !gpu_ready() {
        return 0;
    }
    let Some(t) = make(SDL_TEXTUREACCESS_TARGET, width, height) else {
        eprintln!("gpu: no picture to draw into ({})", crate::video::error());
        return 0;
    };
    // SAFETY: a new texture.
    unsafe { SDL_SetTextureBlendMode(t, SDL_BLENDMODE_NONE) };
    keep(t)
}

/// Draw into a picture from here on, after its rows `rows` are taken from `xrgb` (the whole
/// picture's pixels).
pub fn gpu_begin(picture: u32, xrgb: &[u32], pitch: usize, rows: std::ops::Range<i32>) -> bool {
    let _driver = Driver::new();
    let t = texture(picture);
    if t.is_null() {
        return false;
    }
    let (w, h) = size_of_texture(t);
    if rows.start < rows.end {
        if rows.start < 0 || rows.end > h || !holds(xrgb, w, rows.end, pitch) {
            return false;
        }
        let part = SDL_Rect {
            x: 0,
            y: rows.start,
            w,
            h: rows.end - rows.start,
        };
        let from = &xrgb[rows.start as usize * pitch..];
        // SAFETY: a texture of ours, and the pixels of the part.
        if !unsafe { SDL_UpdateTexture(t, &part, from.as_ptr().cast(), pitch as i32 * 4) } {
            return false;
        }
    }
    // SAFETY: our renderer and a target texture.
    unsafe { SDL_SetRenderTarget(video().renderer, t) }
}

/// Fill the picture drawn into.
pub fn gpu_clear(xrgb: u32) {
    let _driver = Driver::new();
    let renderer = video().renderer;
    let [b, g, r, _] = xrgb.to_le_bytes();
    // SAFETY: our renderer.
    unsafe {
        SDL_SetRenderClipRect(renderer, null());
        SDL_SetRenderDrawColor(renderer, r, g, b, 255);
        SDL_RenderClear(renderer);
    }
}

/// Draw triangles, three corners each, with a texture (or 0) that repeats beyond its edges or
/// not, within `clip` (x, y, width, height).
pub fn gpu_draw(id: u32, wrap: (bool, bool), clip: (i32, i32, i32, i32), corners: &[Vertex]) {
    let _driver = Driver::new();
    let renderer = video().renderer;
    let clip = SDL_Rect {
        x: clip.0,
        y: clip.1,
        w: clip.2,
        h: clip.3,
    };
    let mode = |wrap| {
        if wrap {
            SDL_TEXTURE_ADDRESS_WRAP
        } else {
            SDL_TEXTURE_ADDRESS_CLAMP
        }
    };
    // SAFETY: our renderer and texture, and corners laid out as SDL's (checked above).
    unsafe {
        SDL_SetRenderClipRect(renderer, &clip);
        SDL_SetRenderTextureAddressMode(renderer, mode(wrap.0), mode(wrap.1));
        SDL_RenderGeometry(
            renderer,
            texture(id),
            corners.as_ptr().cast(),
            corners.len() as i32,
            null(),
            0,
        );
    }
}

/// Done with drawing into a picture.
pub fn gpu_done() {
    let _driver = Driver::new();
    let renderer = video().renderer;
    // SAFETY: our renderer.
    unsafe {
        SDL_SetRenderClipRect(renderer, null());
        SDL_SetRenderTarget(renderer, null_mut());
    }
}

/// Copy a picture onto another of its size.
pub fn gpu_copy(from: u32, to: u32) -> bool {
    let _driver = Driver::new();
    let (a, b) = (texture(from), texture(to));
    if a.is_null() || b.is_null() || size_of_texture(a) != size_of_texture(b) {
        return false;
    }
    let renderer = video().renderer;
    // SAFETY: our renderer and textures.
    unsafe {
        if !SDL_SetRenderTarget(renderer, b) {
            return false;
        }
        SDL_SetRenderClipRect(renderer, null());
        let ok = SDL_RenderTexture(renderer, a, null(), null());
        SDL_SetRenderTarget(renderer, null_mut());
        ok
    }
}

/// Read a picture back into `xrgb`, `pitch` pixels from row to row.
pub fn gpu_read(picture: u32, xrgb: &mut [u32], pitch: usize) -> bool {
    let _driver = Driver::new();
    let t = texture(picture);
    if t.is_null() {
        return false;
    }
    let (w, h) = size_of_texture(t);
    if !holds(xrgb, w, h, pitch) {
        return false;
    }
    let renderer = video().renderer;
    // SAFETY: our renderer and texture; the surface is ours, `rows` of `w` pixels each.
    unsafe {
        if !SDL_SetRenderTarget(renderer, t) {
            return false;
        }
        let mut s = SDL_RenderReadPixels(renderer, null());
        SDL_SetRenderTarget(renderer, null_mut());
        if s.is_null() {
            return false;
        }
        if (*s).format != SDL_PIXELFORMAT_ARGB8888 && (*s).format != SDL_PIXELFORMAT_XRGB8888 {
            let converted = SDL_ConvertSurface(s, SDL_PIXELFORMAT_ARGB8888);
            SDL_DestroySurface(s);
            s = converted;
            if s.is_null() {
                return false;
            }
        }
        let rows = h.min((*s).h) as usize;
        let width = w.min((*s).w) as usize;
        for y in 0..rows {
            let row = (*s).pixels.cast::<u8>().add(y * (*s).pitch as usize);
            let to = &mut xrgb[y * pitch..][..width];
            std::ptr::copy_nonoverlapping(row, to.as_mut_ptr().cast(), width * 4);
        }
        SDL_DestroySurface(s);
    }
    true
}

/// Whether the frame last shown over a picture was of this size, and is kept.
pub fn over_is_kept(size: (i32, i32)) -> bool {
    let hw = HARDWARE.get();
    !hw.over.is_null() && hw.over_size == size
}

/// Show a picture with `argb` (of `size`, the picture's) over it. If that is kept
/// ([`over_is_kept`]), only its `parts` (x, y, width, height) are new; else they are all of it.
/// False if it cannot be shown, as with a filter that needs the frame's own pixels.
pub fn present_over(
    picture: u32,
    argb: &[u32],
    size: (i32, i32),
    parts: &[(i32, i32, i32, i32)],
) -> bool {
    let under = texture(picture);
    let (width, height) = size;
    let pitch = width.max(0) as usize;
    if under.is_null()
        || size_of_texture(under) != size
        || !holds(argb, width, height, pitch)
        || !video().shows_layers(size)
    {
        return false;
    }
    let kept = over_is_kept(size);
    let hw = HARDWARE.get();
    if !kept {
        if !hw.over.is_null() {
            // SAFETY: a texture of ours.
            unsafe { SDL_DestroyTexture(hw.over) };
        }
        hw.over = make(SDL_TEXTUREACCESS_STATIC, width, height).unwrap_or(null_mut());
        hw.over_size = size;
        if hw.over.is_null() {
            return false;
        }
        // SAFETY: a new texture.
        unsafe { SDL_SetTextureBlendMode(hw.over, SDL_BLENDMODE_BLEND) };
    }
    let driver = Driver::new();
    for &(x, y, w, h) in parts {
        let within = x >= 0 && y >= 0 && w > 0 && h > 0 && x + w <= width && y + h <= height;
        if !within {
            continue;
        }
        let part = SDL_Rect { x, y, w, h };
        let from = &argb[y as usize * pitch + x as usize..];
        // SAFETY: a texture of this size, and the pixels of a part inside it.
        unsafe { SDL_UpdateTexture(hw.over, &part, from.as_ptr().cast(), width * 4) };
    }
    drop(driver);
    video().present_layers([under, hw.over]);
    true
}
