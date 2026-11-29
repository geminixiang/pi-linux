use super::*;
use crate::mm::{Code, Mm, leases::Leases};
pub(super) use super::mmlock::MmLock;
use super::held::Held;
use profile::stops::Cause;
use std::ops::{Index, IndexMut};

/// Stable across vfork and independent of the process and the arena.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct SpaceId(pub(super) u64);

pub(super) struct Space {
    id: SpaceId,
    /// Its own lock: docs/kernel-lock.md §2 B, `mmlock.rs`.
    pub mm: MmLock,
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
        self.by_id.insert(id, Space { id, mm: MmLock::new(mm), arena, cpus: BTreeMap::new(), leases: Leases::default(), membarrier: false });
        id
    }

    /// The space is returned once its last task leaves; dropping it gives its
    /// frames back to the pool, which callers may do after the unlock.
    pub fn remove_task(&mut self, id: SpaceId, tid: u32) -> Option<Space> {
        let space = &mut self[id];
        space.leases.leave(tid);
        space.cpus.remove(&tid).unwrap();
        if let Some(trace) = space.arena.memory_trace() { trace.record(format_args!("unbind\t{}\t{tid}", id.0)); }
        if space.cpus.is_empty() { self.by_id.remove(&id) } else { None }
    }

    pub fn remove_failed_task(&mut self, tid: u32) {
        if let Some((&id, _)) = self.by_id.iter().find(|(_, space)| space.cpus.contains_key(&tid)) {
            drop(self.remove_task(id, tid));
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
        let mm = self.mm.lock();
        let (base, len) = mm.pool_bounds();
        // SAFETY: `state` is a task joining the space, new or in its own execve: it holds no
        // lease, so nothing else uses its registers (`Task::state`). The pool and the arena
        // outlive the binding: the space holds both (its mm holds the pool).
        unsafe {
            *cpu = regs;
            xl::xl_cpu_set_pool(cpu, base.cast(), len);
            xl::xl_cpu_bind(cpu, mm.root(), self.arena.as_ptr());
        }
        drop(mm);
        assert!(self.cpus.insert(tid, state.clone()).is_none());
        if let Some(trace) = self.arena.memory_trace() {
            trace.record(format_args!("bind\t{}\t{tid}\t{pid}\t{:p}", self.id.0, self.arena.as_ptr()));
        }
    }

    /// Called under the stop, or under the kernel lock by the only task.
    /// A space that alone owns its arena retires the blocks of the pages a
    /// change names. Any other space gives up all of them: it detaches from
    /// an arena that has another owner, or flushes in place the arena it kept
    /// after a fork sibling left. Both end the shared state.
    pub fn flush(&mut self, change: Change, dual: bool, profile: bool, cause: Cause) -> Result<(), Errno> {
        if !change.code.any() && !change.flush_tlb { return Ok(()); }
        assert!(self.leases.drained());
        let mut mm = self.mm.lock();
        let shared = mm.code_shared();
        let owners = Arc::strong_count(&self.arena);
        let whole = match change.code {
            Code::Keep => false,
            Code::Pages(_) => shared || owners > 1,
            Code::All => true,
        };
        let detach = whole && owners > 1;
        let previous = self.arena.as_ptr();
        let mut mode = if detach { "detach" } else { "in_place" };
        let mut flushed = whole;
        if detach {
            let next = cache::fresh(dual, profile, self.arena.memory_trace(), self.arena.counted())?;
            for state in self.cpus.values() {
                // SAFETY: the runners are drained (asserted above), and the space holds `next`
                // from here on.
                unsafe { xl::xl_cpu_bind(state.cpu.as_ptr(), mm.root(), next.as_ptr()); }
            }
            if let Some(trace) = next.memory_trace() { trace.record(format_args!("move\t{}\t{:p}", self.id.0, next.as_ptr())); }
            self.arena = next;
        } else {
            if change.flush_tlb {
                // SAFETY: the runners are drained.
                for state in self.cpus.values() { unsafe { xl::xl_tlb_flush(state.cpu.as_ptr()); } }
            }
            // SAFETY: the runners are drained, and the arena is this space's alone (two owners
            // would have detached above).
            if whole { unsafe { xl::xl_cache_flush(previous); } }
            else if let Code::Pages(ranges) = change.code {
                for &(start, end) in ranges.as_slice() {
                    let mut retired = xl::Retired::default();
                    // SAFETY: as for the whole flush: not `whole` means one owner and no code
                    // shared by fork; C writes `retired`, of this frame.
                    let result = unsafe { xl::xl_cache_invalidate(previous, start, end - start, &mut retired) };
                    if let Some(trace) = self.arena.memory_trace() {
                        let xl::Retired { pages, blocks, bytes } = retired;
                        trace.record(format_args!("code_invalidate\t{}\t{previous:p}\t{}\t{pages}\t{blocks}\t{bytes}", self.id.0, cause.label()));
                    }
                    // The translator flushed everything instead: the bound on
                    // retired code, or it could not record a retirement.
                    if result != 0 {
                        mode = if result == xl::FLUSHED_BOUND { "bound" } else { "error" };
                        flushed = true;
                        break;
                    }
                }
            }
        }
        if flushed {
            if let Some(trace) = self.arena.memory_trace() {
                trace.record(format_args!("code_flush\t{}\t{previous:p}\t{}\t{mode}\t{}", self.id.0, cause.label(), u8::from(shared)));
            }
            // No block is left in the arena this space is bound to now.
            mm.retire_code();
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
    pub(super) fn await_resume<'a>(&self, mut k: Held<'a>, id: SpaceId) -> Held<'a> {
        while !k.stopping && k.spaces[id].leases.stopped() { k = self.wait_lock(k); }
        k
    }

    // Stop only when there can be a sibling. The fast path keeps the
    // kernel lock, which also excludes all new leases until the operation ends.
    pub(super) fn revoke<'a>(&self, mut k: Held<'a>, id: SpaceId, tid: u32, cause: profile::stops::Cause)
        -> (Held<'a>, Option<Stop>) {
        if k.spaces[id].cpus.len() == 1 { return (k, None); }
        let start = Instant::now();
        let space = &mut k.spaces[id];
        let with_runner = !space.leases.drained();
        for runner in space.leases.stop(tid) {
            // SAFETY: a runner holds a lease, so its CPU is alive (the space holds its State);
            // xl_kick only stores to its atomic.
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
            self.wake.notify_shared(); // tasks waiting to run again wait in await_resume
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
        assert!(spaces[id].mm.lock().code_write_fault(a, WRITE));
        let drop_code = Change::ALL_CODE;
        spaces[id].flush(drop_code, false, false, Cause::WriteFault).unwrap();
        assert!(!spaces[id].mm.lock().code_write_fault(a, WRITE));
        assert!(!spaces[id].mm.lock().fault(a, WRITE).unwrap().code.any());
        assert!(spaces[sibling].mm.lock().code_write_fault(a, WRITE));
        spaces[sibling].flush(drop_code, false, false, Cause::WriteFault).unwrap();
        assert!(!spaces[sibling].mm.lock().code_write_fault(a, WRITE));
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

        // The first code event gives up everything, in the arena it kept.
        let space = &mut spaces[parent];
        for page in [a, a + PAGE] {
            space.mm.lock().fault(page, EXEC).unwrap();
            space.mm.lock().protect_code(page).unwrap();
        }
        let first = space.mm.lock().fault(a, WRITE).unwrap();
        assert_eq!(first.code, Code::All);
        space.flush(first, false, false, Cause::WriteFault).unwrap();
        assert_eq!(space.arena.as_ptr(), addr);
        assert!(!space.mm.lock().code_write_fault(a + PAGE, WRITE));
        // From then on a write names its page.
        space.mm.lock().protect_code(a + PAGE).unwrap();
        assert_eq!(space.mm.lock().fault(a + PAGE, WRITE).unwrap().code, pages(a + PAGE, a + 2 * PAGE));
    }

    fn pages(start: u64, end: u64) -> Code {
        let mut code = Code::Keep;
        code.pages(start, end);
        code
    }

    /// `mov x0, #value; svc #0`
    fn returns(value: u32) -> [u8; 8] {
        let mut code = [0; 8];
        code[..4].copy_from_slice(&(0xd280_0000 | value << 5).to_le_bytes());
        code[4..].copy_from_slice(&0xd400_0001u32.to_le_bytes());
        code
    }

    /// Runs the task to its next system call as the task loop would, and
    /// returns the guest's x0.
    fn run(space: &mut Space, tid: u32, pc: u64) -> u64 {
        let cpu = space.cpus[&tid].cpu.as_ptr();
        // SAFETY: the space's one CPU runs on this thread only (here and in the tests below),
        // bound by `sole_space` to the space's page table and arena, which the space holds.
        unsafe { (*cpu).pc = pc; }
        loop {
            // SAFETY: as above.
            let event = unsafe { xl::xl_run(cpu) };
            // SAFETY: as above.
            let (addr, access) = unsafe { ((*cpu).fault_addr, (*cpu).fault_access as u8) };
            let change = match event {
                // SAFETY: as above.
                xl::SYSCALL => return unsafe { (*cpu).x[0] },
                xl::FAULT => space.mm.lock().fault(addr, access).unwrap(),
                xl::CODE_WRITABLE => space.mm.lock().protect_code(addr).unwrap(),
                _ => panic!("translator exit {event}"),
            };
            space.flush(change, false, false, Cause::WriteFault).unwrap();
        }
    }

    fn published(space: &Space) -> u64 {
        let mut stats = [0; 2];
        // SAFETY: C writes two words to `stats`; nothing runs on the arena meanwhile.
        unsafe { xl::xl_cache_stats(space.arena.as_ptr(), stats.as_mut_ptr()); }
        stats[0]
    }

    fn sole_space(mm: Mm) -> (Spaces, SpaceId) {
        let mut spaces = Spaces::default();
        let id = spaces.insert(mm, cache::fresh(false, false, None, false).unwrap());
        spaces[id].attach(1, 1, &Arc::new(xl::State::new(false).unwrap()), xl::Cpu::default());
        (spaces, id)
    }

    #[test]
    fn a_write_to_code_in_a_sole_space_retires_that_page_only() {
        let mut mm = Mm::new((64 * PAGE) as usize).unwrap();
        let (a, _) = mm.mmap(FLOOR, 2 * PAGE, READ | EXEC | WRITE, MAP_PRIVATE | MAP_ANON).unwrap();
        mm.copy_out(a, &returns(1)).unwrap();
        mm.copy_out(a + PAGE, &returns(2)).unwrap();
        let (mut spaces, id) = sole_space(mm);
        let space = &mut spaces[id];
        let arena = space.arena.as_ptr();
        assert_eq!((run(space, 1, a), run(space, 1, a + PAGE)), (1, 2));
        let blocks = published(space);

        let change = space.mm.lock().copy_out(a, &returns(3)).unwrap();
        assert_eq!(change.code, pages(a, a + PAGE));
        space.flush(change, false, false, Cause::WriteFault).unwrap();
        assert_eq!(space.arena.as_ptr(), arena);
        // The other page keeps its mark and its block.
        assert!(space.mm.lock().code_write_fault(a + PAGE, WRITE));
        assert_eq!((run(space, 1, a + PAGE), published(space)), (2, blocks));
        assert_eq!((run(space, 1, a), published(space)), (3, blocks + 1));

        // Unmapping and mapping the same address again runs the new code.
        let change = space.mm.lock().munmap(a, PAGE).unwrap();
        assert_eq!(change.code, pages(a, a + PAGE));
        space.flush(change, false, false, Cause::Syscall(abi::MUNMAP)).unwrap();
        space.mm.lock().mmap(a, PAGE, READ | EXEC | WRITE, MAP_PRIVATE | MAP_ANON | crate::mm::MAP_FIXED).unwrap();
        space.mm.lock().copy_out(a, &returns(4)).unwrap();
        assert_eq!((run(space, 1, a), published(space)), (4, blocks + 2));
        assert_eq!((run(space, 1, a + PAGE), published(space)), (2, blocks + 2));
    }

    #[test]
    fn a_flush_reported_by_the_translator_retires_every_code_mark() {
        const INSNS: usize = PAGE as usize / 4;
        let mut mm = Mm::new((64 * PAGE) as usize).unwrap();
        let (a, _) = mm.mmap(FLOOR, 3 * PAGE, READ | EXEC | WRITE, MAP_PRIVATE | MAP_ANON).unwrap();
        // A page of loads is about 100 KiB of host code each time it is translated.
        let mut code: Vec<u8> = std::iter::repeat_n(0xf940_0041u32.to_le_bytes(), INSNS - 1).flatten().collect(); // ldr x1, [x2]
        code.extend(0xd400_0001u32.to_le_bytes());
        mm.copy_out(a, &code).unwrap();
        mm.copy_out(a + PAGE, &returns(2)).unwrap();
        mm.copy_out(a + 2 * PAGE, &[0; 8]).unwrap();
        let (mut spaces, id) = sole_space(mm);
        let space = &mut spaces[id];
        // SAFETY: as in `run`: the CPU is not running.
        unsafe { (*space.cpus[&1].cpu.as_ptr()).x[2] = a + 2 * PAGE; }
        assert_eq!(run(space, 1, a + PAGE), 2);
        let mut rounds = 0;
        while space.mm.lock().code_write_fault(a + PAGE, WRITE) {
            rounds += 1;
            run(space, 1, a);
            assert_eq!(published(space), 1 + 16 * rounds);
            let change = space.mm.lock().copy_out(a, &code[..4]).unwrap();
            assert_eq!(change.code, pages(a, a + PAGE));
            space.flush(change, false, false, Cause::WriteFault).unwrap();
        }
        // More than 1 MiB was retired; the untouched page lost its block too.
        assert!((8..32).contains(&rounds), "{rounds}");
        assert_eq!((run(space, 1, a + PAGE), published(space)), (2, 2 + 16 * rounds));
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
        let change = space.mm.lock().munmap(a, PAGE).unwrap();
        assert!(change.flush_tlb && change.code == pages(a, a + PAGE));
        // A page is named, but the arena has another owner: detach.
        space.flush(change, false, false, Cause::Syscall(abi::MUNMAP)).unwrap();
        assert_ne!(space.arena.as_ptr(), addr);
        for (&tid, state) in &space.cpus {
            // SAFETY: as in `run`: no CPU is running.
            assert_eq!(unsafe { (*state.cpu.as_ptr()).x[0] }, u64::from(tid));
        }
        space.leases.resume(1);
        assert!(space.leases.take(3));
        assert_eq!(spaces[sibling].arena.as_ptr(), addr);
        assert!(!spaces[sibling].leases.drained());
    }
}
