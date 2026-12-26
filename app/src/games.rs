// SPDX-License-Identifier: MIT
//! The two games: what the program knows of each beyond its manifest.

use crate::patches;

pub struct Game {
    pub id: &'static str,
    pub title: &'static str,
    /// The main executable's names; the first of them an install has is run.
    pub executables: &'static [&'static str],
    /// Where the program believes it is installed.
    pub guest_dir: &'static str,
    /// Sets up the game's patches, before its executable is loaded.
    pub patches: fn(),
    /// The changes to its data, once that is in guest memory.
    pub loaded: fn(),
    /// The films at its start, which it goes on without.
    pub intro: &'static [&'static str],
    /// 256 x 256 pixels, straight-alpha RGBA.
    pub icon: &'static [u8],
}

macro_rules! icon {
    ($id:literal) => {
        include_bytes!(concat!(env!("OUT_DIR"), "/", $id, ".rgba"))
    };
}

pub const GAMES: [Game; 2] = [
    Game {
        id: "tropico1",
        title: "Tropico",
        executables: &["Tropico.EXE"],
        guest_dir: "C:\\Tropico",
        patches: patches::tropico1::register,
        loaded: patches::tropico1::loaded,
        intro: &["movies/preintro.bik", "movies/intro_01.bik"],
        icon: icon!("tropico1"),
    },
    Game {
        id: "tropico2",
        title: "Tropico 2: Pirate Cove",
        executables: &["Tropico2.exe"],
        guest_dir: "C:\\Tropico2",
        patches: patches::tropico2::register,
        loaded: patches::tropico2::loaded,
        intro: &["movies/intro.bik"],
        icon: icon!("tropico2"),
    },
];

pub fn by_id(id: &str) -> Option<&'static Game> {
    GAMES.iter().find(|g| g.id == id)
}
