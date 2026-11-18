mod fs;
mod stdio;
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

fn map_error(err: io::Error) -> i32 {
    match err.raw_os_error() {
        Some(libc::EPERM) => abi::EPERM,
        Some(libc::ENOENT) => abi::ENOENT,
        Some(libc::EINTR) => abi::EINTR,
        Some(libc::EAGAIN) => abi::EAGAIN,
        Some(libc::EBADF) => abi::EBADF,
        Some(libc::ENOMEM) => abi::ENOMEM,
        Some(libc::EACCES) => abi::EACCES,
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
        Some(libc::EOVERFLOW) => abi::EOVERFLOW,
        _ => abi::EIO,
    }
}
