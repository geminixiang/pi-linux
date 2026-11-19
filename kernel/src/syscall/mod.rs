use crate::abi::{self, *};
use crate::fs::{DirPath, HostFs, OpenNode};
use crate::host::{HostWait, Stdio};
use crate::mm::{Change, Mm, PAGE};
use std::sync::Arc;

mod files;
mod io;
mod pipe;
pub(crate) use files::Files;
use files::{Descriptor, Fd};
use io::{IoError, IoResult};
use pipe::Pipe;

pub(crate) enum Outcome {
    Return(i64, Change),
    Exit(u8),
    Block,
    Sigpipe,
    HostWait(HostWait),
    Unsupported,
}

pub(crate) struct Syscalls {
    fds: Vec<Option<Descriptor>>,
    pub(crate) clear_child_tid: u64,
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
        Ok(Self { fds, clear_child_tid: 0 })
    }

    pub(crate) fn fork(&self, files: &mut Files) -> Self {
        for desc in self.fds.iter().flatten() { files.retain(*desc); }
        Self { fds: self.fds.clone(), clear_child_tid: 0 }
    }

    pub(crate) fn close_on_exec(&mut self, files: &mut Files) {
        for slot in &mut self.fds {
            if slot.is_some_and(|d| d.cloexec) { files.release(slot.take().unwrap()); }
        }
    }

    pub(crate) fn close_all(&mut self, files: &mut Files) {
        for desc in self.fds.drain(..).flatten() { files.release(desc); }
    }

    fn slot(&mut self, fd: u64) -> Result<&mut Option<Descriptor>, i32> {
        let slot = self.fds.get_mut(fd as u32 as usize).ok_or(EBADF)?;
        if slot.is_none() { Err(EBADF) } else { Ok(slot) }
    }

    fn fd(&self, fd: u64) -> Result<Descriptor, i32> {
        self.fds.get(fd as u32 as usize).and_then(|slot| *slot).ok_or(EBADF)
    }

    fn dir<'a>(&self, files: &'a Files, fd: u64, path: &[u8]) -> Result<Option<&'a DirPath>, i32> {
        if path.starts_with(b"/") || fd as i32 == AT_FDCWD { return Ok(None); }
        if let Fd::File(f) = files.kind(self.fd(fd)?) {
            if let Some(dir) = &f.dir { return Ok(Some(dir)); }
        }
        Err(ENOTDIR)
    }

    pub(crate) fn call(&mut self, files: &mut Files, mm: &mut Mm, fs: &HostFs, nr: u64, args: [u64; 6]) -> Outcome {
        let r = match nr {
            EXIT_GROUP => return Outcome::Exit(args[0] as u8),
            GETUID => Ok((0, Change::default())),
            BRK => Ok(mm.brk(args[0])),
            MUNMAP => mm.munmap(args[0], args[1]).map(|change| (0, change)),
            MPROTECT => protection(args[2]).and_then(|p| mm.mprotect(args[0], args[1], p)).map(|change| (0, change)),
            MMAP => mmap(mm, args),
            PIPE2 => return self.pipe2(files, mm, args[0], args[1] as u32).into(),
            SYS_READ | SYS_WRITE | WRITEV => return self.io_call(files, mm, nr, args).into(),
            IOCTL | OPENAT | CLOSE | FCNTL | NEWFSTATAT | GETDENTS64 | DUP3 | SENDFILE => self.file_call(files, mm, fs, nr, args),
            // Live execve and the process and signal calls are dispatched by the task loop.
            _ => return Outcome::Unsupported,
        };
        match r {
            Ok((value, change)) => Outcome::Return(value as i64, change),
            Err(errno) => Outcome::Return(-i64::from(errno), Change::default()),
        }
    }

    fn file_call(&mut self, files: &mut Files, mm: &mut Mm, fs: &HostFs, nr: u64, [a, b, c, d, _, _]: [u64; 6]) -> Result<(u64, Change), i32> {
        let value = match nr {
            IOCTL => {
                self.fd(a)?;
                if b as u32 == TIOCGWINSZ { return Err(ENOTTY); }
                return Err(EINVAL);
            }
            CLOSE => { files.release(self.slot(a)?.take().unwrap()); 0 }
            FCNTL => {
                let f = self.slot(a)?.as_mut().unwrap();
                match b as u32 {
                    F_GETFD => u64::from(f.cloexec),
                    F_SETFD => { f.cloexec = c as u32 & FD_CLOEXEC != 0; 0 }
                    _ => return Err(EINVAL),
                }
            }
            DUP3 => self.dup3(files, a, b, c as u32)?,
            SENDFILE => {
                self.fd(a)?;
                self.fd(b)?;
                // Step 2b's input is a pipe. Let cat use its read/write fallback.
                return Err(EINVAL);
            }
            OPENAT => {
                let flags = c as u32;
                if flags & (3 | 0o100 | 0o1000 | 0o2000 | 0o20000000) != 0 { return Err(EROFS); }
                let known = O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC | O_LARGEFILE | O_NONBLOCK;
                if flags & !known != 0 { return Err(EINVAL); }
                let path = user_path(mm, b)?;
                let [fd] = self.slots()?;
                let f = fs.open(self.dir(files, a, &path)?, &path, flags)?;
                self.set(fd, files.new_open(Fd::File(f), flags & O_CLOEXEC != 0));
                fd as u64
            }
            NEWFSTATAT => {
                let flags = d as u32;
                if flags & !(AT_SYMLINK_NOFOLLOW | AT_EMPTY_PATH) != 0 { return Err(EINVAL); }
                let path = if b == 0 && flags & AT_EMPTY_PATH != 0 { Vec::new() } else { user_path(mm, b)? };
                let stat = if path.is_empty() && flags & AT_EMPTY_PATH != 0 && a as i32 != AT_FDCWD {
                    match files.kind(self.fd(a)?) {
                        Fd::Host(s, _) => s.stat()?,
                        Fd::File(f) => f.file.stat()?,
                        Fd::Pipe { id, .. } => Stat { ino: *id as u64 + 1, mode: 0o010600,
                            nlink: 1, blksize: PAGE as i32, ..Stat::default() },
                    }
                } else {
                    let path: &[u8] = if path.is_empty() && flags & AT_EMPTY_PATH != 0 { b"." } else { &path };
                    fs.stat(self.dir(files, a, path)?, path, flags & AT_SYMLINK_NOFOLLOW == 0)?
                };
                return mm.copy_out(c, &stat.encode()).map(|change| (0, change));
            }
            GETDENTS64 => {
                let Fd::File(f) = files.kind_mut(self.fd(a)?) else { return Err(ENOTDIR); };
                let dirents = f.dirents()?;
                // Returning a short buffer is legal and keeps transient allocations bounded.
                let limit = (c as u32 as usize).min(64 * 1024);
                let (bytes, used) = dirents.stage(limit)?;
                let change = mm.copy_out(b, &bytes)?;
                dirents.commit(used);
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

fn mmap(mm: &mut Mm, args: [u64; 6]) -> Result<(u64, Change), i32> {
    let [addr, len, prot, flags, _, off] = args;
    if off % PAGE != 0 { return Err(EINVAL); }
    let flags = flags as u32;
    if flags & abi::MAP_ANONYMOUS == 0 { return Err(ENOSYS); }
    if flags & !(abi::MAP_ANONYMOUS | abi::MAP_FIXED | abi::MAP_PRIVATE) != 0 { return Err(EINVAL); }
    mm.mmap(addr, len, protection(prot)?, u64::from(flags))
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
        FCNTL => "fcntl", IOCTL => "ioctl", OPENAT => "openat", CLOSE => "close",
        GETDENTS64 => "getdents64", SYS_WRITE => "write", WRITEV => "writev", NEWFSTATAT => "newfstatat",
        DUP3 => "dup3", PIPE2 => "pipe2", SYS_READ => "read", SENDFILE => "sendfile",
        EXIT_GROUP => "exit_group", SET_TID_ADDRESS => "set_tid_address", GETUID => "getuid",
        BRK => "brk", MUNMAP => "munmap", EXECVE => "execve", MMAP => "mmap", MPROTECT => "mprotect",
        CLONE => "clone", WAIT4 => "wait4", GETPID => "getpid", GETPPID => "getppid",
        RT_SIGACTION => "rt_sigaction", RT_SIGPROCMASK => "rt_sigprocmask", RT_SIGRETURN => "rt_sigreturn",
        _ => "unknown",
    }
}

#[cfg(test)]
mod tests;
