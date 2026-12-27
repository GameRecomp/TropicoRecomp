// SPDX-License-Identifier: MIT
//! Art for the chosen resolution of Tropico: the game draws its interface from art made for each
//! of its five sizes, and at a size it has none for, it would use the set for 1600x1200. That
//! set, read from the player's own archives, is rescaled to the chosen size ([`artgen`]). The
//! result goes to `data` in the user folder, where the game finds a loose file before the one in
//! its archives.
//!
//! A set is made once per resolution and set of archives: the marker names both, and a set that
//! does not match is made again. Without a chosen resolution the files of a set are removed (the
//! manifest lists them), so the game's own art applies again.
//!
//! The archives' entries are read one at a time: a browser cannot hold the archives in memory.

use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use rc_runtime::clock::ticks_ms;
use rc_runtime::hostfs;

use super::artgen::{self, Asset, Entry, Index};

/// A set in the user folder: the end of its files' names (the game takes the name of a piece of
/// art, `*.imm`, and puts two digits for the resolution's slot in place of the last two letters),
/// its marker and its manifest.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Set {
    digits: &'static str,
    marker: &'static str,
    manifest: &'static str,
    /// The game has no pieces of its own under the set's names.
    complete: bool,
    /// The height at which fonts are as large as the game's for 1600x1200.
    font_height: f64,
}

/// The set for the screen's size, in place of the game's own for its largest slot.
pub const SCREEN: Set = Set {
    digits: "16",
    marker: "ARTSET-MODE.txt",
    manifest: "ARTSET-MANIFEST.txt",
    complete: false,
    font_height: 1080.0,
};
/// The set for the menus and the interface at their full size on a screen of another shape than the
/// game's (`interface.rs`), under names the game has none of.
pub const WHOLE: Set = Set {
    digits: "18",
    marker: "ARTSET-WHOLE.txt",
    manifest: "ARTSET-WHOLE-MANIFEST.txt",
    ..ISLAND
};
/// The set for the interface on the island where it is smaller.
pub const ISLAND: Set = Set {
    digits: "17",
    marker: "ARTSET-ISLAND.txt",
    manifest: "ARTSET-ISLAND-MANIFEST.txt",
    complete: true,
    // (Its units are square, as at 1600x1200: the texts fit as they do there.)
    font_height: 1200.0,
};

impl Set {
    /// The two digits as the game has them, a string of its own in a dword.
    pub fn digits(&self) -> u32 {
        let d = self.digits.as_bytes();
        u32::from(d[0]) | u32::from(d[1]) << 8
    }

    /// The name in this set of a piece of the set for slot 4, `*.i16`.
    fn file(&self, name: &str) -> String {
        format!("{}{}", name.strip_suffix("16").unwrap_or(name), self.digits)
    }
}

/// Above this many bytes the art read so far is dropped.
const CACHE_MAX: usize = 64 << 20;

/// The archives, opened when first read.
struct Archives<'a> {
    index: &'a Index,
    files: Vec<Option<File>>,
}

impl<'a> Archives<'a> {
    fn new(index: &'a Index) -> Self {
        Self {
            index,
            files: index.archives.iter().map(|_| None).collect(),
        }
    }

    /// The bytes of an entry, at most `max`; `None` if they cannot be read.
    fn read(&mut self, entry: &Entry, max: usize) -> Option<Vec<u8>> {
        let slot = self.files.get_mut(entry.archive)?;
        let file = match slot {
            Some(file) => file,
            None => slot.insert(File::open(&self.index.archives[entry.archive]).ok()?),
        };
        let len = max.min(entry.size as usize);
        file.seek(SeekFrom::Start(u64::from(entry.offset))).ok()?;
        hostfs::prefetch(file, entry.offset.into(), len as u64);
        let mut bytes = Vec::new();
        file.take(len as u64).read_to_end(&mut bytes).ok()?;
        (bytes.len() == len).then_some(bytes)
    }
}

/// The bytes of the art, kept while the set is made unless they grow large: a font may be drawn
/// from another.
struct Cache<'a> {
    archives: Archives<'a>,
    assets: &'a [Asset],
    kept: Vec<Option<Rc<[u8]>>>,
    size: usize,
}

impl Cache<'_> {
    fn get(&mut self, i: usize) -> Option<Rc<[u8]>> {
        if let Some(bytes) = &self.kept[i] {
            return Some(bytes.clone());
        }
        if self.size > CACHE_MAX {
            self.kept.fill(None);
            self.size = 0;
        }
        let entry = &self.assets[i].entry;
        let bytes: Rc<[u8]> = self.archives.read(entry, entry.size as usize)?.into();
        self.size += bytes.len();
        self.kept[i] = Some(bytes.clone());
        Some(bytes)
    }
}

/// The path of `rel` in `root`, each part of it found without regard to case if it is not there
/// as given. A part that is not there at all is kept as given.
fn find(root: &Path, rel: &Path) -> PathBuf {
    let mut path = root.to_path_buf();
    for part in rel {
        let mut next = path.join(part);
        if !next.exists() {
            let mut names = fs::read_dir(&path).into_iter().flatten().flatten();
            if let Some(found) = names.find(|e| e.file_name().eq_ignore_ascii_case(part)) {
                next = found.path();
            }
        }
        path = next;
    }
    path
}

/// Whether the set in `out` has this marker, whatever line ends follow it.
fn is_current(set: &Set, out: &Path, marker: &[u8]) -> bool {
    fs::read(out.join(set.marker)).is_ok_and(|have| {
        have.strip_prefix(marker)
            .is_some_and(|rest| rest.iter().all(|c| matches!(c, b'\n' | b'\r')))
    })
}

/// Removes the files of a set made earlier, and its marker.
fn remove_set(set: &Set, out: &Path, log: &impl Fn(&str)) {
    let Ok(manifest) = fs::read(out.join(set.manifest)) else {
        return;
    };
    // (What cannot be removed is not there or is written over.)
    for name in String::from_utf8_lossy(&manifest).lines() {
        if !name.is_empty() && !name.contains(['/', '\\']) {
            let _ = fs::remove_file(out.join(name));
        }
    }
    let _ = fs::remove_file(out.join(set.manifest));
    let _ = fs::remove_file(out.join(set.marker));
    log("art: the set for a chosen resolution is removed");
}

/// Makes a set. Returns how many files it has, `None` if it is not complete.
fn make_set(
    set: &Set,
    data: &Path,
    exe: &Path,
    out: &Path,
    (w, h): (u32, u32),
    log: &impl Fn(&str),
) -> Option<usize> {
    let font_scale = f64::from(h) / set.font_height;
    let Some(index) = Index::load(data) else {
        log(&format!("art: no archives in {}", data.display()));
        return None;
    };
    let Ok(exe) = hostfs::read(exe) else {
        log("art: cannot read the names of the art");
        return None;
    };
    let mut archives = Archives::new(&index);
    let names = artgen::harvest(&index, &exe, |entry, max| archives.read(entry, max));
    let assets = artgen::resolve(&index, &names);
    let kept = vec![None; assets.len()];
    let mut cache = Cache {
        archives,
        assets: &assets,
        kept,
        size: 0,
    };

    let mut manifest = File::create(out.join(set.manifest)).ok();
    let (mut made, mut failed) = (0, 0);
    for (i, asset) in assets.iter().enumerate() {
        let Some(bytes) = cache.get(i) else {
            failed += 1;
            continue;
        };
        let master = artgen::pick_master(&assets, i, font_scale, |j| cache.get(j))
            .and_then(|j| cache.get(j));
        let art =
            artgen::rescale_container(&bytes, asset.screen, (w, h), font_scale, master.as_deref());
        // (Whose other pieces are not made for the screen: the game's own set is under the same
        // names. This set has to be complete.)
        let art = match set.complete {
            true => art
                .or_else(|| artgen::rescale_animation(&bytes, asset.screen, (w, h)))
                .or_else(|| Some(bytes.to_vec())),
            false => art,
        };
        let Some(art) = art else { continue }; // not a container of sprites
        let name = set.file(&asset.name);
        if fs::write(out.join(&name), art).is_err() {
            failed += 1;
            continue;
        }
        made += 1;
        if let Some(manifest) = &mut manifest {
            let _ = writeln!(manifest, "{name}");
        }
    }

    // The marker last: an interrupted set is made again next time.
    if failed > 0 || made == 0 {
        log(&format!(
            "art: {made} written, {failed} failed; made again next time"
        ));
        return None;
    }
    let mut marker = artgen::marker_text(data, w, h);
    marker.push(b'\n');
    let _ = fs::write(out.join(set.marker), marker);
    Some(made)
}

/// Has the art for `w`x`h` in the user folder as this set, or none for 0x0. `exe` is the game's
/// program, in its folder. Returns whether the folder's files changed.
pub fn make(
    set: &Set,
    game_dir: &Path,
    user_dir: &Path,
    exe: &Path,
    (w, h): (u32, u32),
    log: impl Fn(&str),
) -> bool {
    let data = find(game_dir, Path::new("data"));
    let out = find(user_dir, Path::new("data"));
    if w == 0 || h == 0 {
        remove_set(set, &out, &log);
        return true;
    }
    // (If this fails, so does writing the set.)
    let _ = fs::create_dir(&out);
    if is_current(set, &out, &artgen::marker_text(&data, w, h)) {
        return false;
    }
    remove_set(set, &out, &log);
    log(&format!(
        "art: making the art for {w}x{h} from the game's archives"
    ));
    let start = ticks_ms();
    if let Some(made) = make_set(set, &data, &find(game_dir, exe), &out, (w, h), &log) {
        log(&format!(
            "art: {made} pieces of art in {} ms",
            ticks_ms() - start
        ));
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    /// An archive of one file.
    fn archive(name: &str, file: &[u8]) -> Vec<u8> {
        let mut d = Vec::new();
        for n in [1000, 1, artgen::name_hash(name), file.len() as u32, 0] {
            d.extend(u32::to_le_bytes(n));
        }
        d.push(0);
        d.extend(file);
        d
    }

    #[test]
    fn a_set_is_made_once_and_removed() {
        let root = std::env::temp_dir().join(format!("tropico-art-{}", std::process::id()));
        let (game, user) = (root.join("game"), root.join("user"));
        fs::create_dir_all(game.join("Data")).unwrap();
        fs::create_dir_all(&user).unwrap();
        let picture = artgen::tests::container(&[(0, 0, 2, 1, &[4, 2, 7, 9, 0xc0])]);
        fs::write(game.join("Data/px.PK2"), archive("TEST.I16", &picture)).unwrap();
        fs::write(game.join("Game.EXE"), b"\0test.imm\0").unwrap();

        let messages = RefCell::new(Vec::new());
        let run = |w, h| {
            let log = |m: &str| messages.borrow_mut().push(m.to_owned());
            make(&SCREEN, &game, &user, Path::new("game.exe"), (w, h), log);
            messages.take()
        };
        let read = |name: &str| fs::read(user.join("data").join(name));

        assert_eq!(run(3200, 1200).len(), 2);
        let size = fs::metadata(game.join("Data/px.PK2")).unwrap().len();
        let marker = format!("3200x1200\npx.PK2 {size}\nfonts uniform-master\n");
        assert_eq!(read(SCREEN.marker).unwrap(), marker.as_bytes());
        assert_eq!(read(SCREEN.manifest).unwrap(), b"test.i16\n");
        let wide = artgen::tests::container(&[(0, 0, 4, 1, &[6, 4, 7, 7, 9, 9, 0xc0])]);
        assert_eq!(read("test.i16").unwrap(), wide);

        assert!(run(3200, 1200).is_empty());
        assert_eq!(run(1600, 1200).len(), 3);
        assert_eq!(read("test.i16").unwrap(), picture);
        assert_eq!(run(0, 0).len(), 1);
        assert_eq!(fs::read_dir(user.join("data")).unwrap().count(), 0);
        fs::remove_dir_all(root).unwrap();
    }
}
