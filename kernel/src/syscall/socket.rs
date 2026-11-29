use super::*;
use crate::host::socket::{Address, Socket};
use std::time::Duration;

mod message;
mod local;
pub(super) use local::Local;
use super::files::InFlight;
pub(crate) use local::Names;
pub(super) use message::{read_socket, Receiver};

pub(super) fn receiver(fd: &Fd) -> Option<Receiver<'_>> {
    match fd { Fd::Inet(s) => Some(Receiver::Inet(s)), Fd::Local(s) => Some(Receiver::Local(s)), _ => None }
}
const FLAGS: u32 = O_NONBLOCK | O_CLOEXEC;

/// The checks Linux makes of a socket type before a family sees it, in its
/// order: flag bits other than SOCK_NONBLOCK and SOCK_CLOEXEC (EINVAL), an
/// unknown family (EAFNOSUPPORT), then a type past the last one Linux defines
/// (SOCK_PACKET, 10: EINVAL). A defined type a family does not offer is the
/// family's own error.
pub(super) fn check_type(domain: u64, kind: u64) -> Result<(), i32> {
    let kind = kind as u32;
    if kind & !(FLAGS | 0xf) != 0 { return Err(EINVAL); }
    if !matches!(domain as i32, 1 | 2 | 10) { return Err(EAFNOSUPPORT); }
    if kind & 0xf > 10 { return Err(EINVAL); }
    Ok(())
}
pub(super) const NONBLOCK: u32 = 0x40; // MSG_DONTWAIT
const NOSIGNAL: u32 = 0x4000;
const TRUNC: u32 = 0x20;
const PEEK: u32 = 2;
const SOCKET_CAP: u64 = 64 * 1024;

pub(super) struct Inet {
    host: Arc<Socket>,
    pub(super) nonblock: bool,
    datagram: bool,
    /// SO_DOMAIN and SO_PROTOCOL: AF_INET or AF_INET6, IPPROTO_TCP or IPPROTO_UDP.
    domain: i32,
    connecting: bool,
    /// SO_RCVTIMEO and SO_SNDTIMEO.
    timeouts: [Option<Duration>; 2],
}

impl Inet {
    fn new(host: Arc<Socket>, flags: u32, datagram: bool, domain: i32) -> Self {
        Self { host, nonblock: flags & O_NONBLOCK != 0, datagram, domain, connecting: false, timeouts: [None; 2] }
    }

    fn io<T>(&self, r: Result<T, i32>, write: bool, flags: u32) -> Result<T, IoError> {
        match r {
            Err(EPIPE) if flags & NOSIGNAL == 0 => Err(IoError::Sigpipe),
            Err(EAGAIN) if !self.nonblock && flags & NONBLOCK == 0 => Err(self.wait(write)),
            r => Ok(r?),
        }
    }

    fn wait(&self, write: bool) -> IoError {
        let mut wait = HostWait::new(self.host.clone(), write);
        wait.2 = self.timeouts[usize::from(write)];
        IoError::HostWait(wait)
    }

    fn connect(&mut self, addr: &Address) -> Result<(), IoError> {
        if !self.nonblock && self.connecting {
            if self.host.ready(4)? == 0 { return Err(self.wait(true)); }
            self.connecting = false;
            let err = self.host.get_option(1, 4)?;
            if err != 0 { return Err(err.into()); }
            return Ok(());
        }
        match self.host.connect(addr) {
            Err(EINPROGRESS) if !self.nonblock => {
                self.connecting = true;
                Err(self.wait(true))
            }
            r => Ok(r?),
        }
    }

    pub(super) fn send_bytes(&self, data: &[u8], flags: u32) -> Result<usize, IoError> {
        self.io(self.host.send(data, None, flags), true, flags)
    }

    pub(super) fn ready(&self, events: u16) -> Result<u16, i32> { self.host.ready(events) }
}

impl Syscalls {
    pub(super) fn socket_call(&mut self, files: &mut Files, mm: &mut Mm, fs: &mut Vfs, nr: u64, args: [u64; 6]) -> IoResult {
        let [a, b, c, d, e, f] = args;
        if nr == SOCKET { check_type(a, b)?; }
        if nr == SOCKET && a == 1 { return self.unix_socket(files, b, c); }
        if nr == SOCKET {
            let [slot] = self.slots()?;
            let flags = b as u32 & FLAGS;
            let kind = (b as u32 & !FLAGS) as i32;
            let socket = Inet::new(Socket::new(a as i32, kind, c as i32)?, flags, kind == 2, a as i32);
            self.set(slot, files.new_open(Fd::Inet(socket), flags & O_CLOEXEC != 0));
            return Ok((slot as u64, Change::default()));
        }
        let desc = self.fd(a)?;
        if let Fd::Local(_) = files.kind(desc) {
            let r = self.unix_call(files, mm, fs, desc, nr, args);
            files.wake_pipe_peer |= r.is_ok() && matches!(nr, SENDTO | SENDMSG | RECVFROM | RECVMSG | SHUTDOWN);
            files.reap_orphans(); // descriptors that a read or a failed send dropped
            return r;
        }
        let Fd::Inet(s) = files.kind_mut(desc) else { return Err(ENOTSOCK.into()); };
        match nr {
            BIND => s.host.bind(&input_address(mm, b, c)?)?,
            CONNECT => s.connect(&input_address(mm, b, c)?)?,
            LISTEN => s.host.listen(b as i32)?,
            SHUTDOWN => s.host.shutdown(b as i32)?,
            ACCEPT | ACCEPT4 => {
                let flags = if nr == ACCEPT4 { d as u32 } else { 0 };
                if flags & !FLAGS != 0 { return Err(EINVAL.into()); }
                let [slot] = self.slots()?;
                let output = AddressOut::optional(mm, b, c)?;
                output.check_copy_out(mm, MAX_INET_ADDRESS)?;
                let (host, addr) = s.io(s.host.accept(), false, 0)?;
                let change = output.write(mm, &addr.linux()?)?;
                let domain = s.domain;
                self.set(slot, files.new_open(Fd::Inet(Inet::new(host, flags, false, domain)), flags & O_CLOEXEC != 0));
                return Ok((slot as u64, change));
            }
            GETSOCKNAME | GETPEERNAME => {
                let out = AddressOut::new(mm, b, c)?;
                let bytes = s.host.name(nr == GETPEERNAME)?.linux()?;
                return Ok((0, out.write(mm, &bytes)?));
            }
            SETSOCKOPT if b == 1 && matches!(c, 20 | 21) => { // SO_RCVTIMEO, SO_SNDTIMEO
                if (e as u32) < 16 { return Err(EINVAL.into()); }
                let mut tv = [0; 16];
                mm.copy_in(d, &mut tv)?;
                let (sec, usec) = (i64::from_le_bytes(tv[..8].try_into().unwrap()), i64::from_le_bytes(tv[8..].try_into().unwrap()));
                if sec < 0 || !(0..1_000_000).contains(&usec) { return Err(EDOM.into()); }
                let t = Duration::new(sec as u64, usec as u32 * 1000);
                let Fd::Inet(s) = files.kind_mut(desc) else { unreachable!() };
                s.timeouts[usize::from(c == 21)] = (!t.is_zero()).then_some(t);
            }
            GETSOCKOPT if b == 1 && matches!(c, 38 | 39) => { // SO_PROTOCOL, SO_DOMAIN
                let v: i32 = if c == 39 { s.domain } else if s.datagram { 17 } else { 6 };
                let out = AddressOut::new(mm, d, e)?;
                return Ok((0, out.write(mm, &v.to_le_bytes())?));
            }
            GETSOCKOPT if b == 1 && matches!(c, 20 | 21) => {
                let out = AddressOut::new(mm, d, e)?;
                let t = s.timeouts[usize::from(c == 21)].unwrap_or_default();
                let mut tv = (t.as_secs() as i64).to_le_bytes().to_vec();
                tv.extend((i64::from(t.subsec_micros())).to_le_bytes());
                out.check_copy_out(mm, 16)?;
                return Ok((0, out.write(mm, &tv)?));
            }
            SETSOCKOPT => {
                if (e as u32) < 4 { return Err(EINVAL.into()); }
                s.host.set_option(b as i32, c as i32, read_u32(mm, d)? as i32)?;
            }
            GETSOCKOPT => {
                let out = AddressOut::new(mm, d, e)?;
                out.check_copy_out(mm, 4)?; // SO_ERROR is cleared on read
                let v = s.host.get_option(b as i32, c as i32)?;
                return Ok((0, out.write(mm, &v.to_le_bytes())?));
            }
            SENDTO => return send_inet(s, mm, &[(b, c)], d as u32, e, f),
            SENDMSG => {
                let (name, namelen, iov) = message::send_parts(mm, b)?;
                return send_inet(s, mm, &iov, c as u32, name, namelen);
            }
            RECVFROM => return message::recvfrom(Receiver::Inet(s), mm, [b, c, d, e, f]),
            RECVMSG => return message::recvmsg(Receiver::Inet(s), mm, b, c as u32),
            _ => unreachable!(),
        }
        Ok((0, Change::default()))
    }
}

fn input_address(mm: &mut Mm, ptr: u64, len: u64) -> Result<Address, i32> {
    let len = len as u32 as usize;
    let mut buf = [0; 128];
    let input = buf.get_mut(..len).ok_or(EINVAL)?;
    mm.copy_in(ptr, input)?;
    Address::from_linux(input)
}

fn read_u32(mm: &mut Mm, ptr: u64) -> Result<u32, i32> {
    let mut b = [0; 4];
    mm.copy_in(ptr, &mut b)?;
    Ok(u32::from_le_bytes(b))
}

const MAX_INET_ADDRESS: usize = 28; // sockaddr_in6

struct AddressOut { ptr: u64, len: u64, cap: usize }

impl AddressOut {
    fn optional(mm: &mut Mm, ptr: u64, len: u64) -> Result<Self, i32> {
        if ptr == 0 { Ok(Self { ptr, len: 0, cap: 0 }) } else { Self::new(mm, ptr, len) }
    }

    fn new(mm: &mut Mm, ptr: u64, len: u64) -> Result<Self, i32> {
        let cap = read_u32(mm, len)?;
        if cap > i32::MAX as u32 { return Err(EINVAL); }
        Ok(Self { ptr, len, cap: cap as usize })
    }

    fn check_copy_out(&self, mm: &Mm, bytes: usize) -> Result<(), i32> {
        if self.len == 0 { return Ok(()); }
        mm.check_copy_out(self.ptr, self.cap.min(bytes))?;
        mm.check_copy_out(self.len, 4)
    }

    fn write(&self, mm: &mut Mm, data: &[u8]) -> Result<Change, IoError> {
        if self.len == 0 { return Ok(Change::default()); }
        io::copy_outputs(mm, [(self.ptr, &data[..self.cap.min(data.len())]), (self.len, &(data.len() as u32).to_le_bytes()[..])].into_iter())
    }
}

pub(super) fn send_inet(s: &Inet, mm: &mut Mm, iov: &[(u64, u64)], flags: u32, ptr: u64, len: u64) -> IoResult {
    if flags & !(1 | 4 | NONBLOCK | NOSIGNAL) != 0 { return Err(ENOTSUP.into()); }
    let total = iov_len(iov);
    if s.datagram && total >= SOCKET_CAP { return Err(EMSGSIZE.into()); }
    let buf = io::write_buffers(mm, iov, total.min(SOCKET_CAP) as usize)?.concat();
    let addr = (ptr != 0).then(|| input_address(mm, ptr, len)).transpose()?;
    let n = s.io(s.host.send(&buf, addr.as_ref(), flags), true, flags)?;
    Ok((n as u64, Change::default()))
}

fn iov_len(iov: &[(u64, u64)]) -> u64 { iov.iter().fold(0, |n, (_, len)| n.saturating_add(*len)) }
