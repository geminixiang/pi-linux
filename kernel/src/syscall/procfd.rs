use super::*;

impl Syscalls {
    pub(super) fn memfd(&mut self, files: &mut Files, mm: &mut Mm, fs: &mut Vfs, name: u64, flags: u64) -> Result<(u64, Change), Errno> {
        // CLOEXEC is supported; file seals and hugetlb backing are not.
        if flags & !1 != 0 { return Err(EINVAL); }
        let name = user_path(mm, name)?;
        let [fd] = self.slots()?;
        let f = fs.anonymous(&name)?;
        self.set(fd, files.new_open(Fd::File(f), flags & 1 != 0));
        Ok((fd as u64, Change::default()))
    }

    // The first magic links refer to open descriptions, not paths that can be
    // read back through the name table (in particular, a memfd has no name).
    pub(crate) fn proc_fd(&self, path: &[u8]) -> Option<u64> {
        let n = match path {
            b"/dev/stdin" => return Some(0),
            b"/dev/stdout" => return Some(1),
            b"/dev/stderr" => return Some(2),
            _ => path.strip_prefix(b"/dev/fd/").or_else(|| self.proc_suffix(path)?.strip_prefix(b"fd/"))?,
        };
        std::str::from_utf8(n).ok()?.parse::<u32>().ok().map(u64::from)
    }

    fn proc_suffix<'a>(&self, path: &'a [u8]) -> Option<&'a [u8]> {
        let rest = path.strip_prefix(b"/proc/")?;
        let i = rest.iter().position(|&c| c == b'/')?;
        let who = &rest[..i];
        if who == b"self" || who == self.pid.to_string().as_bytes() { Some(&rest[i + 1..]) } else { None }
    }

    pub(crate) fn proc_exe(&self, path: &[u8]) -> bool { self.proc_suffix(path) == Some(b"exe") }

    pub(super) fn read_magic(&self, files: &Files, path: &[u8]) -> Option<Result<Vec<u8>, Errno>> {
        if self.proc_exe(path) {
            return Some(if self.exe.is_empty() { Err(ENOENT) } else { Ok(self.exe.clone()) });
        }
        if let Some(target) = match path {
            b"/dev/stdin" => Some(b"/proc/self/fd/0".as_slice()),
            b"/dev/stdout" => Some(b"/proc/self/fd/1".as_slice()),
            b"/dev/stderr" => Some(b"/proc/self/fd/2".as_slice()),
            _ => None,
        } { return Some(Ok(target.to_vec())); }
        let fd = self.proc_fd(path)?;
        Some(self.fd(fd).map_err(|_| ENOENT).map(|d| match files.kind(d) {
            Fd::File(f) => f.name.clone(),
            Fd::Pipe { id, .. } => format!("pipe:[{}]", id + 1).into_bytes(),
            Fd::Host(..) => format!("/dev/fd/{fd}").into_bytes(),
            Fd::Event(_) => b"anon_inode:[eventfd]".to_vec(),
            Fd::Pidfd { .. } => b"anon_inode:[pidfd]".to_vec(),
            Fd::Timer(_) => b"anon_inode:[timerfd]".to_vec(),
            Fd::Epoll(_) => b"anon_inode:[eventpoll]".to_vec(),
            Fd::Inet(_) | Fd::Local(_) => format!("socket:[{}]", d.open + 1).into_bytes(),
        }))
    }

    pub(super) fn open_magic(&mut self, files: &mut Files, fs: &mut Vfs, path: &[u8], flags: u32) -> Option<Result<u64, Errno>> {
        let fd = self.proc_fd(path)?;
        Some((|| {
            let desc = self.fd(fd).map_err(|_| ENOENT)?;
            if flags & O_NOFOLLOW != 0 { return Err(ELOOP); }
            if flags & O_ACCMODE == O_ACCMODE { return Err(EINVAL); }
            if flags & (O_CREAT | O_EXCL) == (O_CREAT | O_EXCL) { return Err(EEXIST); }
            let [new] = self.slots()?;
            let cloexec = flags & O_CLOEXEC != 0;
            let new_desc = match files.kind(desc) {
                Fd::File(f) => {
                    let reopened = f.reopen(fs, flags)?;
                    files.new_open(Fd::File(reopened), cloexec)
                }
                Fd::Pipe { read, write, .. } if (!*read && flags & O_ACCMODE != O_WRONLY) || (!*write && flags & O_ACCMODE != O_RDONLY) => {
                    return Err(ENXIO);
                }
                Fd::Host(s, _) if (flags & O_ACCMODE == O_RDONLY && !s.can_read()) || (flags & O_ACCMODE == O_WRONLY && !s.can_write()) => {
                    return Err(ENXIO);
                }
                _ => {
                    if flags & O_DIRECTORY != 0 { return Err(ENOTDIR); }
                    files.retain(desc);
                    Descriptor { cloexec, ..desc }
                }
            };
            self.set(new, new_desc);
            Ok(new as u64)
        })())
    }

    pub(crate) fn exec_source(&self, files: &Files, fs: &Vfs, path: &[u8]) -> Result<Option<std::sync::Arc<crate::mm::FileSource>>, Errno> {
        let Some(fd) = self.proc_fd(path) else { return Ok(None); };
        self.file(files, fd)?.map_file(fs).map(Some)
    }

    pub(super) fn magic_stat(&self, files: &Files, fs: &Vfs, path: &[u8], follow: bool) -> Option<Result<Stat, Errno>> {
        if follow {
            if self.proc_exe(path) { return Some(fs.stat(None, &self.exe, true)); }
            return self.proc_fd(path).map(|fd| self.fstat(files, fs, fd).map_err(|e| if e == EBADF { ENOENT } else { e }));
        }
        self.read_magic(files, path).map(|target| target.map(|bytes| Stat {
            mode: 0o120777, nlink: 1, size: bytes.len() as i64, blksize: 4096, ..Stat::default()
        }))
    }
}
