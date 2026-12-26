// SPDX-License-Identifier: MIT
//! Code discovery on the games' lifted binaries, unpacked in `orig/t1/app` and `orig/t2/app`
//! (not available in CI): `cargo test --release -p rc-cli -- --ignored`.
//!
//! With the manifest's hints next to every byte of the code sections is classified, no jump
//! table is left empty, what discovery found agrees with the base relocations where there are
//! any, and the patches find the functions and instructions they name.

use std::path::Path;

use rc_convert::lift;
use rc_manifest::Treatment;

#[test]
#[ignore = "needs the unpacked games in orig/"]
fn the_games_binaries_are_discovered() {
    let repo = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../.."));
    let ms = lift::manifests().expect("manifests");
    let mut checked = 0;
    for (m, folder) in ms.iter().zip(["orig/t1/app", "orig/t2/app"]) {
        let lifted = m.binaries.iter().filter(|b| b.treatment == Treatment::Lift);
        for b in lifted {
            let path = repo.join(folder).join(&b.name);
            let Ok(data) = std::fs::read(&path) else {
                eprintln!("skip {}", path.display());
                continue;
            };
            let what = format!("{}/{}", m.game.id, b.name);
            let known = lift::find(&ms, &b.sha256, &|g| g == m.game.id);
            assert!(known.is_some(), "{what}: another build");
            let l = lift::load(&data, &b.name, known, None, true).expect("discovered");
            let (unknown, size) = l.map.coverage.iter().fold((0, 0), |(u, s), c| {
                (u + u64::from(c.unknown), s + u64::from(c.size))
            });
            assert!(unknown * 100 < size, "{what}: {unknown} unknown bytes");
            assert!(
                l.map.jump_tables.iter().all(|t| !t.targets.is_empty()),
                "{what}: empty jump table"
            );
            if let Some(r) = &l.map.reloc_check {
                assert!(r.bad_sites.is_empty(), "{what}: {:?}", r.bad_sites);
            }
            let mut functions = lift::lift_map(&l).functions;
            lift::apply_patches(&mut functions, &b.patch).expect("patched");
            checked += 1;
        }
    }
    assert!(checked > 0, "nothing unpacked in orig/");
}
