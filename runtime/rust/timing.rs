// SPDX-License-Identifier: MIT
//! Where the time goes, for the extended frame rate display: at any moment the running thread
//! is in one [`Part`], and the time passed is that part's. Guest threads run one at a time and
//! every change hands back what was before, so one clock serves all of them. Off, it costs a
//! load and a branch.

use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::sync::{Mutex, PoisonError};
use std::time::Instant;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Part {
    /// The translated code of the game.
    Game,
    /// The Windows and DirectX replacement, its drawing on the processor included.
    Windows,
    /// Handing a finished frame to the window: uploading and drawing it.
    Present,
    /// The graphics card's driver taking what is drawn, and the frame, the display's refresh
    /// waited for.
    Graphics,
    /// Sleeping: the frame limit, or the program's own waits.
    Wait,
}

pub const PARTS: usize = 5;

/// The books: the part in progress, since when, and each part's sum.
struct Books {
    on: AtomicBool,
    now: AtomicUsize,
    since: AtomicU64,
    total: [AtomicU64; PARTS],
}

impl Books {
    const fn new() -> Books {
        Books {
            on: AtomicBool::new(false),
            now: AtomicUsize::new(0),
            since: AtomicU64::new(0),
            total: [const { AtomicU64::new(0) }; PARTS],
        }
    }

    fn set_on(&self, on: bool, clock: impl FnOnce() -> u64) {
        if self.on.load(Relaxed) != on {
            self.since.store(clock(), Relaxed);
            self.total.iter().for_each(|t| t.store(0, Relaxed));
            self.on.store(on, Relaxed);
        }
    }

    /// The part is followed while off too: counting may start in the middle of a call.
    #[inline]
    fn enter(&self, part: usize, clock: impl FnOnce() -> u64) -> usize {
        let before = self.now.load(Relaxed);
        self.now.store(part, Relaxed);
        if self.on.load(Relaxed) {
            let now = clock();
            let passed = now.saturating_sub(self.since.swap(now, Relaxed));
            // Not `fetch_add`, which takes longer: the parts change on one thread at a time.
            let sum = self.total[before].load(Relaxed) + passed;
            self.total[before].store(sum, Relaxed);
        }
        before
    }

    fn take(&self) -> [u64; PARTS] {
        std::array::from_fn(|i| self.total[i].swap(0, Relaxed))
    }
}

static BOOKS: Books = Books::new();

/// The processor's own counter where there is one, of whatever rate. A game that draws in small
/// pieces makes some 100,000 calls a frame, each timed twice: with the system's clock the
/// display itself took milliseconds, and showed them as the Windows part.
#[inline]
fn ticks() -> u64 {
    #[cfg(target_arch = "x86_64")]
    // SAFETY: every x86-64 processor has it.
    return unsafe { std::arch::x86_64::_rdtsc() };
    #[cfg(target_arch = "aarch64")]
    {
        let t: u64;
        // SAFETY: the virtual counter, which the systems let programs read.
        unsafe { std::arch::asm!("mrs {}, cntvct_el0", out(reg) t, options(nomem, nostack)) };
        return t;
    }
    #[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
    return nanos();
}

fn nanos() -> u64 {
    static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_nanos() as u64
}

/// Both clocks when the sums were last taken: how long a tick is.
static TAKEN: Mutex<(u64, u64)> = Mutex::new((0, 0));

/// Count from now on, or stop.
pub fn set_on(on: bool) {
    BOOKS.set_on(on, || {
        let now = ticks();
        *TAKEN.lock().unwrap_or_else(PoisonError::into_inner) = (now, nanos());
        now
    });
}

/// Go on in `part`; what was before, to hand back to the next call.
#[inline]
pub fn enter(part: usize) -> usize {
    BOOKS.enter(part, ticks)
}

/// Run `f` as part of `part`.
#[inline]
pub fn within<R>(part: Part, f: impl FnOnce() -> R) -> R {
    let before = enter(part as usize);
    let r = f();
    enter(before);
    r
}

/// The nanoseconds in each part since the last call, in [`Part`]'s order.
pub fn take() -> [u64; PARTS] {
    let mut taken = TAKEN.lock().unwrap_or_else(PoisonError::into_inner);
    let now = (ticks(), nanos());
    let passed = (now.0.saturating_sub(taken.0), now.1.saturating_sub(taken.1));
    *taken = now;
    let tick = passed.1 as f64 / passed.0.max(1) as f64;
    BOOKS.take().map(|t| (t as f64 * tick) as u64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn time_goes_to_the_part_entered() {
        // Books of its own, and times given: other tests run the runtime beside this one.
        let books = Books::new();
        let at = |t: u64| move || t;
        // Counting starts inside a call.
        let before = books.enter(Part::Windows as usize, at(0));
        books.set_on(true, at(10));
        books.enter(before, at(15));
        let game = books.enter(Part::Windows as usize, at(35));
        let windows = books.enter(Part::Wait as usize, at(36));
        books.enter(windows, at(46));
        books.enter(game, at(49));
        let spent = books.take();
        assert_eq!(spent[Part::Game as usize], 20);
        assert_eq!(spent[Part::Windows as usize], 5 + 1 + 3);
        assert_eq!(spent[Part::Wait as usize], 10);
        assert_eq!(books.take(), [0; PARTS]);
    }
}
