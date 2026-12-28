// SPDX-License-Identifier: MIT
//! Messages and fatal errors: there is one fatal hook.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};

static HOOK: Mutex<Option<fn(&str)>> = Mutex::new(None);

/// Called once with the message before the program dies of a fatal error.
pub fn set_fatal_hook(hook: fn(&str)) {
    *HOOK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(hook);
}

/// Where a crash is written down, and what stands above it.
static CRASH: OnceLock<(PathBuf, String)> = OnceLock::new();
/// What the program last said with [`event`].
static EVENTS: Mutex<Vec<String>> = Mutex::new(Vec::new());
const EVENTS_KEPT: usize = 12;

/// Crashes and fatal errors of this run go to `file` as well, under `title`: most players see no
/// console.
pub fn set_crash_file(file: PathBuf, title: String) {
    let _ = CRASH.set((file, title));
    let before = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        before(info);
        crashed(&info.to_string());
    }));
}

/// Something said on the console that helps to understand a crash soon after.
pub fn event(message: &str) {
    eprintln!("{message}");
    if let Ok(mut events) = EVENTS.try_lock() {
        if events.len() == EVENTS_KEPT {
            events.remove(0);
        }
        events.push(message.to_string());
    }
}

/// Writes the program's (first) crash down. It may be in any state: what is most likely to work
/// comes first.
pub fn crashed(message: &str) {
    static WRITTEN: AtomicBool = AtomicBool::new(false);
    let Some((path, title)) = CRASH.get() else {
        return;
    };
    if WRITTEN.swap(true, Relaxed) {
        return;
    }
    let events = EVENTS.try_lock().map(|e| e.join("\n")).unwrap_or_default();
    let system = (std::env::consts::OS, std::env::consts::ARCH);
    let text = format!(
        "{title}, {} {}\n{message}\n\n{events}\n",
        system.0, system.1
    );
    let _ = std::fs::write(path, &text);
    let trace = std::backtrace::Backtrace::force_capture();
    let _ = std::fs::write(path, format!("{text}\n{trace}\n"));
}

pub fn fatal(message: &str) -> ! {
    eprintln!("fatal: {message}");
    crashed(message);
    // Once only: the hook itself might fail fatally.
    let hook = HOOK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .take();
    if let Some(hook) = hook {
        hook(message);
    }
    std::process::abort()
}

/// Whether `RC_TRACE` (a comma-separated list) names `what`.
pub fn trace(what: &std::ffi::CStr) -> bool {
    static LIST: OnceLock<String> = OnceLock::new();
    let list = LIST.get_or_init(|| std::env::var("RC_TRACE").unwrap_or_default());
    let what = what.to_bytes();
    !list.is_empty() && list.split(',').any(|w| w.as_bytes() == what)
}
