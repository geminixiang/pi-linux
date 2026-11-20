use super::*;
use std::sync::Arc;

const FD_LIMIT: usize = 1024;

#[derive(Clone, Copy)]
pub(super) struct Descriptor {
    pub open: usize,
    pub cloexec: bool,
}

pub(super) enum Fd {
    Host(Arc<Stdio>, Vec<u8>),
    File(OpenNode),
    Pipe { id: usize, write: bool, nonblock: bool },
}

struct Open {
    refs: usize,
    kind: Fd,
}

// All methods operate under the instance lock. The two pipe endpoints are
// separate open descriptions; dup and fork take another ref to the same one.
#[derive(Default)]
pub(crate) struct Files {
    open: Vec<Option<Open>>,
    pub(super) pipes: Vec<Option<Pipe>>,
    pub(super) locks: locks::Locks,
    pub(super) wake_pipe_peer: bool,
}

impl Files {
    pub(crate) fn pipe_wake(&mut self) -> bool { std::mem::take(&mut self.wake_pipe_peer) }

    pub(super) fn new_open(&mut self, kind: Fd, cloexec: bool) -> Descriptor {
        let open = insert(&mut self.open, Open { refs: 1, kind });
        Descriptor { open, cloexec }
    }

    pub(super) fn new_pipe(&mut self, flags: u32) -> [Descriptor; 2] {
        let id = insert(&mut self.pipes, Pipe::new());
        [false, true].map(|write| self.new_open(Fd::Pipe {
            id, write, nonblock: flags & O_NONBLOCK != 0,
        }, flags & O_CLOEXEC != 0))
    }

    pub(super) fn kind(&self, d: Descriptor) -> &Fd {
        &self.open[d.open].as_ref().unwrap().kind
    }

    pub(super) fn kind_mut(&mut self, d: Descriptor) -> &mut Fd {
        &mut self.open[d.open].as_mut().unwrap().kind
    }

    pub(super) fn retain(&mut self, d: Descriptor) {
        self.open[d.open].as_mut().unwrap().refs += 1;
    }

    pub(super) fn release(&mut self, d: Descriptor, pid: u32) {
        let open = self.open[d.open].as_mut().unwrap();
        if let Fd::File(f) = &open.kind { self.locks.close_record(f.key, pid); }
        open.refs -= 1;
        if open.refs > 0 { return; }
        self.locks.close_flock(d.open);
        if let Fd::Pipe { id, write, .. } = self.open[d.open].take().unwrap().kind {
            let p = self.pipes[id].as_mut().unwrap();
            if write { p.writer = false; } else { p.reader = false; }
            if !p.reader && !p.writer { self.pipes[id] = None; }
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
    pub(super) fn slots<const N: usize>(&self) -> Result<[usize; N], i32> { self.slots_from(0) }

    fn slots_from<const N: usize>(&self, min: usize) -> Result<[usize; N], i32> {
        let mut out = [0; N];
        let mut i = 0;
        for fd in self.fds.iter().enumerate().skip(min).filter_map(|(fd, d)| d.is_none().then_some(fd))
            .chain(min.max(self.fds.len())..FD_LIMIT) {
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

    pub(super) fn fstat(&self, files: &Files, fs: &Vfs, fd: u64) -> Result<Stat, i32> {
        match files.kind(self.fd(fd)?) {
            Fd::Host(s, _) => s.stat(),
            Fd::File(f) => f.stat(fs),
            Fd::Pipe { id, .. } => Ok(Stat { ino: *id as u64 + 1, mode: 0o010600,
                nlink: 1, blksize: PAGE as i32, ..Stat::default() }),
        }
    }

    pub(super) fn fcntl(&mut self, files: &mut Files, fd: u64, cmd: u32, arg: u64) -> Result<u64, i32> {
        let d = self.fd(fd)?;
        let mask = O_APPEND | O_NONBLOCK;
        match cmd {
            0 | F_DUPFD_CLOEXEC => self.dup(files, fd, arg as u32 as usize, cmd == F_DUPFD_CLOEXEC),
            F_GETFD => Ok(u64::from(d.cloexec)),
            F_SETFD => { self.slot(fd)?.as_mut().unwrap().cloexec = arg as u32 & FD_CLOEXEC != 0; Ok(0) }
            F_GETFL => Ok(u64::from(match files.kind(d) {
                Fd::File(f) => f.flags & !(O_CLOEXEC | O_TRUNC | O_CREAT | O_EXCL | O_NOCTTY),
                Fd::Pipe { write, nonblock, .. } => u32::from(*write) | if *nonblock { O_NONBLOCK } else { 0 },
                Fd::Host(s, _) => if s.can_read() && s.can_write() { 2 } else { u32::from(s.can_write()) },
            })),
            F_SETFL => {
                match files.kind_mut(d) {
                    Fd::File(f) => f.flags = (f.flags & !mask) | (arg as u32 & mask),
                    Fd::Pipe { nonblock, .. } => *nonblock = arg as u32 & O_NONBLOCK != 0,
                    Fd::Host(..) => {},
                }
                Ok(0)
            }
            _ => Err(EINVAL),
        }
    }

    pub(super) fn dup(&mut self, files: &mut Files, old: u64, min: usize, cloexec: bool) -> Result<u64, i32> {
        let mut from = self.fd(old)?;
        if min >= FD_LIMIT { return Err(EINVAL); }
        let [new] = self.slots_from(min)?;
        from.cloexec = cloexec;
        files.retain(from);
        self.set(new, from);
        Ok(new as u64)
    }

    pub(super) fn lseek(&self, files: &mut Files, fs: &Vfs, fd: u64, off: i64, whence: u32) -> Result<u64, i32> {
        let Fd::File(f) = files.kind_mut(self.fd(fd)?) else { return Err(ESPIPE); };
        if f.dir.is_some() {
            if off == 0 && whence == 0 { f.rewind_dir(); return Ok(0); }
            return Err(EINVAL);
        }
        let base = match whence { 0 => 0, 1 => f.offset as i64, 2 => f.stat(fs)?.size, _ => return Err(EINVAL) };
        let end = base.checked_add(off).ok_or(EOVERFLOW)?;
        f.offset = u64::try_from(end).map_err(|_| EINVAL)?;
        Ok(f.offset)
    }

    pub(super) fn dup3(&mut self, files: &mut Files, old: u64, new: u64, flags: u32) -> Result<u64, i32> {
        let new = new as u32 as usize;
        if new == old as u32 as usize || flags & !O_CLOEXEC != 0 { return Err(EINVAL); }
        if new >= FD_LIMIT { return Err(EBADF); }
        let mut from = self.fd(old)?;
        from.cloexec = flags & O_CLOEXEC != 0;
        files.retain(from);
        if let Some(prior) = self.set(new, from) { files.release(prior, self.pid); }
        Ok(new as u64)
    }
}
