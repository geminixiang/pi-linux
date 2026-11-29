//! Host INET sockets. Host numbers and pointers stay on this side of the ABI.
use super::{errno, stdio};
use crate::abi::*;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::sync::Arc;

mod address;
mod options;
pub(crate) use address::Address;

pub(crate) struct Socket {
    fd: OwnedFd,
    /// Options Darwin lacks or does differently, remembered and read back but
    /// never sent to the host (options.rs `emulated`).
    #[cfg(target_os = "macos")]
    emulated: [std::sync::atomic::AtomicI32; options::EMULATED],
}

impl AsRawFd for Socket {
    fn as_raw_fd(&self) -> i32 { self.fd.as_raw_fd() }
}

fn result(rc: i32) -> Result<(), Errno> { if rc < 0 { Err(errno()) } else { Ok(()) } }
fn size(rc: libc::ssize_t) -> Result<usize, Errno> { if rc < 0 { Err(errno()) } else { Ok(rc as usize) } }

impl Socket {
    fn adopt(fd: i32) -> Result<Arc<Self>, Errno> {
        result(fd)?;
        let socket = Self {
            // SAFETY: `result` passed, so `fd` is a new descriptor that nothing else owns.
            fd: unsafe { OwnedFd::from_raw_fd(fd) },
            #[cfg(target_os = "macos")]
            emulated: Default::default(),
        };
        #[cfg(target_os = "macos")]
        {
            // SAFETY: F_SETFD reads no memory.
            result(unsafe { libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) })?;
            stdio::nonblocking(fd, stdio::status_flags(fd)?)?;
            socket.set_int(libc::SOL_SOCKET, libc::SO_NOSIGPIPE, 1)?;
        }
        Ok(Arc::new(socket))
    }

    pub(crate) fn new(domain: i32, kind: i32, proto: i32) -> Result<Arc<Self>, Errno> {
        let family = match domain { 2 => libc::AF_INET, 10 => libc::AF_INET6, _ => return Err(EAFNOSUPPORT) };
        let kind = match (kind, proto) {
            (1, 0 | 6) => libc::SOCK_STREAM, (2, 0 | 17) => libc::SOCK_DGRAM,
            (1 | 2, _) => return Err(EPROTONOSUPPORT), _ => return Err(ESOCKTNOSUPPORT),
        };
        #[cfg(not(target_os = "macos"))]
        let kind = kind | libc::SOCK_CLOEXEC | libc::SOCK_NONBLOCK;
        // SAFETY: socket reads no memory.
        Self::adopt(unsafe { libc::socket(family, kind, proto) })
    }

    pub(crate) fn bind(&self, addr: &Address) -> Result<(), Errno> {
        // SAFETY: `addr` is initialized storage of at least addr.len() bytes (socket/address.rs).
        result(unsafe { libc::bind(self.as_raw_fd(), addr.ptr(), addr.len()) })
    }

    pub(crate) fn connect(&self, addr: &Address) -> Result<(), Errno> {
        // SAFETY: as in bind.
        result(unsafe { libc::connect(self.as_raw_fd(), addr.ptr(), addr.len()) })
    }

    pub(crate) fn listen(&self, backlog: i32) -> Result<(), Errno> {
        // SAFETY: listen reads no memory.
        result(unsafe { libc::listen(self.as_raw_fd(), backlog.max(0)) })
    }

    pub(crate) fn accept(&self) -> Result<(Arc<Self>, Address), Errno> {
        let mut addr = Address::empty();
        let (ptr, len) = addr.output();
        // SAFETY: `ptr` and `len` are `addr`'s storage and its size: the host writes at most
        // that many bytes there and the length it would have needed into `len`.
        #[cfg(target_os = "macos")]
        let fd = unsafe { libc::accept(self.as_raw_fd(), ptr, len) };
        // SAFETY: as for accept above.
        #[cfg(not(target_os = "macos"))]
        let fd = unsafe { libc::accept4(self.as_raw_fd(), ptr, len, libc::SOCK_NONBLOCK | libc::SOCK_CLOEXEC) };
        Ok((Self::adopt(fd)?, addr))
    }

    pub(crate) fn name(&self, peer: bool) -> Result<Address, Errno> {
        let mut addr = Address::empty();
        let (ptr, len) = addr.output();
        let op = if peer { libc::getpeername } else { libc::getsockname };
        // SAFETY: as in accept: `addr`'s storage and its size.
        result(unsafe { op(self.as_raw_fd(), ptr, len) })?;
        Ok(addr)
    }

    pub(crate) fn shutdown(&self, how: i32) -> Result<(), Errno> {
        let how = match how { 0 => libc::SHUT_RD, 1 => libc::SHUT_WR, 2 => libc::SHUT_RDWR, _ => return Err(EINVAL) };
        // SAFETY: shutdown reads no memory.
        result(unsafe { libc::shutdown(self.as_raw_fd(), how) })
    }

    pub(crate) fn send(&self, data: &[u8], addr: Option<&Address>, flags: u32) -> Result<usize, Errno> {
        let (ptr, len) = addr.map_or((std::ptr::null(), 0), |a| (a.ptr(), a.len()));
        #[allow(unused_mut, reason = "Android adds MSG_NOSIGNAL below; Darwin sets SO_NOSIGPIPE instead")]
        let mut host = (if flags & 1 != 0 { libc::MSG_OOB } else { 0 }) |
                       (if flags & 4 != 0 { libc::MSG_DONTROUTE } else { 0 });
        // Darwin's SO_NOSIGPIPE is enabled on creation (including accept).
        #[cfg(not(target_os = "macos"))]
        { host |= libc::MSG_NOSIGNAL; }
        // SAFETY: the host reads data.len() bytes of `data`, and the address as in bind, or
        // none (null, 0).
        size(unsafe { libc::sendto(self.as_raw_fd(), data.as_ptr().cast(), data.len(), host, ptr, len) })
    }

    pub(crate) fn recv(&self, data: &mut [u8], flags: u32) -> Result<(usize, Address, u32), Errno> {
        let mut addr = Address::empty();
        let (ptr, len) = addr.output();
        let mut iov = libc::iovec { iov_base: data.as_mut_ptr().cast(), iov_len: data.len() };
        // No ancillary buffer: kernel must never place native descriptors in guest data.
        // SAFETY: msghdr is integers and pointers, for which zero is valid (no buffers, no control).
        let mut hdr: libc::msghdr = unsafe { std::mem::zeroed() };
        hdr.msg_name = ptr.cast();
        hdr.msg_namelen = *len;
        hdr.msg_iov = &mut iov;
        hdr.msg_iovlen = 1;
        let host = (if flags & 1 != 0 { libc::MSG_OOB } else { 0 }) |
                   (if flags & 2 != 0 { libc::MSG_PEEK } else { 0 });
        // SAFETY: `hdr` names `data` through `iov` and `addr`'s storage with its size, all live
        // across the call; with no control buffer the host passes no descriptors.
        let n = size(unsafe { libc::recvmsg(self.as_raw_fd(), &mut hdr, host) })?;
        *len = hdr.msg_namelen;
        let out_flags = (if hdr.msg_flags & libc::MSG_TRUNC != 0 { 0x20 } else { 0 }) |
                        (if hdr.msg_flags & libc::MSG_CTRUNC != 0 { 8 } else { 0 });
        Ok((n, addr, out_flags))
    }

    pub(crate) fn ready(&self, events: u16) -> Result<u16, Errno> { stdio::ready(self.as_raw_fd(), events) }
}
