//! The kernel lock's guard. Without the wall profiler it is the mutex guard;
//! with it, it also times each hold: from acquisition, or from the return of
//! a condition-variable wait, to the drop or the next wait.
use super::Kernel;
use crate::profile::{lock::Caller, Profiler};
use std::ops::{Deref, DerefMut};
use std::sync::MutexGuard;
use std::time::Instant;

pub(super) struct Held<'a> {
    guard: Option<MutexGuard<'a, Kernel>>,
    hold: Option<(&'a Profiler, Caller, Instant)>,
}

impl<'a> Held<'a> {
    pub(super) fn new(guard: MutexGuard<'a, Kernel>, profiler: Option<(&'a Profiler, Caller)>) -> Self {
        let hold = profiler.map(|(p, caller)| { p.hold_begin(caller); (p, caller, Instant::now()) });
        Self { guard: Some(guard), hold }
    }

    /// Run a wait that releases and retakes the lock; the time spent in it is
    /// not a hold. The hold that follows keeps the label of this one.
    pub(super) fn wait(mut self, wait: impl FnOnce(MutexGuard<'a, Kernel>) -> MutexGuard<'a, Kernel>) -> Self {
        let guard = self.guard.take().expect("kernel guard");
        let hold = self.hold.take();
        if let Some((p, caller, since)) = hold { p.hold_end(caller, since.elapsed()); }
        Self::new(wait(guard), hold.map(|(p, caller, _)| (p, caller)))
    }
}

impl Held<'_> {
    /// The holder goes on to other work: end this hold and start one under `caller`.
    pub(super) fn relabel(&mut self, caller: Caller) {
        if let Some((p, old, since)) = self.hold.take() {
            p.hold_end(old, since.elapsed());
            p.hold_begin(caller);
            self.hold = Some((p, caller, Instant::now()));
        }
    }
}

impl Drop for Held<'_> {
    fn drop(&mut self) {
        if let Some((p, caller, since)) = self.hold.take() { p.hold_end(caller, since.elapsed()); }
    }
}

impl Deref for Held<'_> {
    type Target = Kernel;
    fn deref(&self) -> &Kernel { self.guard.as_ref().expect("kernel guard") }
}

impl DerefMut for Held<'_> {
    fn deref_mut(&mut self) -> &mut Kernel { self.guard.as_mut().expect("kernel guard") }
}
