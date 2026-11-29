//! Where blocked tasks park (docs/kernel-lock.md §1). Most waits share one
//! condition variable and every event wakes them all. A narrow waiter parks
//! on its own and says what can end its wait, so that an event which names
//! its targets (a futex wake, one pipe) leaves the others asleep.
use std::sync::{Arc, Condvar, LockResult, Mutex, MutexGuard, PoisonError, WaitTimeoutResult};
use std::time::Duration;

struct Narrow { tid: u32, pipe: Option<usize>, parker: Arc<Condvar> }

#[derive(Default)]
pub(super) struct Waker {
    shared: Condvar,
    // Changed only by parking tasks, which hold the kernel lock.
    narrow: Mutex<Vec<Narrow>>,
}

impl Waker {
    fn narrow(&self) -> MutexGuard<'_, Vec<Narrow>> { self.narrow.lock().unwrap_or_else(PoisonError::into_inner) }

    pub(super) fn wait<'a, T>(&self, guard: MutexGuard<'a, T>) -> LockResult<MutexGuard<'a, T>> { self.shared.wait(guard) }

    pub(super) fn wait_timeout<'a, T>(&self, guard: MutexGuard<'a, T>, timeout: Duration)
        -> LockResult<(MutexGuard<'a, T>, WaitTimeoutResult)> {
        self.shared.wait_timeout(guard, timeout)
    }

    /// Everybody: the shared waiters and every narrow one.
    pub(super) fn notify_all(&self) {
        self.shared.notify_all();
        for waiter in self.narrow().iter() { waiter.parker.notify_one(); }
    }

    /// Only the shared waiters. Lease stop and resume concern tasks that want
    /// to run, and descriptor readiness concerns poll, select and epoll: none
    /// of them parks narrow.
    pub(super) fn notify_shared(&self) { self.shared.notify_all(); }

    /// A descriptor event (close, dup3, a released lock, a socket): the
    /// shared waiters and whoever blocks on a pipe. A futex wait, a wait for
    /// a child and a sleep cannot end by it.
    pub(super) fn notify_files(&self) {
        self.shared.notify_all();
        for waiter in self.narrow().iter().filter(|waiter| waiter.pipe.is_some()) { waiter.parker.notify_one(); }
    }

    /// A signal posted to one task, wherever it waits.
    pub(super) fn notify_task(&self, tid: u32) {
        self.shared.notify_all();
        for waiter in self.narrow().iter().filter(|waiter| waiter.tid == tid) { waiter.parker.notify_one(); }
    }

    /// A futex wake took exactly these tasks off its queue. A target that is
    /// not parked narrow is waiting for something else; wake everybody then.
    pub(super) fn notify_tids(&self, tids: &[u32]) {
        let narrow = self.narrow();
        if tids.iter().all(|tid| narrow.iter().any(|waiter| waiter.tid == *tid)) {
            for waiter in narrow.iter().filter(|waiter| tids.contains(&waiter.tid)) { waiter.parker.notify_one(); }
        } else {
            drop(narrow);
            self.notify_all();
        }
    }

    /// One pipe got its first byte or room for a writer: its blocked readers
    /// and writers, and the shared waiters (poll, select and epoll are there).
    pub(super) fn notify_pipe(&self, id: usize) {
        self.shared.notify_all();
        for waiter in self.narrow().iter().filter(|waiter| waiter.pipe == Some(id)) { waiter.parker.notify_one(); }
    }

    /// Park `tid` until `notify_all`, an event that names it or its pipe, or
    /// the timeout. The caller holds the kernel lock through `guard`, so no
    /// event can fall between its decision to block and this wait.
    pub(super) fn park<'a, T>(&self, guard: MutexGuard<'a, T>, tid: u32, pipe: Option<usize>, parker: &Arc<Condvar>,
        timeout: Option<Duration>) -> LockResult<MutexGuard<'a, T>> {
        self.narrow().push(Narrow { tid, pipe, parker: parker.clone() });
        let result = match timeout {
            None => parker.wait(guard),
            Some(timeout) => match parker.wait_timeout(guard, timeout) {
                Ok((guard, _)) => Ok(guard),
                Err(poisoned) => Err(PoisonError::new(poisoned.into_inner().0)),
            },
        };
        self.narrow().retain(|waiter| waiter.tid != tid);
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
    use std::time::Instant;

    // One mutex stands for the kernel lock; each waiter counts its wake-ups.
    struct Bench { lock: Mutex<()>, waker: Waker, woke: [AtomicUsize; 3] }

    fn bench() -> Arc<Bench> { Arc::new(Bench { lock: Mutex::new(()), waker: Waker::default(), woke: Default::default() }) }

    fn park(bench: &Arc<Bench>, i: usize, pipe: Option<usize>) -> std::thread::JoinHandle<()> {
        let bench = bench.clone();
        std::thread::spawn(move || {
            let parker = Arc::new(Condvar::new());
            let guard = bench.lock.lock().unwrap();
            drop(bench.waker.park(guard, 10 + i as u32, pipe, &parker, None).unwrap());
            bench.woke[i].fetch_add(1, SeqCst);
        })
    }

    fn parked(bench: &Bench, count: usize) {
        let start = Instant::now();
        while bench.waker.narrow().len() != count {
            assert!(start.elapsed() < Duration::from_secs(5), "waiters did not park");
            std::thread::yield_now();
        }
        // A listed waiter still holds the lock until its wait releases it.
        drop(bench.lock.lock().unwrap());
    }

    // Wait for exactly these waiters, then prove the others are still parked.
    fn woke(bench: &Bench, expect: [usize; 3]) {
        let start = Instant::now();
        while bench.woke.each_ref().map(|n| n.load(SeqCst)) != expect {
            assert!(start.elapsed() < Duration::from_secs(5), "woke {:?}, want {expect:?}", bench.woke);
            std::thread::yield_now();
        }
        std::thread::sleep(Duration::from_millis(20));
        assert_eq!(bench.woke.each_ref().map(|n| n.load(SeqCst)), expect);
    }

    #[test]
    fn notify_all_reaches_narrow_waiters_and_a_deadline_ends_the_wait() {
        let bench = bench();
        let waiters = [park(&bench, 0, None), park(&bench, 1, Some(7))];
        parked(&bench, 2);
        woke(&bench, [0, 0, 0]);
        { let _kernel = bench.lock.lock().unwrap(); bench.waker.notify_all(); }
        for waiter in waiters { waiter.join().unwrap(); }
        woke(&bench, [1, 1, 0]);
        assert!(bench.waker.narrow().is_empty());

        let parker = Arc::new(Condvar::new());
        let start = Instant::now();
        drop(bench.waker.park(bench.lock.lock().unwrap(), 1, None, &parker, Some(Duration::from_millis(20))).unwrap());
        assert!(start.elapsed() >= Duration::from_millis(20));
        assert!(bench.waker.narrow().is_empty());
    }

    #[test]
    fn a_named_event_wakes_its_targets_and_leaves_the_others_parked() {
        let bench = bench();
        let waiters = [park(&bench, 0, None), park(&bench, 1, Some(7)), park(&bench, 2, Some(8))];
        parked(&bench, 3);
        { let _kernel = bench.lock.lock().unwrap(); bench.waker.notify_pipe(8); }
        woke(&bench, [0, 0, 1]);
        { let _kernel = bench.lock.lock().unwrap(); bench.waker.notify_tids(&[10]); }
        woke(&bench, [1, 0, 1]);
        { let _kernel = bench.lock.lock().unwrap(); bench.waker.notify_shared(); }
        woke(&bench, [1, 0, 1]);
        // Task 99 is not parked narrow: the wake must not be lost on it.
        { let _kernel = bench.lock.lock().unwrap(); bench.waker.notify_tids(&[99]); }
        woke(&bench, [1, 1, 1]);
        for waiter in waiters { waiter.join().unwrap(); }
    }

    #[test]
    fn a_descriptor_event_wakes_pipe_waiters_and_a_signal_wakes_its_task() {
        let bench = bench();
        let waiters = [park(&bench, 0, None), park(&bench, 1, Some(7)), park(&bench, 2, None)];
        parked(&bench, 3);
        { let _kernel = bench.lock.lock().unwrap(); bench.waker.notify_files(); }
        woke(&bench, [0, 1, 0]);
        { let _kernel = bench.lock.lock().unwrap(); bench.waker.notify_task(12); }
        woke(&bench, [0, 1, 1]);
        { let _kernel = bench.lock.lock().unwrap(); bench.waker.notify_all(); }
        for waiter in waiters { waiter.join().unwrap(); }
        woke(&bench, [1, 1, 1]);
    }

    #[test]
    fn a_pipe_event_also_wakes_the_shared_waiters() {
        let bench = bench();
        let shared = { let bench = bench.clone(); std::thread::spawn(move || {
            let guard = bench.lock.lock().unwrap();
            bench.woke[0].fetch_add(1, SeqCst); // listed as waiting from here on
            drop(bench.waker.wait(guard).unwrap());
            bench.woke[1].fetch_add(1, SeqCst);
        }) };
        woke(&bench, [1, 0, 0]);
        { let _kernel = bench.lock.lock().unwrap(); bench.waker.notify_pipe(3); }
        shared.join().unwrap();
        woke(&bench, [1, 1, 0]);
    }
}
