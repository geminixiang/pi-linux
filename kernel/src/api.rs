//! C callers own the pointers and must not free a handle while a call uses it.
use crate::{abi::{self, Errno}, fs::Vfs, host, task::{self, Command, Config, Instance, Proc, Setup, TEST_PANIC, TEST_WILD, panic_message}};
use std::cell::RefCell;
use std::ffi::{CStr, CString, OsStr, c_char, c_int};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::ptr;
use std::sync::Arc;
use std::time::Duration;

mod file;
// The numbers of include/pilinux.h (PL_E_ARG is -ARG, and so on). The header and this file
// are written by hand; tests/embed.c compares the two through pl_test_abi.
const ABI_VERSION: u32 = 1;
const E_ARG: c_int = 4096;
const E_ABI: c_int = 4097;
const E_FAILED: c_int = 4098;
const MOUNT_RDONLY: u32 = 1;
const MOUNT_NOMODE: u32 = 2;
const FAULT_GUARD: u32 = 1;
const CACHE_DUAL: u32 = 2;
const STORE_BOOTSTRAP: u32 = 4;
thread_local! { static ERROR: RefCell<CString> = RefCell::new(CString::default()); }

#[repr(C)]
pub struct Mount { host: *const c_char, guest: *const c_char, flags: u32 }
#[repr(C)]
pub struct Open {
    abi: u32, store: *const c_char, ram: u64, max_tasks: u32, cpus: u32, log: i32,
    mounts: *const Mount, nmounts: usize, dns: *const *const c_char, ndns: usize, flags: u32,
}
#[repr(C)]
pub struct Spawn {
    argv: *const *const c_char, envp: *const *const c_char, cwd: *const c_char,
    stdin: c_int, stdout: c_int, stderr: c_int,
}
// The handle wraps the Arc rather than exposing an Arc raw pointer to C.
pub struct Handle(Arc<Instance>);

/// What a `pl_*` call fails with: one of pilinux.h's own codes, which lie above every
/// errno, or a Linux errno from the guest kernel. C sees `code()`.
#[derive(Clone, Copy)]
enum ApiError {
    /// PL_E_ARG
    Arg,
    /// PL_E_ABI
    Abi,
    /// PL_E_FAILED
    Failed,
    Errno(Errno),
}
// The two that only this file raises, under the names the header gives them.
const ARG: ApiError = ApiError::Arg;
const ABI: ApiError = ApiError::Abi;

impl ApiError {
    fn code(self) -> c_int {
        match self {
            Self::Arg => -E_ARG,
            Self::Abi => -E_ABI,
            Self::Failed => -E_FAILED,
            Self::Errno(errno) => -errno.number(),
        }
    }
}

impl From<Errno> for ApiError {
    fn from(errno: Errno) -> Self { Self::Errno(errno) }
}

impl From<task::Error> for ApiError {
    fn from(error: task::Error) -> Self {
        match error { task::Error::Failed => Self::Failed, task::Error::Errno(errno) => Self::Errno(errno) }
    }
}

fn error(message: String) -> *const c_char {
    ERROR.with(|v| {
        *v.borrow_mut() = CString::new(message.replace('\0', " ")).unwrap();
        v.borrow().as_ptr()
    })
}

fn boundary<T>(inst: Option<&Instance>, op: impl FnOnce() -> Result<T, ApiError>) -> Result<T, ApiError> {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(op)) {
        Ok(Ok(v)) => Ok(v),
        Ok(Err(e)) => {
            error(match e {
                ApiError::Arg => "invalid argument".into(),
                ApiError::Abi => "ABI version mismatch".into(),
                ApiError::Failed => inst.and_then(Instance::failure).unwrap_or_else(|| task::Error::Failed.to_string()),
                ApiError::Errno(errno) => task::Error::Errno(errno).to_string(),
            });
            Err(e)
        }
        Err(panic) => {
            let msg = panic_message(&panic);
            if let Some(inst) = inst { inst.fail(msg.clone()); }
            error(msg);
            Err(ApiError::Failed)
        }
    }
}

fn call(inst: Option<&Instance>, op: impl FnOnce() -> Result<(), ApiError>) -> c_int {
    boundary(inst, op).map_or_else(ApiError::code, |()| 0)
}
/// # Safety
/// `p` is NULL or a NUL-terminated string that outlives 'a and does not change meanwhile.
unsafe fn bytes<'a>(p: *const c_char) -> Result<&'a [u8], ApiError> {
    // SAFETY: the function's contract.
    if p.is_null() { Err(ARG) } else { Ok(unsafe { CStr::from_ptr(p) }.to_bytes()) }
}
/// # Safety
/// `p` is NULL or a NULL-terminated array of strings as `bytes` takes them, outliving 'a.
unsafe fn strings<'a>(mut p: *const *const c_char) -> Result<Vec<&'a [u8]>, ApiError> {
    let mut values = Vec::new();
    if p.is_null() { return Ok(values); }
    let mut left: usize = 2 << 20;
    loop {
        // SAFETY: the function's contract: `p` is inside the array, at its terminator at most.
        let item = unsafe { *p };
        if item.is_null() { return Ok(values); }
        // SAFETY: the function's contract, for each entry.
        let value = unsafe { bytes(item) }?;
        left = left.checked_sub(value.len() + 9).ok_or(abi::E2BIG)?;
        values.push(value);
        // SAFETY: `item` was not the terminator, so the next entry is in the array.
        p = unsafe { p.add(1) };
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn pl_open(cfg: *const Open, out: *mut *mut Handle) -> c_int {
    // SAFETY: the caller's contract (include/pilinux.h): `out` is NULL or writable, `cfg` is
    // NULL or a pl_config whose arrays hold nmounts and ndns entries and whose strings are
    // NUL-terminated, all live across the call. Only `abi`, the first word, is read before
    // the version is known to match this layout.
    call(None, || unsafe {
        if out.is_null() { return Err(ARG); }
        *out = ptr::null_mut();
        if cfg.is_null() { return Err(ARG); }
        if cfg.cast::<u32>().read() != ABI_VERSION { return Err(ABI); }
        let cfg = &*cfg;
        if cfg.nmounts > 64 || cfg.nmounts != 0 && cfg.mounts.is_null() || cfg.ndns > crate::fs::dns::MAX_SERVERS
            || cfg.ndns != 0 && cfg.dns.is_null() || cfg.flags & !(FAULT_GUARD | CACHE_DUAL | STORE_BOOTSTRAP) != 0 || cfg.log < -1 {
            return Err(ARG);
        }
        let dns = if cfg.ndns == 0 { &[] } else { std::slice::from_raw_parts(cfg.dns, cfg.ndns) };
        let dns = dns.iter().map(|p| bytes(*p)).collect::<Result<Vec<_>, _>>()?;
        let resolv = crate::fs::dns::resolv_conf(dns).map_err(|_| ARG)?;
        let store = Path::new(OsStr::from_bytes(bytes(cfg.store)?));
        let mounts = if cfg.nmounts == 0 { &[] } else { std::slice::from_raw_parts(cfg.mounts, cfg.nmounts) };
        let (mut fs, recovery) = match mounts {
            [m] if bytes(m.guest)? == b"/" => {
                if m.flags & !(MOUNT_RDONLY | MOUNT_NOMODE) != 0 { return Err(ARG); }
                let _ = host::open_root(store)?;
                (Vfs::open_root(Path::new(OsStr::from_bytes(bytes(m.host)?)))?, None)
            }
            _ => {
                let (fs, report) = Vfs::open_store(store)?;
                (fs, Some(report))
            }
        };
        if recovery.is_some() {
            for m in mounts {
                let guest = bytes(m.guest)?;
                if !guest.starts_with(b"/") || guest == b"/" || m.flags & !(MOUNT_RDONLY | MOUNT_NOMODE) != 0 { return Err(ARG); }
                fs.attach_host(guest, Path::new(OsStr::from_bytes(bytes(m.host)?)), m.flags & MOUNT_NOMODE != 0)?;
            }
        }
        let mut config = Config::default();
        if cfg.ram != 0 { config.ram_bytes = usize::try_from(cfg.ram).map_err(|_| ARG)?; }
        if cfg.cpus > 64 { return Err(ARG); }
        if cfg.cpus != 0 { config.cpus = cfg.cpus; }
        if cfg.max_tasks != 0 { config.max_tasks = cfg.max_tasks; }
        config.dual = cfg.flags & CACHE_DUAL != 0;
        config.fault_guard = cfg.flags & FAULT_GUARD != 0;
        // Fail at open, even when the app did not yet submit a guest command.
        drop(crate::xl::CacheOwner::new(config.dual)?);
        if config.fault_guard {
            let failure = crate::xl::xl_guard_init();
            if failure != 0 {
                return Err(host::map_error(std::io::Error::from_raw_os_error(failure)).into());
            }
        }
        let log = if cfg.log == -1 { None } else { Some(host::dup_file(cfg.log)?) };
        fs.write_resolv_conf(&resolv)?;
        // A store gets the system mounts unless the caller is still laying down its tree.
        let system = recovery.is_some() && cfg.flags & STORE_BOOTSTRAP == 0;
        let inst = Instance::new(fs, Setup { system, config, log, ..Setup::default() })?;
        if let Some(r) = recovery
            && (r.journal_tail != 0 || r.garbage != 0 || !r.torn.is_empty() || !r.missing.is_empty()) {
            inst.write_log(format!("store recovery: {r:?}").as_bytes());
        }
        *out = Box::into_raw(Box::new(Handle(inst)));
        Ok(())
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn pl_close(handle: *mut Handle) -> c_int {
    if handle.is_null() { return call(None, || Err(ARG)); }
    // Retain a reference for marking failure if closing unwinds.
    // SAFETY: a non-null handle is one pl_open returned (Box::into_raw), and no call races
    // its destruction (include/pilinux.h); the caller does not use it after this.
    let h = unsafe { Box::from_raw(handle) };
    call(Some(&h.0), || Ok(h.0.close()?))
}

#[unsafe(no_mangle)]
pub extern "C" fn pl_last_error(handle: *const Handle) -> *const c_char {
    // SAFETY: NULL or a live handle from pl_open, which no call may race destroying.
    let inst = unsafe { handle.as_ref() }.map(|h| h.0.as_ref());
    boundary(inst, || Ok(inst.and_then(Instance::failure).map_or_else(
        || ERROR.with(|e| e.borrow().as_ptr()), error)))
        .unwrap_or_else(|_| ERROR.with(|e| e.borrow().as_ptr()))
}

#[unsafe(no_mangle)]
pub extern "C" fn pl_spawn(handle: *const Handle, args: *const Spawn, out: *mut *mut Proc) -> c_int {
    spawn(handle, args, out, false)
}

#[unsafe(no_mangle)]
pub extern "C" fn pl_test_spawn_timed(handle: *const Handle, args: *const Spawn, out: *mut *mut Proc) -> c_int {
    spawn(handle, args, out, true)
}

fn spawn(handle: *const Handle, args: *const Spawn, out: *mut *mut Proc, measure_cpu: bool) -> c_int {
    // SAFETY: as in pl_last_error.
    let h = unsafe { handle.as_ref() };
    // SAFETY: the caller's contract: `out` is NULL or writable; `args` is NULL or a pl_spawn
    // whose argv and envp are NULL or NULL-terminated arrays of strings and whose cwd is NULL
    // or a string, all live across the call.
    call(h.map(|h| h.0.as_ref()), || unsafe {
        if out.is_null() { return Err(ARG); }
        *out = ptr::null_mut();
        let h = h.ok_or(ARG)?;
        h.0.check()?;
        let args = args.as_ref().ok_or(ARG)?;
        let cwd = if args.cwd.is_null() { None } else { Some(bytes(args.cwd)?) };
        if cwd.is_some_and(|p| !p.starts_with(b"/")) { return Err(ARG); }
        let argv = strings(args.argv)?;
        if argv.first().is_none_or(|p| p.is_empty()) { return Err(ARG); }
        let env = strings(args.envp)?;
        *out = Box::into_raw(Box::new(h.0.spawn(Command {
            argv: &argv, env: &env, cwd, stdio: [args.stdin, args.stdout, args.stderr], strict_stdio: true, measure_cpu,
        })?));
        Ok(())
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn pl_wait(proc: *const Proc, timeout: i64, status: *mut c_int) -> c_int {
    // SAFETY: NULL or a live process from pl_spawn, not freed while a call uses it.
    let p = unsafe { proc.as_ref() };
    call(p.map(|p| p.instance.as_ref()), || {
        let p = p.ok_or(ARG)?;
        if status.is_null() || timeout < -1 { return Err(ARG); }
        let duration = (timeout >= 0).then(|| Duration::from_millis(timeout as u64));
        // SAFETY: the caller's contract: a non-null `status` is a writable int.
        unsafe { *status = p.wait(duration)?; }
        Ok(())
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn pl_test_cpu_ns(proc: *const Proc, out: *mut u64) -> c_int {
    // SAFETY: as in pl_wait.
    let p = unsafe { proc.as_ref() };
    call(p.map(|p| p.instance.as_ref()), || {
        let p = p.ok_or(ARG)?;
        if out.is_null() { return Err(ARG); }
        // SAFETY: the caller's contract: a non-null `out` is a writable word.
        unsafe { *out = p.cpu_ns()?; }
        Ok(())
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn pl_test_fsck(path: *const c_char, out: *mut u64) -> c_int {
    // SAFETY: the caller's contract: `path` is NULL or a string, and a non-null `out` holds
    // the four words written.
    call(None, || unsafe {
        if out.is_null() { return Err(ARG); }
        let dir = Path::new(OsStr::from_bytes(bytes(path)?));
        let report = crate::fsck(dir)?;
        let counts = [report.journal_tail, report.garbage,
                      report.torn.len() as u64, report.missing.len() as u64];
        out.copy_from_nonoverlapping(counts.as_ptr(), counts.len());
        Ok(())
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn pl_test_pool(handle: *const Handle, audit: c_int, out: *mut u64) -> c_int {
    // SAFETY: as in pl_last_error.
    let h = unsafe { handle.as_ref() };
    call(h.map(|h| h.0.as_ref()), || {
        if out.is_null() { return Err(ARG); }
        let result = h.ok_or(ARG)?.0.test_pool(audit != 0)?;
        // SAFETY: the caller's contract: a non-null `out` holds two words, the length of `result`.
        unsafe { out.copy_from_nonoverlapping(result.as_ptr(), result.len()); }
        Ok(())
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn pl_kill(proc: *const Proc, signo: c_int) -> c_int {
    // SAFETY: as in pl_wait.
    let p = unsafe { proc.as_ref() };
    call(p.map(|p| p.instance.as_ref()), || {
        if !(0..=64).contains(&signo) { return Err(ARG); }
        Ok(p.ok_or(ARG)?.kill(signo as u8)?)
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn pl_proc_free(proc: *mut Proc) {
    // SAFETY: a non-null process is one pl_spawn returned (Box::into_raw); the caller frees it
    // once and uses it no more.
    if !proc.is_null() { let _ = call(None, || { drop(unsafe { Box::from_raw(proc) }); Ok(()) }); }
}

#[unsafe(no_mangle)]
pub extern "C" fn pl_test_fault(handle: *const Handle, kind: c_int) -> c_int {
    // SAFETY: as in pl_last_error.
    let h = unsafe { handle.as_ref() };
    call(h.map(|h| h.0.as_ref()), || Ok(h.ok_or(ARG)?.0.test_fault(kind)?))
}

/// Test only: this library's copy of the numbers in include/pilinux.h, for tests/embed.c to
/// hold against the compiler's: the size and field offsets of pl_mount, pl_config, pl_spawn
/// and pl_stat, then the constants. Writes at most `n` values and returns how many there are.
#[unsafe(no_mangle)]
pub extern "C" fn pl_test_abi(out: *mut u64, n: usize) -> c_int {
    use std::mem::{offset_of, size_of};
    if out.is_null() { return ARG.code(); }
    let layout = [
        size_of::<Mount>(), offset_of!(Mount, host), offset_of!(Mount, guest), offset_of!(Mount, flags),
        size_of::<Open>(), offset_of!(Open, abi), offset_of!(Open, store), offset_of!(Open, ram), offset_of!(Open, max_tasks),
        offset_of!(Open, cpus), offset_of!(Open, log), offset_of!(Open, mounts), offset_of!(Open, nmounts), offset_of!(Open, dns),
        offset_of!(Open, ndns), offset_of!(Open, flags),
        size_of::<Spawn>(), offset_of!(Spawn, argv), offset_of!(Spawn, envp), offset_of!(Spawn, cwd), offset_of!(Spawn, stdin),
        offset_of!(Spawn, stdout), offset_of!(Spawn, stderr),
    ];
    let constants = [
        ABI_VERSION, E_ARG as u32, E_ABI as u32, E_FAILED as u32, MOUNT_RDONLY, MOUNT_NOMODE, FAULT_GUARD, CACHE_DUAL, STORE_BOOTSTRAP,
        abi::O_RDONLY, abi::O_WRONLY, abi::O_RDWR, abi::O_CREAT, abi::O_EXCL, abi::O_TRUNC, abi::O_APPEND,
        TEST_PANIC as u32, TEST_WILD as u32,
    ];
    let values: Vec<u64> = layout.into_iter().chain(file::stat_layout()).map(|v| v as u64)
        .chain(constants.into_iter().map(u64::from)).collect();
    // SAFETY: the caller's contract: `out` holds `n` words, and at most `n` are written.
    unsafe { out.copy_from_nonoverlapping(values.as_ptr(), values.len().min(n)); }
    values.len() as c_int
}
