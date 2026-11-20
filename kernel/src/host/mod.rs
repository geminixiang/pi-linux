pub(crate) mod clock;
mod fs;
mod stdio;
pub(crate) mod socket;
pub(crate) mod pool;
pub(crate) use stdio::{HostWait, Stdio};
#[cfg(feature = "xlat")]
pub(crate) use stdio::WakeFd;
pub(crate) use fs::{DirStream, HostDirent, HostFile, open_at, open_root, read_link_at, stat_at, search_at};

use crate::abi;
use std::io;

fn errno() -> i32 {
    map_error(io::Error::last_os_error())
}

pub(crate) fn map_error(err: io::Error) -> i32 {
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

#[cfg(feature = "xlat")]
pub(crate) fn thread_cpu_ns() -> Option<u64> {
    let mut ts = std::mem::MaybeUninit::<libc::timespec>::uninit();
    if unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, ts.as_mut_ptr()) } != 0 {
        return None;
    }
    let ts = unsafe { ts.assume_init() };
    (ts.tv_sec as u64).checked_mul(1_000_000_000)?.checked_add(ts.tv_nsec as u64)
}

#[cfg(feature = "xlat")]
pub(crate) fn block_sigpipe() {
    // Guest writes turn EPIPE into a guest signal; never signal the embedder.
    unsafe {
        let mut set = std::mem::MaybeUninit::uninit();
        libc::sigemptyset(set.as_mut_ptr());
        libc::sigaddset(set.as_mut_ptr(), libc::SIGPIPE);
        libc::pthread_sigmask(libc::SIG_BLOCK, set.as_ptr(), std::ptr::null_mut());
    }
}

#[cfg(feature = "xlat")]
pub(crate) fn dup_file(fd: i32) -> Result<std::fs::File, i32> {
    use std::os::fd::FromRawFd;
    let copy = unsafe { libc::fcntl(fd, libc::F_DUPFD_CLOEXEC, 3) };
    if copy < 0 { return Err(errno()); }
    Ok(unsafe { std::fs::File::from_raw_fd(copy) })
}
