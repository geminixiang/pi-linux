use super::*;
use std::collections::VecDeque;

const CAPACITY: usize = 64 * 1024;
const MAX_CAPACITY: usize = 1 << 20;
const PIPE_BUF: usize = 4096;

pub(super) struct Pipe {
    /// Open descriptions that read and that write (a FIFO has any number).
    pub readers: u32,
    pub writers: u32,
    /// How many reading and writing opens there have been, for the open rendezvous
    /// and for POLLHUP (only after a writer came and went since a reader's open).
    pub read_opens: u64,
    pub write_opens: u64,
    data: VecDeque<u8>,
    capacity: usize,
    /// A named FIFO: its inode, and the node for fstat.
    pub(super) fifo: Option<Fifo>,
}

pub(super) struct Fifo {
    pub key: (u64, u64),
    pub node: OpenNode,
}

/// A blocking FIFO open waiting for its partner, kept across the retries of the call.
pub(crate) struct FifoWait { id: usize, read: bool, seen: u64 }

impl Pipe {
    pub(super) fn new() -> Self {
        Self { readers: 1, writers: 1, read_opens: 1, write_opens: 1, data: VecDeque::new(), capacity: CAPACITY, fifo: None }
    }

    fn fifo(node: OpenNode) -> Self {
        let key = node.key;
        Self { readers: 0, writers: 0, read_opens: 0, write_opens: 0, data: VecDeque::new(), capacity: CAPACITY,
            fifo: Some(Fifo { key, node }) }
    }

    /// Nothing holds the pipe: no open, also none waiting for a partner.
    pub(super) fn unused(&self) -> bool { self.readers == 0 && self.writers == 0 }

    pub(super) fn capacity(&self) -> usize { self.capacity }

    pub(super) fn resize(&mut self, bytes: i32) -> Result<usize, Errno> {
        if bytes < 0 { return Err(EINVAL); }
        let rounded = (bytes as usize).max(PIPE_BUF).next_power_of_two();
        if rounded > MAX_CAPACITY { return Err(EPERM); }
        if rounded < self.data.len() { return Err(EBUSY); }
        self.capacity = rounded;
        Ok(rounded)
    }

    pub(super) fn has_input(&self) -> bool { !self.data.is_empty() }
    pub(super) fn below_atomic_write(&self) -> bool { self.capacity - self.data.len() < PIPE_BUF }

    /// Readiness of an end; `seen` is the writer opens at a reader's open.
    pub(super) fn poll(&self, write: bool, interest: u16, seen: u64) -> u16 {
        if write { (if self.data.len() < self.capacity { interest & 4 } else { 0 }) | if self.readers > 0 { 0 } else { 8 } }
        else {
            (if !self.data.is_empty() { interest & 1 } else { 0 })
                | if self.writers > 0 || self.write_opens == seen { 0 } else { 16 }
        }
    }

    pub(super) fn read(&mut self, mm: &mut Mm, addr: u64, count: u64, nonblock: bool) -> IoResult {
        if count == 0 { return Ok((0, Change::default())); }
        let data = self.peek(count as usize, nonblock)?;
        let change = mm.copy_out(addr, &data)?;
        self.consume(data.len());
        Ok((data.len() as u64, change))
    }

    pub(super) fn peek(&self, count: usize, nonblock: bool) -> Result<Vec<u8>, IoError> {
        if count != 0 && self.data.is_empty() && self.writers > 0 { return Err(IoError::would_block(nonblock)); }
        let n = count.min(self.data.len());
        let mut out = io::buffer(n)?;
        // Copy by slices: a byte at a time this was a quarter of native throughput.
        let (front, back) = self.data.as_slices();
        let split = front.len().min(n);
        out[..split].copy_from_slice(&front[..split]);
        out[split..].copy_from_slice(&back[..n - split]);
        Ok(out)
    }

    pub(super) fn consume(&mut self, count: usize) { self.data.drain(..count); }

    pub(super) fn writable(&self, requested: usize, nonblock: bool) -> Result<usize, IoError> {
        if requested == 0 { return Ok(0); }
        if self.readers == 0 { return Err(IoError::Sigpipe); }
        let space = self.capacity - self.data.len();
        if space < requested.min(PIPE_BUF) && (space == 0 || requested <= PIPE_BUF) {
            return Err(IoError::would_block(nonblock));
        }
        Ok(requested.min(space))
    }

    pub(super) fn write(&mut self, data: &[Vec<u8>], bytes: usize) -> IoResult {
        self.data.try_reserve(bytes).map_err(|_| ENOMEM)?;
        let mut left = bytes;
        for chunk in data {
            let n = chunk.len().min(left);
            self.data.extend(chunk[..n].iter());
            left -= n;
            if left == 0 { break; }
        }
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

impl Files {
    /// A blocking FIFO open was abandoned (a signal, an exit): it stops counting.
    pub(crate) fn abandon_fifo_wait(&mut self, w: FifoWait) {
        let Some(pipe) = self.pipes.get_mut(w.id).and_then(Option::as_mut) else { return; };
        if w.read { pipe.readers -= 1; } else { pipe.writers -= 1; }
        self.drop_unused_pipe(w.id);
        self.wake_pipe_peer = true;
    }

    pub(super) fn drop_unused_pipe(&mut self, id: usize) {
        let Some(pipe) = self.pipes[id].as_ref() else { return; };
        if !pipe.unused() { return; }
        if let Some(f) = &pipe.fifo { self.fifos.remove(&f.key); }
        self.pipes[id] = None;
    }
}

impl Syscalls {
    /// Opens a named FIFO: one pipe per inode, shared by all opens. As on Linux,
    /// an open counts as a reader or writer at once; a blocking reader then
    /// waits until a writer has opened (and a blocking writer for a reader), a
    /// nonblocking reader never waits, a nonblocking writer without a reader
    /// fails with ENXIO, and O_RDWR opens alone.
    pub(super) fn open_fifo(&mut self, files: &mut Files, node: OpenNode, flags: u32) -> IoResult {
        let (read, write) = match flags & O_ACCMODE { O_RDONLY => (true, false), O_WRONLY => (false, true), _ => (true, true) };
        let nonblock = flags & O_NONBLOCK != 0;
        let [slot] = self.slots()?;
        let key = node.key;
        let id = match files.fifos.get(&key) {
            Some(&id) => id,
            None => {
                let id = files.insert_pipe(Pipe::fifo(node));
                files.fifos.insert(key, id);
                id
            }
        };
        let waited = match self.fifo_wait.take() {
            Some(w) if w.id == id && w.read == read && !(read && write) => Some(w),
            Some(other) => { files.abandon_fifo_wait(other); None } // the path names another FIFO now
            None => None,
        };
        let pipe = files.pipes[id].as_mut().unwrap();
        let mut seen = 0;
        match waited {
            Some(w) => {
                let partner = if read { pipe.write_opens } else { pipe.read_opens };
                if partner == w.seen { self.fifo_wait = Some(w); return Err(IoError::Block); }
            }
            None => {
                if write && !read && nonblock && pipe.readers == 0 {
                    files.drop_unused_pipe(id);
                    return Err(ENXIO.into());
                }
                if read && !write && pipe.writers == 0 { seen = pipe.write_opens; } // no POLLHUP before a writer
                if read { pipe.readers += 1; pipe.read_opens += 1; }
                if write { pipe.writers += 1; pipe.write_opens += 1; }
                files.wake_pipe_peer = true; // an opener of the other end may go ahead now
                let waits = !nonblock && !(read && write) && if read { pipe.writers == 0 } else { pipe.readers == 0 };
                if waits {
                    let partner = if read { pipe.write_opens } else { pipe.read_opens };
                    self.fifo_wait = Some(FifoWait { id, read, seen: partner });
                    return Err(IoError::Block);
                }
            }
        }
        self.set(slot, files.new_open(Fd::Pipe { id, read, write, nonblock, seen }, flags & O_CLOEXEC != 0));
        Ok((slot as u64, Change::default()))
    }
}
