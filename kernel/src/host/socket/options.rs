use super::{Socket, result};
use crate::abi::*;
use std::os::fd::AsRawFd;

fn option(level: i32, name: i32) -> Result<(i32, i32), i32> {
    Ok(match (level, name) {
        (1, 2) => (libc::SOL_SOCKET, libc::SO_REUSEADDR),
        (1, 3) => (libc::SOL_SOCKET, libc::SO_TYPE),
        (1, 4) => (libc::SOL_SOCKET, libc::SO_ERROR),
        (1, 6) => (libc::SOL_SOCKET, libc::SO_BROADCAST),
        (1, 7) => (libc::SOL_SOCKET, libc::SO_SNDBUF),
        (1, 8) => (libc::SOL_SOCKET, libc::SO_RCVBUF),
        (1, 9) => (libc::SOL_SOCKET, libc::SO_KEEPALIVE),
        (6, 1) => (libc::IPPROTO_TCP, libc::TCP_NODELAY),
        #[cfg(not(target_os = "macos"))]
        (6, 3) => (libc::IPPROTO_TCP, libc::TCP_CORK),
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
    pub(super) fn set_int(&self, level: i32, name: i32, value: i32) -> Result<(), i32> {
        result(unsafe { libc::setsockopt(self.as_raw_fd(), level, name, (&raw const value).cast(), 4) })
    }

    pub(crate) fn set_option(&self, level: i32, name: i32, value: i32) -> Result<(), i32> {
        #[cfg(target_os = "macos")]
        if (level, name) == (6, 3) {
            self.cork.store(value != 0, std::sync::atomic::Ordering::Relaxed);
            return Ok(());
        }
        let (host_level, host_name) = option(level, name)?;
        self.set_int(host_level, host_name, value)
    }

    pub(crate) fn get_option(&self, level: i32, name: i32) -> Result<i32, i32> {
        #[cfg(target_os = "macos")]
        if (level, name) == (6, 3) { return Ok(i32::from(self.cork.load(std::sync::atomic::Ordering::Relaxed))); }
        let (host_level, host_name) = option(level, name)?;
        let mut value: i32 = 0;
        let mut len = 4;
        result(unsafe { libc::getsockopt(self.as_raw_fd(), host_level, host_name, (&raw mut value).cast(), &mut len) })?;
        Ok(match (level, name) {
            (1, 4) if value != 0 => super::super::map_error(std::io::Error::from_raw_os_error(value)),
            (1, 2 | 6 | 9) | (6, 1 | 3) | (41, 26) => i32::from(value != 0),
            _ => value,
        })
    }
}
