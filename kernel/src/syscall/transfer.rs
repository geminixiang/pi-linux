//! Bounded buffered transfers between guest open descriptions. A blocked
//! attempt does not advance offsets or consume pipe bytes.
use super::*;
use crate::fs::{S_IFDIR, S_IFMT, S_IFREG};

const CAP: u64 = 64 * 1024;
const SPLICE_NONBLOCK: u64 = 2;

#[derive(Clone, Copy)]
enum Endpoint {
    File { at: u64, ptr: u64, key: (u64, u64) },
    Pipe { id: usize, nonblock: bool },
    Socket,
    Host,
}

impl Syscalls {
    pub(super) fn transfer(&self, files: &mut Files, mm: &mut Mm, fs: &mut Vfs, nr: u64, args: [u64; 6]) -> IoResult {
        let [src, from, dst, to, count, flags] = if nr == SENDFILE {
            let [dst, src, from, len, ..] = args;
            [src, from, dst, 0, len, 0]
        } else { args };
        if flags & !(if nr == SPLICE { 15 } else { 0 }) != 0 { return Err(EINVAL.into()); }
        let src = self.fd(src)?;
        let dst = self.fd(dst)?;
        let input = endpoint(files.kind(src), fs, mm, from, false)?;
        let output = endpoint(files.kind(dst), fs, mm, to, true)?;
        use Endpoint::*;
        match (nr, input, output) {
            (COPY_FILE_RANGE, File { key: a, at, .. }, File { key: b, at: out, .. }) => {
                if a.0 != b.0 { return Err(EXDEV.into()); }
                if a == b && at.abs_diff(out) < count { return Err(EINVAL.into()); }
            }
            (SPLICE, Pipe { id: a, .. }, Pipe { id: b, .. }) if a == b => return Err(EINVAL.into()),
            (SPLICE, Pipe { .. }, _) | (SPLICE, File { .. }, Pipe { .. }) => (),
            (SENDFILE, File { .. }, _) => (),
            _ => return Err(EINVAL.into()),
        }
        let count = offsets(nr, input, output, count)?;
        if count == 0 { return Ok((0, Change::default())); }
        let count = count.min(CAP) as usize;
        let nonblock = flags & SPLICE_NONBLOCK != 0;
        let data = match input {
            File { at, .. } => {
                let mut data = io::buffer(count)?;
                let Fd::File(file) = files.kind(src) else { unreachable!() };
                let n = file.read_at(fs, &mut data, at)?;
                data.truncate(n);
                data
            }
            Pipe { id, nonblock: mode } => files.pipes[id].as_ref().unwrap().peek(count, mode || nonblock)?,
            _ => return Err(EINVAL.into()),
        };
        if data.is_empty() { return Ok((0, Change::default())); }
        // A successful transfer may already have published bytes. Check any
        // explicit offset writebacks before committing to the destination.
        for end in [input, output] {
            if let File { ptr, .. } = end {
                if ptr != 0 { mm.check_copy_out(ptr, 8)?; }
            }
        }
        let n = match output {
            File { at, .. } => {
                let Fd::File(file) = files.kind_mut(dst) else { unreachable!() };
                file.write_at(fs, &data, at)?.0
            }
            Pipe { id, nonblock: mode } => {
                let pipe = files.pipes[id].as_mut().unwrap();
                let len = pipe.writable(data.len(), mode || nonblock)?;
                pipe.write(&[data], len)?.0 as usize
            }
            Socket => {
                let flags = if nonblock { socket::NONBLOCK } else { 0 };
                match files.kind(dst) {
                    Fd::Inet(s) => s.send_bytes(&data, flags)?,
                    Fd::Local(s) => s.send_bytes(data, flags)?.0 as usize,
                    _ => unreachable!(),
                }
            }
            Host => {
                let Fd::Host(s, _) = files.kind(dst) else { unreachable!() };
                match s.writev(&[data]) {
                    Err(EAGAIN) if !nonblock => return Err(IoError::HostWait(s.wait_for(true))),
                    Err(EPIPE) => return Err(IoError::Sigpipe),
                    r => r?,
                }
            }
        };
        if let Pipe { id, .. } = input { files.pipes[id].as_mut().unwrap().consume(n); }
        files.wake_pipe_peer |= n != 0;
        let mut offsets = [(0, [0; 8]); 2];
        for ((end, desc), wire) in [(input, src), (output, dst)].into_iter().zip(&mut offsets) {
            if let File { at, ptr, .. } = end {
                let next = at + n as u64;
                if ptr == 0 {
                    let Fd::File(file) = files.kind_mut(desc) else { unreachable!() };
                    file.offset = next;
                } else { *wire = (ptr, next.to_le_bytes()); }
            }
        }
        let change = io::copy_outputs(mm, offsets.iter().filter(|(ptr, _)| *ptr != 0)
            .map(|(ptr, wire)| (*ptr, wire.as_slice())))?;
        Ok((n as u64, change))
    }

}

/// Each call's own rules for file offsets near the largest `off_t`, as Linux
/// 6.8 answers them (tests/boundary-args.c); returns the count to copy.
fn offsets(nr: u64, input: Endpoint, output: Endpoint, count: u64) -> Result<u64, Errno> {
    const MAX: u64 = i64::MAX as u64;
    let files = [input, output].map(|end| match end { Endpoint::File { at, .. } => Some(at), _ => None });
    match nr {
        // An offset and count that wrap around 2^64 overflow; then a negative
        // offset is invalid. The destination stops at the largest off_t
        // (15 bytes of 16 at MAX - 15, EFBIG at MAX).
        COPY_FILE_RANGE => {
            if files.iter().flatten().any(|at| at.checked_add(count).is_none()) { return Err(EOVERFLOW); }
            if files.iter().flatten().any(|&at| at > MAX) { return Err(EINVAL); }
            let Some(out) = files[1] else { return Ok(count) };
            if count != 0 && out >= MAX { return Err(EFBIG); }
            Ok(count.min(MAX - out))
        }
        // A count past SSIZE_MAX is invalid; the count is then clamped to
        // what one call transfers, and a negative offset or an end past the
        // largest off_t is invalid at either end.
        SENDFILE => {
            if count > MAX { return Err(EINVAL); }
            let count = count.min(io::MAX_RW);
            for at in files.into_iter().flatten() { io::file_range(at, count)?; }
            Ok(count)
        }
        _ => {
            for at in files.into_iter().flatten() {
                if at > MAX { return Err(EINVAL); }
                if at > MAX - CAP { return Err(EOVERFLOW); }
            }
            Ok(count)
        }
    }
}

fn endpoint(fd: &Fd, fs: &Vfs, mm: &mut Mm, ptr: u64, writing: bool) -> Result<Endpoint, Errno> {
    match fd {
        Fd::File(file) => {
            if file.flags & O_PATH != 0 || file.flags & O_ACCMODE == if writing { O_RDONLY } else { O_WRONLY } { return Err(EBADF); }
            match file.stat(fs)?.mode & S_IFMT { S_IFREG => (), S_IFDIR => return Err(EISDIR), _ => return Err(EINVAL) }
            if writing && file.flags & O_APPEND != 0 { return Err(EINVAL); }
            let at = if ptr == 0 { file.offset } else {
                let mut wire = [0; 8];
                mm.copy_in(ptr, &mut wire)?;
                u64::from_le_bytes(wire)
            };
            Ok(Endpoint::File { at, ptr, key: file.key })
        }
        Fd::Pipe { id, read, write, nonblock, .. } => {
            if ptr != 0 { return Err(ESPIPE); }
            if !(if writing { *write } else { *read }) { return Err(EBADF); }
            Ok(Endpoint::Pipe { id: *id, nonblock: *nonblock })
        }
        Fd::Inet(_) | Fd::Local(_) if writing && ptr == 0 => Ok(Endpoint::Socket),
        Fd::Host(s, _) if writing && ptr == 0 && s.can_write() => Ok(Endpoint::Host),
        _ => Err(EINVAL),
    }
}
