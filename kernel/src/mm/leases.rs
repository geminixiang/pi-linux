//! Run-lease state. Callers hold the kernel lock for each transition.
use std::collections::BTreeSet;

#[derive(Default)]
pub(crate) struct Leases {
    owner: Option<u32>,
    runners: BTreeSet<u32>,
}

impl Leases {
    pub(crate) fn take(&mut self, tid: u32) -> bool {
        !self.stopped() && self.runners.insert(tid)
    }

    pub(crate) fn leave(&mut self, tid: u32) -> bool {
        self.runners.remove(&tid) && self.stopped() && self.runners.is_empty()
    }

    pub(crate) fn stopped(&self) -> bool { self.owner.is_some() }
    pub(crate) fn drained(&self) -> bool { self.runners.is_empty() }

    pub(crate) fn stop(&mut self, tid: u32) -> impl Iterator<Item = u32> + '_ {
        assert!(!self.stopped() && !self.runners.contains(&tid));
        self.owner = Some(tid);
        self.runners.iter().copied()
    }

    pub(crate) fn resume(&mut self, tid: u32) {
        assert!(self.drained());
        assert_eq!(self.owner.take(), Some(tid));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mm::{EXEC, FLOOR, MAP_ANON, MAP_PRIVATE, Mm, PAGE, READ};

    #[test]
    fn unmap_waits_for_runners_not_the_parked_task() {
        let mut mm = Mm::new(64 * PAGE as usize).unwrap();
        let (va, _) = mm.mmap(FLOOR, PAGE, READ | EXEC, MAP_PRIVATE | MAP_ANON).unwrap();
        mm.fault(va, EXEC).unwrap();
        mm.protect_code(va).unwrap();
        let original = mm.pt.get(va);
        let mut leases = Leases::default();
        let mut tlbs = [Some(original); 3]; // both runners and a parked waiter
        let mut cache = Some(va);
        assert!(leases.take(1));
        assert!(leases.take(2));
        assert_eq!(leases.stop(4).collect::<Vec<_>>(), [1, 2]);
        assert!(leases.stopped() && !leases.drained());
        assert!(!leases.take(3));
        assert!(!leases.leave(1));
        assert!(!leases.drained());
        assert_eq!(mm.pt.get(va), original);
        assert!(leases.leave(2));
        assert!(leases.drained() && leases.stopped());
        let change = mm.munmap(va, PAGE).unwrap();
        if change.flush_tlb { tlbs.fill(None); }
        if change.code.any() { cache = None; }
        assert_eq!(mm.pt.get(va), 0);
        assert_eq!(tlbs, [None; 3]);
        assert_eq!(cache, None);
        leases.resume(4);
        assert!(leases.take(3));
        assert!(!leases.drained());
    }
}
