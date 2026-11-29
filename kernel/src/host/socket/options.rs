use super::{Socket, result};
use crate::abi::*;
use std::os::fd::AsRawFd;
#[cfg(target_os = "macos")]
use std::sync::atomic::Ordering::Relaxed;

#[cfg(target_os = "macos")]
pub(super) const EMULATED: usize = 5;

/// Kept only by the guest on Darwin: TCP_CORK (TCP_NOPUSH held a request on a
/// reused connection about 5 s after it was cleared), and the path-MTU and
/// error-queue options, which Darwin does not have. Values are checked as Linux
/// checks them; no ICMP error is ever queued.
#[cfg(target_os = "macos")]
fn emulated(level: i32, name: i32) -> Option<(usize, i32)> {
    Some(match (level, name) {
        (6, 3) => (0, 1),       // TCP_CORK: any value, read back as 0 or 1
        (0, 10) => (1, 5),      // IP_MTU_DISCOVER: IP_PMTUDISC_DONT..IP_PMTUDISC_OMIT
        (0, 11) => (2, 1),      // IP_RECVERR
        (41, 23) => (3, 5),     // IPV6_MTU_DISCOVER
        (41, 25) => (4, 1),     // IPV6_RECVERR
        _ => return None,
    })
}

fn option(level: i32, name: i32) -> Result<(i32, i32), Errno> {
    Ok(match (level, name) {
        (1, 2) => (libc::SOL_SOCKET, libc::SO_REUSEADDR),
        (1, 3) => (libc::SOL_SOCKET, libc::SO_TYPE),
        (1, 4) => (libc::SOL_SOCKET, libc::SO_ERROR),
        (1, 6) => (libc::SOL_SOCKET, libc::SO_BROADCAST),
        (1, 7) => (libc::SOL_SOCKET, libc::SO_SNDBUF),
        (1, 8) => (libc::SOL_SOCKET, libc::SO_RCVBUF),
        (1, 9) => (libc::SOL_SOCKET, libc::SO_KEEPALIVE),
        (1, 15) => (libc::SOL_SOCKET, libc::SO_REUSEPORT),
        (6, 1) => (libc::IPPROTO_TCP, libc::TCP_NODELAY),
        #[cfg(not(target_os = "macos"))]
        (6, 3) => (libc::IPPROTO_TCP, libc::TCP_CORK),
        #[cfg(not(target_os = "macos"))]
        (0, 10) => (libc::IPPROTO_IP, libc::IP_MTU_DISCOVER),
        #[cfg(not(target_os = "macos"))]
        (0, 11) => (libc::IPPROTO_IP, libc::IP_RECVERR),
        #[cfg(not(target_os = "macos"))]
        (41, 23) => (libc::IPPROTO_IPV6, libc::IPV6_MTU_DISCOVER),
        #[cfg(not(target_os = "macos"))]
        (41, 25) => (libc::IPPROTO_IPV6, libc::IPV6_RECVERR),
        #[cfg(target_os = "macos")]
        (6, 4) => (libc::IPPROTO_TCP, libc::TCP_KEEPALIVE),
        #[cfg(not(target_os = "macos"))]
        (6, 4) => (libc::IPPROTO_TCP, libc::TCP_KEEPIDLE),
        (6, 5) => (libc::IPPROTO_TCP, libc::TCP_KEEPINTVL),
        (6, 6) => (libc::IPPROTO_TCP, libc::TCP_KEEPCNT),
        (41, 26) => (libc::IPPROTO_IPV6, libc::IPV6_V6ONLY),
        _ => return Err(ENOPROTOOPT),
    })
}

impl Socket {
    pub(super) fn set_int(&self, level: i32, name: i32, value: i32) -> Result<(), Errno> {
        // SAFETY: the host reads the 4 bytes of `value`.
        result(unsafe { libc::setsockopt(self.as_raw_fd(), level, name, (&raw const value).cast(), 4) })
    }

    pub(crate) fn set_option(&self, level: i32, name: i32, value: i32) -> Result<(), Errno> {
        #[cfg(target_os = "macos")]
        if let Some((slot, max)) = emulated(level, name) {
            let value = if max == 1 { i32::from(value != 0) } else if (0..=max).contains(&value) { value } else { return Err(EINVAL) };
            self.emulated[slot].store(value, Relaxed);
            return Ok(());
        }
        let (host_level, host_name) = option(level, name)?;
        self.set_int(host_level, host_name, value)
    }

    /// SO_ERROR: the socket's pending error, which the read clears.
    pub(crate) fn take_error(&self) -> Result<Option<Errno>, Errno> {
        let mut value: i32 = 0;
        let mut len = 4;
        // SAFETY: the host writes at most `len` (4) bytes to `value`, an i32.
        result(unsafe { libc::getsockopt(self.as_raw_fd(), libc::SOL_SOCKET, libc::SO_ERROR, (&raw mut value).cast(), &mut len) })?;
        Ok(Self::pending_error(value))
    }

    fn pending_error(host: i32) -> Option<Errno> {
        (host != 0).then(|| super::super::map_error(std::io::Error::from_raw_os_error(host)))
    }

    pub(crate) fn get_option(&self, level: i32, name: i32) -> Result<i32, Errno> {
        #[cfg(target_os = "macos")]
        if let Some((slot, _)) = emulated(level, name) { return Ok(self.emulated[slot].load(Relaxed)); }
        let (host_level, host_name) = option(level, name)?;
        let mut value: i32 = 0;
        let mut len = 4;
        // SAFETY: as in take_error.
        result(unsafe { libc::getsockopt(self.as_raw_fd(), host_level, host_name, (&raw mut value).cast(), &mut len) })?;
        Ok(match (level, name) {
            (1, 4) => Self::pending_error(value).map_or(0, Errno::number),
            (1, 2 | 6 | 9 | 15) | (6, 1 | 3) | (0, 11) | (41, 25 | 26) => i32::from(value != 0),
            _ => value,
        })
    }
}
