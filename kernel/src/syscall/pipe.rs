use super::*;
use std::collections::VecDeque;

const CAPACITY: usize = 64 * 1024;
const MAX_CAPACITY: usize = 1 << 20;
const PIPE_BUF: usize = 4096;

pub(super) struct Pipe {
    pub reader: bool,
    pub writer: bool,
    data: VecDeque<u8>,
    capacity: usize,
}

impl Pipe {
    pub(super) fn new() -> Self { Self { reader: true, writer: true, data: VecDeque::new(), capacity: CAPACITY } }

    pub(super) fn capacity(&self) -> usize { self.capacity }

    pub(super) fn resize(&mut self, bytes: i32) -> Result<usize, i32> {
        if bytes < 0 { return Err(EINVAL); }
        let rounded = (bytes as usize).max(PIPE_BUF).next_power_of_two();
        if rounded > MAX_CAPACITY { return Err(EPERM); }
        if rounded < self.data.len() { return Err(EBUSY); }
        self.capacity = rounded;
        Ok(rounded)
    }

    pub(super) fn has_input(&self) -> bool { !self.data.is_empty() }
    pub(super) fn below_atomic_write(&self) -> bool { self.capacity - self.data.len() < PIPE_BUF }

    pub(super) fn poll(&self, write: bool, interest: u16) -> u16 {
        if write { (if self.data.len() < self.capacity { interest & 4 } else { 0 }) | if self.reader { 0 } else { 8 } }
        else { (if !self.data.is_empty() { interest & 1 } else { 0 }) | if self.writer { 0 } else { 16 } }
    }

    pub(super) fn read(&mut self, mm: &mut Mm, addr: u64, count: u64, nonblock: bool) -> IoResult {
        if count == 0 { return Ok((0, Change::default())); }
        let data = self.peek(count as usize, nonblock)?;
        let change = mm.copy_out(addr, &data)?;
        self.consume(data.len());
        Ok((data.len() as u64, change))
    }

    pub(super) fn peek(&self, count: usize, nonblock: bool) -> Result<Vec<u8>, IoError> {
        if count != 0 && self.data.is_empty() && self.writer { return Err(IoError::would_block(nonblock)); }
        let mut out = io::buffer(count.min(self.data.len()))?;
        for (byte, source) in out.iter_mut().zip(&self.data) { *byte = *source; }
        Ok(out)
    }

    pub(super) fn consume(&mut self, count: usize) { self.data.drain(..count); }

    pub(super) fn writable(&self, requested: usize, nonblock: bool) -> Result<usize, IoError> {
        if requested == 0 { return Ok(0); }
        if !self.reader { return Err(IoError::Sigpipe); }
        let space = self.capacity - self.data.len();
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
