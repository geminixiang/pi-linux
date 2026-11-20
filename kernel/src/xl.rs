use std::ffi::{c_int, c_void};
use std::mem::{align_of, offset_of, size_of};
use std::ptr::NonNull;
use std::sync::Arc;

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

unsafe extern "C" {
    fn xl_cpu_new() -> *mut Cpu;
    fn xl_cpu_free(cpu: *mut Cpu);
    fn xl_cache_new_mode(bytes: usize, dual: c_int, error: *mut c_int) -> *mut Cache;
    pub fn xl_guard_init() -> c_int;
    fn xl_cpu_set_guard(cpu: *mut Cpu, enabled: c_int);
    pub fn xl_test_wild(cpu: *mut Cpu, detail: *mut c_int) -> c_int;
    pub fn xl_cache_error(cache: *const Cache) -> c_int;
    fn xl_cache_free(cache: *mut Cache);
    pub fn xl_cpu_set_pool(cpu: *mut Cpu, base: *const c_void, bytes: usize);
    pub fn xl_cpu_bind(cpu: *mut Cpu, root: *const u64, cache: *mut Cache);
    pub fn xl_tlb_flush(cpu: *mut Cpu);
    pub fn xl_cache_flush(cache: *mut Cache);
    pub fn xl_run(cpu: *mut Cpu) -> c_int;
    pub fn xl_run_profile(cpu: *mut Cpu, phase: extern "C" fn(c_int)) -> c_int;
    pub fn xl_kick(cpu: *mut Cpu);
    pub fn xl_clear_exclusive(cpu: *mut Cpu);
    fn xl_abi_check(offsets: *const u32, count: usize) -> c_int;
    pub fn xl_cache_set_regprof(cache: *mut Cache, enable: c_int);
    pub fn xl_cache_snapshot(cpu: *mut Cpu) -> c_int;
    pub fn xl_cache_saved_pages(cache: *const Cache, out: *mut u64, cap: usize) -> usize;
    pub fn xl_cache_reuse(cpu: *mut Cpu) -> c_int;
    pub fn xl_cache_stats(cache: *const Cache, out: *mut u64);
    pub fn xl_regprof(cache: *const Cache, out: *mut u64);
    pub fn xl_classify(word: u32) -> c_int;
}

pub(crate) struct State {
    pub cpu: NonNull<Cpu>,
    pub cache: Arc<CacheOwner>,
}

pub(crate) struct CacheOwner(NonNull<Cache>);
// Access to the C arena (including stats/flush) requires the instance lock
// and no outstanding lease, or the sole arena run lease outside that lock.
unsafe impl Send for CacheOwner {}
unsafe impl Sync for CacheOwner {}
impl CacheOwner {
    pub fn new(dual: bool) -> Result<Self, i32> {
        let mut error = 0;
        let p = unsafe { xl_cache_new_mode(32 << 20, dual.into(), &mut error) };
        NonNull::new(p).map(Self).ok_or_else(|| {
            // The Android and guest errno ABIs are both Linux aarch64. Keep the
            // original policy denial errno, including values not used by guest syscalls.
            #[cfg(target_os = "android")]
            { error }
            #[cfg(not(target_os = "android"))]
            { crate::host::map_error(std::io::Error::from_raw_os_error(error)) }
        })
    }
    pub fn as_ptr(&self) -> *mut Cache { self.0.as_ptr() }
}
impl Drop for CacheOwner {
    fn drop(&mut self) { unsafe { xl_cache_free(self.as_ptr()); } }
}
// The allocations have a single owner and no C thread affinity. A Task
// transfers ownership once to its worker; concurrent kicks are atomic in C.
unsafe impl Send for State {}

impl State {
    pub fn new(dual: bool, guard: bool) -> Result<Self, i32> {
        Self::with_cache(Arc::new(CacheOwner::new(dual)?), guard)
    }

    pub fn with_cache(cache: Arc<CacheOwner>, guard: bool) -> Result<Self, i32> {
        use crate::abi::{EINVAL, ENOMEM};
        let offsets = [size_of::<Cpu>(), align_of::<Cpu>(), offset_of!(Cpu, x),
            offset_of!(Cpu, sp), offset_of!(Cpu, pc), offset_of!(Cpu, nzcv),
            offset_of!(Cpu, tpidr), offset_of!(Cpu, fpcr), offset_of!(Cpu, fpsr),
            offset_of!(Cpu, v), offset_of!(Cpu, fault_addr), offset_of!(Cpu, fault_access),
            offset_of!(Cpu, insn)].map(|v| v as u32);
        // Both pointers are freed here or by the owner below, never by the C run loop.
        unsafe {
            if xl_abi_check(offsets.as_ptr(), offsets.len()) == 0 { return Err(EINVAL); }
            let cpu = NonNull::new(xl_cpu_new()).ok_or(ENOMEM)?;
            xl_cpu_set_guard(cpu.as_ptr(), guard.into());
            Ok(Self { cpu, cache })
        }
    }
}
impl Drop for State {
    fn drop(&mut self) {
        unsafe { xl_cpu_free(self.cpu.as_ptr()); }
    }
}
