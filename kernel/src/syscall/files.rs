use super::*;
use std::sync::{Arc, Mutex};
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Clone, Copy)]
pub(super) struct Descriptor {
    pub open: usize,
    pub cloexec: bool,
}

pub(super) enum Fd {
    Host(Arc<Stdio>, Vec<u8>),
    Inet(socket::Inet),
    Local(socket::Local),
    File(OpenNode),
    /// An anonymous pipe end or an open of a named FIFO (O_RDWR: both).
    /// `seen` is the pipe's writer opens when this was opened (POLLHUP rule).
    Pipe { id: usize, read: bool, write: bool, nonblock: bool, seen: u64 },
    Event(event::EventFd),
    Timer(timerfd::TimerFd),
    Epoll(epoll::Epoll),
    /// pidfd_open: ready once the process has exited.
    Pidfd { exited: Arc<std::sync::atomic::AtomicBool>, nonblock: bool },
}

impl Fd {
    pub(super) fn host_polled(&self) -> bool { matches!(self, Fd::Host(..) | Fd::Inet(_)) }
}

struct Open {
    refs: usize,
    kind: Fd,
    /// Reads and writes through this description, for edge-triggered epoll.
    io: u64,
}

// All methods operate under the instance lock. The two pipe endpoints are
// separate open descriptions; dup and fork take another ref to the same one.
#[derive(Default)]
pub(crate) struct Files {
    open: Vec<Option<Open>>,
    pub(super) pipes: Vec<Option<Pipe>>,
    pub(super) locks: locks::Locks,
    pub(super) wake_pipe_peer: bool,
    // One pipe changed state since the last wake (two different ones set
    // wake_pipe_peer instead), and the pipe the last attempt blocked on.
    woken_pipe: Option<usize>,
    blocked_pipe: Option<usize>,
    pub(super) epoll_count: usize,
    pub(super) timerfd_count: usize,
    /// Named FIFOs that are open (or being opened), by inode: their pipe.
    pub(super) fifos: std::collections::HashMap<(u64, u64), usize>,
    /// AF_UNIX names in use (path sockets by inode, abstract names).
    pub(super) unix: socket::Names,
    /// Descriptors that were in flight (SCM_RIGHTS) when their message was
    /// dropped; their references are released by `reap_orphans`.
    pub(super) orphans: Arc<Orphans>,
    eventfd_count: usize,
    /// Bytes this attempt's read took from the host without the lock.
    pub(crate) prefetch: Option<super::io::Prefetch>,
}

impl Files {
    pub(crate) fn has_pollers(&self) -> bool { self.epoll_count != 0 || self.timerfd_count != 0 || self.eventfd_count != 0 }

    /// What the caller must wake after a syscall: everybody, the waiters
    /// of one pipe, or nobody.
    pub(crate) fn pipe_wake(&mut self) -> (bool, Option<usize>) {
        (std::mem::take(&mut self.wake_pipe_peer), self.woken_pipe.take())
    }

    pub(super) fn wake_pipe(&mut self, id: usize) {
        if self.woken_pipe.is_some_and(|other| other != id) { self.wake_pipe_peer = true; }
        self.woken_pipe = Some(id);
    }

    pub(super) fn block_on_pipe(&mut self, id: usize) { self.blocked_pipe = Some(id); }

    /// The pipe a blocking read or write just found empty or full, if any.
    pub(crate) fn blocked_pipe(&mut self) -> Option<usize> { self.blocked_pipe.take() }

    pub(super) fn new_open(&mut self, kind: Fd, cloexec: bool) -> Descriptor {
        self.epoll_count += usize::from(matches!(kind, Fd::Epoll(_)));
        self.eventfd_count += usize::from(matches!(kind, Fd::Event(_)));
        self.timerfd_count += usize::from(matches!(kind, Fd::Timer(_)));
        let open = insert(&mut self.open, Open { refs: 1, kind, io: 0 });
        Descriptor { open, cloexec }
    }

    pub(super) fn new_pipe(&mut self, flags: u32) -> [Descriptor; 2] {
        let id = insert(&mut self.pipes, Pipe::new());
        [false, true].map(|write| self.new_open(Fd::Pipe {
            id, read: !write, write, nonblock: flags & O_NONBLOCK != 0, seen: 0,
        }, flags & O_CLOEXEC != 0))
    }

    pub(super) fn insert_pipe(&mut self, pipe: Pipe) -> usize { insert(&mut self.pipes, pipe) }

    pub(super) fn kind(&self, d: Descriptor) -> &Fd {
        &self.open[d.open].as_ref().unwrap().kind
    }

    pub(super) fn kind_mut(&mut self, d: Descriptor) -> &mut Fd {
        &mut self.open[d.open].as_mut().unwrap().kind
    }

    pub(super) fn open_kinds_mut(&mut self) -> impl Iterator<Item = &mut Fd> {
        self.open.iter_mut().flatten().map(|open| &mut open.kind)
    }
    pub(super) fn open_len(&self) -> usize { self.open.len() }
    pub(super) fn io_count(&self, i: usize) -> u64 { self.open.get(i).and_then(Option::as_ref).map_or(0, |o| o.io) }
    pub(super) fn touch(&mut self, i: usize) { if let Some(Some(o)) = self.open.get_mut(i) { o.io += 1; } }
    pub(super) fn kind_at(&self, i: usize) -> Option<&Fd> { self.open.get(i)?.as_ref().map(|open| &open.kind) }
    pub(super) fn take_epoll(&mut self, i: usize) -> Fd {
        std::mem::replace(&mut self.open[i].as_mut().unwrap().kind, Fd::Epoll(epoll::Epoll::default()))
    }
    pub(super) fn put_epoll(&mut self, i: usize, kind: Fd) { self.open[i].as_mut().unwrap().kind = kind; }

    pub(super) fn retain(&mut self, d: Descriptor) {
        self.open[d.open].as_mut().unwrap().refs += 1;
    }

    pub(super) fn release(&mut self, d: Descriptor, pid: u32) {
        let open = self.open[d.open].as_mut().unwrap();
        if let Fd::File(f) = &open.kind { self.locks.close_record(f.key, pid); }
        open.refs -= 1;
        if open.refs > 0 { return; }
        self.locks.close_flock(d.open);
        let kind = self.open[d.open].take().unwrap().kind;
        self.epoll_count -= usize::from(matches!(kind, Fd::Epoll(_)));
        self.eventfd_count -= usize::from(matches!(kind, Fd::Event(_)));
        self.timerfd_count -= usize::from(matches!(kind, Fd::Timer(_)));
        if self.epoll_count != 0 {
            for other in self.open_kinds_mut() { if let Fd::Epoll(e) = other { e.forget(d.open); } }
        }
        if let Fd::Pipe { id, read, write, .. } = kind {
            let p = self.pipes[id].as_mut().unwrap();
            if read { p.readers -= 1; }
            if write { p.writers -= 1; }
            self.drop_unused_pipe(id); // a FIFO's unread data goes with its last open
        } else if let Fd::Local(_) = kind {
            // A socket's queues may hold in-flight descriptors.
            drop(kind);
            self.reap_orphans();
        }
    }
}

/// Open descriptions whose in-flight reference was dropped undelivered. A
/// socket's queue cannot reach `Files` when it is dropped, so it leaves them here.
#[derive(Default)]
pub(super) struct Orphans { list: Mutex<Vec<usize>>, any: AtomicBool }

/// A reference to an open description inside an AF_UNIX message.
pub(super) struct InFlight { open: Option<usize>, orphans: Arc<Orphans> }

impl InFlight {
    pub(super) fn open(&self) -> usize { self.open.unwrap() }
    /// The reference becomes a descriptor of the receiver.
    pub(super) fn deliver(mut self) -> usize { self.open.take().unwrap() }
}

impl Drop for InFlight {
    fn drop(&mut self) {
        if let Some(open) = self.open.take() {
            self.orphans.list.lock().unwrap_or_else(std::sync::PoisonError::into_inner).push(open);
            self.orphans.any.store(true, Ordering::Release);
        }
    }
}

impl Files {
    /// Takes a reference for a message: the description stays open until delivered or dropped.
    pub(super) fn in_flight(&mut self, d: Descriptor) -> InFlight {
        self.retain(d);
        InFlight { open: Some(d.open), orphans: self.orphans.clone() }
    }

    /// Releases the references of dropped in-flight descriptors (which may drop more).
    pub(super) fn reap_orphans(&mut self) {
        // A plain load first: this runs after every AF_UNIX call and read.
        while self.orphans.any.load(Ordering::Relaxed) && self.orphans.any.swap(false, Ordering::Acquire) {
            let list = std::mem::take(&mut *self.orphans.list.lock().unwrap_or_else(std::sync::PoisonError::into_inner));
            for open in list { self.release(Descriptor { open, cloexec: false }, 0); }
        }
    }
}

fn insert<T>(slots: &mut Vec<Option<T>>, value: T) -> usize {
    if let Some(i) = slots.iter().position(Option::is_none) {
        slots[i] = Some(value);
        i
    } else {
        slots.push(Some(value));
        slots.len() - 1
    }
}

impl Syscalls {
    fn fd_limit(&self) -> usize { self.limits.soft(rlimit::NOFILE) as usize }

    pub(super) fn slots<const N: usize>(&self) -> Result<[usize; N], Errno> { self.slots_from(0) }

    fn slots_from<const N: usize>(&self, min: usize) -> Result<[usize; N], Errno> {
        let mut out = [0; N];
        let mut i = 0;
        let max = self.fd_limit();
        for fd in self.fds.iter().take(max).enumerate().skip(min).filter_map(|(fd, d)| d.is_none().then_some(fd))
            .chain(min.max(self.fds.len())..max) {
            out[i] = fd;
            i += 1;
            if i == N { return Ok(out); }
        }
        Err(EMFILE)
    }

    pub(super) fn set(&mut self, fd: usize, d: Descriptor) -> Option<Descriptor> {
        if self.fds.len() <= fd { self.fds.resize(fd + 1, None); }
        self.fds[fd].replace(d)
    }

    pub(super) fn fstat(&self, files: &Files, fs: &Vfs, fd: u64) -> Result<Stat, Errno> {
        let d = self.fd(fd)?;
        match files.kind(d) {
            Fd::Host(s, _) => s.stat(),
            Fd::Inet(_) | Fd::Local(_) => Ok(Stat { ino: d.open as u64 + 1, mode: 0o140777, nlink: 1, ..Stat::default() }),
            Fd::File(f) => f.stat(fs),
            Fd::Pipe { id, .. } => match &files.pipes[*id].as_ref().unwrap().fifo {
                Some(f) => f.node.stat(fs),
                None => Ok(Stat { ino: *id as u64 + 1, mode: 0o010600, nlink: 1, blksize: PAGE as i32, ..Stat::default() }),
            },
            Fd::Event(_) | Fd::Timer(_) | Fd::Epoll(_) | Fd::Pidfd { .. } => Ok(Stat { mode: 0o600, ..Stat::default() }),
        }
    }

    pub(super) fn fcntl(&mut self, files: &mut Files, fd: u64, cmd: u32, arg: u64) -> Result<u64, Errno> {
        let d = self.fd(fd)?;
        let mask = O_APPEND | O_NONBLOCK;
        if matches!(files.kind(d), Fd::File(f) if f.flags & O_PATH != 0) &&
            !matches!(cmd, 0 | F_DUPFD_CLOEXEC | F_GETFD | F_SETFD | F_GETFL) { return Err(EBADF); }
        match cmd {
            F_GETPIPE_SZ | F_SETPIPE_SZ => {
                let Fd::Pipe { id, .. } = *files.kind(d) else { return Err(EBADF); };
                let pipe = files.pipes[id].as_mut().unwrap();
                if cmd == F_GETPIPE_SZ { return Ok(pipe.capacity() as u64); }
                let capacity = pipe.resize(arg as i32)?;
                files.wake_pipe_peer = true;
                Ok(capacity as u64)
            }
            0 | F_DUPFD_CLOEXEC => {
                let min = arg as u32 as usize;
                if min >= self.fd_limit() { return Err(EINVAL); }
                self.dup(files, fd, min, cmd == F_DUPFD_CLOEXEC)
            }
            F_GETFD => Ok(u64::from(d.cloexec)),
            F_SETFD => { self.slot(fd)?.as_mut().unwrap().cloexec = arg as u32 & FD_CLOEXEC != 0; Ok(0) }
            F_GETFL => Ok(u64::from(match files.kind(d) {
                Fd::File(f) => f.flags & !(O_CLOEXEC | O_TRUNC | O_CREAT | O_EXCL | O_NOCTTY),
                Fd::Pipe { read, write, nonblock, .. } => (if *read && *write { 2 } else { u32::from(*write) }) | if *nonblock { O_NONBLOCK } else { 0 },
                Fd::Host(s, _) => if s.can_read() && s.can_write() { 2 } else { u32::from(s.can_write()) },
                Fd::Inet(s) => 2 | if s.nonblock { O_NONBLOCK } else { 0 },
                Fd::Local(s) => 2 | if s.nonblock { O_NONBLOCK } else { 0 },
                Fd::Event(e) => 2 | if e.nonblock { O_NONBLOCK } else { 0 },
                Fd::Pidfd { nonblock, .. } => 2 | if *nonblock { O_NONBLOCK } else { 0 },
                Fd::Timer(t) => 2 | if t.nonblock { O_NONBLOCK } else { 0 },
                Fd::Epoll(_) => 2,
            })),
            F_SETFL => {
                match files.kind_mut(d) {
                    Fd::File(f) => f.flags = (f.flags & !mask) | (arg as u32 & mask),
                    Fd::Pipe { nonblock, .. } => *nonblock = arg as u32 & O_NONBLOCK != 0,
                    Fd::Inet(s) => s.nonblock = arg as u32 & O_NONBLOCK != 0,
                    Fd::Local(s) => s.nonblock = arg as u32 & O_NONBLOCK != 0,
                    Fd::Event(e) => e.nonblock = arg as u32 & O_NONBLOCK != 0,
                    Fd::Pidfd { nonblock, .. } => *nonblock = arg as u32 & O_NONBLOCK != 0,
                    Fd::Timer(t) => t.nonblock = arg as u32 & O_NONBLOCK != 0,
                    Fd::Host(..) | Fd::Epoll(_) => {},
                }
                Ok(0)
            }
            _ => Err(EINVAL),
        }
    }

    pub(super) fn dup(&mut self, files: &mut Files, old: u64, min: usize, cloexec: bool) -> Result<u64, Errno> {
        let mut from = self.fd(old)?;
        let [new] = self.slots_from(min)?;
        from.cloexec = cloexec;
        files.retain(from);
        self.set(new, from);
        Ok(new as u64)
    }

    pub(super) fn lseek(&self, files: &mut Files, fs: &Vfs, fd: u64, off: i64, whence: u32) -> Result<u64, Errno> {
        let Fd::File(f) = files.kind_mut(self.fd(fd)?) else { return Err(ESPIPE); };
        if f.flags & O_PATH != 0 { return Err(EBADF); }
        if f.dir.is_some() {
            if off == 0 && whence == 0 { f.rewind_dir(); return Ok(0); }
            return Err(EINVAL);
        }
        let base = match whence { 0 => 0, 1 => f.offset as i64, 2 => f.stat(fs)?.size, _ => return Err(EINVAL) };
        let end = base.checked_add(off).ok_or(EINVAL)?; // Linux: EINVAL past the largest off_t
        f.offset = u64::try_from(end).map_err(|_| EINVAL)?;
        Ok(f.offset)
    }

    pub(super) fn dup3(&mut self, files: &mut Files, old: u64, new: u64, flags: u32) -> Result<u64, Errno> {
        let new = new as u32 as usize;
        if new == old as u32 as usize || flags & !O_CLOEXEC != 0 { return Err(EINVAL); }
        if new >= self.fd_limit() { return Err(EBADF); }
        let mut from = self.fd(old)?;
        from.cloexec = flags & O_CLOEXEC != 0;
        files.retain(from);
        if let Some(prior) = self.set(new, from) { files.release(prior, self.pid); }
        Ok(new as u64)
    }
}
