use crate::abi::{self, *};
use crate::fs::{DirPath, HostFs, OpenNode};
use crate::host::Stdio;
use crate::mm::{Change, Mm, PAGE};

pub(crate) enum Outcome {
    Return(i64, Change),
    Exit(u8),
    Unsupported,
}

struct Descriptor {
    kind: Fd,
    cloexec: bool,
}
enum Fd {
    Host(Stdio),
    File(OpenNode),
}

pub(crate) struct Syscalls {
    fds: Vec<Option<Descriptor>>,
    pub(crate) clear_child_tid: u64,
}

impl Syscalls {
    pub(crate) fn new() -> Result<Self, i32> {
        let mut fds = Vec::new();
        for fd in 0..3 {
            fds.push(Stdio::capture(fd)?.map(|s| Descriptor { kind: Fd::Host(s), cloexec: false }));
        }
        Ok(Self { fds, clear_child_tid: 0 })
    }

    fn slot(&mut self, fd: u64) -> Result<&mut Option<Descriptor>, i32> {
        let slot = self.fds.get_mut(fd as u32 as usize).ok_or(EBADF)?;
        if slot.is_none() { Err(EBADF) } else { Ok(slot) }
    }

    fn fd(&mut self, fd: u64) -> Result<&mut Descriptor, i32> {
        Ok(self.slot(fd)?.as_mut().unwrap())
    }

    fn dir(&mut self, fd: u64, path: &[u8]) -> Result<Option<&DirPath>, i32> {
        if path.starts_with(b"/") || fd as i32 == AT_FDCWD { return Ok(None); }
        if let Fd::File(f) = &self.fd(fd)?.kind {
            if let Some(dir) = &f.dir { return Ok(Some(dir)); }
        }
        Err(ENOTDIR)
    }

    fn push(&mut self, descriptor: Descriptor) -> Result<u64, i32> {
        if let Some(fd) = self.fds.iter().position(Option::is_none) {
            self.fds[fd] = Some(descriptor);
            return Ok(fd as u64);
        }
        if self.fds.len() >= 1024 { return Err(EMFILE); }
        let fd = self.fds.len() as u64;
        self.fds.push(Some(descriptor));
        Ok(fd)
    }

    pub(crate) fn call(&mut self, mm: &mut Mm, fs: &HostFs, nr: u64, args: [u64; 6]) -> Outcome {
        let r = match nr {
            EXIT_GROUP => return Outcome::Exit(args[0] as u8),
            #[cfg(feature = "probe-bench")]
            64 => self.probe_write(mm, args),
            SET_TID_ADDRESS => { self.clear_child_tid = args[0]; Ok((1, Change::default())) }
            GETUID => Ok((0, Change::default())),
            BRK => Ok(mm.brk(args[0])),
            MUNMAP => mm.munmap(args[0], args[1]).map(|change| (0, change)),
            MPROTECT => protection(args[2]).and_then(|p| mm.mprotect(args[0], args[1], p)).map(|change| (0, change)),
            MMAP => mmap(mm, args),
            IOCTL | OPENAT | CLOSE | FCNTL | NEWFSTATAT | GETDENTS64 | WRITEV => self.file_call(mm, fs, nr, args),
            // Initial execve is load+bind during spawn. Live execve belongs to 2b.
            _ => return Outcome::Unsupported,
        };
        match r {
            Ok((value, change)) => Outcome::Return(value as i64, change),
            Err(errno) => Outcome::Return(-i64::from(errno), Change::default()),
        }
    }

    #[cfg(feature = "probe-bench")]
    fn probe_write(&mut self, mm: &mut Mm, [fd, ptr, len, ..]: [u64; 6]) -> Result<(u64, Change), i32> {
        if !matches!(fd, 1 | 2) { return Err(EBADF); }
        let Fd::Host(stream) = &self.fd(fd)?.kind else { return Err(EBADF); };
        let mut data = vec![0; len.min(4096) as usize];
        mm.copy_in(ptr, &mut data)?;
        Ok((stream.writev(&[data])? as u64, Change::default()))
    }

    fn file_call(&mut self, mm: &mut Mm, fs: &HostFs, nr: u64, [a, b, c, d, _, _]: [u64; 6]) -> Result<(u64, Change), i32> {
        let value = match nr {
            IOCTL => {
                self.fd(a)?;
                if b as u32 == TIOCGWINSZ { return Err(ENOTTY); }
                return Err(EINVAL);
            }
            CLOSE => { *self.slot(a)? = None; 0 }
            FCNTL => {
                let f = self.fd(a)?;
                match b as u32 {
                    F_GETFD => u64::from(f.cloexec),
                    F_SETFD => { f.cloexec = c as u32 & FD_CLOEXEC != 0; 0 }
                    _ => return Err(EINVAL),
                }
            }
            OPENAT => {
                let flags = c as u32;
                if flags & (3 | 0o100 | 0o1000 | 0o2000 | 0o20000000) != 0 { return Err(EROFS); }
                let known = O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC | O_LARGEFILE | O_NONBLOCK;
                if flags & !known != 0 { return Err(EINVAL); }
                let path = user_path(mm, b)?;
                let f = fs.open(self.dir(a, &path)?, &path, flags)?;
                self.push(Descriptor { kind: Fd::File(f), cloexec: flags & O_CLOEXEC != 0 })?
            }
            NEWFSTATAT => {
                let flags = d as u32;
                if flags & !(AT_SYMLINK_NOFOLLOW | AT_EMPTY_PATH) != 0 { return Err(EINVAL); }
                let path = if b == 0 && flags & AT_EMPTY_PATH != 0 { Vec::new() } else { user_path(mm, b)? };
                let stat = if path.is_empty() && flags & AT_EMPTY_PATH != 0 && a as i32 != AT_FDCWD {
                    match &self.fd(a)?.kind { Fd::Host(s) => s.stat()?, Fd::File(f) => f.file.stat()? }
                } else {
                    let path: &[u8] = if path.is_empty() && flags & AT_EMPTY_PATH != 0 { b"." } else { &path };
                    fs.stat(self.dir(a, path)?, path, flags & AT_SYMLINK_NOFOLLOW == 0)?
                };
                return mm.copy_out(c, &stat.encode()).map(|change| (0, change));
            }
            GETDENTS64 => {
                let Fd::File(f) = &mut self.fd(a)?.kind else { return Err(ENOTDIR); };
                let dirents = f.dirents()?;
                // Returning a short buffer is legal and keeps transient allocations bounded.
                let limit = (c as u32 as usize).min(64 * 1024);
                let (bytes, used) = dirents.stage(limit)?;
                let change = mm.copy_out(b, &bytes)?;
                dirents.commit(used);
                return Ok((bytes.len() as u64, change));
            }
            WRITEV => {
                let Fd::Host(s) = &self.fd(a)?.kind else { return Err(EBADF); };
                s.writev(&read_iov(mm, b, c as i32)?)? as u64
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

fn user_path(mm: &mut Mm, mut ptr: u64) -> Result<Vec<u8>, i32> {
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

fn read_iov(mm: &mut Mm, ptr: u64, count: i32) -> Result<Vec<Vec<u8>>, i32> {
    if !(0..=1024).contains(&count) { return Err(EINVAL); }
    let mut desc = vec![0; count as usize * 16];
    mm.copy_in(ptr, &mut desc)?;
    let mut left = 16 * 1024 * 1024;
    let mut data = Vec::new();
    for d in desc.chunks_exact(16) {
        let base = u64::from_le_bytes(d[..8].try_into().unwrap());
        let size = u64::from_le_bytes(d[8..].try_into().unwrap());
        if size == 0 { continue; }
        if size > i64::MAX as u64 { return Err(EINVAL); }
        let len = left.min(size as usize);
        let mut buf = Vec::new();
        buf.try_reserve_exact(len).map_err(|_| ENOMEM)?;
        buf.resize(len, 0);
        mm.copy_in(base, &mut buf)?;
        data.push(buf);
        left -= len;
        if left == 0 { break; }
    }
    Ok(data)
}

pub(crate) fn name(nr: u64) -> &'static str {
    match nr {
        FCNTL => "fcntl", IOCTL => "ioctl", OPENAT => "openat", CLOSE => "close",
        GETDENTS64 => "getdents64", WRITEV => "writev", NEWFSTATAT => "newfstatat",
        EXIT_GROUP => "exit_group", SET_TID_ADDRESS => "set_tid_address", GETUID => "getuid",
        BRK => "brk", MUNMAP => "munmap", EXECVE => "execve", MMAP => "mmap", MPROTECT => "mprotect",
        _ => "unknown",
    }
}

#[cfg(test)]
mod tests;
