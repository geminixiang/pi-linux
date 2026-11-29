use super::*;
use crate::fs::{S_IFDIR, S_IFLNK, S_IFMT, S_IFREG, store::{SetAttr, now}};

impl Syscalls {
    pub(super) fn path_call(&mut self, files: &Files, mm: &mut Mm, fs: &mut Vfs, nr: u64,
        [a, b, c, d, e, _]: [u64; 6]) -> Result<(u64, Change), Fail> {
        let fdcwd = AT_FDCWD as i64 as u64;
        let result = match nr {
            GETCWD => {
                let mut path = fs.cwd(self.cwd.as_ref())?;
                path.push(0);
                if path.len() as u64 > b { return Err(ERANGE.into()); }
                return mm.copy_out(a, &path).map(|change| (path.len() as u64, change));
            }
            CHDIR => {
                let path = user_path(mm, a)?;
                self.cwd = fs.open(self.cwd.as_ref(), &path, O_DIRECTORY, 0)?.dir;
                0
            }
            FCHDIR => {
                self.cwd = Some(self.file(files, a)?.dir.clone().ok_or(ENOTDIR)?);
                0
            }
            UMASK => u64::from(std::mem::replace(&mut self.umask, a as u32 & 0o777)),
            MKDIRAT | MKNODAT => {
                let path = user_path(mm, b)?;
                let mode = c as u32;
                let ty = if nr == MKDIRAT { S_IFDIR } else {
                    match mode & S_IFMT { 0 => S_IFREG, S_IFDIR => return Err(EPERM.into()), ty => ty }
                };
                fs.create(self.dir(files, a, &path)?, &path, ty | (mode & 0o7777 & !self.umask), vec![], if nr == MKNODAT { d } else { 0 })?;
                0
            }
            SYMLINKAT => {
                let target = user_path(mm, a)?;
                let path = user_path(mm, c)?;
                fs.create(self.dir(files, b, &path)?, &path, S_IFLNK | 0o777, target, 0)?;
                0
            }
            UNLINKAT => {
                if c as u32 & !AT_REMOVEDIR != 0 { return Err(EINVAL.into()); }
                let path = user_path(mm, b)?;
                fs.remove(self.dir(files, a, &path)?, &path, Some(c as u32 & AT_REMOVEDIR != 0))?;
                0
            }
            RENAMEAT | RENAMEAT2 | LINKAT => {
                let src = user_path(mm, b)?;
                let dst = user_path(mm, d)?;
                let from = self.dir(files, a, &src)?;
                let to = self.dir(files, c, &dst)?;
                if nr == LINKAT {
                    if e as u32 & !AT_SYMLINK_FOLLOW != 0 { return Err(EINVAL.into()); }
                    fs.link(from, &src, to, &dst, e as u32 & AT_SYMLINK_FOLLOW != 0)?;
                } else {
                    if nr == RENAMEAT2 && e as u32 != 0 { return Err(EINVAL.into()); }
                    fs.rename(from, &src, to, &dst)?;
                }
                0
            }
            READLINKAT => {
                if d as i32 <= 0 { return Err(EINVAL.into()); }
                let path = user_path(mm, b)?;
                let target = match self.read_magic(files, &path) {
                    Some(r) => r?, None => fs.readlink(self.dir(files, a, &path)?, &path)?,
                };
                let len = target.len().min(d as i32 as usize);
                return mm.copy_out(c, &target[..len]).map(|ch| (len as u64, ch));
            }
            FACCESSAT | FACCESSAT2 => {
                let flags = if nr == FACCESSAT2 { d as u32 } else { 0 };
                if flags & !(AT_SYMLINK_NOFOLLOW | AT_EMPTY_PATH | 0x200) != 0 || c as u32 & !7 != 0 { return Err(EINVAL.into()); }
                let path = user_path(mm, b)?;
                let st = if path.is_empty() && flags & AT_EMPTY_PATH != 0 && a as i32 != AT_FDCWD { self.fstat(files, fs, a)? }
                    else {
                        let path = if path.is_empty() && flags & AT_EMPTY_PATH != 0 { b".".as_slice() } else { &path };
                        fs.stat(self.dir(files, a, path)?, path, flags & AT_SYMLINK_NOFOLLOW == 0)?
                    };
                if c & 1 != 0 && st.mode & S_IFMT == S_IFREG && st.mode & 0o111 == 0 { return Err(EACCES.into()); }
                0
            }
            FCHMOD | FCHOWN => {
                let attrs = if nr == FCHMOD { SetAttr { mode: Some(b as u32), ..SetAttr::default() } } else { owners(b, c) };
                let file = self.file(files, a)?;
                if file.flags & O_PATH != 0 { return Err(EBADF.into()); }
                file.setattr(fs, attrs)?;
                0
            }
            FCHMODAT | FCHMODAT2 | FCHOWNAT | UTIMENSAT => {
                let (flags, attrs) = match nr {
                    FCHMODAT => (0, SetAttr { mode: Some(c as u32), ..SetAttr::default() }),
                    FCHMODAT2 => (d as u32, SetAttr { mode: Some(c as u32), ..SetAttr::default() }),
                    FCHOWNAT => (e as u32, owners(c, d)),
                    _ => (d as u32, times(mm, c)?),
                };
                if flags & !(AT_SYMLINK_NOFOLLOW | AT_EMPTY_PATH) != 0 { return Err(EINVAL.into()); }
                let path = if nr == UTIMENSAT && b == 0 { vec![] } else { user_path(mm, b)? };
                if nr == UTIMENSAT && attrs.atime.is_none() && attrs.mtime.is_none() { return Ok((0, Change::default())); }
                if path.is_empty() && (flags & AT_EMPTY_PATH != 0 || nr == UTIMENSAT && b == 0) {
                    if a == fdcwd || a as i32 == AT_FDCWD {
                        fs.setattr(self.cwd.as_ref(), b".", true, attrs)?;
                    } else { self.file(files, a)?.setattr(fs, attrs)?; }
                } else {
                    let follow = flags & AT_SYMLINK_NOFOLLOW == 0;
                    // Linux has no mode on a symbolic link: fchmodat2 with NOFOLLOW refuses one.
                    if nr == FCHMODAT2 && !follow && fs.stat(self.dir(files, a, &path)?, &path, false)?.mode & S_IFMT == S_IFLNK {
                        return Err(ENOTSUP.into());
                    }
                    fs.setattr(self.dir(files, a, &path)?, &path, follow, attrs)?;
                }
                0
            }
            TRUNCATE | FTRUNCATE => {
                if b > i64::MAX as u64 { return Err(EINVAL.into()); }
                if nr == TRUNCATE {
                    let path = user_path(mm, a)?;
                    fs.open(self.cwd.as_ref(), &path, O_WRONLY, 0)?.truncate(fs, b)?;
                } else { self.file(files, a)?.truncate(fs, b)?; }
                0
            }
            FALLOCATE => {
                if (c as i64) < 0 || (d as i64) <= 0 { return Err(EINVAL.into()); }
                if b as u32 != 0 { return Err(ENOTSUP.into()); }
                let end = c.checked_add(d).filter(|&n| n <= i64::MAX as u64).ok_or(EFBIG)?;
                self.file(files, a)?.allocate(fs, c, end)?;
                0
            }
            STATFS | FSTATFS => {
                let bytes = if nr == STATFS {
                    let path = user_path(mm, a)?;
                    fs.statfs(self.cwd.as_ref(), &path)?
                } else { self.file(files, a)?.statfs(fs) };
                return mm.copy_out(b, &bytes).map(|c| (0, c));
            }
            SYNC | FSYNC | FDATASYNC => {
                if nr != SYNC && self.file(files, a)?.flags & O_PATH != 0 { return Err(EBADF.into()); }
                fs.sync()?;
                0
            }
            _ => unreachable!(),
        };
        Ok((result, Change::default()))
    }

    pub(super) fn file<'a>(&self, files: &'a Files, fd: u64) -> Result<&'a OpenNode, Errno> {
        if let Fd::File(f) = files.kind(self.fd(fd)?) { Ok(f) } else { Err(EBADF) }
    }
}

fn owners(uid: u64, gid: u64) -> SetAttr {
    let (u, g) = (uid as u32, gid as u32);
    SetAttr { uid: (u != u32::MAX).then_some(u), gid: (g != u32::MAX).then_some(g), ..SetAttr::default() }
}

fn times(mm: &mut Mm, ptr: u64) -> Result<SetAttr, Errno> {
    let current = now();
    let [atime, mtime] = if ptr == 0 { [Some(current); 2] } else {
        let mut bytes = [0; 32];
        mm.copy_in(ptr, &mut bytes)?;
        let mut out = [None; 2];
        for (part, value) in bytes.chunks_exact(16).zip(&mut out) {
            let sec = i64::from_le_bytes(part[..8].try_into().unwrap());
            let ns = i64::from_le_bytes(part[8..].try_into().unwrap());
            *value = match ns { 0..=999_999_999 => Some((sec, ns)), 1_073_741_823 => Some(current), 1_073_741_822 => None, _ => return Err(EINVAL) };
        }
        out
    };
    Ok(SetAttr { atime, mtime, ..SetAttr::default() })
}
