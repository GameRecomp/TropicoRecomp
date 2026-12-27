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

const MARKER: &str = "ARTSET-MODE.txt";
const MANIFEST: &str = "ARTSET-MANIFEST.txt";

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
fn is_current(out: &Path, marker: &[u8]) -> bool {
    fs::read(out.join(MARKER)).is_ok_and(|have| {
        have.strip_prefix(marker)
            .is_some_and(|rest| rest.iter().all(|c| matches!(c, b'\n' | b'\r')))
    })
}

/// Removes the files of a set made earlier, and its marker.
fn remove_set(out: &Path, log: &impl Fn(&str)) {
    let Ok(manifest) = fs::read(out.join(MANIFEST)) else {
        return;
    };
    // (What cannot be removed is not there or is written over.)
    for name in String::from_utf8_lossy(&manifest).lines() {
        if !name.is_empty() && !name.contains(['/', '\\']) {
            let _ = fs::remove_file(out.join(name));
        }
    }
    let _ = fs::remove_file(out.join(MANIFEST));
    let _ = fs::remove_file(out.join(MARKER));
    log("art: the set for a chosen resolution is removed");
}

/// Makes a set. Returns how many files it has, `None` if it is not complete.
fn make_set(
    data: &Path,
    exe: &Path,
    out: &Path,
    (w, h): (u32, u32),
    log: &impl Fn(&str),
) -> Option<usize> {
    let font_scale = f64::from(h) / 1080.0;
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

    let mut manifest = File::create(out.join(MANIFEST)).ok();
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
        let Some(art) = art else { continue }; // not a container of sprites
        if fs::write(out.join(&asset.name), art).is_err() {
            failed += 1;
            continue;
        }
        made += 1;
        if let Some(manifest) = &mut manifest {
            let _ = writeln!(manifest, "{}", asset.name);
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
    let _ = fs::write(out.join(MARKER), marker);
    Some(made)
}

/// Has the art for `w`x`h` in the user folder, or none for 0x0. `exe` is the game's program, in
/// its folder.
pub fn make(game_dir: &Path, user_dir: &Path, exe: &Path, w: u32, h: u32, log: impl Fn(&str)) {
    let data = find(game_dir, Path::new("data"));
    let out = find(user_dir, Path::new("data"));
    if w == 0 || h == 0 {
        remove_set(&out, &log);
        return;
    }
    // (If this fails, so does writing the set.)
    let _ = fs::create_dir(&out);
    if is_current(&out, &artgen::marker_text(&data, w, h)) {
        return;
    }
    remove_set(&out, &log);
    log(&format!(
        "art: making the art for {w}x{h} from the game's archives"
    ));
    let start = ticks_ms();
    if let Some(made) = make_set(&data, &find(game_dir, exe), &out, (w, h), &log) {
        log(&format!(
            "art: {made} pieces of art in {} ms",
            ticks_ms() - start
        ));
    }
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
            make(&game, &user, Path::new("game.exe"), w, h, log);
            messages.take()
        };
        let read = |name: &str| fs::read(user.join("data").join(name));

        assert_eq!(run(3200, 1200).len(), 2);
        let size = fs::metadata(game.join("Data/px.PK2")).unwrap().len();
        let marker = format!("3200x1200\npx.PK2 {size}\nfonts uniform-master\n");
        assert_eq!(read(MARKER).unwrap(), marker.as_bytes());
        assert_eq!(read(MANIFEST).unwrap(), b"test.i16\n");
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
