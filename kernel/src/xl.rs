use crate::abi::Errno;
use std::ffi::{c_int, c_void};
use std::mem::{align_of, offset_of, size_of};
use std::ptr::NonNull;
use std::sync::Arc;
use crate::profile::memory::{self, MemoryTrace};

const ARENA_BYTES: usize = 32 << 20;

#[repr(C, align(16))]
#[derive(Clone, Copy, Default)]
pub(crate) struct Cpu {
    pub x: [u64; 31],
    pub sp: u64,
    pub pc: u64,
    pub nzcv: u64,
    pub tpidr: u64,
    pub fpcr: u32,
    pub fpsr: u32,
    pub v: [[u8; 16]; 32],
    pub fault_addr: u64,
    pub fault_access: u32,
    pub insn: u32,
}

#[repr(C)]
pub(crate) struct Cache { _opaque: [u8; 0] }

pub(crate) const SYSCALL: c_int = 0;
pub(crate) const FAULT: c_int = 1;
pub(crate) const UNDEF: c_int = 2;
pub(crate) const BRK: c_int = 3;
pub(crate) const POLL: c_int = 4;
pub(crate) const CODE_WRITABLE: c_int = 5;
pub(crate) const CACHE_FULL: c_int = 6;
pub(crate) const HOST_ERROR: c_int = 7;
pub(crate) const GUARD_FAULT: c_int = 10;
pub(crate) const ALIGN_FAULT: u32 = 8;

#[repr(C)]
#[derive(Default, Clone, Copy)]
pub(crate) struct Counts {
    pub lookups: u64,
    pub misses: u64,
    pub recheck_hits: u64,
    pub direct_exits: u64,
    pub indirect_probes: u64,
    pub indirect_misses: u64,
    pub indirect_full_exits: u64,
    pub mmu_refills: u64,
    pub mmu_splits: u64,
    pub mmu_split_commits: u64,
    pub mmu_atomics: u64,
    pub mmu_stxr: u64,
    pub mmu_faults: u64,
}

/// Profile only: totals of `xl_prof_totals`, and one `xl_prof_sample`.
pub(crate) const PROF_TOTALS: usize = 4 + 2 * 16 + 16 + 7;
#[repr(C)]
pub(crate) struct Sample {
    pub pc: u64,
    pub guest_pc: u64,
    pub symbol: *const std::ffi::c_char,
    pub tag: u32,
    pub words: u32,
    pub mix: [u16; 32],
}

/// What one `xl_cache_invalidate` call retired before it returned.
#[repr(C)]
#[derive(Default, Clone, Copy)]
pub(crate) struct Retired {
    pub pages: u64,
    pub blocks: u64,
    pub bytes: u64,
}

/// `xl_cache_invalidate` results other than zero: the whole arena was flushed.
pub(crate) const FLUSHED_BOUND: c_int = 1;

unsafe extern "C" {
    fn xl_cpu_new() -> *mut Cpu;
    fn xl_cpu_free(cpu: *mut Cpu);
    fn xl_cache_new_mode(bytes: usize, dual: c_int, error: *mut c_int) -> *mut Cache;
    pub fn xl_guard_init() -> c_int;
    fn xl_cpu_set_guard(cpu: *mut Cpu, enabled: c_int);
    pub fn xl_test_wild(cpu: *mut Cpu, detail: *mut c_int) -> c_int;
    pub fn xl_cpu_error(cpu: *const Cpu) -> c_int;
    fn xl_cache_free(cache: *mut Cache);
    pub fn xl_cpu_set_pool(cpu: *mut Cpu, base: *const c_void, bytes: usize);
    pub fn xl_cpu_bind(cpu: *mut Cpu, root: *const u64, cache: *mut Cache);
    pub fn xl_tlb_flush(cpu: *mut Cpu);
    pub fn xl_cache_flush(cache: *mut Cache);
    pub fn xl_cache_invalidate(cache: *mut Cache, start: u64, len: u64, retired: *mut Retired) -> c_int;
    pub fn xl_run(cpu: *mut Cpu) -> c_int;
    pub fn xl_cpu_step(cpu: *mut Cpu);
    pub fn xl_run_profile(cpu: *mut Cpu, phase: extern "C" fn(c_int)) -> c_int;
    pub fn xl_cache_enable_counts(cache: *mut Cache);
    pub fn xl_run_counted(cpu: *mut Cpu, counts: *mut Counts,
        published: extern "C" fn(*mut c_void, u64, *const u8, usize, u64), ctx: *mut c_void) -> c_int;
    pub fn xl_kick(cpu: *mut Cpu);
    pub fn xl_clear_exclusive(cpu: *mut Cpu);
    fn xl_abi_check(offsets: *const u32, count: usize) -> c_int;
    pub fn xl_cache_set_regprof(cache: *mut Cache, enable: c_int);
    pub fn xl_cache_snapshot(cpu: *mut Cpu) -> c_int;
    pub fn xl_cache_saved_pages(cache: *const Cache, out: *mut u64, cap: usize) -> usize;
    pub fn xl_cache_reuse(cpu: *mut Cpu) -> c_int;
    pub fn xl_cache_stats(cache: *const Cache, out: *mut u64);
    fn xl_cache_observe(cache: *mut Cache, cb: extern "C" fn(*const c_void, *const Cache, usize, usize, usize), ctx: *const c_void) -> usize;
    pub fn xl_regprof(cache: *const Cache, out: *mut u64);
    pub fn xl_classify(word: u32) -> c_int;
    pub fn xl_guest_hwcap() -> u64;
    pub fn xl_cache_enable_tags(cache: *mut Cache, mix: c_int) -> c_int;
    pub fn xl_prof_totals(out: *mut u64);
    pub fn xl_prof_thread_self() -> u32;
    pub fn xl_prof_sample(thread: u32, out: *mut Sample) -> c_int;
}

pub(crate) struct State {
    pub cpu: NonNull<Cpu>,
}

pub(crate) struct CacheOwner(NonNull<Cache>, Option<Arc<MemoryTrace>>, bool);
// SAFETY: concurrent xl_run calls share published blocks and take the translator's lock on
// a miss. Every other arena operation runs with the space's runners drained
// (task/space.rs `flush`) or reads metadata that does not change.
unsafe impl Send for CacheOwner {}
// SAFETY: as for Send.
unsafe impl Sync for CacheOwner {}
impl CacheOwner {
    pub fn new(dual: bool) -> Result<Self, Errno> {
        let mut error = 0;
        // SAFETY: C writes `error`, an int of this frame, only; the cache it returns has one
        // owner, the CacheOwner made from it.
        let p = unsafe { xl_cache_new_mode(ARENA_BYTES, dual.into(), &mut error) };
        let Some(p) = NonNull::new(p) else {
            // The Android and guest errno ABIs are both Linux aarch64. Keep the
            // original policy denial errno, including values not used by guest syscalls.
            #[cfg(target_os = "android")]
            return Err(Errno::from_linux_host(error));
            #[cfg(not(target_os = "android"))]
            return Err(crate::host::map_error(std::io::Error::from_raw_os_error(error)));
        };
        Ok(Self(p, None, false))
    }
    pub fn as_ptr(&self) -> *mut Cache { self.0.as_ptr() }
    pub fn counted(&self) -> bool { self.2 }
    pub fn enable_counts(&mut self) {
        // SAFETY: the cache lives while self does. C sets the flag only before the first
        // translation; task::cache::fresh calls this before any CPU is bound to the arena.
        unsafe { xl_cache_enable_counts(self.as_ptr()); }
        self.2 = true;
    }
    pub fn memory_trace(&self) -> Option<&Arc<MemoryTrace>> { self.1.as_ref() }
    pub fn watch(&mut self, trace: &Arc<MemoryTrace>) {
        let ptr = self.as_ptr();
        // SAFETY: C keeps the trace's address as the observer's context; self.1 holds an Arc of
        // it past xl_cache_free in drop, so it outlives every call. xlat.h asks for a fresh
        // cache: fresh() is the only caller.
        let bytes = unsafe { xl_cache_observe(ptr, memory::arena, Arc::as_ptr(trace).cast()) };
        trace.record(format_args!("alloc\t{ptr:p}\t{ARENA_BYTES}\t{bytes}"));
        self.1 = Some(trace.clone());
    }
}
impl Drop for CacheOwner {
    fn drop(&mut self) {
        let ptr = self.as_ptr();
        if let Some(trace) = self.memory_trace() { trace.record(format_args!("free\t{ptr:p}")); }
        // SAFETY: the cache is this owner's, shared only through the Arc of task::cache::Arena:
        // the last space or idle slot has let go of it. A CPU still bound to it runs no more
        // before it is bound again (Space::attach) or freed, and xl_cpu_free does not read it.
        unsafe { xl_cache_free(ptr); }
    }
}
// SAFETY: the worker owns execution. The kernel shares the allocation so that it can kick a
// running CPU (xl_kick only stores to an atomic), and binds or flushes one only while it is
// not running: its task holds no run lease, or the space's runners are drained.
unsafe impl Send for State {}
// SAFETY: as for Send.
unsafe impl Sync for State {}

impl State {
    pub fn new(guard: bool) -> Result<Self, Errno> {
        use crate::abi::{EINVAL, ENOMEM};
        let offsets = [size_of::<Cpu>(), align_of::<Cpu>(), offset_of!(Cpu, x),
            offset_of!(Cpu, sp), offset_of!(Cpu, pc), offset_of!(Cpu, nzcv),
            offset_of!(Cpu, tpidr), offset_of!(Cpu, fpcr), offset_of!(Cpu, fpsr),
            offset_of!(Cpu, v), offset_of!(Cpu, fault_addr), offset_of!(Cpu, fault_access),
            offset_of!(Cpu, insn)].map(|v| v as u32);
        // State owns the C allocation; the run loop borrows it.
        // SAFETY: `offsets` is an array of offsets.len() words; the new CPU has no other user yet.
        unsafe {
            if xl_abi_check(offsets.as_ptr(), offsets.len()) == 0 { return Err(EINVAL); }
            let cpu = NonNull::new(xl_cpu_new()).ok_or(ENOMEM)?;
            xl_cpu_set_guard(cpu.as_ptr(), guard.into());
            Ok(Self { cpu })
        }
    }
}
impl Drop for State {
    fn drop(&mut self) {
        // SAFETY: the last Arc is gone, so no space lists this CPU, and its task withdrew the
        // Lease that let other threads kick it (task.rs `Lease`) before letting go.
        unsafe { xl_cpu_free(self.cpu.as_ptr()); }
    }
}
