use super::*;

const SEMAPHORE: u32 = 1;
const LIMIT: u64 = u64::MAX - 1;

pub(super) struct EventFd {
    count: u64,
    semaphore: bool,
    pub nonblock: bool,
}

impl EventFd {
    pub fn poll(&self) -> u16 { u16::from(self.count != 0) | (u16::from(self.count < LIMIT) << 2) }

    pub fn read(&mut self, mm: &mut Mm, addr: u64, count: u64) -> IoResult {
        if count < 8 { return Err(EINVAL.into()); }
        if self.count == 0 { return Err(IoError::would_block(self.nonblock)); }
        let n = if self.semaphore { 1 } else { self.count };
        let change = mm.copy_out(addr, &n.to_le_bytes())?;
        self.count -= n;
        Ok((8, change))
    }

    pub fn write(&mut self, mm: &mut Mm, iov: &[(u64, u64)], count: usize) -> IoResult {
        if count < 8 { return Err(EINVAL.into()); }
        let mut bytes = [0; 8];
        let mut done = 0;
        for &(p, len) in iov {
            let n = (8 - done).min(len as usize);
            if n != 0 { mm.copy_in(p, &mut bytes[done..done + n])?; }
            done += n;
            if done == 8 { break; }
        }
        let n = u64::from_le_bytes(bytes);
        if n == u64::MAX { return Err(EINVAL.into()); }
        let sum = self.count.checked_add(n).filter(|&x| x <= LIMIT).ok_or(IoError::would_block(self.nonblock))?;
        self.count = sum;
        Ok((8, Change::default()))
    }
}

impl Syscalls {
    pub(super) fn eventfd(&mut self, files: &mut Files, init: u32, flags: u32) -> Result<(u64, Change), Errno> {
        if flags & !(SEMAPHORE | O_CLOEXEC | O_NONBLOCK) != 0 { return Err(EINVAL); }
        let [fd] = self.slots()?;
        let event = EventFd { count: u64::from(init), semaphore: flags & SEMAPHORE != 0, nonblock: flags & O_NONBLOCK != 0 };
        self.set(fd, files.new_open(Fd::Event(event), flags & O_CLOEXEC != 0));
        Ok((fd as u64, Change::default()))
    }
}
