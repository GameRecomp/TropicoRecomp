// SPDX-License-Identifier: MIT
//! Work on all cores: worker threads wait for a job, and the caller works on it too. Each run
//! takes the next index until none is left. In a browser it is one after the other.

/// Work of `count` runs, each given its index.
pub type Work<'a> = &'a (dyn Fn(usize) + Sync);

#[cfg(target_os = "emscripten")]
mod threads {
    use super::Work;

    pub fn workers() -> usize {
        1
    }

    pub fn run(count: usize, _most: usize, work: Work) {
        (0..count).for_each(work);
    }
}

#[cfg(not(target_os = "emscripten"))]
mod threads {
    use super::Work;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Condvar, Mutex, OnceLock, PoisonError};

    const MOST: usize = 16;

    /// The caller's work with its lifetime taken off: `run` returns only once every worker that
    /// took a ticket is done with it.
    #[derive(Clone, Copy)]
    struct Job {
        work: Work<'static>,
        count: usize,
    }

    #[derive(Default)]
    struct State {
        job: Option<Job>,
        /// Workers that may still join the job, and those of the job not yet done.
        tickets: usize,
        running: usize,
    }

    #[derive(Default)]
    struct Pool {
        state: Mutex<State>,
        start: Condvar,
        done: Condvar,
        next: AtomicUsize,
        /// One job at a time.
        turn: Mutex<()>,
    }

    impl Pool {
        fn work_on(&self, job: Job) {
            loop {
                let i = self.next.fetch_add(1, Ordering::Relaxed);
                if i >= job.count {
                    return;
                }
                (job.work)(i);
            }
        }

        fn worker(&self) {
            let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            loop {
                if let (Some(job), true) = (state.job, state.tickets > 0) {
                    state.tickets -= 1;
                    drop(state);
                    self.work_on(job);
                    state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
                    state.running -= 1;
                    if state.running == 0 {
                        self.done.notify_one();
                    }
                } else {
                    state = self
                        .start
                        .wait(state)
                        .unwrap_or_else(PoisonError::into_inner);
                }
            }
        }
    }

    /// The pool, and its workers besides the caller.
    fn pool() -> &'static (Arc<Pool>, usize) {
        static POOL: OnceLock<(Arc<Pool>, usize)> = OnceLock::new();
        POOL.get_or_init(|| {
            let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
            let pool = Arc::new(Pool::default());
            let started = (1..cores.min(MOST + 1))
                .map_while(|_| {
                    let pool = pool.clone();
                    std::thread::Builder::new()
                        .name("rc-worker".into())
                        .spawn(move || pool.worker())
                        .ok()
                })
                .count();
            (pool, started)
        })
    }

    pub fn workers() -> usize {
        pool().1 + 1
    }

    /// On so many threads at most, the caller's too.
    pub fn run(count: usize, most: usize, work: Work) {
        let (pool, started) = pool();
        let helpers = (*started).min(count.min(most).saturating_sub(1));
        if helpers == 0 {
            return (0..count).for_each(work);
        }
        let _turn = pool.turn.lock().unwrap_or_else(PoisonError::into_inner);
        // SAFETY: only the lifetime changes; the job is taken back below before this returns.
        let work = unsafe { std::mem::transmute::<Work<'_>, Work<'static>>(work) };
        let job = Job { work, count };
        pool.next.store(0, Ordering::Relaxed);
        {
            let mut state = pool.state.lock().unwrap_or_else(PoisonError::into_inner);
            (state.job, state.tickets, state.running) = (Some(job), helpers, helpers);
        }
        pool.start.notify_all();
        pool.work_on(job);
        let mut state = pool.state.lock().unwrap_or_else(PoisonError::into_inner);
        // Those that have not woken up yet are not needed any more.
        state.running -= std::mem::take(&mut state.tickets);
        while state.running > 0 {
            state = pool
                .done
                .wait(state)
                .unwrap_or_else(PoisonError::into_inner);
        }
        state.job = None;
    }
}

/// How many runs [`run`] makes at once (1 where serial).
pub fn workers() -> usize {
    threads::workers()
}

/// Do all `count` runs of the work, on all cores, and return when they are done. Work must not
/// start other work.
pub fn run(count: usize, work: Work) {
    threads::run(count, usize::MAX, work);
}

/// The same on a few cores, for passes over a picture's memory: a few are as fast as all, since
/// they wait for the memory, and what waits for the last of all cores takes long when another
/// program has one of them.
pub fn run_few(count: usize, work: Work) {
    threads::run(count, 4, work);
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn every_run_is_made_once() {
        for count in [0, 1, 3, 100] {
            for _ in 0..200 {
                let made: Vec<AtomicUsize> = (0..count).map(|_| AtomicUsize::new(0)).collect();
                let work = |i: usize| {
                    made[i].fetch_add(1, Ordering::Relaxed);
                };
                super::run(count, &work);
                super::run_few(count, &work);
                assert!(made.iter().all(|m| m.load(Ordering::Relaxed) == 2));
            }
        }
    }
}
