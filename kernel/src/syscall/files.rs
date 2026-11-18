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
    // Keep inherited descriptors until the run ends to restore their host flags.
    pub(super) inherited: Vec<Arc<Stdio>>,
}

impl Files {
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

    pub(super) fn release(&mut self, d: Descriptor) {
        let open = self.open[d.open].as_mut().unwrap();
        open.refs -= 1;
        if open.refs > 0 { return; }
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
    pub(super) fn slots<const N: usize>(&self) -> Result<[usize; N], i32> {
        let mut out = [0; N];
        let mut i = 0;
        for fd in self.fds.iter().enumerate().filter_map(|(fd, d)| d.is_none().then_some(fd))
            .chain(self.fds.len()..FD_LIMIT) {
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

    pub(super) fn dup3(&mut self, files: &mut Files, old: u64, new: u64, flags: u32) -> Result<u64, i32> {
        let new = new as u32 as usize;
        if new == old as u32 as usize || flags & !O_CLOEXEC != 0 { return Err(EINVAL); }
        if new >= FD_LIMIT { return Err(EBADF); }
        let mut from = self.fd(old)?;
        from.cloexec = flags & O_CLOEXEC != 0;
        files.retain(from);
        if let Some(prior) = self.set(new, from) { files.release(prior); }
        Ok(new as u64)
    }
}
