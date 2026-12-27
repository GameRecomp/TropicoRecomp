// SPDX-License-Identifier: MIT
//! The texts the patches show in the game, in the language of the game's own texts, and that
//! language in the window's title.
//!
//! Every release of Tropico 2 has its texts in Data/text.{} (plain text in the game's character
//! set), and the program keeps no number for their language. So the language is the one whose
//! most common short words ("the", "der", "les", ...) that file holds most often.
//!
//! To add a text: a name in `Text` and its row in `texts`, one column per language. To add a
//! language: a row in `LANGUAGES` and a column in `texts`.

use rc_hle::api::{Global, bytes, game_dir, vm};
use rc_runtime::hostfs;

/// The texts.
#[derive(Clone, Copy)]
pub enum Text {
    /// The title of the filter's choice, on the graphics page.
    Filter,
    /// Its buttons.
    Nearest,
    Linear,
    /// Their texts in the status line.
    NearestHint,
    LinearHint,
    /// The title of the scale's slider (that was the resolution's).
    Scale,
    ScaleHint,
    /// The graphics page's box that was "Reduced Graphics Shifting".
    NoEdgeScroll,
    NoEdgeScrollHint,
}

const TEXTS: usize = Text::NoEdgeScrollHint as usize + 1;

struct Language {
    /// Its own name, for the title.
    name: &'static str,
    /// Common words, with the spaces around them.
    words: [&'static str; 4],
}

const LANGUAGES: [Language; 5] = [
    Language {
        name: "English",
        words: [" the ", " and ", " you ", " of "],
    },
    Language {
        name: "Deutsch",
        words: [" der ", " die ", " und ", " nicht "],
    },
    Language {
        name: "Español",
        words: [" los ", " las ", " que ", " del "],
    },
    Language {
        name: "Français",
        words: [" les ", " des ", " est ", " vous "],
    },
    Language {
        name: "Italiano",
        words: [" della ", " che ", " per ", " non "],
    },
];

/// A text in every language, in the order of `LANGUAGES`. The two lines of a text for the
/// status line are parted by '*'.
fn texts(text: Text) -> [&'static str; LANGUAGES.len()] {
    match text {
        Text::Filter => [
            "Scaling:",
            "Skalierung:",
            "Escalado:",
            "Mise à l'échelle :",
            "Scalatura:",
        ],
        Text::Nearest => ["Nearest", "Nächster", "Vecino", "Plus proche", "Più vicino"],
        Text::Linear => ["Linear", "Linear", "Lineal", "Linéaire", "Lineare"],
        Text::NearestHint => [
            "The game screen is scaled to the window by whole pixels.*\
             Sharp, but uneven at a scale such as 1.5x.",
            "Der Spielbildschirm wird mit ganzen Pixeln auf das Fenster skaliert.*\
             Scharf, aber ungleichmäßig bei einer Skalierung wie 1,5x.",
            "La pantalla de juego se escala a la ventana por píxeles enteros.*\
             Nítida, pero desigual con una escala como 1,5x.",
            "L'écran de jeu est mis à l'échelle de la fenêtre par pixels entiers.*\
             Net, mais inégal à une échelle comme 1,5x.",
            "La schermata di gioco è scalata alla finestra per pixel interi.*\
             Nitida, ma irregolare con una scala come 1,5x.",
        ],
        Text::LinearHint => [
            "The game screen is scaled to the window smoothly.*\
             Even at any scale, but softer.",
            "Der Spielbildschirm wird weich auf das Fenster skaliert.*\
             Gleichmäßig bei jeder Skalierung, aber weicher.",
            "La pantalla de juego se escala a la ventana de forma suave.*\
             Uniforme con cualquier escala, pero más suave.",
            "L'écran de jeu est mis à l'échelle de la fenêtre en douceur.*\
             Régulier à toute échelle, mais plus doux.",
            "La schermata di gioco è scalata alla finestra in modo morbido.*\
             Uniforme a ogni scala, ma più morbida.",
        ],
        Text::Scale => ["Scale", "Skalierung", "Escala", "Échelle", "Scala"],
        Text::ScaleHint => [
            "The game screen is the window's size divided by the scale.*\
             The interface takes the largest size that fits it.",
            "Der Spielbildschirm ist die Fenstergröße geteilt durch die Skalierung.*\
             Die Oberfläche nimmt die größte Größe, die hineinpasst.",
            "La pantalla de juego es el tamaño de la ventana dividido por la escala.*\
             La interfaz toma el mayor tamaño que cabe en ella.",
            "L'écran de jeu est la taille de la fenêtre divisée par l'échelle.*\
             L'interface prend la plus grande taille qui y tient.",
            "La schermata di gioco è la dimensione della finestra divisa per la scala.*\
             L'interfaccia prende la dimensione più grande che vi entra.",
        ],
        Text::NoEdgeScroll => [
            "No Edge Scrolling",
            "Kein Rand-Scrollen",
            "Sin desplazamiento en bordes",
            "Pas de défilement aux bords",
            "Nessuno scorrimento ai bordi",
        ],
        Text::NoEdgeScrollHint => [
            "The map does not scroll when the mouse is at the edge of the screen.*\
             Dragging it always scrolls it; with a touch screen the edge is off anyway.",
            "Die Karte scrollt nicht, wenn die Maus am Bildschirmrand ist.*\
             Ziehen verschiebt sie immer; mit dem Finger ist der Rand ohnehin aus.",
            "El mapa no se desplaza con el ratón en el borde de la pantalla.*\
             Arrastrarlo siempre lo desplaza; en pantalla táctil el borde está desactivado.",
            "La carte ne défile pas quand la souris est au bord de l'écran.*\
             La faire glisser la déplace toujours\u{a0}; au doigt, le bord est désactivé.",
            "La mappa non scorre quando il mouse è sul bordo dello schermo.*\
             Trascinarla la sposta sempre; al tocco il bordo è comunque disattivato.",
        ],
    }
}

/// The language of the game's texts, by its place in `LANGUAGES`; English for one this project
/// has no texts in.
static LANGUAGE: Global<usize> = Global::new(0);

/// The texts in guest memory, each made when first shown.
static MADE: Global<[u32; TEXTS]> = Global::new([0; TEXTS]);

/// The bytes of a text in the game's character set, Windows-1252, where the letters used here
/// have their Unicode numbers.
fn encode(text: &str) -> Vec<u8> {
    text.chars()
        .map(|ch| u8::try_from(ch).unwrap_or(b'?'))
        .collect()
}

/// A string of the game's in guest memory, for good; 0 if there is no room.
pub fn guest_string(text: &str) -> u32 {
    let mut data = encode(text);
    data.push(0);
    let at = vm::heap_alloc(0, data.len() as u32, false);
    if at != 0 {
        bytes(at, data.len()).copy_from_slice(&data);
    }
    at
}

/// A text in the game's language, in guest memory; 0 if there is no room.
pub fn guest_text(text: Text) -> u32 {
    let made = &mut MADE.get()[text as usize];
    if *made == 0 {
        *made = guest_string(texts(text)[*LANGUAGE.get()]);
    }
    *made
}

/// The language whose words `text` holds most often, if it holds any.
fn language_of(text: &[u8]) -> Option<usize> {
    let mut count = [0u32; LANGUAGES.len()];
    // Every word starts with a space.
    for at in (0..text.len()).filter(|&i| text[i] == b' ') {
        for (n, l) in count.iter_mut().zip(&LANGUAGES) {
            let here = |w: &&str| text[at..].starts_with(w.as_bytes());
            *n += l.words.iter().filter(|w| here(w)).count() as u32;
        }
    }
    let most = *count.iter().max()?;
    count.iter().position(|&n| n == most && n > 0)
}

/// Find the language, and put it in the window's title.
pub fn init() {
    let text = game_dir()
        .and_then(|dir| hostfs::resolve(dir, b"Data/text.{}", false))
        .and_then(|path| hostfs::read(&hostfs::path(&path)).ok());
    let Some(found) = text.as_deref().and_then(language_of) else {
        eprintln!("texts: the game's texts were not found");
        return;
    };
    *LANGUAGE.get() = found;
    let name = LANGUAGES[found].name;
    eprintln!("texts: the game's texts are in {name}");
    let (version, revision) = (env!("CARGO_PKG_VERSION"), env!("RC_GIT_HASH"));
    rc_platform::title_suffix(&format!(" {version} ({revision}, {name})"));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_language_with_most_of_its_words() {
        assert_eq!(language_of(b"los barcos que las islas"), Some(2));
        assert_eq!(language_of(b"an island of the king and you know"), Some(0));
        assert_eq!(language_of(b"640x480"), None);
    }

    #[test]
    fn texts_fit_the_character_set() {
        for i in 0..LANGUAGES.len() {
            for text in [
                Text::Filter,
                Text::Nearest,
                Text::NearestHint,
                Text::LinearHint,
                Text::Scale,
                Text::ScaleHint,
                Text::NoEdgeScroll,
                Text::NoEdgeScrollHint,
            ] {
                assert!(!encode(texts(text)[i]).contains(&b'?'));
            }
        }
        assert_eq!(encode("Nächster"), b"N\xe4chster");
    }
}
