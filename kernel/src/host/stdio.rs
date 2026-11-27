use super::errno;
use crate::abi::{self, Stat};
use std::fs::File;
use std::os::fd::{AsRawFd, FromRawFd};
use std::sync::Arc;

pub(crate) struct Stdio(File, bool, i32);

pub(super) fn status_flags(fd: i32) -> Result<i32, i32> {
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
    if flags < 0 { Err(errno()) } else { Ok(flags) }
}

pub(super) fn nonblocking(fd: i32, flags: i32) -> Result<bool, i32> {
    if flags & libc::O_NONBLOCK != 0 { return Ok(false); }
    if unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) } < 0 {
        return Err(errno());
    }
    Ok(true)
}

impl Drop for Stdio {
    fn drop(&mut self) {
        if !self.1 { return; }
        let fd = self.0.as_raw_fd();
        let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
        if flags >= 0 { unsafe { libc::fcntl(fd, libc::F_SETFL, flags & !libc::O_NONBLOCK); } }
    }
}

impl Stdio {
    #[cfg(any(feature = "xlat", test))]
    pub(crate) fn dev_null(write: bool) -> Result<Self, i32> {
        let file = std::fs::OpenOptions::new().read(!write).write(write)
            .open("/dev/null").map_err(super::map_error)?;
        Ok(Self(file, false, if write { libc::O_WRONLY } else { libc::O_RDONLY }))
    }

    pub(crate) fn capture(host_fd: i32) -> Result<Option<Self>, i32> {
        let fd = unsafe { libc::fcntl(host_fd, libc::F_DUPFD_CLOEXEC, 3) };
        if fd < 0 {
            return match errno() { abi::EBADF => Ok(None), e => Err(e) };
        }
        let file = unsafe { File::from_raw_fd(fd) };
        let flags = status_flags(fd)?;
        let restore = nonblocking(fd, flags)?;
        Ok(Some(Self(file, restore, flags & libc::O_ACCMODE)))
    }

    pub(crate) fn stat(&self) -> Result<Stat, i32> { super::fs::fstat(self.0.as_raw_fd()) }

    pub(crate) fn can_read(&self) -> bool { self.2 != libc::O_WRONLY }
    pub(crate) fn can_write(&self) -> bool { self.2 != libc::O_RDONLY }

    pub(crate) fn read(&self, data: &mut [u8]) -> Result<usize, i32> {
        if data.is_empty() { return Ok(0); }
        let r = unsafe { libc::read(self.0.as_raw_fd(), data.as_mut_ptr().cast(), data.len()) };
        if r < 0 { Err(errno()) } else { Ok(r as usize) }
    }

    pub(crate) fn ready(&self, guest: u16) -> Result<u16, i32> { ready(self.as_raw_fd(), guest) }

    pub(crate) fn wait_for(self: &Arc<Self>, write: bool) -> HostWait { HostWait::new(self.clone(), write) }

    pub(crate) fn writev(&self, data: &[Vec<u8>]) -> Result<usize, i32> {
        if data.is_empty() { return Ok(0); }
        let vec: Vec<_> = data.iter().map(|buf| libc::iovec {
            iov_base: buf.as_ptr().cast_mut().cast(), iov_len: buf.len(),
        }).collect();
        let r = unsafe { libc::writev(self.0.as_raw_fd(), vec.as_ptr(), vec.len() as i32) };
        if r < 0 { Err(errno()) } else { Ok(r as usize) }
    }
}

impl AsRawFd for Stdio {
    fn as_raw_fd(&self) -> i32 { self.0.as_raw_fd() }
}

pub(super) fn ready(fd: i32, guest: u16) -> Result<u16, i32> {
    let flags = [(1, libc::POLLIN), (2, libc::POLLPRI), (4, libc::POLLOUT),
        (8, libc::POLLERR), (16, libc::POLLHUP), (32, libc::POLLNVAL)].into_iter()
        .chain(std::iter::once((0x2000, rdhup())));
    let events = flags.clone().fold(0, |all, (bit, host)| if guest & bit != 0 { all | host } else { all });
    let mut fd = libc::pollfd { fd, events, revents: 0 };
    if unsafe { libc::poll(&mut fd, 1, 0) } < 0 { return Err(errno()); }
    Ok(flags.fold(0, |all, (bit, host)| if fd.revents & host != 0 { all | bit } else { all }))
}

fn rdhup() -> libc::c_short {
    #[cfg(target_os = "macos")] { 0 }
    #[cfg(not(target_os = "macos"))] { libc::POLLRDHUP }
}

// The Arc pins the host descriptor across poll after releasing the kernel lock.
// A socket's SO_RCVTIMEO or SO_SNDTIMEO sets `timeout`; the syscall layer
// turns it into the call's deadline (`until`), after which the call fails EAGAIN.
pub(crate) struct HostWait(Arc<dyn AsRawFd + Send + Sync>, libc::c_short, pub Option<std::time::Duration>, pub Option<std::time::Instant>);

impl HostWait {
    pub(crate) fn new(fd: Arc<impl AsRawFd + Send + Sync + 'static>, write: bool) -> Self {
        Self(fd, if write { libc::POLLOUT } else { libc::POLLIN }, None, None)
    }

    pub(crate) fn wait(self, wake: &WakeFd) -> Result<(), i32> {
        let mut fds = [
            libc::pollfd { fd: self.0.as_raw_fd(), events: self.1, revents: 0 },
            libc::pollfd { fd: wake.0.as_raw_fd(), events: libc::POLLIN, revents: 0 },
        ];
        loop {
            let ms = self.3.map_or(-1, |at| at.saturating_duration_since(std::time::Instant::now()).as_micros().div_ceil(1000).min(i32::MAX as u128) as libc::c_int);
            if unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as _, ms) } >= 0 { return Ok(()); }
            let e = errno();
            if e != abi::EINTR { return Err(e); }
        }
    }
}

// One-shot wake descriptor for a single kernel-unlocked poll. Both ends stay
// alive through any concurrent notification; saturation already means ready.
pub(crate) struct WakeFd(File, File);

impl WakeFd {
    pub(crate) fn new() -> Result<Self, i32> {
        let mut fds = [-1; 2];
        #[cfg(target_os = "macos")]
        let rc = unsafe { libc::pipe(fds.as_mut_ptr()) };
        #[cfg(not(target_os = "macos"))]
        let rc = unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC | libc::O_NONBLOCK) };
        if rc < 0 { return Err(errno()); }
        let [r, w] = fds.map(|fd| unsafe { File::from_raw_fd(fd) });
        #[cfg(target_os = "macos")]
        for fd in fds {
            if unsafe { libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) } < 0 { return Err(errno()); }
            nonblocking(fd, status_flags(fd)?)?;
        }
        Ok(Self(r, w))
    }

    pub(crate) fn notify(&self) {
        let byte = 1u8;
        loop {
            if unsafe { libc::write(self.1.as_raw_fd(), (&raw const byte).cast(), 1) } >= 0 { return; }
            if errno() != abi::EINTR { return; }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::os::unix::net::UnixStream;

    #[test]
    fn poll_can_wake_for_a_notification_or_host_input() {
        let (r, mut w) = UnixStream::pair().unwrap();
        let s = Arc::new(Stdio::capture(r.as_raw_fd()).unwrap().unwrap());
        let mut buf = [0];
        assert_eq!(s.read(&mut buf), Err(abi::EAGAIN));
        let signal = WakeFd::new().unwrap();
        signal.notify();
        s.wait_for(false).wait(&signal).unwrap();
        assert_eq!(s.read(&mut buf), Err(abi::EAGAIN));
        let io = WakeFd::new().unwrap();
        w.write_all(b"X").unwrap();
        s.wait_for(false).wait(&io).unwrap();
        assert_eq!(s.read(&mut buf), Ok(1));
        assert_eq!(buf, *b"X");
        drop(s);
        assert_eq!(status_flags(r.as_raw_fd()).unwrap() & libc::O_NONBLOCK, 0);
    }
}
