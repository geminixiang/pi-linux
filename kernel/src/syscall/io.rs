use super::*;

pub(super) enum IoError {
    Errno(Errno),
    Copy(Errno, Change),
    Block,
    BlockUnlocked,
    Until(std::time::Instant),
    HostWait(HostWait),
    Sigpipe,
    RetryStopped,
}
pub(super) type IoResult = Result<(u64, Change), IoError>;

impl IoError {
    pub(super) fn would_block(nonblock: bool) -> Self {
        if nonblock { Self::Errno(EAGAIN) } else { Self::Block }
    }
}

impl From<Errno> for IoError {
    fn from(errno: Errno) -> Self { Self::Errno(errno) }
}

impl From<Fail> for IoError {
    fn from(fail: Fail) -> Self {
        match fail { Fail::Errno(errno) => Self::Errno(errno), Fail::RetryStopped => Self::RetryStopped }
    }
}

impl From<IoResult> for Outcome {
    fn from(r: IoResult) -> Self {
        match r {
            Ok((n, change)) => Self::Return(n as i64, change),
            Err(IoError::Copy(e, change)) => Self::Return(e.ret(), change),
            Err(IoError::Errno(e)) => Self::Return(e.ret(), Change::default()),
            Err(IoError::Block) => Self::Block,
            Err(IoError::BlockUnlocked) => Self::BlockUnlocked,
            Err(IoError::Until(at)) => Self::Until(at),
            Err(IoError::HostWait(w)) => Self::HostWait(w),
            Err(IoError::Sigpipe) => Self::Sigpipe,
            Err(IoError::RetryStopped) => Self::RetryStopped,
        }
    }
}

const READ_CAP: usize = 64 * 1024;
const WRITE_CAP: usize = 16 * 1024 * 1024;

/// A file read whose host I/O runs without the instance lock: planned under
/// the lock, read, then handed to the read syscall of the same attempt
/// (`Files::prefetch`), which uses it only if the open file still names the
/// same inode at the same offset. The bytes are the file's at an instant
/// during the syscall, as when a read overlaps a write.
pub(crate) struct ReadPlan { file: crate::fs::Reader, key: (u64, u64), start: u64, len: usize }
pub(crate) struct Prefetch { key: (u64, u64), start: u64, data: Vec<u8>, opened: Option<Arc<std::fs::File>> }

impl ReadPlan {
    pub(crate) fn read(self) -> Option<Prefetch> {
        use std::os::unix::fs::FileExt;
        let _phase = crate::profile::scope(crate::profile::STORE);
        let (file, opened) = match self.file {
            crate::fs::Reader::Open(file) => (file, None),
            crate::fs::Reader::Path(path) => {
                let file = Arc::new(std::fs::File::open(path).ok()?);
                (file.clone(), Some(file))
            }
        };
        let mut data = Vec::new();
        data.try_reserve_exact(self.len).ok()?;
        data.resize(self.len, 0);
        let mut have = 0;
        while have < self.len {
            match file.read_at(&mut data[have..], self.start + have as u64) {
                Ok(0) => break,
                Ok(n) => have += n,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Err(_) => return None,
            }
        }
        data.truncate(have);
        Some(Prefetch { key: self.key, start: self.start, data, opened })
    }
}

impl Syscalls {
    /// The plan for `read` or `pread64` of a regular file whose backend has
    /// a host file (the store's objects); None for everything else.
    pub(crate) fn plan_read(&self, files: &Files, fs: &Vfs, nr: u64, [fd, _, count, off, ..]: [u64; 6]) -> Option<ReadPlan> {
        let Fd::File(f) = files.kind(self.fd(fd).ok()?) else { return None; };
        let start = match nr { SYS_READ => f.offset, PREAD64 if off <= i64::MAX as u64 => off, _ => return None };
        let (file, len) = f.read_plan(fs, start, count.min(WRITE_CAP as u64) as usize)?;
        Some(ReadPlan { file, key: f.key, start, len })
    }
}

impl Syscalls {
    pub(super) fn io_call(&self, files: &mut Files, mm: &mut Mm, fs: &mut Vfs, nr: u64, [fd, addr, count, off, ..]: [u64; 6]) -> IoResult {
        let desc = self.fd(fd)?;
        let positioned = matches!(nr, PREAD64 | PWRITE64).then_some(off);
        if positioned.is_some_and(|p| p > i64::MAX as u64) { return Err(EINVAL.into()); }
        if positioned.is_some() && !matches!(files.kind(desc), Fd::File(_)) { return Err(ESPIPE.into()); }
        if matches!(nr, SYS_READ | PREAD64 | SYS_WRITE | PWRITE64) { user_range(addr, count)?; }
        if matches!(nr, SYS_READ | PREAD64) { return read(files, mm, fs, desc, addr, count, positioned); }
        if nr == READV {
            if let Some(s) = socket::receiver(files.kind(desc)) {
                let local = matches!(s, socket::Receiver::Local(_));
                let iov = iovecs(mm, addr, count as i32)?;
                let r = socket::read_socket(s, mm, &iov);
                files.wake_pipe_peer |= local && r.is_ok();
                if local { files.reap_orphans(); }
                return r;
            }
            // Give a short read at the first non-empty segment. This avoids
            // consuming pipe data for a destination that cannot be copied out.
            let iov = iovecs(mm, addr, count as i32)?;
            let (base, size) = iov.into_iter().find(|&(_, n)| n != 0).unwrap_or((0, 0));
            return read(files, mm, fs, desc, base, size.min(MAX_RW), None);
        }
        let iov = if nr == WRITEV { iovecs(mm, addr, count as i32)? } else { vec![(addr, count)] };
        let len = iov.iter().fold(0, |acc: u64, (_, n)| acc.saturating_add(*n)).min(WRITE_CAP as u64) as usize;
        match files.kind_mut(desc) {
            Fd::Inet(s) => socket::send_inet(s, mm, &iov, 0, 0, 0),
            Fd::Local(s) => {
                let r = s.send(mm, &iov, 0, false);
                files.wake_pipe_peer |= r.is_ok();
                r
            }
            Fd::Event(e) => e.write(mm, &iov, len),
            Fd::File(f) => {
                let total = iov.iter().fold(0, |acc: u64, (_, n)| acc.saturating_add(*n));
                file_range(positioned.unwrap_or(f.offset), if nr == WRITEV { total.min(MAX_RW) } else { total })?;
                let mut data = write_buffers(mm, &iov, len)?;
                let data = if data.len() == 1 { data.pop().unwrap() } else { data.concat() };
                let (n, start) = f.write_at(fs, &data, positioned.unwrap_or(f.offset))?;
                if positioned.is_none() { f.offset = start + n as u64; }
                Ok((n as u64, Change::default()))
            }
            Fd::Host(s, _) if s.can_write() => {
                let data = write_buffers(mm, &iov, len)?;
                let n = match s.writev(&data) {
                    Err(EAGAIN) => return Err(IoError::HostWait(s.wait_for(true))),
                    Err(EPIPE) => return Err(IoError::Sigpipe),
                    r => r?,
                };
                Ok((n as u64, Change::default()))
            }
            Fd::Pipe { id, write: true, nonblock, .. } => {
                let (id, nonblock) = (*id, *nonblock);
                let pipe = files.pipes[id].as_mut().unwrap();
                let bytes = match pipe.writable(len, nonblock) {
                    Err(IoError::Block) => { files.block_on_pipe(id); return Err(IoError::Block); }
                    r => r?,
                };
                let data = write_buffers(mm, &iov, bytes)?;
                let pipe = files.pipes[id].as_mut().unwrap();
                let empty = !pipe.has_input();
                let result = pipe.write(&data, bytes);
                if result.is_ok() && empty && bytes != 0 { files.wake_pipe(id); }
                result
            }
            Fd::Pidfd { .. } => Err(EINVAL.into()), // no write operation, as on Linux
            _ => Err(EBADF.into()),
        }
    }
}

fn read(files: &mut Files, mm: &mut Mm, fs: &Vfs, d: Descriptor, addr: u64, count: u64, positioned: Option<u64>) -> IoResult {
    let len = count.min(READ_CAP as u64) as usize;
    let prefetch = files.prefetch.take();
    if let Fd::Pipe { id, read, nonblock, .. } = *files.kind(d) {
        if !read { return Err(EBADF.into()); }
        let pipe = files.pipes[id].as_mut().unwrap();
        let tight = pipe.below_atomic_write();
        let result = pipe.read(mm, addr, len as u64, nonblock);
        if tight && result.as_ref().is_ok_and(|(n, _)| *n != 0) { files.wake_pipe(id); }
        if matches!(result, Err(IoError::Block)) { files.block_on_pipe(id); }
        return result;
    }
    if let Some(s) = socket::receiver(files.kind(d)) {
        let local = matches!(s, socket::Receiver::Local(_));
        let r = socket::read_socket(s, mm, &[(addr, count)]);
        files.wake_pipe_peer |= local && r.is_ok();
        if local { files.reap_orphans(); }
        return r;
    }
    match files.kind_mut(d) {
        Fd::Event(e) => e.read(mm, addr, count),
        Fd::Timer(t) => t.read(mm, addr, count),
        Fd::File(f) => {
            // Linux returns a short read of a file only at its end, and Node's
            // fs.promises.readFile relies on it. Read up to the write bound in
            // chunks, so a small file never costs a large buffer.
            let want = count.min(WRITE_CAP as u64) as usize;
            let start = positioned.unwrap_or(f.offset);
            file_range(start, count)?;
            let mut data = Vec::new();
            let mut prefetched = false;
            if let Some(p) = prefetch.filter(|p| p.key == f.key) {
                if let Some(file) = p.opened { f.keep_reader(fs, file); }
                if p.start == start && p.data.len() <= want {
                    // A truncation since the host read may have cut the file.
                    let size = u64::try_from(f.stat(fs)?.size).unwrap_or(0);
                    data = p.data;
                    data.truncate(size.saturating_sub(start).min(data.len() as u64) as usize);
                    prefetched = true;
                }
            }
            while !prefetched && data.len() < want {
                let have = data.len();
                let chunk = (want - have).min(READ_CAP);
                data.try_reserve_exact(chunk).map_err(|_| ENOMEM)?;
                data.resize(have + chunk, 0);
                let n = match f.read_at(fs, &mut data[have..], start + have as u64) {
                    Ok(n) => n,
                    Err(e) if have == 0 => return Err(e.into()),
                    Err(_) => 0,
                };
                data.truncate(have + n);
                if n < chunk { break; }
            }
            let n = data.len();
            let change = mm.copy_out(addr, &data)?;
            if positioned.is_none() { f.offset += n as u64; }
            Ok((n as u64, change))
        }
        Fd::Host(s, pending) if s.can_read() => {
            if len != 0 && pending.is_empty() {
                let mut data = buffer(len)?;
                let n = match s.read(&mut data) {
                    Err(EAGAIN) => return Err(IoError::HostWait(s.wait_for(false))),
                    r => r?,
                };
                data.truncate(n);
                // Preserve bytes consumed from the host if the guest copy fails.
                *pending = data;
            }
            let n = len.min(pending.len());
            let change = mm.copy_out(addr, &pending[..n])?;
            pending.drain(..n);
            Ok((n as u64, change))
        }
        Fd::Pidfd { .. } => Err(EINVAL.into()), // no read operation, as on Linux
        _ => Err(EBADF.into()),
    }
}

// If a later segment faults, the dispatcher must still flush invalidations
// from earlier copies before returning the error to the guest.
pub(super) fn copy_outputs<'a>(mm: &mut Mm, output: impl Iterator<Item = (u64, &'a [u8])> + Clone) -> Result<Change, IoError> {
    // A deferred attempt must not publish even an otherwise-safe prefix.
    for (addr, data) in output.clone() { mm.check_copy_out(addr, data.len())?; }
    let mut change = Change::default();
    for (addr, data) in output {
        match mm.copy_out(addr, data) {
            Ok(c) => change.merge(c),
            Err(Fail::Errno(e)) => return Err(IoError::Copy(e, change)),
            // Every output passed check_copy_out above, so a deferred attempt ended there.
            Err(Fail::RetryStopped) => return Err(IoError::RetryStopped),
        }
    }
    Ok(change)
}

pub(super) fn getrandom(mm: &mut Mm, [addr, count, flags, ..]: [u64; 6]) -> Result<(u64, Change), Fail> {
    if flags as u32 & !7 != 0 || flags as u32 & 6 == 6 { return Err(EINVAL.into()); }
    let count = count.min(READ_CAP as u64);
    if count == 0 { return Ok((0, Change::default())); }
    let mut data = buffer(count as usize)?;
    crate::host::pool::random_bytes(&mut data).map_err(crate::host::map_error)?;
    Ok((count, mm.copy_out(addr, &data)?))
}

pub(super) fn buffer(len: usize) -> Result<Vec<u8>, Errno> {
    let mut buf = Vec::new();
    buf.try_reserve_exact(len).map_err(|_| ENOMEM)?;
    buf.resize(len, 0);
    Ok(buf)
}

pub(super) fn write_buffers(mm: &mut Mm, iov: &[(u64, u64)], mut left: usize) -> Result<Vec<Vec<u8>>, Errno> {
    let mut data = Vec::new();
    for &(ptr, size) in iov {
        if left == 0 { break; }
        if size == 0 { continue; }
        let len = left.min(size as usize);
        let mut segment = buffer(len)?;
        mm.copy_in(ptr, &mut segment)?;
        data.push(segment);
        left -= len;
    }
    Ok(data)
}

/// The most one read or write transfers on Linux (read(2), NOTES). Vector
/// calls and sendfile check file offsets against the clamped count; plain
/// read, write, pread and pwrite against the count asked for.
pub(super) const MAX_RW: u64 = 0x7fff_f000;

/// A guest buffer must lie inside the user address space, as Linux checks
/// before it reads or writes anything: `EFAULT` past it, whatever the file.
pub(super) fn user_range(addr: u64, len: u64) -> Result<(), Errno> {
    // Up to mm::USER_TOP a count is not a fault on Linux; only the bytes
    // actually copied must be mapped.
    if addr.checked_add(len).is_none_or(|end| end > crate::mm::USER_TOP) { return Err(EFAULT); }
    Ok(())
}

/// A read or write of a file must end at or below the largest `off_t`:
/// `EINVAL` otherwise, even for one byte (Linux, tests/boundary-args.c).
pub(super) fn file_range(pos: u64, count: u64) -> Result<(), Errno> {
    if pos.checked_add(count).is_none_or(|end| end > i64::MAX as u64) { return Err(EINVAL); }
    Ok(())
}

pub(super) fn iovecs(mm: &mut Mm, ptr: u64, count: i32) -> Result<Vec<(u64, u64)>, Errno> {
    if !(0..=1024).contains(&count) { return Err(EINVAL); }
    let mut desc = buffer(count as usize * 16)?;
    mm.copy_in(ptr, &mut desc)?;
    let iov: Vec<(u64, u64)> = desc.chunks_exact(16).map(|d| {
        (u64::from_le_bytes(d[..8].try_into().unwrap()), u64::from_le_bytes(d[8..].try_into().unwrap()))
    }).collect();
    // Every length first (EINVAL), then every range (EFAULT), as Linux.
    if iov.iter().any(|&(_, size)| size > i64::MAX as u64) { return Err(EINVAL); }
    for &(base, size) in &iov { user_range(base, size)?; }
    Ok(iov)
}
