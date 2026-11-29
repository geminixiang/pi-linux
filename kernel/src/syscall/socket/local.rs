//! AF_UNIX sockets, entirely inside the instance: socketpair, and sockets by
//! name (a path in the guest's file system, an abstract name, or an autobound
//! one). Behaviour is matched black-box against Alpine (tests/unix-socket.c).
use super::*;
use std::collections::{HashMap, VecDeque};
use std::sync::{Mutex, Weak};

const CAP: usize = SOCKET_CAP as usize;
/// The longest sockaddr_un: the family and 108 bytes of path.
pub(super) const MAX_ADDRESS: usize = 110;
const MAX_BACKLOG: usize = 4096;
const MAX_DATAGRAMS: usize = 512;
const S_IFSOCK: u32 = 0o140000;
/// SCM_MAX_FD: the most descriptors one message carries.
pub(super) const MAX_RIGHTS: usize = 253;

/// Descriptors that a read took from a message (or saw with MSG_PEEK).
#[derive(Default)]
pub(in crate::syscall) enum Rights {
    #[default]
    None,
    Taken(Vec<InFlight>),
    Peeked(Vec<usize>),
    /// Some did not fit the control buffer and were closed (MSG_CTRUNC).
    Truncated,
}

impl Rights {
    pub(super) fn dropped(&self) -> bool { matches!(self, Rights::Truncated) }
}

/// Descriptors sent with the bytes [start, end) of a stream, in absolute offsets.
struct Message { start: u64, end: u64, fds: Vec<InFlight> }

struct Inbox {
    readable: bool,
    writable: bool,
    open: bool,
    bytes: VecDeque<u8>,
    packets: VecDeque<usize>,
    /// Bytes consumed so far: the absolute offset of `bytes[0]`.
    read: u64,
    messages: VecDeque<Message>,
}

impl Default for Inbox {
    fn default() -> Self {
        Self { readable: true, writable: true, open: true, bytes: VecDeque::new(), packets: VecDeque::new(), read: 0, messages: VecDeque::new() }
    }
}

impl Inbox {
    fn free(&self) -> usize { CAP - self.bytes.len() - self.packets.len() }
    fn ready(&self) -> bool { !self.bytes.is_empty() || !self.packets.is_empty() }
}

#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(i32)]
enum Kind { Stream = 1, Datagram = 2, SeqPacket = 5 }

/// struct ucred: who created a socketpair, connected, or listened.
#[derive(Clone, Copy)]
pub(in crate::syscall) struct Cred { pid: u32, uid: u32, gid: u32 }

impl Cred {
    pub(in crate::syscall) fn of(s: &Syscalls) -> Self { Self { pid: s.pid, uid: s.creds.uid[1], gid: s.creds.gid[1] } }
    // Linux reports an unconnected socket as pid 0 and the overflow IDs.
    const NONE: Self = Self { pid: 0, uid: 65534, gid: 65534 };
    fn wire(self) -> [u8; 12] {
        let mut out = [0; 12];
        for (i, v) in [self.pid, self.uid, self.gid].into_iter().enumerate() { out[i * 4..i * 4 + 4].copy_from_slice(&v.to_le_bytes()); }
        out
    }
}

/// A bound name: the bytes after sun_family (a path with its NUL, or a NUL
/// and the abstract name) and what identifies it.
#[derive(Clone)]
struct Name { bytes: Arc<[u8]>, key: Key }

#[derive(Clone, PartialEq, Eq, Hash)]
enum Key { Abstract(Vec<u8>), Inode(u64, u64) }

impl Name {
    fn address(&self) -> Vec<u8> { [&[1u8, 0][..], &self.bytes].concat() }
}

/// What a bound socket offers others: its queue of connections or its datagrams.
struct Port {
    name: Name,
    kind: Kind,
    state: Mutex<PortState>,
}

#[derive(Default)]
struct PortState {
    listener: Option<Listener>,
    datagrams: VecDeque<(Vec<u8>, Option<Name>, Vec<InFlight>)>,
    queued: usize,
}

struct Listener {
    backlog: usize,
    pending: VecDeque<Local>,
    cred: Cred,
}

impl PortState {
    fn room(&self, n: usize) -> bool { self.queued + n <= CAP && self.datagrams.len() < MAX_DATAGRAMS }
}

/// The names in use in one instance. Entries of closed sockets are dead
/// weak references and are replaced by the next bind.
#[derive(Default)]
pub(crate) struct Names {
    ports: HashMap<Key, Weak<Port>>,
    next_auto: u32,
}

impl Names {
    fn live(&self, key: &Key) -> Option<Arc<Port>> { self.ports.get(key).and_then(Weak::upgrade) }

    fn insert(&mut self, key: Key, port: &Arc<Port>) {
        // Drop the entries of closed sockets whenever the table doubles.
        if self.ports.len() >= 64 && self.ports.len().is_power_of_two() { self.ports.retain(|_, p| p.strong_count() > 0); }
        self.ports.insert(key, Arc::downgrade(port));
    }
}

enum Conn {
    None,
    Pair { pair: Arc<Mutex<[Inbox; 2]>>, side: usize },
    Listening,
}

struct Peer {
    name: Option<Name>,
    cred: Cred,
    /// The destination of a connected datagram socket.
    port: Option<Weak<Port>>,
}

pub(crate) struct Local {
    kind: Kind,
    pub(crate) nonblock: bool,
    conn: Conn,
    /// The name this socket is bound to (and keeps reserved), if any.
    port: Option<Arc<Port>>,
    /// getsockname: the bound name, or for an accepted socket its listener's.
    name: Option<Name>,
    peer: Option<Peer>,
    passcred: bool,
}

impl Drop for Local {
    fn drop(&mut self) {
        if let Conn::Pair { pair, side } = &self.conn {
            let mut pair = pair.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            pair[*side] = Inbox { open: false, readable: false, writable: false, ..Inbox::default() };
        }
    }
}

/// A sockaddr_un from the guest.
enum Address { Unnamed, Abstract(Vec<u8>), Path(Vec<u8>) }

fn read_address(mm: &mut Mm, ptr: u64, len: u64) -> Result<Address, Errno> {
    let len = len as u32 as usize;
    if !(2..=MAX_ADDRESS).contains(&len) { return Err(EINVAL); }
    let mut buf = [0; MAX_ADDRESS];
    mm.copy_in(ptr, &mut buf[..len])?;
    if u16::from_le_bytes([buf[0], buf[1]]) != 1 { return Err(EINVAL); }
    let rest = &buf[2..len];
    Ok(match rest.first() {
        None => Address::Unnamed,
        Some(0) => Address::Abstract(rest[1..].to_vec()),
        Some(_) => Address::Path(rest[..rest.iter().position(|&b| b == 0).unwrap_or(rest.len())].to_vec()),
    })
}

impl Local {
    fn new(kind: Kind, flags: u32) -> Self {
        Self { kind, nonblock: flags & O_NONBLOCK != 0, conn: Conn::None, port: None, name: None, peer: None, passcred: false }
    }

    fn new_pair(flags: u32, kind: Kind, cred: Cred) -> [Self; 2] {
        let pair = Arc::new(Mutex::new(std::array::from_fn(|_| Inbox::default())));
        [0, 1].map(|side| Self {
            kind, nonblock: flags & O_NONBLOCK != 0, conn: Conn::Pair { pair: pair.clone(), side }, port: None,
            name: None, peer: Some(Peer { name: None, cred, port: None }), passcred: false,
        })
    }

    fn packet(&self) -> bool { self.kind != Kind::Stream }

    /// A datagram socket made by socket(), as opposed to one of a socketpair.
    fn by_name(&self) -> bool { self.kind == Kind::Datagram && !matches!(self.conn, Conn::Pair { .. }) }

    pub(crate) fn ready(&self, events: u16) -> u16 {
        let (pair, side) = match &self.conn {
            Conn::Pair { pair, side } => (pair, *side),
            Conn::Listening => {
                let pending = self.port.as_ref().is_some_and(|p| p.state.lock().unwrap().listener.as_ref().is_some_and(|l| !l.pending.is_empty()));
                return if pending { events & 1 } else { 0 };
            }
            Conn::None if self.kind == Kind::Datagram => {
                let readable = self.port.as_ref().is_some_and(|p| !p.state.lock().unwrap().datagrams.is_empty());
                let writable = match self.peer.as_ref().and_then(|p| p.port.as_ref()).map(Weak::upgrade) {
                    Some(Some(p)) => p.state.lock().unwrap().room(1),
                    _ => true,
                };
                return (if readable { events & 1 } else { 0 }) | (if writable { events & 4 } else { 0 });
            }
            // An unconnected stream socket: hung up, writes fail at once.
            Conn::None => return (events & 4) | 16,
        };
        let pair = pair.lock().unwrap();
        let this = &pair[side];
        let peer = &pair[1 - side];
        let eof = !this.readable || (self.kind != Kind::Datagram && !peer.writable);
        let hup = self.kind != Kind::Datagram && (!peer.open || !this.readable && !this.writable);
        (if eof || this.ready() { events & 1 } else { 0 }) |
        (if peer.free() > 0 || !peer.readable || !this.writable { events & 4 } else { 0 }) |
        (if hup { 16 } else { 0 }) | (if eof { events & 0x2000 } else { 0 })
    }

    fn shutdown(&self, how: i32) -> Result<(), Errno> {
        if !(0..=2).contains(&how) { return Err(EINVAL); }
        // Linux accepts shutdown on any AF_UNIX socket; only a connection has a peer to tell.
        let Conn::Pair { pair, side } = &self.conn else { return Ok(()); };
        let mut pair = pair.lock().unwrap();
        let this = &mut pair[*side];
        if how != 1 { this.readable = false; }
        if how != 0 { this.writable = false; }
        Ok(())
    }

    pub(super) fn receive(&self, cap: usize, flags: u32) -> Result<message::Received, IoError> {
        if flags & 1 != 0 { return Err(ENOTSUP.into()); }
        if self.by_name() { return self.receive_datagram(cap, flags); }
        // Linux: reading an unconnected stream or seqpacket socket is EINVAL.
        let Conn::Pair { pair, side } = &self.conn else { return Err(EINVAL.into()); };
        let side = *side;
        let mut pair = pair.lock().unwrap();
        let eof = !pair[side].readable || self.kind != Kind::Datagram && !pair[1 - side].writable;
        let this = &mut pair[side];
        if !this.ready() && !eof && (cap != 0 || self.packet()) {
            return Err(IoError::would_block(self.nonblock || flags & NONBLOCK != 0));
        }
        let mut available = this.packets.front().copied().unwrap_or(this.bytes.len());
        // A read may run into a message that carries descriptors, takes them,
        // and stops at that message's end (Linux, black-box).
        let pos = this.read;
        let mut rights = Rights::None;
        if let Some(m) = this.messages.front_mut().filter(|m| m.start < pos + available.min(cap) as u64) {
            available = available.min((m.end - pos) as usize);
            if !m.fds.is_empty() {
                rights = if flags & PEEK != 0 { Rights::Peeked(m.fds.iter().map(InFlight::open).collect()) }
                         else { Rights::Taken(std::mem::take(&mut m.fds)) };
            }
        }
        let n = available.min(cap);
        let mut data = io::buffer(n)?;
        // Copy by slices: a byte at a time this was a twentieth of native throughput.
        let (front, back) = this.bytes.as_slices();
        let split = front.len().min(n);
        data[..split].copy_from_slice(&front[..split]);
        data[split..].copy_from_slice(&back[..n - split]);
        let truncated = self.packet() && available > n;
        if flags & PEEK == 0 {
            let consume = this.packets.pop_front().unwrap_or(n);
            this.bytes.drain(..consume);
            this.read += consume as u64;
            let read = this.read;
            while this.messages.front().is_some_and(|m| m.end <= read) { this.messages.pop_front(); }
        }
        Ok(message::Received {
            reported: (if truncated && flags & TRUNC != 0 { available } else { n }) as u64,
            data, name: Vec::new(), flags: if truncated { TRUNC } else { 0 }, rights,
        })
    }

    fn receive_datagram(&self, cap: usize, flags: u32) -> Result<message::Received, IoError> {
        let block = || IoError::would_block(self.nonblock || flags & NONBLOCK != 0);
        let Some(port) = &self.port else { return Err(block()); };
        let mut state = port.state.lock().unwrap();
        let Some((packet, from, fds)) = state.datagrams.front() else { return Err(block()); };
        let n = packet.len().min(cap);
        let truncated = packet.len() > n;
        let reported = if truncated && flags & TRUNC != 0 { packet.len() } else { n };
        let mut data = io::buffer(n)?;
        data.copy_from_slice(&packet[..n]);
        // An unnamed sender gives no address at all (msg_namelen 0).
        let name = from.as_ref().map(Name::address).unwrap_or_default();
        let mut rights = if fds.is_empty() { Rights::None } else { Rights::Peeked(fds.iter().map(InFlight::open).collect()) };
        if flags & PEEK == 0 {
            let (packet, _, fds) = state.datagrams.pop_front().unwrap();
            state.queued -= packet.len();
            if !fds.is_empty() { rights = Rights::Taken(fds); }
        }
        Ok(message::Received { reported: reported as u64, data, name, flags: if truncated { TRUNC } else { 0 }, rights })
    }

    pub(crate) fn send(&self, mm: &mut Mm, iov: &[(u64, u64)], flags: u32, has_address: bool) -> IoResult {
        self.send_with(mm, iov, flags, has_address, Vec::new())
    }

    fn send_with(&self, mm: &mut Mm, iov: &[(u64, u64)], flags: u32, has_address: bool, fds: Vec<InFlight>) -> IoResult {
        if has_address && !self.by_name() { return Err(EISCONN.into()); }
        if flags & !(NONBLOCK | NOSIGNAL | 4) != 0 { return Err(ENOTSUP.into()); }
        self.send_data(iov_len(iov), flags, fds, |n| io::write_buffers(mm, iov, n))
    }

    pub(in crate::syscall) fn send_bytes(&self, bytes: Vec<u8>, flags: u32) -> IoResult {
        self.send_data(bytes.len() as u64, flags, Vec::new(), |n| {
            let mut bytes = bytes;
            bytes.truncate(n);
            Ok(vec![bytes])
        })
    }

    fn send_data(&self, total: u64, flags: u32, fds: Vec<InFlight>, read: impl FnOnce(usize) -> Result<Vec<Vec<u8>>, Errno>) -> IoResult {
        if self.by_name() {
            let port = match self.peer.as_ref().and_then(|p| p.port.as_ref()) {
                Some(weak) => weak.upgrade().ok_or(ECONNREFUSED)?,
                None => return Err(ENOTCONN.into()),
            };
            return self.send_datagram(&port, total, flags, fds, read);
        }
        let Conn::Pair { pair, side } = &self.conn else {
            return Err(ENOTCONN.into());
        };
        let side = *side;
        let charge = usize::from(self.packet());
        if self.packet() && total > (CAP - charge) as u64 { return Err(EMSGSIZE.into()); }
        let mut pair = pair.lock().unwrap();
        let writable = pair[side].writable;
        let peer = &mut pair[1 - side];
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
        for chunk in &data { peer.bytes.extend(chunk.iter()); }
        // Descriptors go with the first part a stream accepts (or the packet).
        if !fds.is_empty() && n != 0 {
            let start = peer.read + (peer.bytes.len() - n) as u64;
            peer.messages.push_back(Message { start, end: start + n as u64, fds });
        }
        Ok((n as u64, Change::default()))
    }

    fn send_datagram(&self, port: &Port, total: u64, flags: u32, fds: Vec<InFlight>, read: impl FnOnce(usize) -> Result<Vec<Vec<u8>>, Errno>) -> IoResult {
        if port.kind != Kind::Datagram { return Err(EPROTOTYPE.into()); }
        if total as usize > CAP { return Err(EMSGSIZE.into()); }
        let mut state = port.state.lock().unwrap();
        if !state.room(total as usize) { return Err(IoError::would_block(self.nonblock || flags & NONBLOCK != 0)); }
        let packet = read(total as usize)?.concat();
        state.queued += packet.len();
        state.datagrams.push_back((packet, self.name.clone(), fds));
        Ok((total, Change::default()))
    }
}

impl Syscalls {
    pub(in crate::syscall) fn socketpair(&mut self, files: &mut Files, mm: &mut Mm, [domain, kind, proto, ptr, ..]: [u64; 6]) -> IoResult {
        super::check_type(domain, kind)?;
        if domain as i32 != 1 { return Err(EAFNOSUPPORT.into()); }
        let flags = kind as u32 & FLAGS;
        let kind = parse_kind(kind as u32 & !FLAGS, proto)?;
        let slots: [usize; 2] = self.slots()?;
        let wire: Vec<_> = slots.into_iter().flat_map(|fd| (fd as i32).to_le_bytes()).collect();
        let change = mm.copy_out(ptr, &wire)?;
        for (slot, s) in slots.into_iter().zip(Local::new_pair(flags, kind, Cred::of(self))) {
            self.set(slot, files.new_open(Fd::Local(s), flags & O_CLOEXEC != 0));
        }
        Ok((0, change))
    }

    pub(in crate::syscall) fn unix_socket(&mut self, files: &mut Files, kind: u64, proto: u64) -> IoResult {
        let flags = kind as u32 & FLAGS;
        let kind = parse_kind(kind as u32 & !FLAGS, proto)?;
        let [slot] = self.slots()?;
        self.set(slot, files.new_open(Fd::Local(Local::new(kind, flags)), flags & O_CLOEXEC != 0));
        Ok((slot as u64, Change::default()))
    }

    /// The calls on an AF_UNIX socket; `desc` is a `Fd::Local`.
    pub(in crate::syscall) fn unix_call(&mut self, files: &mut Files, mm: &mut Mm, fs: &mut Vfs, desc: Descriptor, nr: u64, [_, a, b, c, d, e]: [u64; 6]) -> IoResult {
        fn local(files: &mut Files, desc: Descriptor) -> &mut Local {
            let Fd::Local(s) = files.kind_mut(desc) else { unreachable!() };
            s
        }
        match nr {
            BIND => {
                let address = read_address(mm, a, b)?;
                let s = local(files, desc);
                let kind = s.kind;
                let bound = s.port.is_some();
                let name = self.claim(files, fs, address, bound)?;
                let port = Arc::new(Port { name: name.clone(), kind, state: Mutex::new(PortState::default()) });
                files.unix.insert(name.key.clone(), &port);
                let s = local(files, desc);
                s.port = Some(port);
                s.name = Some(name);
                Ok((0, Change::default()))
            }
            LISTEN => {
                let cred = Cred::of(self);
                let s = local(files, desc);
                if s.kind == Kind::Datagram { return Err(ENOTSUP.into()); }
                if matches!(s.conn, Conn::Pair { .. }) { return Err(EINVAL.into()); }
                let Some(port) = &s.port else { return Err(EINVAL.into()); };
                let backlog = (a as i32).clamp(0, MAX_BACKLOG as i32) as usize;
                let mut state = port.state.lock().unwrap();
                match &mut state.listener {
                    Some(l) => l.backlog = backlog,
                    None => state.listener = Some(Listener { backlog, pending: VecDeque::new(), cred }),
                }
                drop(state);
                s.conn = Conn::Listening;
                Ok((0, Change::default()))
            }
            CONNECT => {
                let address = read_address(mm, a, b)?;
                let s = local(files, desc);
                if s.by_name() {
                    // A datagram socket only remembers its destination.
                    let target = match address {
                        Address::Unnamed => { s.peer = None; return Ok((0, Change::default())); }
                        address => self.find(files, fs, &address)?,
                    };
                    if target.kind != Kind::Datagram { return Err(EPROTOTYPE.into()); }
                    let s = local(files, desc);
                    s.peer = Some(Peer { name: Some(target.name.clone()), cred: Cred::NONE, port: Some(Arc::downgrade(&target)) });
                    return Ok((0, Change::default()));
                }
                match s.conn {
                    Conn::Pair { .. } => return Err(EISCONN.into()),
                    Conn::Listening => return Err(EINVAL.into()),
                    Conn::None => {}
                }
                if matches!(address, Address::Unnamed) { return Err(EINVAL.into()); }
                let target = self.find(files, fs, &address)?;
                let cred = Cred::of(self);
                let s = local(files, desc);
                if target.kind != s.kind { return Err(EPROTOTYPE.into()); }
                let mut state = target.state.lock().unwrap();
                let Some(listener) = &mut state.listener else { return Err(ECONNREFUSED.into()); };
                // Linux queues one more connection than the backlog.
                if listener.pending.len() > listener.backlog { return Err(IoError::would_block(s.nonblock)); }
                let [mut client, mut server] = Local::new_pair(0, s.kind, cred);
                server.name = Some(target.name.clone());
                server.peer = Some(Peer { name: s.name.clone(), cred, port: None });
                client.peer = Some(Peer { name: Some(target.name.clone()), cred: listener.cred, port: None });
                listener.pending.push_back(server);
                drop(state);
                s.conn = std::mem::replace(&mut client.conn, Conn::None);
                s.peer = client.peer.take();
                files.wake_pipe_peer = true;
                Ok((0, Change::default()))
            }
            ACCEPT | ACCEPT4 => {
                let flags = if nr == ACCEPT4 { c as u32 } else { 0 };
                if flags & !FLAGS != 0 { return Err(EINVAL.into()); }
                let output = AddressOut::optional(mm, a, b)?;
                output.check_copy_out(mm, MAX_ADDRESS)?;
                let [slot] = self.slots()?;
                let s = local(files, desc);
                let (Conn::Listening, Some(port)) = (&s.conn, &s.port) else { return Err(EINVAL.into()); };
                let mut state = port.state.lock().unwrap();
                let listener = state.listener.as_mut().unwrap();
                let Some(mut conn) = listener.pending.pop_front() else { return Err(IoError::would_block(s.nonblock)); };
                drop(state);
                conn.nonblock = flags & O_NONBLOCK != 0;
                let address = conn.peer.as_ref().and_then(|p| p.name.as_ref()).map_or_else(|| vec![1, 0], Name::address);
                let change = output.write(mm, &address)?;
                self.set(slot, files.new_open(Fd::Local(conn), flags & O_CLOEXEC != 0));
                files.wake_pipe_peer = true; // a connect waiting for room in the backlog
                Ok((slot as u64, change))
            }
            SENDTO | SENDMSG => {
                let (name, namelen, iov, control) = if nr == SENDTO { (d, e, vec![(a, b)], Vec::new()) } else { message::send_control(mm, a)? };
                let flags = if nr == SENDTO { c as u32 } else { b as u32 };
                let fds = self.rights_to_send(files, &control)?;
                let s = local(files, desc);
                if name == 0 || !s.by_name() { return s.send_with(mm, &iov, flags, name != 0, fds); }
                if flags & !(NONBLOCK | NOSIGNAL | 4) != 0 { return Err(ENOTSUP.into()); }
                let address = read_address(mm, name, namelen)?;
                if matches!(address, Address::Unnamed) { return Err(EINVAL.into()); }
                let target = self.find(files, fs, &address)?;
                local(files, desc).send_datagram(&target, iov_len(&iov), flags, fds, |n| io::write_buffers(mm, &iov, n))
            }
            RECVMSG => {
                let flags = b as u32;
                let receiver = message::Receiver::Local(local(files, desc));
                let h = message::recv_header(mm, a, &receiver)?;
                let mut r = message::recv_data(receiver, &h, flags)?;
                let (control, used) = self.install_rights(files, &mut r, h.controllen, flags & message::MSG_CMSG_CLOEXEC != 0);
                message::recv_write(mm, &h, r, &control, used, flags)
            }
            RECVFROM => message::recvfrom(message::Receiver::Local(local(files, desc)), mm, [a, b, c, d, e]),
            SHUTDOWN => Ok((0, { local(files, desc).shutdown(a as i32)?; Change::default() })),
            GETSOCKNAME | GETPEERNAME => {
                let s = local(files, desc);
                let name = if nr == GETSOCKNAME { s.name.as_ref() } else {
                    let connected = matches!(s.conn, Conn::Pair { .. }) || s.peer.as_ref().is_some_and(|p| p.port.is_some());
                    if !connected { return Err(ENOTCONN.into()); }
                    s.peer.as_ref().and_then(|p| p.name.as_ref())
                };
                let address = name.map_or_else(|| vec![1, 0], Name::address);
                Ok((0, AddressOut::new(mm, a, b)?.write(mm, &address)?))
            }
            GETSOCKOPT => {
                let s = local(files, desc);
                let value: Vec<u8> = match (a as i32, b as i32) {
                    (1, 3) => (s.kind as i32).to_le_bytes().to_vec(), // SO_TYPE
                    (1, 38) => 0i32.to_le_bytes().to_vec(), // SO_PROTOCOL
                    (1, 39) => 1i32.to_le_bytes().to_vec(), // SO_DOMAIN: AF_UNIX
                    (1, 4 | 2) => 0i32.to_le_bytes().to_vec(), // SO_ERROR, SO_REUSEADDR
                    (1, 7 | 8) => (CAP as i32).to_le_bytes().to_vec(),
                    (1, 16) => i32::from(s.passcred).to_le_bytes().to_vec(), // SO_PASSCRED
                    (1, 17) => s.peer.as_ref().map_or(Cred::NONE, |p| p.cred).wire().to_vec(), // SO_PEERCRED
                    (1, 30) => i32::from(matches!(s.conn, Conn::Listening)).to_le_bytes().to_vec(), // SO_ACCEPTCONN
                    _ => return Err(ENOPROTOOPT.into()),
                };
                Ok((0, AddressOut::new(mm, c, d)?.write(mm, &value)?))
            }
            SETSOCKOPT => {
                if (d as u32) < 4 { return Err(EINVAL.into()); }
                let value = read_u32(mm, c)?;
                let s = local(files, desc);
                match (a as i32, b as i32) {
                    (1, 16) => s.passcred = value != 0,
                    // Buffer sizes and timeouts are accepted and not applied.
                    (1, 2 | 7 | 8 | 20 | 21 | 32 | 33) => {}
                    _ => return Err(ENOPROTOOPT.into()),
                }
                Ok((0, Change::default()))
            }
            _ => Err(EINVAL.into()),
        }
    }

    /// The descriptors of SCM_RIGHTS control messages, as references for a message.
    fn rights_to_send(&self, files: &mut Files, control: &[u8]) -> Result<Vec<InFlight>, IoError> {
        let mut wanted = Vec::new();
        let mut rest = control;
        // cmsghdr on arm64: u64 cmsg_len (header included), i32 level, i32 type, data; 8-byte aligned.
        while rest.len() >= 16 {
            let len = u64::from_le_bytes(rest[..8].try_into().unwrap()) as usize;
            if len < 16 || len > rest.len() { return Err(EINVAL.into()); }
            let level = i32::from_le_bytes(rest[8..12].try_into().unwrap());
            let kind = i32::from_le_bytes(rest[12..16].try_into().unwrap());
            if (level, kind) != (1, 1) { return Err(EINVAL.into()); } // only SOL_SOCKET SCM_RIGHTS
            wanted.extend(rest[16..len].chunks_exact(4).map(|b| i32::from_le_bytes(b.try_into().unwrap())));
            if wanted.len() > MAX_RIGHTS { return Err(EINVAL.into()); }
            rest = &rest[((len + 7) & !7).min(rest.len())..];
        }
        let descriptors = wanted.into_iter().map(|fd| self.fd(fd as u32 as u64)).collect::<Result<Vec<_>, Errno>>()?;
        Ok(descriptors.into_iter().map(|d| files.in_flight(d)).collect())
    }

    /// Installs received descriptors as far as the control buffer (and the
    /// descriptor limit) allows; the rest are closed and MSG_CTRUNC is set.
    /// Returns the control bytes and the msg_controllen to report.
    fn install_rights(&mut self, files: &mut Files, r: &mut message::Received, space: u64, cloexec: bool) -> (Vec<u8>, u64) {
        let opens: Vec<(usize, Option<InFlight>)> = match std::mem::take(&mut r.rights) {
            Rights::Taken(fds) => fds.into_iter().map(|f| (f.open(), Some(f))).collect(),
            Rights::Peeked(opens) => opens.into_iter().map(|o| (o, None)).collect(),
            Rights::None | Rights::Truncated => return (Vec::new(), 0),
        };
        let room = if space >= 16 { ((space - 16) / 4) as usize } else { 0 };
        let mut installed = Vec::new();
        let mut dropped = false;
        for (open, flight) in opens {
            let slot = if installed.len() < room { self.slots::<1>().ok() } else { None };
            let Some([slot]) = slot else { dropped = true; continue; }; // `flight` drops: closed
            let d = Descriptor { open, cloexec };
            match flight {
                Some(f) => { f.deliver(); }
                None => files.retain(d), // MSG_PEEK: a new descriptor for the same description
            }
            self.set(slot, d);
            installed.push(slot as i32);
        }
        if dropped { r.rights = Rights::Truncated; }
        if installed.is_empty() { return (Vec::new(), 0); }
        let len = 16 + 4 * installed.len();
        let mut bytes = Vec::with_capacity(len);
        bytes.extend((len as u64).to_le_bytes());
        bytes.extend(1i32.to_le_bytes());
        bytes.extend(1i32.to_le_bytes());
        for fd in installed { bytes.extend(fd.to_le_bytes()); }
        (bytes, (((len + 7) & !7) as u64).min(space))
    }

    /// Reserves a name for bind: creates a path's socket file or takes an
    /// abstract name (autobind picks five hex digits).
    fn claim(&self, files: &mut Files, fs: &mut Vfs, address: Address, bound: bool) -> Result<Name, IoError> {
        let names = &mut files.unix;
        let abstract_name = |name: Vec<u8>| Name { bytes: [&[0u8][..], &name].concat().into(), key: Key::Abstract(name) };
        match address {
            Address::Unnamed => {
                if bound { return Err(EINVAL.into()); }
                for _ in 0..0x10_0000 {
                    names.next_auto = (names.next_auto + 1) & 0xf_ffff;
                    let name = format!("{:05x}", names.next_auto).into_bytes();
                    if names.live(&Key::Abstract(name.clone())).is_none() { return Ok(abstract_name(name)); }
                }
                Err(ENOSPC.into())
            }
            Address::Abstract(name) => {
                if bound { return Err(EINVAL.into()); }
                if names.live(&Key::Abstract(name.clone())).is_some() { return Err(EADDRINUSE.into()); }
                Ok(abstract_name(name))
            }
            Address::Path(path) => {
                let base = self.dir(files, AT_FDCWD as i64 as u64, &path)?.cloned();
                // Linux makes the file first, so an existing path wins over "already bound".
                match fs.create(base.as_ref(), &path, S_IFSOCK | (0o777 & !self.umask), vec![], 0) {
                    Err(EEXIST) => return Err(EADDRINUSE.into()),
                    r => r?,
                }
                if bound {
                    let _ = fs.remove(base.as_ref(), &path, Some(false));
                    return Err(EINVAL.into());
                }
                let st = fs.stat(base.as_ref(), &path, false)?;
                let mut bytes = path;
                bytes.push(0);
                Ok(Name { bytes: bytes.into(), key: Key::Inode(st.dev, st.ino) })
            }
        }
    }

    /// The live socket a connect or sendto names.
    fn find(&self, files: &Files, fs: &Vfs, address: &Address) -> Result<Arc<Port>, IoError> {
        let key = match address {
            Address::Unnamed => return Err(EINVAL.into()),
            Address::Abstract(name) => Key::Abstract(name.clone()),
            Address::Path(path) => {
                let st = fs.stat(self.dir(files, AT_FDCWD as i64 as u64, path)?, path, true)?;
                if st.mode & 0o170000 != S_IFSOCK { return Err(ECONNREFUSED.into()); }
                Key::Inode(st.dev, st.ino)
            }
        };
        files.unix.live(&key).ok_or_else(|| ECONNREFUSED.into())
    }
}

fn parse_kind(kind: u32, proto: u64) -> Result<Kind, Errno> {
    let kind = match kind { 1 => Kind::Stream, 2 | 3 => Kind::Datagram, 5 => Kind::SeqPacket, _ => return Err(ESOCKTNOSUPPORT) };
    if !matches!(proto as i32, 0 | 1) { return Err(EPROTONOSUPPORT); }
    Ok(kind)
}
