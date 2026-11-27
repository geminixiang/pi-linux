use super::*;
use std::collections::VecDeque;
use std::sync::Mutex;

const CAP: usize = SOCKET_CAP as usize;

struct Inbox {
    readable: bool,
    writable: bool,
    open: bool,
    bytes: VecDeque<u8>,
    packets: VecDeque<usize>,
}

impl Default for Inbox {
    fn default() -> Self {
        Self { readable: true, writable: true, open: true, bytes: VecDeque::new(), packets: VecDeque::new() }
    }
}

impl Inbox {
    fn free(&self) -> usize { CAP - self.bytes.len() - self.packets.len() }
    fn ready(&self) -> bool { !self.bytes.is_empty() || !self.packets.is_empty() }
}

#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(i32)]
enum Kind { Stream = 1, Datagram = 2, SeqPacket = 5 }

pub(crate) struct Local {
    pair: Arc<Mutex<[Inbox; 2]>>,
    side: usize,
    kind: Kind,
    pub(crate) nonblock: bool,
}

impl Drop for Local {
    fn drop(&mut self) {
        let mut pair = self.pair.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        pair[self.side] = Inbox { open: false, readable: false, writable: false, ..Inbox::default() };
    }
}

impl Local {
    fn new_pair(flags: u32, kind: Kind) -> [Self; 2] {
        let pair = Arc::new(Mutex::new(std::array::from_fn(|_| Inbox::default())));
        [0, 1].map(|side| Self { pair: pair.clone(), side, kind, nonblock: flags & O_NONBLOCK != 0 })
    }

    fn packet(&self) -> bool { self.kind != Kind::Stream }

    pub(crate) fn ready(&self, events: u16) -> u16 {
        let pair = self.pair.lock().unwrap();
        let this = &pair[self.side];
        let peer = &pair[1 - self.side];
        let eof = !this.readable || (self.kind != Kind::Datagram && !peer.writable);
        let hup = self.kind != Kind::Datagram && (!peer.open || !this.readable && !this.writable);
        (if eof || this.ready() { events & 1 } else { 0 }) |
        (if peer.free() > 0 || !peer.readable || !this.writable { events & 4 } else { 0 }) |
        (if hup { 16 } else { 0 }) | (if eof { events & 0x2000 } else { 0 })
    }

    fn shutdown(&self, how: i32) -> Result<(), i32> {
        if !(0..=2).contains(&how) { return Err(EINVAL); }
        let mut pair = self.pair.lock().unwrap();
        let this = &mut pair[self.side];
        if how != 1 { this.readable = false; }
        if how != 0 { this.writable = false; }
        Ok(())
    }

    pub(super) fn receive(&self, cap: usize, flags: u32) -> Result<message::Received, IoError> {
        if flags & 1 != 0 { return Err(ENOTSUP.into()); }
        let mut pair = self.pair.lock().unwrap();
        let eof = !pair[self.side].readable || self.kind != Kind::Datagram && !pair[1 - self.side].writable;
        let this = &mut pair[self.side];
        if !this.ready() && !eof && (cap != 0 || self.packet()) {
            return Err(IoError::would_block(self.nonblock || flags & NONBLOCK != 0));
        }
        let available = this.packets.front().copied().unwrap_or(this.bytes.len());
        let n = available.min(cap);
        let mut data = io::buffer(n)?;
        for (out, byte) in data.iter_mut().zip(&this.bytes) { *out = *byte; }
        let truncated = self.packet() && available > n;
        if flags & PEEK == 0 {
            let consume = this.packets.pop_front().unwrap_or(n);
            this.bytes.drain(..consume);
        }
        Ok(message::Received {
            reported: (if truncated && flags & TRUNC != 0 { available } else { n }) as u64,
            data, name: Vec::new(), flags: if truncated { TRUNC } else { 0 },
        })
    }

    pub(crate) fn send(&self, mm: &mut Mm, iov: &[(u64, u64)], flags: u32, has_address: bool) -> IoResult {
        if has_address { return Err(EISCONN.into()); }
        if flags & !(NONBLOCK | NOSIGNAL | 4) != 0 { return Err(ENOTSUP.into()); }
        self.send_data(iov_len(iov), flags, |n| io::write_buffers(mm, iov, n))
    }

    pub(in crate::syscall) fn send_bytes(&self, bytes: Vec<u8>, flags: u32) -> IoResult {
        self.send_data(bytes.len() as u64, flags, |n| {
            let mut bytes = bytes;
            bytes.truncate(n);
            Ok(vec![bytes])
        })
    }

    fn send_data(&self, total: u64, flags: u32, read: impl FnOnce(usize) -> Result<Vec<Vec<u8>>, i32>) -> IoResult {
        let charge = usize::from(self.packet());
        if self.packet() && total > (CAP - charge) as u64 { return Err(EMSGSIZE.into()); }
        let mut pair = self.pair.lock().unwrap();
        let writable = pair[self.side].writable;
        let peer = &mut pair[1 - self.side];
        if !peer.open && self.kind == Kind::Datagram { return Err(ECONNREFUSED.into()); }
        if !writable || !peer.readable {
            return Err(if flags & NOSIGNAL == 0 { IoError::Sigpipe } else { EPIPE.into() });
        }
        if peer.free() < charge || self.packet() && total as usize + charge > peer.free() || peer.free() == 0 && total != 0 {
            return Err(IoError::would_block(self.nonblock || flags & NONBLOCK != 0));
        }
        let n = (total.min((peer.free() - charge) as u64)) as usize;
        let data = read(n)?;
        peer.bytes.try_reserve(n).map_err(|_| ENOMEM)?;
        if self.packet() {
            peer.packets.try_reserve(1).map_err(|_| ENOMEM)?;
            peer.packets.push_back(n);
        }
        peer.bytes.extend(data.into_iter().flatten());
        Ok((n as u64, Change::default()))
    }
}

impl Syscalls {
    pub(in crate::syscall) fn socketpair(&mut self, files: &mut Files, mm: &mut Mm, [domain, kind, proto, ptr, ..]: [u64; 6]) -> IoResult {
        if domain as i32 != 1 { return Err(EAFNOSUPPORT.into()); }
        let flags = kind as u32 & FLAGS;
        let kind = match kind as u32 & !FLAGS {
            1 => Kind::Stream, 2 => Kind::Datagram, 5 => Kind::SeqPacket,
            _ => return Err(ESOCKTNOSUPPORT.into()),
        };
        if proto as i32 != 0 { return Err(EPROTONOSUPPORT.into()); }
        let slots: [usize; 2] = self.slots()?;
        let wire: Vec<_> = slots.into_iter().flat_map(|fd| (fd as i32).to_le_bytes()).collect();
        let change = mm.copy_out(ptr, &wire)?;
        for (slot, s) in slots.into_iter().zip(Local::new_pair(flags, kind)) {
            self.set(slot, files.new_open(Fd::Local(s), flags & O_CLOEXEC != 0));
        }
        Ok((0, change))
    }
}

pub(super) fn call(s: &Local, mm: &mut Mm, nr: u64, [_, a, b, c, d, e]: [u64; 6]) -> IoResult {
    match nr {
        RECVMSG => message::recvmsg(message::Receiver::Local(s), mm, a, b as u32),
        RECVFROM => message::recvfrom(message::Receiver::Local(s), mm, [a, b, c, d, e]),
        SENDTO => s.send(mm, &[(a, b)], c as u32, d != 0),
        SENDMSG => {
            let (name, _, iov) = message::send_parts(mm, a)?;
            s.send(mm, &iov, b as u32, name != 0)
        }
        SHUTDOWN => Ok((0, { s.shutdown(a as i32)?; Change::default() })),
        GETSOCKNAME | GETPEERNAME => Ok((0, AddressOut::new(mm, a, b)?.write(mm, &[1, 0])?)),
        GETSOCKOPT => {
            let value: i32 = match (a as i32, b as i32) {
                (1, 3) => s.kind as i32, // SO_TYPE
                (1, 38) => 0, // SO_PROTOCOL
                (1, 39) => 1, // SO_DOMAIN: AF_UNIX
                (1, 4) => 0, // SO_ERROR
                (1, 7 | 8) => CAP as i32,
                _ => return Err(ENOPROTOOPT.into()),
            };
            Ok((0, AddressOut::new(mm, c, d)?.write(mm, &value.to_le_bytes())?))
        }
        SETSOCKOPT => Err(ENOPROTOOPT.into()),
        CONNECT => Err(EISCONN.into()),
        _ => Err(EINVAL.into()),
    }
}
