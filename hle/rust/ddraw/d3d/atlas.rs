// SPDX-License-Identifier: MIT
//! Small textures side by side in a few large ones: the ground's tiles and the sprites have a
//! texture each, and triangles that share one are drawn at once.
//!
//! A sheet is cut into strips as high as the textures in them. A place given back is taken by
//! the next texture of its size; when the sheets are full, all of it starts anew.

use std::collections::BTreeMap;

use rc_platform as platform;

/// Larger textures than this (width or height) have one of their own.
const LARGEST: i32 = 256;
/// A sheet's size and how many there are at most: the first that the hardware has textures so wide
/// for. One sheet for all where memory allows: seen from afar, draws that went back and forth
/// between four made thousands of batches of what is a few dozen in one.
const SHEETS: [((i32, i32), usize); 3] = [((8192, 4096), 1), ((4096, 2048), 4), ((2048, 2048), 4)];
/// The largest is made whole at once, which is much for a phone or a browser.
const HAS_LARGEST: bool = !platform::PHONE && !cfg!(target_os = "emscripten");
/// The texture's edge is repeated around it so far, for a sample that rounding puts beyond it.
const EDGE: i32 = 1;

/// Where a texture is: the sheet's id (the platform's), and its top left there.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Place {
    pub sheet: u32,
    pub x: i32,
    pub y: i32,
}

struct Strip {
    sheet: u32,
    y: i32,
    height: i32,
    /// Taken up to here.
    x: i32,
}

/// The sheets' use, without the hardware.
struct Room {
    size: (i32, i32),
    /// How many there may be.
    most: usize,
    /// Their ids, and how far down each is cut into strips.
    sheets: Vec<(u32, i32)>,
    strips: Vec<Strip>,
    /// Places given back, by size.
    free: BTreeMap<(i32, i32), Vec<Place>>,
}

impl Room {
    const fn new() -> Room {
        Room {
            size: (0, 0),
            most: 1,
            sheets: Vec::new(),
            strips: Vec::new(),
            free: BTreeMap::new(),
        }
    }

    fn place(&mut self, w: i32, h: i32) -> Option<Place> {
        if let Some(place) = self.free.get_mut(&(w, h)).and_then(Vec::pop) {
            return Some(place);
        }
        let (width, height) = (w + 2 * EDGE, h + 2 * EDGE);
        let fits = |s: &&mut Strip| s.height == height && s.x + width <= self.size.0;
        if let Some(strip) = self.strips.iter_mut().find(fits) {
            let x = strip.x + EDGE;
            strip.x += width;
            return Some(Place {
                sheet: strip.sheet,
                x,
                y: strip.y + EDGE,
            });
        }
        let below = |s: &&mut (u32, i32)| s.1 + height <= self.size.1;
        let (sheet, used) = self.sheets.iter_mut().find(below)?;
        let y = *used;
        *used += height;
        self.strips.push(Strip {
            sheet: *sheet,
            y,
            height,
            x: width,
        });
        Some(Place {
            sheet: *sheet,
            x: EDGE,
            y: y + EDGE,
        })
    }

    fn clear(&mut self) {
        self.strips.clear();
        self.free.clear();
        for sheet in &mut self.sheets {
            sheet.1 = 0;
        }
    }
}

pub struct Atlas {
    room: Room,
    /// A texture found no place.
    full: bool,
    /// A texture with its edge around it, on its way there.
    framed: Vec<u32>,
}

impl Atlas {
    pub const fn new() -> Atlas {
        Atlas {
            room: Room::new(),
            full: false,
            framed: Vec::new(),
        }
    }

    /// Whether a texture of this size goes here.
    pub fn takes((w, h): (i32, i32)) -> bool {
        (1..=LARGEST).contains(&w) && (1..=LARGEST).contains(&h)
    }

    /// The sheets' size.
    pub fn size(&self) -> (i32, i32) {
        self.room.size
    }

    /// Before the draws of a queue: true if all places have become void.
    pub fn renew(&mut self) -> bool {
        let anew = std::mem::take(&mut self.full);
        if anew {
            self.room.clear();
        }
        anew
    }

    /// Put a texture (0xAARRGGBB pixels, row after row) here; `None` if there is no room.
    pub fn put(&mut self, argb: &[u32], (w, h): (i32, i32)) -> Option<Place> {
        let mut place = self.room.place(w, h);
        if place.is_none() && self.room.sheets.len() < self.room.most && !self.full {
            let mut id = 0;
            if self.room.sheets.is_empty() {
                let widest = platform::gpu_largest_texture();
                let kinds = &SHEETS[usize::from(!HAS_LARGEST)..];
                let last = SHEETS.len() - 1;
                for &(size, most) in kinds {
                    if size.0 <= widest || size == SHEETS[last].0 {
                        (self.room.size, self.room.most) = (size, most);
                        id = platform::gpu_sheet(size.0, size.1);
                        if id != 0 {
                            break;
                        }
                    }
                }
            } else {
                id = platform::gpu_sheet(self.room.size.0, self.room.size.1);
            }
            if id != 0 {
                self.room.sheets.push((id, 0));
                place = self.room.place(w, h);
            }
        }
        let Some(place) = place else {
            self.full = true;
            return None;
        };
        self.framed.clear();
        for y in -EDGE..h + EDGE {
            let row = &argb[(y.clamp(0, h - 1) * w) as usize..][..w as usize];
            self.framed.extend([row[0]; EDGE as usize]);
            self.framed.extend_from_slice(row);
            self.framed.extend([row[w as usize - 1]; EDGE as usize]);
        }
        let part = (place.x - EDGE, place.y - EDGE, w + 2 * EDGE, h + 2 * EDGE);
        platform::gpu_update(place.sheet, &self.framed, part);
        Some(place)
    }

    pub fn give_back(&mut self, place: Place, size: (i32, i32)) {
        self.room.free.entry(size).or_default().push(place);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn places_do_not_overlap() {
        let mut room = Room {
            size: (512, 256),
            sheets: vec![(1, 0), (2, 0)],
            ..Room::new()
        };
        let sizes = [(64, 64), (32, 64), (128, 128), (64, 32), (1, 1)];
        let mut taken: Vec<(Place, (i32, i32))> = Vec::new();
        for i in 0.. {
            let size = sizes[i % sizes.len()];
            let Some(place) = room.place(size.0, size.1) else {
                break;
            };
            assert!(place.x + size.0 + EDGE <= 512 && place.y + size.1 + EDGE <= 256);
            for (p, s) in &taken {
                let apart = p.sheet != place.sheet
                    || p.x + s.0 + EDGE <= place.x - EDGE
                    || place.x + size.0 + EDGE <= p.x - EDGE
                    || p.y + s.1 + EDGE <= place.y - EDGE
                    || place.y + size.1 + EDGE <= p.y - EDGE;
                assert!(apart, "{p:?} {s:?} and {place:?} {size:?}");
            }
            taken.push((place, size));
        }
        assert!(taken.len() > 15 && taken.iter().any(|t| t.0.sheet == 2));
        // One given back is taken again by its size.
        let (place, size) = taken[1];
        room.free.entry(size).or_default().push(place);
        assert_eq!(room.place(size.0, size.1), Some(place));
        room.clear();
        assert_eq!(room.place(64, 64), Some(taken[0].0));
    }
}
