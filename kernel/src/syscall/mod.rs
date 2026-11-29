use crate::abi::*;
use crate::fs::{DirPath, OpenNode, SharedFile, Vfs};
use crate::host::{HostWait, Stdio};
use crate::mm::{Change, Mm, PAGE};
use std::sync::Arc;

mod files;
mod credentials;
pub(crate) use credentials::Credentials;
mod event;
mod timerfd;
mod epoll;
mod rlimit;
#[cfg(feature = "xlat")]
pub(crate) use timerfd::Timer;
mod io;
mod locks;
mod pipe;
pub(crate) use pipe::FifoWait;
mod transfer;
mod path;
mod poll;
#[cfg(feature = "xlat")]
pub(crate) use poll::{deadline, poll_mask};
mod procfd;
mod socket;
pub(crate) use files::Files;
use files::{Descriptor, Fd};
use io::{IoError, IoResult};
use pipe::Pipe;

pub(crate) enum Outcome {
    Return(i64, Change),
    Exit(u8),
    Block,
    BlockUnlocked,
    Until(std::time::Instant),
    Sigpipe,
    HostWait(HostWait),
    Unsupported,
}

pub(crate) struct Syscalls {
    fds: Vec<Option<Descriptor>>,
    pub(crate) cwd: Option<DirPath>,
    pub(crate) pid: u32,
    pub(crate) exe: Vec<u8>,
    pub(crate) deadline: Option<std::time::Instant>,
    /// A blocking FIFO open waiting for its partner (kept, like `deadline`, across retries).
    pub(crate) fifo_wait: Option<FifoWait>,
    pub(crate) limits: rlimit::Limits,
    umask: u32,
    pub(crate) creds: Credentials,
}

impl Syscalls {
    #[cfg(test)]
    pub(crate) fn new() -> Result<(Self, Files), i32> {
        let mut files = Files::default();
        let syscalls = Self::with_stdio(&mut files, [0, 1, 2], false)?;
        Ok((syscalls, files))
    }

    #[cfg(any(feature = "xlat", test))]
    pub(crate) fn with_stdio(files: &mut Files, fds: [i32; 3], strict: bool) -> Result<Self, i32> {
        // Do not publish any descriptors to the instance until all three are ready.
        let stdio = fds.into_iter().enumerate().map(|(i, fd)| {
            if strict && fd == -1 { return Stdio::dev_null(i != 0).map(Some); }
            let s = Stdio::capture(fd)?;
            if strict && s.is_none() { return Err(EBADF); }
            Ok(s)
        }).collect::<Result<Vec<_>, i32>>()?;
        let fds = stdio.into_iter().map(|s| {
            s.map(|s| files.new_open(Fd::Host(Arc::new(s), Vec::new()), false))
        }).collect();
        Ok(Self { fds, cwd: None, pid: 0, exe: Vec::new(), deadline: None, fifo_wait: None, limits: rlimit::Limits::default(), umask: 0o022, creds: Credentials::default() })
    }

    pub(crate) fn fork(&self, files: &mut Files) -> Self {
        for desc in self.fds.iter().flatten() { files.retain(*desc); }
        Self { fds: self.fds.clone(), cwd: self.cwd.clone(), pid: 0, exe: self.exe.clone(), deadline: None, fifo_wait: None, limits: self.limits.clone(), umask: self.umask, creds: self.creds.clone() }
    }

    pub(crate) fn close_on_exec(&mut self, files: &mut Files) {
        for slot in &mut self.fds {
            if slot.is_some_and(|d| d.cloexec) { files.release(slot.take().unwrap(), self.pid); }
        }
    }

    pub(crate) fn close_all(&mut self, files: &mut Files) {
        for desc in self.fds.drain(..).flatten() { files.release(desc, self.pid); }
    }

    fn slot(&mut self, fd: u64) -> Result<&mut Option<Descriptor>, i32> {
        let slot = self.fds.get_mut(fd as u32 as usize).ok_or(EBADF)?;
        if slot.is_none() { Err(EBADF) } else { Ok(slot) }
    }

    fn fd(&self, fd: u64) -> Result<Descriptor, i32> {
        self.fds.get(fd as u32 as usize).and_then(|slot| *slot).ok_or(EBADF)
    }

    fn dir<'a>(&'a self, files: &'a Files, fd: u64, path: &[u8]) -> Result<Option<&'a DirPath>, i32> {
        if path.starts_with(b"/") { return Ok(None); }
        if fd as i32 == AT_FDCWD { return Ok(self.cwd.as_ref()); }
        if let Fd::File(f) = files.kind(self.fd(fd)?) {
            if let Some(dir) = &f.dir { return Ok(Some(dir)); }
        }
        Err(ENOTDIR)
    }

    pub(crate) fn call(&mut self, files: &mut Files, mm: &mut Mm, fs: &mut Vfs, nr: u64, args: [u64; 6]) -> Outcome {
        if matches!(nr, SYS_READ | READV | PREAD64 | SYS_WRITE | WRITEV | PWRITE64 | RECVFROM | RECVMSG | SENDTO | SENDMSG | ACCEPT | ACCEPT4) && files.epoll_count != 0 {
            if let Ok(d) = self.fd(args[0]) { files.touch(d.open); }
        }
        let r = match nr {
            EXIT_GROUP => return Outcome::Exit(args[0] as u8),
            GETUID | GETEUID | GETGID | GETEGID | GETGROUPS | SETGROUPS | SETUID | SETGID | SETREUID
            | SETREGID | SETRESUID | SETRESGID | GETRESUID | GETRESGID => return self.creds.call(mm, nr, args).into(),
            SETXATTR..=FREMOVEXATTR => Err(ENOTSUP),
            BRK => Ok(mm.brk_limited(args[0], self.limits.soft(rlimit::DATA))),
            MUNMAP => mm.munmap(args[0], args[1]).map(|change| (0, change)),
            MPROTECT => protection(args[2]).and_then(|p| mm.mprotect(args[0], args[1], p)).map(|change| (0, change)),
            MMAP => self.mmap(files, mm, fs, args),
            MREMAP => mm.mremap_limited(args[0], args[1], args[2], args[3] as u32, args[4], self.limits.soft(rlimit::DATA)),
            MADVISE => mm.madvise(args[0], args[1], args[2] as u32).map(|ch| (0, ch)),
            MSYNC => mm.msync(args[0], args[1], args[2] as u32).map(|()| (0, Change::default())),
            SENDFILE | SPLICE | COPY_FILE_RANGE => return self.transfer(files, mm, fs, nr, args).into(),
            PIPE2 => return self.pipe2(files, mm, args[0], args[1] as u32).into(),
            SYS_READ | SYS_WRITE | READV | WRITEV | PREAD64 | PWRITE64 => return self.io_call(files, mm, fs, nr, args).into(),
            EVENTFD2 => self.eventfd(files, args[0] as u32, args[1] as u32),
            TIMERFD_CREATE | TIMERFD_GETTIME | TIMERFD_SETTIME => self.timerfd(files, mm, nr, args),
            EPOLL_CREATE1 | EPOLL_CTL | EPOLL_PWAIT | EPOLL_PWAIT2 => return self.epoll(files, mm, nr, args).into(),
            FLOCK => return self.flock(files, args[0], args[1] as u32).into(),
            MEMFD_CREATE => self.memfd(files, mm, fs, args[0], args[1]),
            GETRANDOM => io::getrandom(mm, args),
            // A hint: the host scheduler already runs every guest task on its own thread.
            SCHED_YIELD => Ok((0, Change::default())),
            SOCKETPAIR => return self.socketpair(files, mm, args).into(),
            SOCKET | BIND | LISTEN | ACCEPT | ACCEPT4 | CONNECT | GETSOCKNAME | GETPEERNAME | SENDTO
            | RECVFROM | SETSOCKOPT | GETSOCKOPT | SHUTDOWN | RECVMSG | SENDMSG => return self.socket_call(files, mm, fs, nr, args).into(),
            PSELECT6 => return self.pselect(files, mm, args).into(),
            PPOLL => return self.ppoll(files, mm, args).into(),
            // The wait mask is in place (task loop); only a signal ends it, with EINTR.
            RT_SIGSUSPEND => return Outcome::Block,
            NANOSLEEP | CLOCK_NANOSLEEP => return self.sleep(mm, nr, args).into(),
            CLOCK_GETTIME | CLOCK_GETRES | GETTIMEOFDAY | UNAME => poll::system_info(mm, nr, args),
            FCNTL if matches!(args[1] as u32, F_GETLK | F_SETLK | F_SETLKW) => return self.record_lock(files, mm, fs, args).into(),
            OPENAT => return self.openat(files, mm, fs, args).into(),
            IOCTL | CLOSE | FCNTL | NEWFSTATAT | STATX | FSTAT | GETDENTS64 | DUP | DUP3 | LSEEK => self.file_call(files, mm, fs, nr, args),
            GETCWD | CHDIR | FCHDIR | MKNODAT | MKDIRAT | UNLINKAT | SYMLINKAT | LINKAT | RENAMEAT | RENAMEAT2
            | FACCESSAT | FACCESSAT2 | READLINKAT | FCHMOD | FCHMODAT | FCHMODAT2 | FCHOWNAT | FCHOWN | UTIMENSAT
            | SYNC | FSYNC | FDATASYNC | TRUNCATE | FTRUNCATE | FALLOCATE | UMASK | STATFS | FSTATFS => self.path_call(files, mm, fs, nr, args),
            // Live execve and the process and signal calls are dispatched by the task loop.
            _ => return Outcome::Unsupported,
        };
        match r {
            Ok((value, change)) => Outcome::Return(value as i64, change),
            Err(errno) => Outcome::Return(-i64::from(errno), Change::default()),
        }
    }

    fn openat(&mut self, files: &mut Files, mm: &mut Mm, fs: &mut Vfs, [a, b, c, d, ..]: [u64; 6]) -> IoResult {
        let flags = c as u32;
        let path = user_path(mm, b)?;
        if let Some(r) = self.open_magic(files, fs, &path, flags) {
            return Ok((r?, Change::default()));
        }
        let path = if self.proc_exe(&path) {
            if flags & O_NOFOLLOW != 0 { return Err(ELOOP.into()); }
            self.exe.as_slice()
        } else { &path };
        let [fd] = self.slots()?;
        let f = fs.open(self.dir(files, a, path)?, path, flags, d as u32 & !self.umask)?;
        if f.is_fifo() { return self.open_fifo(files, f, flags); }
        self.set(fd, files.new_open(Fd::File(f), flags & O_CLOEXEC != 0));
        Ok((fd as u64, Change::default()))
    }

    fn file_call(&mut self, files: &mut Files, mm: &mut Mm, fs: &mut Vfs, nr: u64, [a, b, c, d, e, _]: [u64; 6]) -> Result<(u64, Change), i32> {
        let value = match nr {
            IOCTL => {
                self.fd(a)?;
                match b as u32 {
                    FIOCLEX | FIONCLEX => self.fcntl(files, a, F_SETFD, if b as u32 == FIOCLEX { FD_CLOEXEC.into() } else { 0 })?,
                    FIONBIO => {
                        let mut value = [0; 4];
                        mm.copy_in(c, &mut value)?;
                        let old = self.fcntl(files, a, F_GETFL, 0)?;
                        let nonblock = u64::from(O_NONBLOCK);
                        self.fcntl(files, a, F_SETFL, (old & !nonblock) | if i32::from_le_bytes(value) != 0 { nonblock } else { 0 })?
                    }
                    TIOCGWINSZ => return Err(ENOTTY), // not a terminal
                    // FICLONE, FICLONERANGE: no reflinks here, as on ext4.
                    0x4004_9409 | 0x4020_940d => return Err(ENOTSUP),
                    // What a file does not know is ENOTTY on Linux.
                    _ => return Err(ENOTTY),
                }
            }
            CLOSE => { files.release(self.slot(a)?.take().unwrap(), self.pid); 0 }
            FCNTL => self.fcntl(files, a, b as u32, c)?,
            DUP => self.dup(files, a, 0, false)?,
            DUP3 => self.dup3(files, a, b, c as u32)?,
            NEWFSTATAT | STATX => {
                // statx(dirfd, path, flags, mask, out); the mask is a request, the result says what is filled.
                let (flags, sync) = if nr == STATX { (c as u32, AT_STATX_SYNC_TYPE) } else { (d as u32, 0) };
                if flags & !(AT_SYMLINK_NOFOLLOW | AT_EMPTY_PATH | AT_NO_AUTOMOUNT | sync) != 0 { return Err(EINVAL); }
                if sync != 0 && flags & sync == sync { return Err(EINVAL); } // FORCE_SYNC and DONT_SYNC together
                let path = if b == 0 && flags & AT_EMPTY_PATH != 0 { Vec::new() } else { user_path(mm, b)? };
                let stat = if path.is_empty() && flags & AT_EMPTY_PATH != 0 && a as i32 != AT_FDCWD {
                    self.fstat(files, fs, a)?
                } else {
                    let path: &[u8] = if path.is_empty() && flags & AT_EMPTY_PATH != 0 { b"." } else { &path };
                    let follow = flags & AT_SYMLINK_NOFOLLOW == 0;
                    match self.magic_stat(files, fs, path, follow) {
                        Some(r) => r?,
                        None => fs.stat(self.dir(files, a, path)?, path, follow)?,
                    }
                };
                if nr == STATX { return mm.copy_out(e, &stat.encode_statx()).map(|change| (0, change)); }
                return mm.copy_out(c, &stat.encode()).map(|change| (0, change));
            }
            FSTAT => return mm.copy_out(b, &self.fstat(files, fs, a)?.encode()).map(|change| (0, change)),
            LSEEK => self.lseek(files, fs, a, b as i64, c as u32)?,
            GETDENTS64 => {
                let Fd::File(f) = files.kind_mut(self.fd(a)?) else { return Err(ENOTDIR); };
                let extra = if f.needs_dir_source() && f.proc_fd_owner() == Some(self.pid) {
                    self.fds.iter().enumerate().filter_map(|(fd, slot)| slot.map(|_| crate::host::HostDirent {
                        ino: fd as u64 + 1, kind: 10, name: fd.to_string().into_bytes(),
                    })).collect()
                } else { Vec::new() };
                let limit = (c as u32 as usize).min(64 * 1024);
                let (bytes, used) = f.stage(fs, limit, extra)?;
                let change = mm.copy_out(b, &bytes)?;
                f.commit(used);
                return Ok((bytes.len() as u64, change));
            }
            _ => unreachable!(),
        };
        Ok((value, Change::default()))
    }
}

fn protection(bits: u64) -> Result<u8, i32> {
    if bits as u32 & !7 != 0 { Err(EINVAL) } else { Ok(bits as u8) }
}

impl Syscalls {
    fn mmap(&self, files: &Files, mm: &mut Mm, fs: &Vfs, [addr, len, prot, flags, fd, off]: [u64; 6]) -> Result<(u64, Change), i32> {
        if off % PAGE != 0 { return Err(EINVAL); }
        let flags = flags as u32;
        let prot = protection(prot)?;
        // Guest mappings reserve no pool frames until first access.
        if flags & !(MAP_ANONYMOUS | MAP_FIXED | MAP_PRIVATE | MAP_SHARED | MAP_NORESERVE | 0x800 | 0x1000 | 0x20000) != 0 { return Err(EINVAL); }
        let known = flags & (MAP_ANONYMOUS | MAP_FIXED | MAP_PRIVATE | MAP_SHARED);
        let fixed = flags & MAP_FIXED != 0;
        if flags & (MAP_PRIVATE | MAP_SHARED) == MAP_PRIVATE && prot & crate::mm::WRITE != 0 {
            mm.check_data_mapping(self.limits.soft(rlimit::DATA), fixed.then_some(addr), len)?;
        }
        if flags & MAP_ANONYMOUS != 0 { return mm.mmap(addr, len, prot, u64::from(known)); }
        let sharing = flags & (MAP_PRIVATE | MAP_SHARED);
        if !matches!(sharing, MAP_PRIVATE | MAP_SHARED) { return Err(EINVAL); }
        let Fd::File(file) = files.kind(self.fd(fd)?) else { return Err(if sharing == MAP_SHARED { ENOTSUP } else { EACCES }); };
        if sharing == MAP_PRIVATE { return mm.mmap_file(addr, len, prot, fixed, file.map_file(fs)?, off); }
        match file.map_shared_file(fs, mm.pool_frames(), prot)? {
            SharedFile::Live { file, may_write } => mm.mmap_live(addr, len, prot, fixed, file, off, may_write),
            SharedFile::Snapshot(file) => mm.mmap_shared_snapshot(addr, len, prot, fixed, file, off),
        }
    }
}

pub(crate) fn user_path(mm: &mut Mm, mut ptr: u64) -> Result<Vec<u8>, i32> {
    let mut path = Vec::new();
    let mut chunk = [0; PATH_MAX];
    while path.len() < PATH_MAX {
        let n = (PATH_MAX - path.len()).min(PATH_MAX - (ptr as usize % PATH_MAX));
        mm.copy_in(ptr, &mut chunk[..n])?;
        if let Some(end) = chunk[..n].iter().position(|&b| b == 0) {
            path.extend_from_slice(&chunk[..end]);
            return Ok(path);
        }
        path.extend_from_slice(&chunk[..n]);
        ptr = ptr.checked_add(n as u64).ok_or(EFAULT)?;
    }
    Err(ENAMETOOLONG)
}

pub(crate) fn name(nr: u64) -> &'static str {
    match nr {
        FCNTL => "fcntl", FLOCK => "flock", IOCTL => "ioctl", OPENAT => "openat", CLOSE => "close",
        GETDENTS64 => "getdents64", SYS_WRITE => "write", WRITEV => "writev", NEWFSTATAT => "newfstatat", STATX => "statx",
        DUP3 => "dup3", PIPE2 => "pipe2", SYS_READ => "read", READV => "readv", SENDFILE => "sendfile",
        SPLICE => "splice", COPY_FILE_RANGE => "copy_file_range",
        STATFS => "statfs", FSTATFS => "fstatfs", MEMFD_CREATE => "memfd_create",
        EXIT => "exit", EXIT_GROUP => "exit_group", GETTID => "gettid", SET_TID_ADDRESS => "set_tid_address", FUTEX => "futex", GETUID => "getuid",
        BRK => "brk", MUNMAP => "munmap", EXECVE => "execve", MMAP => "mmap", MPROTECT => "mprotect",
        FALLOCATE => "fallocate", MREMAP => "mremap", MADVISE => "madvise", MSYNC => "msync", PPOLL => "ppoll", PSELECT6 => "pselect6", UNAME => "uname",
        NANOSLEEP => "nanosleep", CLOCK_NANOSLEEP => "clock_nanosleep", CLOCK_GETTIME => "clock_gettime",
        CLOCK_GETRES => "clock_getres",
        TIMES => "times", CLOCK_SETTIME => "clock_settime", GETRUSAGE => "getrusage", PIDFD_OPEN => "pidfd_open",
        GETTIMEOFDAY => "gettimeofday", GETRANDOM => "getrandom", SCHED_YIELD => "sched_yield",
        SOCKET => "socket", SOCKETPAIR => "socketpair", BIND => "bind", LISTEN => "listen", ACCEPT => "accept", ACCEPT4 => "accept4",
        CONNECT => "connect", GETSOCKNAME => "getsockname", GETPEERNAME => "getpeername",
        SENDTO => "sendto", RECVFROM => "recvfrom", RECVMSG => "recvmsg", SENDMSG => "sendmsg", SETSOCKOPT => "setsockopt",
        GETSOCKOPT => "getsockopt", SHUTDOWN => "shutdown",
        GETITIMER => "getitimer", SETITIMER => "setitimer",
        PRLIMIT64 => "prlimit64", GETRLIMIT => "getrlimit", SETRLIMIT => "setrlimit",
        EVENTFD2 => "eventfd2", EPOLL_CREATE1 => "epoll_create1", EPOLL_CTL => "epoll_ctl",
        EPOLL_PWAIT => "epoll_pwait", EPOLL_PWAIT2 => "epoll_pwait2",
        TIMERFD_CREATE => "timerfd_create", TIMERFD_SETTIME => "timerfd_settime", TIMERFD_GETTIME => "timerfd_gettime",
        PRCTL => "prctl", SCHED_GETAFFINITY => "sched_getaffinity", MEMBARRIER => "membarrier",
        SCHED_GETSCHEDULER => "sched_getscheduler", SCHED_GETPARAM => "sched_getparam",
        CLONE => "clone", WAIT4 => "wait4", GETPID => "getpid", GETPPID => "getppid",
        KILL => "kill", SETSID => "setsid", GETSID => "getsid", SETPGID => "setpgid", GETPGID => "getpgid",
        TKILL => "tkill", TGKILL => "tgkill", SIGALTSTACK => "sigaltstack", RT_SIGACTION => "rt_sigaction", RT_SIGPROCMASK => "rt_sigprocmask", RT_SIGRETURN => "rt_sigreturn",
        _ => "unknown",
    }
}

#[cfg(test)]
mod tests;
