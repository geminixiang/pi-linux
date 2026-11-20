use super::*;
use std::collections::VecDeque;

const CAPACITY: usize = 64 * 1024;
const PIPE_BUF: usize = 4096;

pub(super) struct Pipe {
    pub reader: bool,
    pub writer: bool,
    data: VecDeque<u8>,
}

impl Pipe {
    pub(super) fn new() -> Self { Self { reader: true, writer: true, data: VecDeque::new() } }

    pub(super) fn has_input(&self) -> bool { !self.data.is_empty() }
    pub(super) fn below_atomic_write(&self) -> bool { CAPACITY - self.data.len() < PIPE_BUF }

    pub(super) fn poll(&self, write: bool, interest: u16) -> u16 {
        if write { (if self.data.len() < CAPACITY { interest & 4 } else { 0 }) | if self.reader { 0 } else { 8 } }
        else { (if !self.data.is_empty() { interest & 1 } else { 0 }) | if self.writer { 0 } else { 16 } }
    }

    pub(super) fn read(&mut self, mm: &mut Mm, addr: u64, count: u64, nonblock: bool) -> IoResult {
        if count == 0 { return Ok((0, Change::default())); }
        if self.data.is_empty() {
            return if self.writer { Err(IoError::would_block(nonblock)) } else { Ok((0, Change::default())) };
        }
        let len = count.min(self.data.len() as u64) as usize;
        let data = self.data.iter().take(len).copied().collect::<Vec<_>>();
        let change = mm.copy_out(addr, &data)?;
        self.data.drain(..len);
        Ok((len as u64, change))
    }

    pub(super) fn writable(&self, requested: usize, nonblock: bool) -> Result<usize, IoError> {
        if requested == 0 { return Ok(0); }
        if !self.reader { return Err(IoError::Sigpipe); }
        let space = CAPACITY - self.data.len();
        if space < requested.min(PIPE_BUF) && (space == 0 || requested <= PIPE_BUF) {
            return Err(IoError::would_block(nonblock));
        }
        Ok(requested.min(space))
    }

    pub(super) fn write(&mut self, data: &[Vec<u8>], bytes: usize) -> IoResult {
        self.data.try_reserve(bytes).map_err(|_| ENOMEM)?;
        self.data.extend(data.iter().flatten().copied().take(bytes));
        Ok((bytes as u64, Change::default()))
    }
}

impl Syscalls {
    pub(super) fn pipe2(&mut self, files: &mut Files, mm: &mut Mm, ptr: u64, flags: u32) -> IoResult {
        if flags & !(O_NONBLOCK | O_CLOEXEC) != 0 { return Err(EINVAL.into()); }
        let fds = self.slots::<2>()?;
        let mut encoded = [0; 8];
        encoded[..4].copy_from_slice(&(fds[0] as i32).to_le_bytes());
        encoded[4..].copy_from_slice(&(fds[1] as i32).to_le_bytes());
        let change = mm.copy_out(ptr, &encoded)?;
        for (fd, desc) in fds.into_iter().zip(files.new_pipe(flags)) { self.set(fd, desc); }
        Ok((0, change))
    }
}
