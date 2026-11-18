use super::errno;
use crate::abi::{self, Stat};
use std::fs::File;
use std::os::fd::{AsRawFd, FromRawFd};

pub(crate) struct Stdio(File);

impl Stdio {
    pub(crate) fn capture(host_fd: i32) -> Result<Option<Self>, i32> {
        let fd = unsafe { libc::fcntl(host_fd, libc::F_DUPFD_CLOEXEC, 3) };
        if fd < 0 {
            return match errno() { abi::EBADF => Ok(None), e => Err(e) };
        }
        Ok(Some(Self(unsafe { File::from_raw_fd(fd) })))
    }

    pub(crate) fn stat(&self) -> Result<Stat, i32> { super::fs::fstat(self.0.as_raw_fd()) }

    pub(crate) fn writev(&self, data: &[Vec<u8>]) -> Result<usize, i32> {
        if data.is_empty() { return Ok(0); }
        let vec: Vec<_> = data.iter().map(|buf| libc::iovec {
            iov_base: buf.as_ptr().cast_mut().cast(), iov_len: buf.len(),
        }).collect();
        let r = unsafe { libc::writev(self.0.as_raw_fd(), vec.as_ptr(), vec.len() as i32) };
        if r < 0 { Err(errno()) } else { Ok(r as usize) }
    }
}
