pub(crate) mod clock;
mod fs;
mod stdio;
pub(crate) mod socket;
pub(crate) mod pool;
pub(crate) use stdio::{HostWait, Stdio};
pub(crate) use stdio::WakeFd;
pub(crate) use fs::{DirStream, HostDirent, HostFile, open_at, open_root, read_link_at, stat_at, search_at};

use crate::abi::{self, Errno};
use std::io;

fn errno() -> Errno {
    map_error(io::Error::last_os_error())
}

pub(crate) fn map_error(err: io::Error) -> Errno {
    match err.raw_os_error() {
        Some(libc::EPERM) => abi::EPERM,
        Some(libc::ENOENT) => abi::ENOENT,
        Some(libc::EINTR) => abi::EINTR,
        Some(libc::EAGAIN) => abi::EAGAIN,
        Some(libc::EBADF) => abi::EBADF,
        Some(libc::ENOMEM) => abi::ENOMEM,
        Some(libc::EACCES) => abi::EACCES,
        Some(libc::EBUSY) => abi::EBUSY,
        Some(libc::EEXIST) => abi::EEXIST,
        Some(libc::EXDEV) => abi::EXDEV,
        Some(libc::ENOTDIR) => abi::ENOTDIR,
        Some(libc::EISDIR) => abi::EISDIR,
        Some(libc::EINVAL) => abi::EINVAL,
        Some(libc::ENFILE) => abi::ENFILE,
        Some(libc::EMFILE) => abi::EMFILE,
        Some(libc::ENOTTY) => abi::ENOTTY,
        Some(libc::ENOSPC) => abi::ENOSPC,
        Some(libc::EROFS) => abi::EROFS,
        Some(libc::EPIPE) => abi::EPIPE,
        Some(libc::ELOOP) => abi::ELOOP,
        Some(libc::ENAMETOOLONG) => abi::ENAMETOOLONG,
        Some(libc::ENOSYS) => abi::ENOSYS,
        Some(libc::ENOTSUP) => abi::ENOTSUP,
        Some(libc::EOVERFLOW) => abi::EOVERFLOW,
        Some(libc::ENOTSOCK) => abi::ENOTSOCK,
        Some(libc::EDESTADDRREQ) => abi::EDESTADDRREQ,
        Some(libc::EMSGSIZE) => abi::EMSGSIZE,
        Some(libc::EPROTOTYPE) => abi::EPROTOTYPE,
        Some(libc::ENOPROTOOPT) => abi::ENOPROTOOPT,
        Some(libc::EPROTONOSUPPORT) => abi::EPROTONOSUPPORT,
        Some(libc::ESOCKTNOSUPPORT) => abi::ESOCKTNOSUPPORT,
        Some(libc::EAFNOSUPPORT) => abi::EAFNOSUPPORT,
        Some(libc::EADDRINUSE) => abi::EADDRINUSE,
        Some(libc::EADDRNOTAVAIL) => abi::EADDRNOTAVAIL,
        Some(libc::ENETDOWN) => abi::ENETDOWN,
        Some(libc::ENETUNREACH) => abi::ENETUNREACH,
        Some(libc::ENETRESET) => abi::ENETRESET,
        Some(libc::ECONNABORTED) => abi::ECONNABORTED,
        Some(libc::ECONNRESET) => abi::ECONNRESET,
        Some(libc::ENOBUFS) => abi::ENOBUFS,
        Some(libc::EISCONN) => abi::EISCONN,
        Some(libc::ENOTCONN) => abi::ENOTCONN,
        Some(libc::ETIMEDOUT) => abi::ETIMEDOUT,
        Some(libc::ECONNREFUSED) => abi::ECONNREFUSED,
        Some(libc::EHOSTUNREACH) => abi::EHOSTUNREACH,
        Some(libc::EALREADY) => abi::EALREADY,
        Some(libc::EINPROGRESS) => abi::EINPROGRESS,
        _ => abi::EIO,
    }
}

pub(crate) fn thread_cpu_ns() -> Option<u64> {
    let mut ts = std::mem::MaybeUninit::<libc::timespec>::uninit();
    // SAFETY: the pointer is to a timespec of this frame, which clock_gettime only writes.
    if unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, ts.as_mut_ptr()) } != 0 {
        return None;
    }
    // SAFETY: clock_gettime returned 0, so it filled in the timespec.
    let ts = unsafe { ts.assume_init() };
    (ts.tv_sec as u64).checked_mul(1_000_000_000)?.checked_add(ts.tv_nsec as u64)
}

/// The CPU clock of a host thread: user and system time, readable from any
/// thread while that thread lives. Each guest task runs on its own host thread,
/// so this is the task's CPU time (translated code and kernel work).
#[derive(Clone, Copy)]
pub(crate) struct CpuClock(#[cfg(target_os = "macos")] libc::mach_port_t, #[cfg(not(target_os = "macos"))] libc::clockid_t);

#[cfg(not(target_os = "macos"))]
unsafe extern "C" {
    fn pthread_getcpuclockid(thread: libc::pthread_t, clock: *mut libc::clockid_t) -> libc::c_int;
}

impl CpuClock {
    /// The calling thread's clock.
    pub(crate) fn current() -> Option<Self> {
        #[cfg(target_os = "macos")]
        // SAFETY: pthread_self is the calling thread, which is alive while it asks.
        return Some(Self(unsafe { libc::pthread_mach_thread_np(libc::pthread_self()) }));
        #[cfg(not(target_os = "macos"))]
        {
            let mut id = 0;
            // SAFETY: the calling thread is alive, and `id` is a clockid_t of this frame.
            (unsafe { pthread_getcpuclockid(libc::pthread_self(), &mut id) } == 0).then_some(Self(id))
        }
    }

    #[cfg(target_os = "macos")]
    pub(crate) fn ns(self) -> Option<u64> {
        let mut info = std::mem::MaybeUninit::<libc::thread_basic_info>::zeroed();
        let mut count = libc::THREAD_BASIC_INFO_COUNT;
        // SAFETY: `info` has room for THREAD_BASIC_INFO_COUNT words, the count passed in. A port
        // of a thread that has exited fails with an error, not a fault (`ns` is "while it lives").
        let r = unsafe { libc::thread_info(self.0, libc::THREAD_BASIC_INFO as libc::thread_flavor_t, info.as_mut_ptr().cast(), &mut count) };
        if r != 0 { return None; }
        // SAFETY: zeroed is a valid thread_basic_info (integers only), and thread_info filled it.
        let info = unsafe { info.assume_init() };
        let us = |t: libc::time_value_t| t.seconds as u64 * 1_000_000 + t.microseconds as u64;
        Some((us(info.user_time) + us(info.system_time)) * 1000)
    }

    #[cfg(not(target_os = "macos"))]
    pub(crate) fn ns(self) -> Option<u64> {
        let mut ts = std::mem::MaybeUninit::<libc::timespec>::uninit();
        // SAFETY: as in thread_cpu_ns; a clock of a thread that has exited fails with EINVAL.
        if unsafe { libc::clock_gettime(self.0, ts.as_mut_ptr()) } != 0 { return None; }
        // SAFETY: clock_gettime returned 0, so it filled in the timespec.
        let ts = unsafe { ts.assume_init() };
        Some(ts.tv_sec as u64 * 1_000_000_000 + ts.tv_nsec as u64)
    }
}

pub(crate) fn block_sigpipe() {
    // Guest writes turn EPIPE into a guest signal; never signal the embedder.
    // SAFETY: sigemptyset initializes the set before sigaddset and pthread_sigmask read it;
    // the mask changes only for the calling thread, a worker this crate started.
    unsafe {
        let mut set = std::mem::MaybeUninit::uninit();
        libc::sigemptyset(set.as_mut_ptr());
        libc::sigaddset(set.as_mut_ptr(), libc::SIGPIPE);
        libc::pthread_sigmask(libc::SIG_BLOCK, set.as_ptr(), std::ptr::null_mut());
    }
}

pub(crate) fn dup_file(fd: i32) -> Result<std::fs::File, Errno> {
    use std::os::fd::FromRawFd;
    // SAFETY: F_DUPFD_CLOEXEC reads no memory; a bad `fd` is an error.
    let copy = unsafe { libc::fcntl(fd, libc::F_DUPFD_CLOEXEC, 3) };
    if copy < 0 { return Err(errno()); }
    // SAFETY: `copy` is a new descriptor that nothing else owns.
    Ok(unsafe { std::fs::File::from_raw_fd(copy) })
}
