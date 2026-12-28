// SPDX-License-Identifier: MIT
//! DirectDraw, for software rendering: display modes, surfaces whose pixels live in guest
//! memory, blits ([`blit`]), flips, palettes and clippers. Presenting the primary surface
//! converts it to the platform's 32-bit frame.
//!
//! COM objects are small guest blocks: a vtable pointer, the index of the host object and the
//! interface version. A vtable is a guest array of reserved import addresses named after the
//! methods (`IDirectDrawSurface::Blt`), so a method without an implementation stops with its
//! name. One host object has a guest interface per version it was asked for.
//!
//! Direct3D 7 ([`d3d`]) draws into the surfaces: what it has queued is drawn ([`d3d::flush`])
//! before anything else reads, writes or frees pixels.

mod blit;
pub use blit::sum_of;
pub use enlarge::Place;
mod d3d;
mod empty;
mod enlarge;
mod over;

use crate::api::*;
use crate::gdi32;
use crate::host;
use blit::{Rect, Surface};
use empty::Empty;
use rc_runtime::{clock, imports, process, thread};
use std::collections::BTreeSet;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use std::sync::{Mutex, MutexGuard};

const COM: &str = "DDRAW_COM";
const DD_OK: u32 = 0;
const DDERR_INVALIDPARAMS: u32 = 0x8007_0057;
const E_NOINTERFACE: u32 = 0x8000_4002;
const DDERR_NOTFOUND: u32 = 0x8876_00ff;
const DDERR_OUTOFMEMORY: u32 = 0x8007_000e;
const DDERR_NOCOLORKEY: u32 = 0x8876_0173;

const DDSD_CAPS: u32 = 0x1;
const DDSD_HEIGHT: u32 = 0x2;
const DDSD_WIDTH: u32 = 0x4;
const DDSD_PITCH: u32 = 0x8;
const DDSD_BACKBUFFERCOUNT: u32 = 0x20;
const DDSD_LPSURFACE: u32 = 0x800;
const DDSD_PIXELFORMAT: u32 = 0x1000;
const DDSD_CKSRCBLT: u32 = 0x10000;
const DDSD_REFRESHRATE: u32 = 0x40000;

const DDSCAPS_BACKBUFFER: u32 = 0x4;
const DDSCAPS_COMPLEX: u32 = 0x8;
const DDSCAPS_FLIP: u32 = 0x10;
const DDSCAPS_FRONTBUFFER: u32 = 0x20;
const DDSCAPS_OFFSCREENPLAIN: u32 = 0x40;
const DDSCAPS_PRIMARYSURFACE: u32 = 0x200;
const DDSCAPS_SYSTEMMEMORY: u32 = 0x800;
const DDSCAPS_VIDEOMEMORY: u32 = 0x4000;
const DDSCAPS_VISIBLE: u32 = 0x8000;
const DDSCAPS_LOCALVIDMEM: u32 = 0x1000_0000;

const DDBLT_COLORFILL: u32 = 0x400;
const DDBLT_KEYSRC: u32 = 0x8000;
const DDBLT_KEYSRCOVERRIDE: u32 = 0x10000;
const DDBLTFAST_SRCCOLORKEY: u32 = 1;
const DDCKEY_SRCBLT: u32 = 8;

const VERSIONS: usize = 8;
/// More objects than this are a leak. (Tropico 2 has a texture for every tile of ground and every
/// sprite in view: some ten thousand on a large screen, seen from afar.)
const OBJECTS: usize = 1 << 20;
/// A frame the same as the last one shown, shown less than this long ago, is counted but not
/// drawn again (the game copies to the screen more than once in a loop).
const SAME_FRAME_MS: u64 = 100;
/// A copy to the primary surface counts as a frame, but it is drawn onto the window once the
/// program has done its pass and looks for messages (or after this long): a game copies each
/// part of the screen it changed by itself, several times a pass.
const PENDING_MS: u64 = 50;

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    DirectDraw,
    Surface,
    Palette,
    Clipper,
    Direct3D,
    Device,
    VertexBuffer,
}

struct Object {
    kind: Kind,
    refs: u32,
    /// Guest interface per version.
    iface: [u32; VERSIONS],
    s: Surface,
    /// Palette entries as 0x00RRGGBB.
    rgb: Option<Box<[u32; 256]>>,
    /// Which of the surface's tiles show only the world on the hardware.
    empty: Empty,
}

#[derive(Default)]
struct Shown {
    pixels: Vec<u8>,
    size: (u32, u32, u32),
    palette: Vec<u32>,
    at: u64,
}

struct Display {
    /// When the last frame was let through the limit.
    paced: u64,
    /// Index 0 stays empty.
    objects: Vec<Option<Object>>,
    /// The places in it given back; the first one is taken next.
    vacant: BTreeSet<usize>,
    w: u32,
    h: u32,
    bpp: u32,
    primary: usize,
    hwnd: u32,
    directdraw: usize,
    shown: Shown,
    frame: Vec<u32>,
    over: over::Over,
    /// The primary surface as the window has it, if it is the whole picture.
    whole: over::Over,
    /// What of it moved since it was shown, as far as the program's patches know; and what is
    /// drawn moved, but not yet on it.
    moved: Option<over::Moved>,
    moving: Option<over::Moved>,
    /// A frame waiting to be drawn, since when.
    pending: Option<u64>,
    frames: u32,
    extra_mode: (u32, u32),
    added_modes: Vec<(u32, u32)>,
    stretch: (u32, u32),
    widen: u32,
    /// The surface as large as the screen that was last drawn on, but for the primary one.
    composed: usize,
    enlarged: enlarge::Enlarged,
}

static DISPLAY: Mutex<Display> = Mutex::new(Display {
    objects: Vec::new(),
    vacant: BTreeSet::new(),
    w: 640,
    h: 480,
    bpp: 16,
    primary: 0,
    hwnd: 0,
    directdraw: 0,
    paced: 0,
    shown: Shown {
        pixels: Vec::new(),
        size: (0, 0, 0),
        palette: Vec::new(),
        at: 0,
    },
    frame: Vec::new(),
    over: over::Over::new(),
    whole: over::Over::new(),
    moved: None,
    moving: None,
    pending: None,
    frames: 0,
    extra_mode: (0, 0),
    added_modes: Vec::new(),
    stretch: (0, 0),
    widen: 0,
    composed: 0,
    enlarged: enlarge::Enlarged::new(),
});

/// Never held while guest code, the windows or the script run.
fn display() -> MutexGuard<'static, Display> {
    lock(&DISPLAY)
}

// ---- vtables ----

const DDRAW_METHODS: [&str; 30] = [
    "QueryInterface",
    "AddRef",
    "Release",
    "Compact",
    "CreateClipper",
    "CreatePalette",
    "CreateSurface",
    "DuplicateSurface",
    "EnumDisplayModes",
    "EnumSurfaces",
    "FlipToGDISurface",
    "GetCaps",
    "GetDisplayMode",
    "GetFourCCCodes",
    "GetGDISurface",
    "GetMonitorFrequency",
    "GetScanLine",
    "GetVerticalBlankStatus",
    "Initialize",
    "RestoreDisplayMode",
    "SetCooperativeLevel",
    "SetDisplayMode",
    "WaitForVerticalBlank",
    "GetAvailableVidMem",
    "GetSurfaceFromDC",
    "RestoreAllSurfaces",
    "TestCooperativeLevel",
    "GetDeviceIdentifier",
    "StartModeTest",
    "EvaluateMode",
];
const SURFACE_METHODS: [&str; 49] = [
    "QueryInterface",
    "AddRef",
    "Release",
    "AddAttachedSurface",
    "AddOverlayDirtyRect",
    "Blt",
    "BltBatch",
    "BltFast",
    "DeleteAttachedSurface",
    "EnumAttachedSurfaces",
    "EnumOverlayZOrders",
    "Flip",
    "GetAttachedSurface",
    "GetBltStatus",
    "GetCaps",
    "GetClipper",
    "GetColorKey",
    "GetDC",
    "GetFlipStatus",
    "GetOverlayPosition",
    "GetPalette",
    "GetPixelFormat",
    "GetSurfaceDesc",
    "Initialize",
    "IsLost",
    "Lock",
    "ReleaseDC",
    "Restore",
    "SetClipper",
    "SetColorKey",
    "SetOverlayPosition",
    "SetPalette",
    "Unlock",
    "UpdateOverlay",
    "UpdateOverlayDisplay",
    "UpdateOverlayZOrder",
    "GetDDInterface",
    "PageLock",
    "PageUnlock",
    "SetSurfaceDesc",
    "SetPrivateData",
    "GetPrivateData",
    "FreePrivateData",
    "GetUniquenessValue",
    "ChangeUniquenessValue",
    "SetPriority",
    "GetPriority",
    "SetLOD",
    "GetLOD",
];
const PALETTE_METHODS: [&str; 7] = [
    "QueryInterface",
    "AddRef",
    "Release",
    "GetCaps",
    "GetEntries",
    "Initialize",
    "SetEntries",
];
const CLIPPER_METHODS: [&str; 9] = [
    "QueryInterface",
    "AddRef",
    "Release",
    "GetClipList",
    "GetHWnd",
    "Initialize",
    "IsClipListChanged",
    "SetClipList",
    "SetHWnd",
];

fn interface_name(kind: Kind) -> &'static str {
    match kind {
        Kind::DirectDraw => "IDirectDraw",
        Kind::Surface => "IDirectDrawSurface",
        Kind::Palette => "IDirectDrawPalette",
        Kind::Clipper => "IDirectDrawClipper",
        Kind::Direct3D => "IDirect3D7",
        Kind::Device => "IDirect3DDevice7",
        Kind::VertexBuffer => "IDirect3DVertexBuffer7",
    }
}

fn vtable(kind: Kind, v: usize) -> u32 {
    static TABLES: [[AtomicU32; VERSIONS]; 7] =
        [const { [const { AtomicU32::new(0) }; VERSIONS] }; 7];
    let cell = &TABLES[kind as usize][v];
    let t = cell.load(Relaxed);
    if t != 0 {
        return t;
    }
    let methods: &[&str] = match kind {
        Kind::DirectDraw => {
            &DDRAW_METHODS[..match v {
                1 => 23,
                2 => 24,
                4 => 28,
                _ => 30,
            }]
        }
        Kind::Surface => {
            &SURFACE_METHODS[..match v {
                1 => 36,
                2 => 39,
                3 => 40,
                4 => 45,
                _ => 49,
            }]
        }
        Kind::Palette => &PALETTE_METHODS,
        Kind::Clipper => &CLIPPER_METHODS,
        Kind::Direct3D => &d3d::DIRECT3D_METHODS,
        Kind::Device => &d3d::DEVICE_METHODS,
        Kind::VertexBuffer => &d3d::VERTEX_BUFFER_METHODS,
    };
    let t = vm::heap_alloc(0, 4 * methods.len() as u32, false);
    for (i, &m) in methods.iter().enumerate() {
        // Names whose signature differs between versions have one of their own.
        let versioned = match kind {
            Kind::DirectDraw => {
                (v == 1 && m == "SetDisplayMode")
                    || (v >= 4 && (m == "EnumDisplayModes" || m == "GetDisplayMode"))
            }
            Kind::Surface => {
                v >= 4 && matches!(m, "GetCaps" | "GetSurfaceDesc" | "GetAttachedSurface")
            }
            _ => false,
        };
        let suffix = match (versioned, v) {
            (false, _) => "",
            (true, 1) => "1",
            (true, _) => "4",
        };
        let name = format!("{}{suffix}::{m}", interface_name(kind));
        st32(t + 4 * i as u32, imports::address(COM, &name));
    }
    cell.store(t, Relaxed);
    t
}

impl Display {
    fn new_object(&mut self, kind: Kind) -> usize {
        if self.objects.is_empty() {
            self.objects.push(None);
        }
        let i = match self.vacant.pop_first() {
            Some(i) => i,
            None if self.objects.len() < OBJECTS => {
                self.objects.push(None);
                self.objects.len() - 1
            }
            None => fatal("DirectDraw: out of objects"),
        };
        self.objects[i] = Some(Object {
            kind,
            refs: 1,
            iface: [0; VERSIONS],
            s: Surface::default(),
            rgb: None,
            empty: Empty::default(),
        });
        i
    }

    fn drop_object(&mut self, i: usize) {
        if self.objects[i].take().is_some() {
            self.vacant.insert(i);
        }
    }

    fn at(&mut self, i: usize) -> Option<&mut Object> {
        self.objects.get_mut(i)?.as_mut()
    }

    /// The guest interface of object `o` for version `v`.
    fn interface(&mut self, o: usize, v: usize) -> u32 {
        let v = v.min(VERSIONS - 1);
        let Some(x) = self.at(o) else {
            return 0;
        };
        if x.iface[v] == 0 {
            let g = vm::heap_alloc(0, 12, false);
            st32(g, vtable(x.kind, v));
            st32(g + 4, o as u32);
            st32(g + 8, v as u32);
            x.iface[v] = g;
        }
        x.iface[v]
    }

    /// The object a guest interface names, if it is of the kind.
    fn index(&mut self, p: u32, kind: Kind) -> Option<usize> {
        let o = object(p);
        self.at(o).filter(|x| x.kind == kind).map(|_| o)
    }

    /// The object a method was called on.
    fn this(&mut self, p: u32, kind: Kind) -> usize {
        self.index(p, kind).unwrap_or_else(|| {
            fatal(&format!(
                "DirectDraw: bad this pointer {p:#x} for {}",
                interface_name(kind)
            ))
        })
    }

    fn surface(&mut self, p: u32) -> (usize, Surface) {
        let o = self.this(p, Kind::Surface);
        (o, self.at(o).map(|x| x.s).unwrap_or_default())
    }

    fn surface_mut(&mut self, p: u32) -> &mut Surface {
        let o = self.this(p, Kind::Surface);
        &mut self.objects[o].as_mut().expect("this").s
    }

    /// Copy the pixels of a surface over a world on the hardware to another, `before` as it was.
    fn copy_empty(&mut self, from: usize, to: usize, before: &Surface) {
        let mut empty = self.at(from).map(|x| std::mem::take(&mut x.empty));
        let source = self.at(from).map(|x| x.s);
        if let (Some(empty), Some(source), Some(x)) = (&mut empty, source, self.at(to)) {
            empty.copy(&source, &mut x.empty, before, &x.s);
        }
        if let (Some(empty), Some(x)) = (empty, self.at(from)) {
            x.empty = empty;
        }
    }

    /// Something is drawn on a surface.
    fn drawn_on(&mut self, o: usize, s: &Surface) {
        if o != self.primary && (s.w, s.h) == (self.w, self.h) {
            self.composed = o;
        }
    }

    fn palette_of(&self, s: &Surface) -> Option<&[u32; 256]> {
        self.objects.get(s.palette)?.as_ref()?.rgb.as_deref()
    }

    fn make_surface(&mut self, w: u32, h: u32, bpp: u32, caps: u32) -> Option<usize> {
        let s = Surface::new(w, h, bpp, caps)?;
        let o = self.new_object(Kind::Surface);
        let x = self.at(o)?;
        x.s = s;
        x.s.changed();
        Some(o)
    }

    // ---- presenting ----

    fn same_as_shown(&self, s: &Surface) -> bool {
        let shown = &self.shown;
        shown.size == (s.w, s.h, s.bpp)
            && shown.pixels.len() == s.bytes()
            && (s.bpp != 8 || self.palette_of(s).is_none_or(|p| shown.palette == p[..]))
            && shown.pixels == bytes(s.pixels, s.bytes())
    }

    /// A 32-bit primary surface is the frame as it is: compared with the one the platform
    /// keeps and copied once, with no copy of our own.
    fn draw_32(&mut self, s: &Surface, now: u64) {
        // SAFETY: the surface's memory, rows of four-byte pixels from an aligned allocation.
        let pixels = unsafe { bytes(s.pixels, s.bytes()).align_to::<u32>().1 };
        if rc_platform::shows(pixels, s.w as i32, s.h as i32) && now - self.shown.at < SAME_FRAME_MS
        {
            rc_platform::frame_unchanged();
            return;
        }
        let mut frame = std::mem::take(&mut self.frame);
        frame.clear();
        frame.extend_from_slice(pixels);
        // The copy of a picture of another depth, should one follow.
        self.shown.pixels.clear();
        rc_platform::present_swap(&mut frame, s.w as i32, s.h as i32);
        self.frame = frame;
        self.shown.at = now;
    }

    /// The primary surface onto the window.
    fn draw(&mut self) {
        let Some(s) = self.at(self.primary).map(|x| x.s) else {
            return;
        };
        if u64::from(s.w) * u64::from(s.h) > 8192 * 8192 || s.w == 0 || s.h == 0 {
            return;
        }
        let now = clock::peek_ms();
        if s.bpp == 32 && s.pitch == 4 * s.w {
            self.draw_32(&s, now);
            return;
        }
        if s.bpp == 16 && s.masks[1] == 0x07e0 {
            // Only what changed, straight into the frame that the platform keeps.
            let (w, h) = (s.w as i32, s.h as i32);
            let (frame, same) = rc_platform::kept_frame(w, h);
            if !same {
                self.whole.forget();
            }
            let moved = self.moved.take();
            let change = self.whole.update_whole(&s, frame, moved);
            let is_same = change.parts.is_empty() && change.moved.is_empty();
            if is_same && now - self.shown.at < SAME_FRAME_MS {
                rc_platform::frame_unchanged();
                return;
            }
            self.shown.pixels.clear();
            rc_platform::present_change(w, h, &change);
            self.shown.at = now;
            return;
        }
        if self.same_as_shown(&s) && now - self.shown.at < SAME_FRAME_MS {
            rc_platform::frame_unchanged();
            return;
        }
        let mut frame = std::mem::take(&mut self.frame);
        frame.resize((s.w * s.h) as usize, 0);
        s.convert(self.palette_of(&s), &mut frame);
        let palette = self.palette_of(&s).map(|p| p.to_vec()).unwrap_or_default();
        self.shown.pixels.clear();
        self.shown
            .pixels
            .extend_from_slice(bytes(s.pixels, s.bytes()));
        self.shown.size = (s.w, s.h, s.bpp);
        self.shown.palette = palette;
        // The platform keeps this buffer and gives the previous frame's back.
        rc_platform::present_swap(&mut frame, s.w as i32, s.h as i32);
        self.frame = frame;
        self.shown.at = now;
    }
}

/// The primary surface onto the window; what Direct3D drew on the hardware stays there, under
/// the surface's own pixels.
fn draw() {
    let primary = {
        let mut d = display();
        let o = d.primary;
        d.at(o).filter(|x| x.s.world).map(|x| (o, x.s))
    };
    if let Some((o, s)) = primary {
        if s.bpp == 16 && !crate::frames::screenshot_due(display().frames) && draw_over(&s) {
            return;
        }
        d3d::resolve(o);
    }
    display().draw();
}

/// Show the surface over its world on the hardware; false if that cannot be done.
fn draw_over(s: &Surface) -> bool {
    let mut d = display();
    let mut frame = std::mem::take(&mut d.frame);
    frame.resize((s.w * s.h) as usize, 0);
    let size = (s.w as i32, s.h as i32);
    if !rc_platform::over_is_kept(size) {
        d.over.forget();
    }
    let d = &mut *d;
    let primary = d.objects.get(d.primary).and_then(Option::as_ref);
    let empty = primary.and_then(|x| x.empty.of(s));
    let parts = d.over.update(s, &mut frame, empty);
    let shown = rc_platform::present_over(s.picture, &frame, size, &parts);
    d.frame = frame;
    if !shown {
        d.over.forget();
    } else {
        d.shown.pixels.clear();
        d.shown.at = clock::peek_ms();
    }
    shown
}

/// Draw the waiting frame. At most so many frames a second (settings: fps): the pass that made a
/// frame waits, when it looks for messages, until the frame is due. Not on the virtual clock,
/// whose runs are to repeat exactly.
unsafe extern "C" fn flush(_cpu: *mut Cpu) {
    let paced_at = {
        let d = display();
        if d.pending.is_none() || d.primary == 0 {
            return;
        }
        d.paced
    };
    let max_fps = host::display_get().max_fps;
    if max_fps > 0 && !clock::is_virtual() {
        // Counted from the last frame drawn, shown or not: an unchanged one is not shown, and
        // the game must not run on unbraked for that.
        let due = paced_at + 1000 / max_fps as u64;
        let now = clock::peek_ms();
        if now < due && due - now <= 1000 {
            thread::sleep((due - now) as u32);
        }
    }
    {
        let mut d = display();
        d.pending = None;
        d.paced = clock::peek_ms();
    }
    draw();
}

/// The program changed what the primary surface shows.
fn present() {
    let (frame, late, due) = {
        let mut d = display();
        if d.primary == 0 {
            return;
        }
        d.frames += 1;
        if let Some((area, by)) = d.moving.take() {
            d.moved = Some(further(d.moved, area, by));
        }
        thread::work();
        let now = clock::peek_ms();
        let since = *d.pending.get_or_insert(now);
        let frame = d.frames;
        if crate::frames::screenshot_due(frame) {
            d.pending = None;
            (frame, false, true)
        } else {
            (frame, now - since >= PENDING_MS, false)
        }
    };
    if due {
        draw();
    }
    if late {
        // SAFETY: flush takes no CPU.
        unsafe { flush(std::ptr::null_mut()) };
    }
    crate::frames::presented(frame);
}

fn present_if_primary(o: usize) {
    let primary = display().primary;
    if o == primary {
        present();
    }
}

// ---- for the other modules ----

/// What was just drawn in this area (left, top, right, bottom, all inside) of the next picture
/// is what was there, moved so far (right, down). Only a hint: pixels that are not are sent.
pub fn moved(area: [i32; 4], by: (i32, i32)) {
    let mut d = display();
    d.moving = Some(further(d.moving, area, by));
}

fn further(before: Option<over::Moved>, area: [i32; 4], by: (i32, i32)) -> over::Moved {
    let (x, y) = before.map_or((0, 0), |m| m.1);
    (area, (x + by.0, y + by.1))
}

/// The display mode (0 x 0 before one is set).
#[no_mangle]
pub extern "C" fn rc_ddraw_mode(w: &mut u32, h: &mut u32) {
    let d = display();
    (*w, *h) = (d.w, d.h);
}

/// Whether a primary surface exists (the program shows itself through DirectDraw).
#[no_mangle]
pub extern "C" fn rc_ddraw_has_primary() -> bool {
    display().primary != 0
}

/// A display mode offered besides the list; 0 x 0 for none.
#[no_mangle]
pub extern "C" fn rc_ddraw_extra_mode(w: u32, h: u32) {
    display().extra_mode = (w, h);
}

/// Further display modes listed beside the own, kept (up to 8).
#[no_mangle]
pub extern "C" fn rc_ddraw_add_mode(w: u32, h: u32) {
    let mut d = display();
    if w != 0 && h != 0 && d.added_modes.len() < 8 && !d.added_modes.contains(&(w, h)) {
        d.added_modes.push((w, h));
    }
}

/// The next Blt from a source one column wide stretches it to `width` columns; the column it
/// takes is, within `range` columns of its own, the one most typical of them.
#[no_mangle]
pub extern "C" fn rc_ddraw_stretch_next(width: u32, range: u32) {
    display().stretch = (width, range);
}

/// The next Blt of a picture with a repeating pattern draws it `width` wide.
#[no_mangle]
pub extern "C" fn rc_ddraw_widen_next(width: u32) {
    display().widen = width;
}

/// The picture the program has just drawn at the top left of its screen, at its size, is shown
/// larger at a place, and darkened around it; false if it could not be.
pub fn enlarge(place: Place) -> bool {
    d3d::flush();
    let mut d = display();
    let o = d.composed;
    let screen = (d.w, d.h);
    let Some(s) = d.at(o).filter(|x| x.kind == Kind::Surface).map(|x| x.s) else {
        return false;
    };
    if (s.w, s.h) != screen || !d.enlarged.show(&s, place) {
        return false;
    }
    if let Some(x) = d.at(o) {
        x.s.changed();
        (x.s.world, x.s.cleared) = (false, None); // all of it is covered
    }
    true
}

/// An off-screen surface of the display's format (a movie stream's frames): its guest
/// `IDirectDrawSurface`.
pub fn offscreen(w: u32, h: u32) -> u32 {
    let mut d = display();
    let bpp = if d.bpp != 0 { d.bpp } else { 16 };
    match d.make_surface(w, h, bpp, DDSCAPS_OFFSCREENPLAIN) {
        Some(o) => d.interface(o, 1),
        None => 0,
    }
}

/// Write `rgb` pixels (`w` by `h`) into the surface behind a guest interface, from its top left.
pub fn put_picture(surface: u32, rgb: &[u32], w: u32, h: u32) {
    let s = {
        let mut d = display();
        d.index(surface, Kind::Surface)
            .and_then(|o| d.at(o).map(|x| x.s))
    };
    if let Some(s) = s {
        s.put_picture(rgb, w, h);
    }
}

// ---- descriptions ----

/// DDPIXELFORMAT.
fn put_pixel_format(p: u32, s: &Surface) {
    bytes(p, 32).fill(0);
    st32(p, 32);
    let flags = if s.bpp == 8 {
        0x20 | 0x40 // DDPF_PALETTEINDEXED8, DDPF_RGB
    } else {
        0x40 | u32::from(s.masks[3] != 0)
    };
    st32(p + 4, flags);
    st32(p + 12, s.bpp);
    for (i, m) in s.masks.iter().enumerate() {
        st32(p + 16 + 4 * i as u32, *m);
    }
}

/// Fill a DDSURFACEDESC(2) for a surface; `lp` is the pixel address.
fn put_desc(d: u32, s: &Surface, lp: u32) {
    let size = ld32(d);
    let size = if size > 4 && size <= 124 { size } else { 108 };
    bytes(d + 4, size as usize - 4).fill(0);
    let mut flags = DDSD_CAPS | DDSD_HEIGHT | DDSD_WIDTH | DDSD_PITCH | DDSD_PIXELFORMAT;
    if lp != 0 {
        flags |= DDSD_LPSURFACE;
    }
    if s.back != 0 {
        flags |= DDSD_BACKBUFFERCOUNT;
    }
    st32(d + 8, s.h);
    st32(d + 12, s.w);
    st32(d + 16, s.pitch);
    st32(d + 20, u32::from(s.back != 0));
    st32(d + 36, lp);
    if let Some(key) = s.key {
        flags |= DDSD_CKSRCBLT;
        st32(d + 64, key);
        st32(d + 68, key);
    }
    st32(d + 4, flags);
    put_pixel_format(d + 72, s);
    st32(d + 104, s.caps);
}

fn mode_desc(d: u32, size: u32, w: u32, h: u32, bpp: u32) {
    bytes(d, size as usize).fill(0);
    st32(d, size);
    st32(
        d + 4,
        DDSD_HEIGHT | DDSD_WIDTH | DDSD_PITCH | DDSD_PIXELFORMAT | DDSD_REFRESHRATE,
    );
    st32(d + 8, h);
    st32(d + 12, w);
    st32(d + 16, w * (bpp / 8));
    st32(d + 24, 60);
    let s = Surface {
        bpp,
        masks: blit::masks(bpp),
        ..Surface::default()
    };
    put_pixel_format(d + 72, &s);
}

/// The usual modes of the time; the games' resolution patches add theirs.
const SIZES: [(u32, u32); 5] = [
    (640, 480),
    (800, 600),
    (1024, 768),
    (1280, 1024),
    (1600, 1200),
];

unsafe fn enum_modes(cpu: *mut Cpu, size: u32, context: u32, callback: u32) {
    let modes: Vec<(u32, u32)> = {
        let d = display();
        SIZES
            .iter()
            .copied()
            .chain([d.extra_mode])
            .chain(d.added_modes.iter().copied())
            .filter(|m| m.0 != 0 && m.1 != 0)
            .collect()
    };
    let desc = vm::heap_alloc(0, size, true);
    'modes: for (w, h) in modes {
        for bpp in [8, 16, 32] {
            mode_desc(desc, size, w, h, bpp);
            if imports::call_guest(cpu, callback, &[desc, context]) == 0 {
                break 'modes;
            }
        }
    }
    vm::heap_free(desc);
}

unsafe fn set_mode(w: u32, h: u32, bpp: u32) {
    let hwnd = {
        let mut d = display();
        (d.w, d.h, d.bpp) = (w, h, bpp);
        d.hwnd
    };
    let hwnd = if hwnd != 0 {
        hwnd
    } else {
        crate::user32::window::main_window()
    };
    crate::user32::window::resize_to_screen(hwnd, w as i32, h as i32);
    if trace(c"ddraw") {
        eprintln!("[ddraw] display mode {w}x{h}x{bpp}");
    }
}

/// The one DirectDraw object's interface of version `v`.
fn directdraw(v: usize, out: u32) {
    static WATCHING: AtomicBool = AtomicBool::new(false);
    if !WATCHING.swap(true, Relaxed) {
        // SAFETY: a hook with the signature asked for.
        crate::user32::input::add_pump_hook(flush);
    }
    let mut d = display();
    if d.directdraw == 0 {
        d.directdraw = d.new_object(Kind::DirectDraw);
    }
    let o = d.directdraw;
    if let Some(x) = d.at(o) {
        x.refs += 1;
    }
    st32(out, d.interface(o, v));
}

/// A copy of a whole surface whose world is on the hardware onto one of its size takes the world
/// along there (true); for any other copy from it, its pixels are made whole.
fn world_along(this: u32, drp: u32, source: u32, srp: u32, flags: u32) -> bool {
    let (from, to, along) = {
        let mut d = display();
        let Some((from, s)) = d
            .index(source, Kind::Surface)
            .and_then(|i| Some((i, d.at(i)?.s)))
        else {
            return false;
        };
        if !s.world {
            return false;
        }
        let (o, t) = d.surface(this);
        let keyed =
            flags & DDBLT_KEYSRCOVERRIDE != 0 || flags & DDBLT_KEYSRC != 0 && s.key.is_some();
        let plain = !keyed && d.stretch.0 == 0 && d.widen == 0;
        let same = (s.w, s.h, s.bpp) == (t.w, t.h, t.bpp) && o != from;
        let whole = t.whole(Rect::read(drp, &t)) && s.whole(Rect::read(srp, &s));
        let mut picture = t.picture;
        if plain && same && whole && picture == 0 {
            picture = rc_platform::gpu_picture(t.w as i32, t.h as i32);
            d.surface_mut(this).picture = picture;
        }
        (from, picture, (plain && same && whole).then_some(s.picture))
    };
    d3d::clear_picture(from);
    if along.is_some_and(|picture| rc_platform::gpu_copy(picture, to)) {
        return true;
    }
    d3d::resolve(from);
    false
}

/// The object behind a guest interface; 0 for a null pointer.
fn object(p: u32) -> usize {
    if p != 0 {
        ld32(p + 4) as usize
    } else {
        0
    }
}

/// PALETTEENTRY (r, g, b, flags) to 0x00RRGGBB and back (the same swap).
fn swap_red_blue(e: u32) -> u32 {
    ((e & 0xff) << 16) | (e & 0xff00) | ((e >> 16) & 0xff)
}

stdcall! {
    fn create_surface(c, this, desc, out, _outer) {
        let v = ld32(this + 8) as usize;
        let mut d = display();
        d.this(this, Kind::DirectDraw);
        let flags = ld32(desc + 4);
        let mut caps = if flags & DDSD_CAPS != 0 { ld32(desc + 104) } else { 0 };
        let mut w = if flags & DDSD_WIDTH != 0 { ld32(desc + 12) } else { d.w };
        let mut h = if flags & DDSD_HEIGHT != 0 { ld32(desc + 8) } else { d.h };
        let mut bpp = if flags & DDSD_PIXELFORMAT != 0 { ld32(desc + 84) } else { d.bpp };
        let primary = caps & DDSCAPS_PRIMARYSURFACE != 0;
        if primary {
            (w, h, bpp) = (d.w, d.h, d.bpp);
        }
        if caps & DDSCAPS_SYSTEMMEMORY == 0 {
            caps |= DDSCAPS_VIDEOMEMORY | DDSCAPS_LOCALVIDMEM;
        }
        if primary {
            caps |= DDSCAPS_VISIBLE | DDSCAPS_FRONTBUFFER;
        }
        let Some(o) = d.make_surface(w, h, bpp, caps) else {
            return DDERR_OUTOFMEMORY;
        };
        let back = if primary && flags & DDSD_BACKBUFFERCOUNT != 0 && ld32(desc + 20) > 0 {
            d.make_surface(w, h, bpp, DDSCAPS_BACKBUFFER | DDSCAPS_FLIP | DDSCAPS_COMPLEX
                | DDSCAPS_VIDEOMEMORY | DDSCAPS_LOCALVIDMEM)
        } else {
            None
        };
        if let Some(x) = d.at(o) {
            let s = &mut x.s;
            // DDPF_RGB: its masks, and the alpha mask with DDPF_ALPHAPIXELS.
            if flags & DDSD_PIXELFORMAT != 0 && (bpp == 16 || bpp == 32) && ld32(desc + 76) & 0x40 != 0 {
                let alpha = if ld32(desc + 76) & 1 != 0 { ld32(desc + 100) } else { 0 };
                s.masks = [ld32(desc + 88), ld32(desc + 92), ld32(desc + 96), alpha];
            }
            if flags & DDSD_CKSRCBLT != 0 {
                s.key = Some(ld32(desc + 64));
            }
            s.back = back.unwrap_or(0);
        }
        if primary {
            d.primary = o;
        }
        st32(out, d.interface(o, v));
        DD_OK
    }
    fn surface_query_interface(c, this, iid, out) {
        let v = match ld32(iid) {
            0x6c14_db81 => 1,
            0x5780_5885 => 2,
            0xda04_4e00 => 3,
            0x0b2b_8630 => 4,
            0x0667_5a80 => 7,
            _ => {
                st32(out, 0);
                return E_NOINTERFACE;
            }
        };
        let mut d = display();
        let o = d.this(this, Kind::Surface);
        if let Some(x) = d.at(o) {
            x.refs += 1;
        }
        st32(out, d.interface(o, v));
        DD_OK
    }
    fn add_ref(c, this) {
        let mut d = display();
        d.at(ld32(this + 4) as usize).map_or(0, |x| {
            x.refs += 1;
            x.refs
        })
    }
    fn release(c, this) {
        let o = object(this);
        let back = display().at(o).map_or(0, |x| x.s.back);
        d3d::flush_for(&[o, back]);
        let mut d = display();
        let Some(x) = d.at(o) else {
            return 0;
        };
        x.refs = x.refs.saturating_sub(1);
        let refs = x.refs;
        if refs == 0 {
            if x.kind == Kind::Surface {
                let (pixels, back) = (x.s.pixels, x.s.back);
                rc_platform::gpu_free(x.s.picture);
                if back != 0 {
                    if let Some(b) = d.at(back).map(|b| b.s) {
                        rc_platform::gpu_free(b.picture);
                        vm::heap_free(b.pixels);
                        d.drop_object(back);
                    }
                }
                vm::heap_free(pixels);
                if d.primary == o {
                    d.primary = 0;
                }
            }
            // The guest interfaces stay allocated: stale pointers fail loudly.
            d.drop_object(o);
        }
        refs
    }
    fn get_surface_desc(c, this, desc) {
        put_desc(desc, &display().surface(this).1, 0);
        DD_OK
    }
    fn get_pixel_format(c, this, format) {
        put_pixel_format(format, &display().surface(this).1);
        DD_OK
    }
    fn surface_get_caps(c, this, caps) {
        st32(caps, display().surface(this).1.caps);
        DD_OK
    }
    fn surface_get_caps4(c, this, caps) {
        bytes(caps, 16).fill(0);
        st32(caps, display().surface(this).1.caps);
        DD_OK
    }
    fn get_attached_surface(c, this, caps, out) {
        let v = ld32(this + 8) as usize;
        let mut d = display();
        let back = d.surface(this).1.back;
        if ld32(caps) & DDSCAPS_BACKBUFFER != 0 && back != 0 {
            if let Some(x) = d.at(back) {
                x.refs += 1;
            }
            st32(out, d.interface(back, v));
            return DD_OK;
        }
        st32(out, 0);
        DDERR_NOTFOUND
    }
    fn lock_surface(c, this, rect, desc, _flags, _event) {
        d3d::flush_for(&[object(this)]);
        let s = {
            let mut d = display();
            let s = d.surface_mut(this);
            s.locked += 1;
            s.changed();
            *s
        };
        let mut lp = s.pixels;
        if rect != 0 {
            let (x, y) = (ld32(rect), ld32(rect + 4));
            lp = lp.wrapping_add(y.wrapping_mul(s.pitch)).wrapping_add(x.wrapping_mul(s.bpp / 8));
        }
        put_desc(desc, &s, lp);
        DD_OK
    }
    fn unlock_surface(c, this, _rect) {
        let o = {
            let mut d = display();
            let s = d.surface_mut(this);
            s.locked = s.locked.saturating_sub(1);
            s.changed();
            d.this(this, Kind::Surface)
        };
        present_if_primary(o);
        DD_OK
    }
    fn restore(c, this) {
        d3d::flush_for(&[object(this)]);
        display().this(this, Kind::Surface);
        DD_OK
    }
    fn is_lost(c, this) {
        display().this(this, Kind::Surface);
        DD_OK
    }
    fn flip(c, this, _target, _flags) {
        d3d::flush();
        let (o, s) = display().surface(this);
        if s.back != 0 {
            d3d::resolve(o);
            d3d::resolve(s.back);
        }
        let o = {
            let mut d = display();
            let (o, s) = d.surface(this);
            if let Some(behind) = d.at(s.back).map(|b| b.s.pixels) {
                if let Some(b) = d.at(s.back) {
                    b.s.pixels = s.pixels;
                    b.s.changed();
                }
                if let Some(x) = d.at(o) {
                    x.s.pixels = behind;
                    x.s.changed();
                }
            }
            o
        };
        present_if_primary(o);
        DD_OK
    }
    fn set_color_key(c, this, flags, key) {
        if flags & DDCKEY_SRCBLT != 0 {
            d3d::flush_for(&[object(this)]);
            display().surface_mut(this).key = (key != 0).then(|| ld32(key));
        }
        DD_OK
    }
    fn get_color_key(c, this, _flags, out) {
        match display().surface(this).1.key {
            Some(key) => {
                st32(out, key);
                st32(out + 4, key);
                DD_OK
            }
            None => DDERR_NOCOLORKEY,
        }
    }
    fn set_palette(c, this, palette) {
        display().surface_mut(this).palette = if palette != 0 { ld32(palette + 4) as usize } else { 0 };
        DD_OK
    }
    fn set_clipper(c, this, _clipper) {
        display().this(this, Kind::Surface);
        DD_OK
    }
    fn blt(c, this, drp, source, srp, flags, fx) {
        thread::work();
        let from = if flags & DDBLT_COLORFILL == 0 { object(source) } else { 0 };
        d3d::flush_for(&[object(this), from]);
        let along = flags & DDBLT_COLORFILL == 0 && world_along(this, drp, source, srp, flags);
        let o = {
            let mut d = display();
            let before = d.surface(this).1;
            d.surface_mut(this).changed();
            let (o, dst) = d.surface(this);
            d.drawn_on(o, &dst);
            let mut dr = Rect::read(drp, &dst);
            let whole = dst.whole(dr);
            if flags & DDBLT_COLORFILL != 0 {
                let colour = ld32(fx + 80);
                if whole && dst.by_hardware {
                    if let Some(x) = d.at(o) {
                        x.empty.clear(&before, &dst);
                    }
                }
                let s = d.surface_mut(this);
                if whole && s.by_hardware {
                    // It draws first this time too, over this colour.
                    (s.world, s.world_version, s.cleared) = (true, s.version, Some(colour));
                } else {
                    dst.fill(dr, colour);
                }
                if whole && !s.by_hardware {
                    (s.world, s.cleared) = (false, None);
                    (s.fill_version, s.fill_colour) = (s.version, colour);
                }
            } else {
                let Some(src) = d.index(source, Kind::Surface).and_then(|i| d.at(i).map(|x| x.s)) else {
                    return DDERR_INVALIDPARAMS;
                };
                let overridden = flags & DDBLT_KEYSRCOVERRIDE != 0;
                let key = if overridden { Some(ld32(fx + 100)) } else { src.key };
                let key = key.filter(|_| flags & (DDBLT_KEYSRC | DDBLT_KEYSRCOVERRIDE) != 0);
                if along {
                    let s = d.surface_mut(this);
                    (s.world, s.world_version, s.cleared) = (true, s.version, None);
                } else if whole && key.is_none() {
                    let s = d.surface_mut(this);
                    (s.world, s.cleared) = (false, None);
                }
                let mut sr = Rect::read(srp, &src);
                let (stretch, range) = std::mem::take(&mut d.stretch);
                if stretch != 0 && sr.width() == 1 {
                    sr.l = src.typical_column(sr, key, range);
                    sr.r = sr.l + 1;
                    dr.r = dr.l + stretch as i32;
                }
                match std::mem::take(&mut d.widen) {
                    _ if along => d.copy_empty(from, o, &before),
                    0 => blit::blit(&dst, dr, &src, sr, key),
                    width => blit::widen(&dst, dr, &src, sr, key, width as i32),
                }
            }
            o
        };
        present_if_primary(o);
        DD_OK
    }
    fn blt_fast(c, this, x, y, source, srp, trans) {
        d3d::flush_for(&[object(this), object(source)]);
        let from = display().index(source, Kind::Surface);
        if let Some(from) = from {
            d3d::resolve(from);
        }
        let o = {
            let mut d = display();
            d.surface_mut(this).changed();
            let (o, dst) = d.surface(this);
            d.drawn_on(o, &dst);
            let Some(src) = d.index(source, Kind::Surface).and_then(|i| d.at(i).map(|x| x.s)) else {
                return DDERR_INVALIDPARAMS;
            };
            let sr = Rect::read(srp, &src);
            let (x, y) = (x as i32, y as i32);
            let dr = Rect { l: x, t: y, r: x.wrapping_add(sr.width()), b: y.wrapping_add(sr.height()) };
            blit::blit(&dst, dr, &src, sr, src.key.filter(|_| trans & DDBLTFAST_SRCCOLORKEY != 0));
            o
        };
        present_if_primary(o);
        DD_OK
    }
    fn get_dc(c, this, out) {
        d3d::flush_for(&[object(this)]);
        let o = display().this(this, Kind::Surface);
        d3d::resolve(o);
        let (s, palette) = {
            let mut d = display();
            d.surface_mut(this).changed();
            let s = d.surface(this).1;
            (s, d.palette_of(&s).copied())
        };
        let [rmask, gmask, bmask, _] = s.masks;
        let target = gdi32::types::Pixels {
            pixels: s.pixels,
            w: s.w,
            h: s.h,
            pitch: s.pitch,
            bpp: s.bpp,
            rmask,
            gmask,
            bmask,
        };
        st32(out, gdi32::surface_dc(target, palette.as_ref()));
        DD_OK
    }
    fn release_dc(c, this, dc) {
        let o = {
            let mut d = display();
            d.surface_mut(this).changed();
            d.this(this, Kind::Surface)
        };
        gdi32::free_dc(dc);
        present_if_primary(o);
        DD_OK
    }

    // ---- palettes and clippers ----
    fn create_palette(c, this, _flags, entries, out, _outer) {
        let mut d = display();
        d.this(this, Kind::DirectDraw);
        let o = d.new_object(Kind::Palette);
        let mut rgb = Box::new([0; 256]);
        if entries != 0 {
            for (i, v) in rgb.iter_mut().enumerate() {
                *v = swap_red_blue(ld32(entries + 4 * i as u32));
            }
        }
        if let Some(x) = d.at(o) {
            x.rgb = Some(rgb);
        }
        st32(out, d.interface(o, 1));
        DD_OK
    }
    fn set_entries(c, this, _flags, start, count, entries) {
        let shown = {
            let mut d = display();
            let o = d.this(this, Kind::Palette);
            if let Some(rgb) = d.at(o).and_then(|x| x.rgb.as_mut()) {
                for i in 0..count.min(256u32.saturating_sub(start)) {
                    rgb[(start + i) as usize] = swap_red_blue(ld32(entries + 4 * i));
                }
            }
            let primary = d.primary;
            d.at(primary).is_some_and(|x| x.s.palette == o)
        };
        if shown {
            present();
        }
        DD_OK
    }
    fn get_entries(c, this, _flags, start, count, entries) {
        let mut d = display();
        let o = d.this(this, Kind::Palette);
        if let Some(rgb) = d.at(o).and_then(|x| x.rgb.as_ref()) {
            for i in 0..count.min(256u32.saturating_sub(start)) {
                st32(entries + 4 * i, swap_red_blue(rgb[(start + i) as usize]));
            }
        }
        DD_OK
    }
    fn create_clipper(c, this, _flags, out, _outer) {
        let mut d = display();
        d.this(this, Kind::DirectDraw);
        let o = d.new_object(Kind::Clipper);
        st32(out, d.interface(o, 1));
        DD_OK
    }
    // A clip list (RGNDATA): blits are clipped to the surface anyway.
    fn set_clip_list(c, this, region, _flags) {
        display().this(this, Kind::Clipper);
        if trace(c"ddraw") && region != 0 {
            let v = |at| ld32(region + at) as i32;
            eprintln!(
                "[ddraw] clip list of {} rectangles, bounds {},{}-{},{}",
                v(8), v(16), v(20), v(24), v(28)
            );
        }
        DD_OK
    }
    fn set_hwnd(c, this, _flags, _hwnd) {
        display().this(this, Kind::Clipper);
        DD_OK
    }

    // ---- the DirectDraw object ----
    fn query_interface(c, this, iid, out) {
        let id = ld32(iid);
        if id == 0xf504_9e77 {
            st32(out, d3d::create()); // IDirect3D7
            return DD_OK;
        }
        let mut d = display();
        let o = d.this(this, Kind::DirectDraw);
        let v = match id {
            0x6c14_db80 => 1,
            0xb3a6_f3e0 => 2,
            0x9c59_509a => 4,
            0x15e6_5ec0 => 7,
            _ => {
                if trace(c"ddraw") {
                    eprintln!("[ddraw] QueryInterface for {id:08x}: not offered");
                }
                st32(out, 0);
                return E_NOINTERFACE;
            }
        };
        if let Some(x) = d.at(o) {
            x.refs += 1;
        }
        st32(out, d.interface(o, v));
        DD_OK
    }
    fn set_cooperative_level(c, this, hwnd, _flags) {
        let mut d = display();
        d.this(this, Kind::DirectDraw);
        d.hwnd = hwnd;
        DD_OK
    }
    fn set_display_mode1(c, this, w, h, bpp) {
        display().this(this, Kind::DirectDraw);
        set_mode(w, h, bpp);
        DD_OK
    }
    fn set_display_mode(c, this, w, h, bpp, _refresh, _flags) {
        d3d::flush();
        display().this(this, Kind::DirectDraw);
        set_mode(w, h, bpp);
        DD_OK
    }
    // The primary is what is shown anyway.
    fn ok1(c, this) {
        display().this(this, Kind::DirectDraw);
        DD_OK
    }
    fn wait_for_vertical_blank(c, _this, _flags, _event) { DD_OK }
    fn enum_display_modes(cpu, _this, _flags, _desc, context, callback) {
        enum_modes(cpu, 108, context, callback);
        DD_OK
    }
    fn enum_display_modes4(cpu, _this, _flags, _desc, context, callback) {
        enum_modes(cpu, 124, context, callback);
        DD_OK
    }
    fn get_display_mode(c, _this, desc) {
        let (w, h, bpp) = { let d = display(); (d.w, d.h, d.bpp) };
        mode_desc(desc, 108, w, h, bpp);
        DD_OK
    }
    fn get_display_mode4(c, _this, desc) {
        let (w, h, bpp) = { let d = display(); (d.w, d.h, d.bpp) };
        mode_desc(desc, 124, w, h, bpp);
        DD_OK
    }
    fn get_caps(c, _this, hardware, emulation) {
        for (i, p) in [hardware, emulation].into_iter().enumerate() {
            if p == 0 {
                continue;
            }
            let size = ld32(p);
            let size = if (8..=1024).contains(&size) { size } else { 316 };
            bytes(p + 4, size as usize - 4).fill(0);
            if i == 0 {
                st32(p + 4, 0x40 | 0x400); // DDCAPS_BLT | DDCAPS_COLORKEY
                st32(p + 60, 64 << 20); // dwVidMemTotal
                st32(p + 64, 48 << 20); // dwVidMemFree
            }
        }
        DD_OK
    }
    fn get_available_vid_mem(c, _this, _caps, total, free) {
        if total != 0 {
            st32(total, 64 << 20);
        }
        if free != 0 {
            st32(free, 48 << 20);
        }
        DD_OK
    }
    fn release_directdraw(c, this) {
        let mut d = display();
        let o = d.this(this, Kind::DirectDraw);
        d.at(o).map_or(0, |x| {
            x.refs = x.refs.saturating_sub(1);
            x.refs
        })
    }

    // ---- exports ----
    fn directdraw_create(c, _guid, out, _outer) {
        directdraw(1, out);
        DD_OK
    }
    fn directdraw_create_ex(c, _guid, out, _iid, _outer) {
        directdraw(7, out);
        DD_OK
    }
    fn directdraw_enumerate_ex(cpu, callback, context, _flags) {
        let desc = process::alloc_str(b"Primary Display Driver");
        let name = process::alloc_str(b"display");
        imports::call_guest(cpu, callback, &[0, desc, name, context, 0]);
        DD_OK
    }
    fn directdraw_enumerate(cpu, callback, context) {
        let desc = process::alloc_str(b"Primary Display Driver");
        let name = process::alloc_str(b"display");
        imports::call_guest(cpu, callback, &[0, desc, name, context]);
        DD_OK
    }
}

#[no_mangle]
pub extern "C" fn rc_hle_ddraw() {
    register(
        "DDRAW.dll",
        &[
            ("DirectDrawCreate", directdraw_create),
            ("DirectDrawCreateEx", directdraw_create_ex),
            ("DirectDrawEnumerateExA", directdraw_enumerate_ex),
            ("DirectDrawEnumerateA", directdraw_enumerate),
        ],
    );
    let define = |interface: &str, methods: &[(&str, GuestFn)]| {
        for &(method, f) in methods {
            register(COM, &[(&format!("{interface}::{method}"), f)]);
        }
    };
    define(
        "IDirectDraw",
        &[
            ("QueryInterface", query_interface),
            ("AddRef", add_ref),
            ("Release", release_directdraw),
            ("CreateClipper", create_clipper),
            ("CreatePalette", create_palette),
            ("CreateSurface", create_surface),
            ("EnumDisplayModes", enum_display_modes),
            ("GetCaps", get_caps),
            ("GetDisplayMode", get_display_mode),
            ("RestoreDisplayMode", ok1),
            ("FlipToGDISurface", ok1),
            ("SetCooperativeLevel", set_cooperative_level),
            ("SetDisplayMode", set_display_mode),
            ("WaitForVerticalBlank", wait_for_vertical_blank),
            ("GetAvailableVidMem", get_available_vid_mem),
        ],
    );
    define(
        "IDirectDraw4",
        &[
            ("EnumDisplayModes", enum_display_modes4),
            ("GetDisplayMode", get_display_mode4),
        ],
    );
    define("IDirectDraw1", &[("SetDisplayMode", set_display_mode1)]);
    define(
        "IDirectDrawSurface",
        &[
            ("QueryInterface", surface_query_interface),
            ("AddRef", add_ref),
            ("Release", release),
            ("Blt", blt),
            ("BltFast", blt_fast),
            ("Flip", flip),
            ("GetAttachedSurface", get_attached_surface),
            ("GetCaps", surface_get_caps),
            ("GetColorKey", get_color_key),
            ("GetDC", get_dc),
            ("GetPixelFormat", get_pixel_format),
            ("GetSurfaceDesc", get_surface_desc),
            ("IsLost", is_lost),
            ("Lock", lock_surface),
            ("ReleaseDC", release_dc),
            ("Restore", restore),
            ("SetClipper", set_clipper),
            ("SetColorKey", set_color_key),
            ("SetPalette", set_palette),
            ("Unlock", unlock_surface),
        ],
    );
    define(
        "IDirectDrawSurface4",
        &[
            ("GetAttachedSurface", get_attached_surface),
            ("GetCaps", surface_get_caps4),
            ("GetSurfaceDesc", get_surface_desc),
        ],
    );
    define(
        "IDirectDrawPalette",
        &[
            ("AddRef", add_ref),
            ("Release", release),
            ("GetEntries", get_entries),
            ("SetEntries", set_entries),
        ],
    );
    define(
        "IDirectDrawClipper",
        &[
            ("AddRef", add_ref),
            ("Release", release),
            ("SetHWnd", set_hwnd),
            ("SetClipList", set_clip_list),
        ],
    );
    d3d::register();
}
