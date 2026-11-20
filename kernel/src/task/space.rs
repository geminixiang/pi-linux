use super::*;
use crate::mm::{Mm, leases::Leases};
use std::sync::MutexGuard;
use profile::stops::Cause;
use std::ops::{Index, IndexMut};

/// Stable across vfork and independent of the process and the arena.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct SpaceId(pub(super) u64);

pub(super) struct Space {
    id: SpaceId,
    pub mm: Mm,
    pub arena: cache::Arena,
    pub cpus: BTreeMap<u32, Arc<xl::State>>,
    pub leases: Leases,
    pub membarrier: bool,
}

#[derive(Default)]
pub(super) struct Spaces {
    next: u64,
    by_id: BTreeMap<SpaceId, Space>,
}

impl Spaces {
    pub fn insert(&mut self, mm: Mm, arena: cache::Arena) -> SpaceId {
        let id = SpaceId(self.next);
        self.next = self.next.checked_add(1).unwrap();
        self.by_id.insert(id, Space { id, mm, arena, cpus: BTreeMap::new(), leases: Leases::default(), membarrier: false });
        id
    }

    pub fn remove_task(&mut self, id: SpaceId, tid: u32) {
        let space = &mut self[id];
        space.leases.leave(tid);
        space.cpus.remove(&tid).unwrap();
        if let Some(trace) = space.arena.memory_trace() { trace.record(format_args!("unbind\t{}\t{tid}", id.0)); }
        if space.cpus.is_empty() { self.by_id.remove(&id); }
    }

    pub fn remove_failed_task(&mut self, tid: u32) {
        if let Some((&id, _)) = self.by_id.iter().find(|(_, space)| space.cpus.contains_key(&tid)) {
            self.remove_task(id, tid);
        }
    }
}

impl Index<SpaceId> for Spaces {
    type Output = Space;
    fn index(&self, id: SpaceId) -> &Space { &self.by_id[&id] }
}

impl IndexMut<SpaceId> for Spaces {
    fn index_mut(&mut self, id: SpaceId) -> &mut Space { self.by_id.get_mut(&id).unwrap() }
}

impl Space {
    pub fn attach(&mut self, tid: u32, pid: u32, state: &Arc<xl::State>, regs: xl::Cpu) {
        let cpu = state.cpu.as_ptr();
        let (base, len) = self.mm.pool_bounds();
        unsafe {
            *cpu = regs;
            xl::xl_cpu_set_pool(cpu, base.cast(), len);
            xl::xl_cpu_bind(cpu, self.mm.root(), self.arena.as_ptr());
        }
        assert!(self.cpus.insert(tid, state.clone()).is_none());
        if let Some(trace) = self.arena.memory_trace() {
            trace.record(format_args!("bind\t{}\t{tid}\t{pid}\t{:p}", self.id.0, self.arena.as_ptr()));
        }
    }

    pub fn flush(&mut self, change: Change, dual: bool, profile: bool, cause: Cause) -> Result<(), i32> {
        if !change.flush_code && !change.flush_tlb { return Ok(()); }
        assert!(self.leases.drained());
        let detach = change.flush_code && Arc::strong_count(&self.arena) > 1;
        let shared = self.mm.code_shared();
        let previous = self.arena.as_ptr();
        if detach {
            let next = cache::fresh(dual, profile, self.arena.memory_trace(), self.arena.counted())?;
            for state in self.cpus.values() {
                unsafe { xl::xl_cpu_bind(state.cpu.as_ptr(), self.mm.root(), next.as_ptr()); }
            }
            if let Some(trace) = next.memory_trace() { trace.record(format_args!("move\t{}\t{:p}", self.id.0, next.as_ptr())); }
            self.arena = next;
        } else {
            if change.flush_tlb {
                for state in self.cpus.values() { unsafe { xl::xl_tlb_flush(state.cpu.as_ptr()); } }
            }
            if change.flush_code { unsafe { xl::xl_cache_flush(self.arena.as_ptr()); } }
        }
        if change.flush_code {
            if let Some(trace) = self.arena.memory_trace() {
                let mode = if detach { "detach" } else { "in_place" };
                trace.record(format_args!("code_flush\t{}\t{previous:p}\t{}\t{mode}\t{}", self.id.0, cause.label(), u8::from(shared)));
            }
            self.mm.retire_code();
        }
        Ok(())
    }
}

pub(super) struct Stop {
    started: Instant,
    drained: Instant,
    with_runner: bool,
    cause: profile::stops::Cause,
}

impl Stop {
    pub(super) fn times(&self) -> (Duration, Duration) {
        (self.started.elapsed(), self.drained.duration_since(self.started))
    }
}

impl Instance {
    pub(super) fn await_resume<'a>(&self, mut k: MutexGuard<'a, Kernel>, id: SpaceId) -> MutexGuard<'a, Kernel> {
        while !k.stopping && k.spaces[id].leases.stopped() { k = self.wait_lock(k); }
        k
    }

    // Stop only when there can be a sibling. The fast path keeps the
    // kernel lock, which also excludes all new leases until the operation ends.
    pub(super) fn revoke<'a>(&self, mut k: MutexGuard<'a, Kernel>, id: SpaceId, tid: u32, cause: profile::stops::Cause)
        -> (MutexGuard<'a, Kernel>, Option<Stop>) {
        if k.spaces[id].cpus.len() == 1 { return (k, None); }
        let start = Instant::now();
        let space = &mut k.spaces[id];
        let with_runner = !space.leases.drained();
        for runner in space.leases.stop(tid) {
            unsafe { xl::xl_kick(space.cpus[&runner].cpu.as_ptr()); }
        }
        if !k.spaces[id].leases.drained() {
            let _phase = profile::scope(profile::DRAIN);
            while !k.spaces[id].leases.drained() { k = self.wait_wake(k); }
        }
        (k, Some(Stop { started: start, drained: Instant::now(), with_runner, cause }))
    }

    pub(super) fn resume(&self, k: &mut Kernel, id: SpaceId, tid: u32, stop: Option<Stop>) {
        if let Some(stop) = stop {
            k.spaces[id].leases.resume(tid);
            if let Some(profiler) = &self.profiler {
                profiler.revocation(stop.cause, stop.started.elapsed(), stop.drained.duration_since(stop.started), stop.with_runner);
            }
            self.wake.notify_all();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mm::{EXEC, FLOOR, MAP_ANON, MAP_PRIVATE, PAGE, READ, WRITE};

    #[test]
    fn full_flush_retires_code_marks_for_that_mm_only() {
        let mut mm = Mm::new((64 * PAGE) as usize).unwrap();
        let (a, _) = mm.mmap(FLOOR, PAGE, READ | EXEC | WRITE, MAP_PRIVATE | MAP_ANON).unwrap();
        mm.fault(a, EXEC).unwrap();
        mm.protect_code(a).unwrap();
        let mut fork_mm = mm.fork().unwrap();
        fork_mm.protect_code(a).unwrap();
        let arena = cache::fresh(false, false, None, false).unwrap();
        let mut spaces = Spaces::default();
        let id = spaces.insert(mm, arena.clone());
        let sibling = spaces.insert(fork_mm, arena);
        assert!(spaces[id].mm.code_write_fault(a, WRITE));
        let drop_code = Change { flush_code: true, flush_tlb: false };
        spaces[id].flush(drop_code, false, false, Cause::WriteFault).unwrap();
        assert!(!spaces[id].mm.code_write_fault(a, WRITE));
        assert!(!spaces[id].mm.fault(a, WRITE).unwrap().flush_code);
        assert!(spaces[sibling].mm.code_write_fault(a, WRITE));
        spaces[sibling].flush(drop_code, false, false, Cause::WriteFault).unwrap();
        assert!(!spaces[sibling].mm.code_write_fault(a, WRITE));
    }

    #[test]
    fn sole_survivor_leaves_shared_mode_after_first_flush_in_place() {
        let mut mm = Mm::new((64 * PAGE) as usize).unwrap();
        let (a, _) = mm.mmap(FLOOR, 2 * PAGE, READ | EXEC | WRITE, MAP_PRIVATE | MAP_ANON).unwrap();
        let mut fork_mm = mm.fork().unwrap();
        mm.share_code(true);
        fork_mm.share_code(true);
        let arena = cache::fresh(false, false, None, false).unwrap();
        let addr = arena.as_ptr();
        let mut spaces = Spaces::default();
        let parent = spaces.insert(mm, arena.clone());
        let child = spaces.insert(fork_mm, arena);
        spaces[child].attach(2, 2, &Arc::new(xl::State::new(false).unwrap()), xl::Cpu::default());
        spaces.remove_task(child, 2);

        let space = &mut spaces[parent];
        let first = space.mm.fault(a, WRITE).unwrap();
        assert!(first.flush_code);
        space.flush(first, false, false, Cause::WriteFault).unwrap();
        assert_eq!(space.arena.as_ptr(), addr);
        assert!(!space.mm.fault(a + PAGE, WRITE).unwrap().flush_code);
    }

    #[test]
    fn a_running_fork_sibling_keeps_its_arena_when_a_threaded_mm_detaches() {
        let mut mm = Mm::new((64 * PAGE) as usize).unwrap();
        let (a, _) = mm.mmap(FLOOR, PAGE, READ | EXEC, MAP_PRIVATE | MAP_ANON).unwrap();
        mm.fault(a, EXEC).unwrap();
        mm.protect_code(a).unwrap();
        let fork_mm = mm.fork().unwrap();
        let arena = cache::fresh(false, false, None, false).unwrap();
        let addr = arena.as_ptr();
        let mut spaces = Spaces::default();
        let id = spaces.insert(mm, arena.clone());
        let sibling = spaces.insert(fork_mm, arena);
        for (space, tid) in [(id, 1), (id, 2), (id, 3), (sibling, 4), (id, 5)] {
            let state = Arc::new(xl::State::new(false).unwrap());
            spaces[space].attach(tid, tid, &state, xl::Cpu { x: [u64::from(tid); 31], ..xl::Cpu::default() });
        }
        // vfork attaches to the same mm without interrupting another runner.
        assert!(spaces[id].leases.take(2));
        assert!(spaces[id].leases.take(5));
        assert!(spaces[sibling].leases.take(4));
        // 3 is parked, 1 requests the unmap. 5 exits instead of reentering.
        assert_eq!(spaces[id].leases.stop(1).collect::<Vec<_>>(), [2, 5]);
        assert!(!spaces[id].leases.take(3));
        assert!(!spaces[id].leases.leave(2));
        assert!(spaces[id].leases.leave(5));
        spaces.remove_task(id, 5);
        let space = &mut spaces[id];
        let change = space.mm.munmap(a, PAGE).unwrap();
        assert!(change.flush_tlb && change.flush_code);
        space.flush(change, false, false, Cause::Syscall(abi::MUNMAP)).unwrap();
        assert_ne!(space.arena.as_ptr(), addr);
        for (&tid, state) in &space.cpus {
            assert_eq!(unsafe { (*state.cpu.as_ptr()).x[0] }, u64::from(tid));
        }
        space.leases.resume(1);
        assert!(space.leases.take(3));
        assert_eq!(spaces[sibling].arena.as_ptr(), addr);
        assert!(!spaces[sibling].leases.drained());
    }
}
