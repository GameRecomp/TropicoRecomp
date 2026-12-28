// SPDX-License-Identifier: MIT
//! Running a game: the install's executable, its native code, the window and the settings, and
//! the runtime.

use std::ffi::{CString, c_char};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use rc_runtime::imports;
#[cfg(not(target_os = "emscripten"))]
use rc_runtime::native;
use rc_runtime::process::{self, Config};

use crate::games::{self, Game};
use crate::{code, library};
use rc_convert::language;

pub struct Run {
    pub dir: PathBuf,
    /// Another program of the install.
    pub exe: Option<String>,
    /// Where the game writes saves and settings.
    pub user_dir: Option<PathBuf>,
    /// The game's own command line.
    pub args: String,
}

static GAME: OnceLock<&'static Game> = OnceLock::new();
/// " <version> (<revision>, <language>)", for the window's title after the game's.
static SUFFIX: OnceLock<String> = OnceLock::new();

/// The language of an install: GOG's `goggame-*.info` says it, else the variant ("gog-de").
pub fn install_language(dir: &Path, variant: &str) -> Option<&'static str> {
    let said = library::info_file(dir).and_then(|info| language::code_in(&info));
    said.map_or_else(|| language::name_of(variant), language::name_of)
}

unsafe extern "C" fn setup() {
    let Some(game) = GAME.get() else {
        return;
    };
    if !rc_platform::init(game.title) {
        rc_runtime::log::fatal("no display");
    }
    let suffix = SUFFIX.get().map_or("", String::as_str);
    rc_platform::title_suffix(suffix);
    rc_platform::window_icon(game.icon, 256);
    eprintln!("title: {}{suffix}", game.title);
    rc_hle::rc_hle_all();
    if rc_platform::display_get().skip_intro {
        rc_hle::kernel32::file::hide(game.intro);
    }
    (game.patches)();
}

unsafe extern "C" fn loaded() {
    if let Some(game) = GAME.get() {
        (game.loaded)();
    }
}

fn show_fatal(message: &str) {
    let title = GAME.get().map_or("Tropico", |g| g.title);
    rc_platform::host::message_error(title, message);
}

fn leak(s: impl Into<Vec<u8>>) -> *const c_char {
    CString::new(s).unwrap_or_default().into_raw()
}

/// The code prepared with the program.
#[cfg(not(any(target_os = "emscripten", target_os = "ios")))]
fn bundled_code() -> Option<PathBuf> {
    library::bundle().map(|b| b.join("code"))
}

/// Translate every program of an install into `cache`, so that playing it needs no waiting.
#[cfg(not(target_os = "emscripten"))]
pub fn prepare(dir: &Path, cache: &Path) -> Result<(), String> {
    let id = code::identify(dir)?;
    let game = games::by_id(&id.manifest.game.id).ok_or("a game the program does not know")?;
    let main = executable(game, dir, None)?;
    let mut programs = vec![main.clone()];
    programs.extend(
        rc_convert::code::PROGRAMS
            .iter()
            .filter(|n| !n.eq_ignore_ascii_case(&main) && code::install_file(dir, n).is_some())
            .map(|n| n.to_string()),
    );
    for exe in programs {
        // A program of the folder that is not a known build is not translated.
        if let Err(e) = code::native(dir, &id, &exe, cache, None) {
            eprintln!("{e}");
        }
    }
    Ok(())
}

/// The executable to run: the one asked for, else the game's first the install has.
fn executable(game: &Game, dir: &Path, asked: Option<&str>) -> Result<String, String> {
    let names = match asked {
        Some(name) => vec![name],
        None => game.executables.to_vec(),
    };
    names
        .iter()
        .find(|n| code::install_file(dir, n).is_some())
        .map(|n| n.to_string())
        .ok_or_else(|| format!("{} not found in {}", names[0], dir.display()))
}

/// Run an install; returns only if it cannot be started, or with its exit code.
pub fn run(run: Run) -> Result<i32, String> {
    let id = code::identify(&run.dir)?;
    let game = games::by_id(&id.manifest.game.id).ok_or("a game the program does not know")?;
    let exe = executable(game, &run.dir, run.exe.as_deref())?;
    // iOS runs no code made on the device: it is in the program.
    // SAFETY: a section of the program's own code.
    #[cfg(target_os = "ios")]
    unsafe {
        native::load_in_place(code::in_program(&run.dir, &id, &exe)?)?
    };
    // In a browser the page has linked the game's code in already.
    #[cfg(not(any(target_os = "emscripten", target_os = "ios")))]
    native::load(
        &code::native(
            &run.dir,
            &id,
            &exe,
            &library::code_cache(),
            bundled_code().as_deref(),
        )?,
        0,
    )?;
    let language = install_language(&run.dir, &id.variant);
    let code = library::info_file(&run.dir)
        .and_then(|info| language::code_in(&info))
        .or_else(|| id.variant.rsplit('-').next())
        .unwrap_or("en");
    rc_platform::ui::speak(code);
    let _ = GAME.set(game);
    let version = env!("CARGO_PKG_VERSION");
    let hash = env!("RC_GIT_HASH");
    let _ = SUFFIX.set(match language {
        Some(l) => format!(" {version} ({hash}, {l})"),
        None => format!(" {version} ({hash})"),
    });
    // The settings are the program's, unless the run has a folder of its own.
    let settings_dir = run.user_dir.clone().unwrap_or_else(library::home);
    let user_dir = run
        .user_dir
        .or_else(|| rc_platform::host::user_dir("tropicorecomp", game.id))
        .unwrap_or_else(|| PathBuf::from("user"));
    std::fs::create_dir_all(&user_dir).map_err(|e| format!("{}: {e}", user_dir.display()))?;
    // How the game is shown and what resolution it plays at.
    std::fs::create_dir_all(&settings_dir)
        .map_err(|e| format!("{}: {e}", settings_dir.display()))?;
    rc_platform::settings::display_load(Some(&settings_dir));
    rc_runtime::log::set_fatal_hook(show_fatal);
    let suffix = SUFFIX.get().map_or("", |s| s);
    let title = format!("{}{suffix}", game.title);
    rc_runtime::log::set_crash_file(settings_dir.join("crash.log"), title);
    let bytes = |p: &Path| p.as_os_str().as_encoded_bytes().to_vec();
    let config = Box::leak(Box::new(Config {
        id: leak(game.id),
        game_dir: leak(bytes(&run.dir)),
        user_dir: leak(bytes(&user_dir)),
        exe: leak(exe),
        guest_dir: leak(game.guest_dir),
        args: leak(run.args),
        setup: Some(setup),
        loaded: Some(loaded),
        lifted: std::ptr::null(),
        nlifted: 0,
    }));
    // SAFETY: the configuration and its strings live as long as the process.
    Ok(unsafe { process::run(config) })
}

/// Every import of the executable, per DLL, implemented or not.
pub fn check(dir: &Path, asked: Option<&str>) -> Result<(), String> {
    let id = code::identify(dir)?;
    let game = games::by_id(&id.manifest.game.id).ok_or("a game the program does not know")?;
    let exe = executable(game, dir, asked)?;
    let data = code::read(dir, &exe).ok_or_else(|| format!("cannot read {exe}"))?;
    let pe = rc_pe::parse(&data).map_err(|e| format!("{exe}: {e}"))?;
    rc_hle::rc_hle_all();
    let trace = rc_runtime::log::trace(c"check");
    let (mut total, mut done) = (0, 0);
    for dll in &pe.imports {
        let mut have = 0;
        for f in &dll.functions {
            let name = match &f.name {
                rc_pe::ImportName::Name { name, .. } => name.clone(),
                rc_pe::ImportName::Ordinal(o) => format!("#{o}"),
            };
            if imports::implemented(&dll.dll, &name) {
                have += 1;
            } else if trace {
                println!("  missing {}!{name}", dll.dll);
            }
        }
        println!(
            "  {:<20} {:4} imported, {have:4} implemented",
            dll.dll,
            dll.functions.len()
        );
        total += dll.functions.len();
        done += have;
    }
    println!(
        "{exe}: {total} imports, {done} implemented, {} missing (RC_TRACE=check lists them)",
        total - done
    );
    Ok(())
}
