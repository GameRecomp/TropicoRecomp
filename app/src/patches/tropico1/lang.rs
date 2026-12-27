// SPDX-License-Identifier: MIT
//! The texts the patches show in the game, in the language of the game's own texts, and that
//! language in the window's title (see docs/notes/tropico1-texts.md).
//!
//! The game reads its texts from data2's Tropico.lng (or from the folder data2\overridelanguage
//! names); every release has its own. Once they are loaded, the game tells which language they
//! are in by the start of text 406 ("The threat of a military coup...") and keeps the answer at
//! `GAME_LANGUAGE`: 0 English, 1 German, 2 French, 3 Italian, 4 Spanish, 5 Portuguese, 6 none of
//! them, 7 a release whose text 2702 is "128". Every way through that ends at `LANGUAGE_KNOWN`,
//! a patch point. Its own texts in German (two settings of its options page) are chosen by the
//! same number.
//!
//! To add a text: a name in [`Text`] and a row in [`TEXTS`], one column per language. To add a
//! language: a name in [`Lang`], the game's number for it in [`lang`], and a column in
//! [`TEXTS`].

use rc_hle::api::Global;
use rc_runtime::cpu::Cpu;
use rc_runtime::dispatch::on_point;
use rc_runtime::mem::ld32;

const GAME_LANGUAGE: u32 = 0x0061_3074;
const LANGUAGE_KNOWN: u32 = 0x004f_1e9c;

/// The languages this project has texts in.
#[derive(Clone, Copy)]
pub enum Lang {
    En,
    De,
    Es,
    Fr,
    It,
}

pub const LANGS: usize = 5;

#[derive(Clone, Copy)]
pub enum Text {
    /// The options page's check box, and its tooltip.
    NoEdgeScroll,
    NoEdgeScrollTip,
    /// The box that opens the settings menu, and its tooltip.
    RecompOptions,
    RecompOptionsTip,
}

pub const TEXT_COUNT: usize = 4;

/// Each language of the game by its own name (for the title), by the game's number.
const TITLES: [&str; 6] = [
    "English",
    "Deutsch",
    "Français",
    "Italiano",
    "Español",
    "Português",
];

/// Windows-1252; a row per text, a column per language (en, de, es, fr, it).
const TEXTS: [[&[u8]; LANGS]; TEXT_COUNT] = [
    [
        b"No edge scrolling",
        b"Kein Rand-Scrollen",
        b"Sin desplazamiento en bordes",
        b"Pas de d\xe9filement aux bords",
        b"Nessuno scorrimento ai bordi",
    ],
    [
        b"The map does not scroll when the mouse is at the edge of the screen. It always scrolls \
          by dragging it; with a touch screen, edge scrolling is off anyway.",
        b"Die Karte scrollt nicht, wenn die Maus am Bildschirmrand ist. Ziehen verschiebt sie \
          immer; bei Bedienung mit dem Finger ist das Scrollen am Rand ohnehin aus.",
        b"El mapa no se desplaza cuando el rat\xf3n est\xe1 en el borde de la pantalla. Siempre \
          se puede arrastrar; con una pantalla t\xe1ctil, el desplazamiento en los bordes \
          est\xe1 desactivado.",
        b"La carte ne d\xe9file pas quand la souris est au bord de l'\xe9cran. On peut toujours \
          la faire glisser\xa0; sur un \xe9cran tactile, le d\xe9filement aux bords est \
          d\xe9sactiv\xe9.",
        b"La mappa non scorre quando il mouse \xe8 sul bordo dello schermo. Si pu\xf2 sempre \
          trascinarla; con uno schermo tattile, lo scorrimento ai bordi \xe8 disattivato.",
    ],
    [
        b"Recomp Options",
        b"Recomp-Optionen",
        b"Opciones de Recomp",
        b"Options Recomp",
        b"Opzioni Recomp",
    ],
    [
        b"Opens the settings menu, with the resolution, full screen and more.",
        b"\xd6ffnet das Einstellungsmen\xfc mit Aufl\xf6sung, Vollbild und mehr.",
        b"Abre el men\xfa de ajustes, con la resoluci\xf3n, la pantalla completa y m\xe1s.",
        b"Ouvre le menu des r\xe9glages\xa0: r\xe9solution, plein \xe9cran et plus.",
        b"Apre il menu delle impostazioni: risoluzione, schermo intero e altro.",
    ],
];

/// The game has found its language.
static KNOWN: Global<bool> = Global::new(false);

/// The language of the game's texts, as the game itself found it from them; English for one this
/// project has no texts in (and until the game has loaded its texts).
pub fn lang() -> Lang {
    if !*KNOWN.get() {
        return Lang::En;
    }
    match ld32(GAME_LANGUAGE) {
        1 => Lang::De,
        2 => Lang::Fr,
        3 => Lang::It,
        4 => Lang::Es,
        _ => Lang::En,
    }
}

/// A text in that language, in the game's character set (Windows-1252).
pub fn tr(t: Text) -> &'static [u8] {
    TEXTS[t as usize][lang() as usize]
}

/// The title has the install's language until now; what the game reads may be another
/// (data2\overridelanguage).
unsafe extern "C" fn language_known(_: *mut Cpu) {
    *KNOWN.get() = true;
    let build = concat!(env!("CARGO_PKG_VERSION"), " (", env!("RC_GIT_HASH"));
    let number = ld32(GAME_LANGUAGE);
    let suffix = match TITLES.get(number as usize) {
        Some(name) => {
            eprintln!("texts: the game's texts are in {name}");
            format!(" {build}, {name})")
        }
        None => {
            eprintln!("texts: the game's texts are in a language it does not name ({number})");
            format!(" {build})")
        }
    };
    rc_platform::title_suffix(&suffix);
}

pub fn register() {
    on_point(LANGUAGE_KNOWN, language_known);
}
