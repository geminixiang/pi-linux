//! An address space's own lock (docs/kernel-lock.md §2 B).
//!
//! Order: the kernel lock, then one address space's lock, then the frame pool
//! and the file backings, which have their own. A page fault that needs no
//! stop takes only this lock, while its task keeps its run lease; nothing may
//! take the kernel lock, or a second address space's lock, while holding it.
//! Both are checked on every acquisition: a violation panics (and fails the
//! instance) instead of deadlocking.
use crate::mm::Mm;
use std::cell::Cell;
use std::ops::{Deref, DerefMut};
use std::sync::{Arc, Mutex, MutexGuard};

thread_local! { static HELD: Cell<bool> = const { Cell::new(false) }; }

/// Called before the kernel lock is taken.
pub(super) fn assert_none_held() {
    assert!(!HELD.with(Cell::get), "kernel lock taken while holding an address space's lock");
}

#[derive(Clone)]
pub(crate) struct MmLock(Arc<Mutex<Mm>>);

impl MmLock {
    pub(crate) fn new(mm: Mm) -> Self { Self(Arc::new(Mutex::new(mm))) }

    pub(crate) fn lock(&self) -> MmGuard<'_> {
        assert!(!HELD.with(|h| h.replace(true)), "two address-space locks held by one thread");
        // A panic under this lock already fails the instance through the
        // kernel lock's poison; the mm itself is left as the panic left it.
        let guard = self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        MmGuard(guard)
    }
}

pub(crate) struct MmGuard<'a>(MutexGuard<'a, Mm>);

impl Drop for MmGuard<'_> {
    fn drop(&mut self) { HELD.with(|h| h.set(false)); }
}

impl Deref for MmGuard<'_> {
    type Target = Mm;
    fn deref(&self) -> &Mm { &self.0 }
}

impl DerefMut for MmGuard<'_> {
    fn deref_mut(&mut self) -> &mut Mm { &mut self.0 }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mm::PAGE;

    #[test]
    fn one_address_space_lock_at_a_time() {
        let a = MmLock::new(Mm::new((16 * PAGE) as usize).unwrap());
        let b = a.clone();
        drop(a.lock());
        let held = a.lock();
        assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| drop(b.lock()))).is_err());
        assert!(std::panic::catch_unwind(assert_none_held).is_err());
        drop(held);
        assert_none_held();
        drop(b.lock());
    }
}
