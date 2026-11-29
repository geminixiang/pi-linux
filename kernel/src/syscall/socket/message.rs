use super::*;

pub(in crate::syscall) enum Receiver<'a> { Inet(&'a Inet), Local(&'a Local) }

pub(super) struct Received {
    pub reported: u64,
    pub data: Vec<u8>,
    pub name: Vec<u8>,
    pub flags: u32,
    /// Descriptors that came with the data (AF_UNIX SCM_RIGHTS).
    pub rights: local::Rights,
}

pub(super) const MSG_CTRUNC: u32 = 8;
pub(super) const MSG_CMSG_CLOEXEC: u32 = 0x4000_0000;

/// The destination and data of a guest msghdr for sendmsg. Control data is
/// supported only on AF_UNIX sockets (SCM_RIGHTS); see `send_control`.
pub(super) fn send_parts(mm: &mut Mm, ptr: u64) -> Result<(u64, u64, Vec<(u64, u64)>), IoError> {
    let (name, namelen, iov, control) = send_control(mm, ptr)?;
    if !control.is_empty() { return Err(ENOTSUP.into()); }
    Ok((name, namelen, iov))
}

/// As `send_parts`, with the control bytes.
pub(super) fn send_control(mm: &mut Mm, ptr: u64) -> Result<(u64, u64, Vec<(u64, u64)>, Vec<u8>), IoError> {
    let mut header = [0; 56];
    mm.copy_in(ptr, &mut header)?;
    let word = |i| u64::from_le_bytes(header[i..i + 8].try_into().unwrap());
    let (name, namelen, count, control, controllen) = (word(0), u64::from(word(8) as u32), word(24), word(32), word(40));
    if count > 1024 { return Err(EMSGSIZE.into()); }
    // Linux limits control data to its optmem (20 KiB by default).
    if controllen > 20480 { return Err(ENOBUFS.into()); }
    let mut bytes = vec![0; controllen as usize];
    if controllen != 0 { mm.copy_in(control, &mut bytes)?; }
    Ok((name, namelen, io::iovecs(mm, word(16), count as i32)?, bytes))
}

pub(super) fn recvfrom(s: Receiver<'_>, mm: &mut Mm, [addr, len, flags, name, namelen]: [u64; 5]) -> IoResult {
    let out = AddressOut::optional(mm, name, namelen)?;
    let name_cap = if matches!(s, Receiver::Inet(_)) { MAX_INET_ADDRESS } else { local::MAX_ADDRESS };
    out.check_copy_out(mm, name_cap)?;
    check_receive_data(mm, &[(addr, len)])?;
    let r = receive(s, &[(addr, len)], flags as u32, out.len != 0)?;
    let actual = (r.name.len() as u32).to_le_bytes();
    let outputs = [(addr, r.data.as_slice()), (out.ptr, &r.name[..out.cap.min(r.name.len())]), (out.len, &actual)];
    let n = if out.len == 0 { 1 } else { outputs.len() };
    Ok((r.reported, io::copy_outputs(mm, outputs.into_iter().take(n))?))
}

/// A guest msghdr for recvmsg, checked before anything is consumed.
pub(super) struct RecvHeader { ptr: u64, name: u64, cap: u32, iov: Vec<(u64, u64)>, pub control: u64, pub controllen: u64 }

pub(super) fn recvmsg(s: Receiver<'_>, mm: &mut Mm, ptr: u64, flags: u32) -> IoResult {
    let h = recv_header(mm, ptr, &s)?;
    let r = recv_data(s, &h, flags)?;
    recv_write(mm, &h, r, &[], 0, flags)
}

pub(super) fn recv_header(mm: &mut Mm, ptr: u64, s: &Receiver<'_>) -> Result<RecvHeader, IoError> {
    // Linux AArch64 msghdr: pointer, socklen+pad, pointer, size_t,
    // pointer, size_t, int+pad. Never hand the guest layout to libc.
    let mut header = [0; 56];
    mm.copy_in(ptr, &mut header)?;
    let word = |i| u64::from_le_bytes(header[i..i + 8].try_into().unwrap());
    let (name, cap, count, control, controllen) = (word(0), word(8) as u32, word(24), word(32), word(40));
    if count > 1024 || name != 0 && cap > i32::MAX as u32 { return Err(EINVAL.into()); }
    let iov = io::iovecs(mm, word(16), count as i32)?;
    check_receive_data(mm, &iov)?;
    if name != 0 {
        let most = if matches!(s, Receiver::Inet(_)) { MAX_INET_ADDRESS } else { local::MAX_ADDRESS };
        mm.check_copy_out(name, (cap as usize).min(most))?;
    }
    for (offset, bytes) in [(8, 4), (40, 8), (48, 4)] { mm.check_copy_out(ptr + offset, bytes)?; }
    if control != 0 && controllen != 0 && matches!(s, Receiver::Local(_)) {
        mm.check_copy_out(control, (controllen as usize).min(16 + 4 * local::MAX_RIGHTS))?;
    }
    Ok(RecvHeader { ptr, name, cap, iov, control, controllen: if control == 0 { 0 } else { controllen } })
}

pub(super) fn recv_data(s: Receiver<'_>, h: &RecvHeader, flags: u32) -> Result<Received, IoError> {
    receive(s, &h.iov, flags, h.name != 0)
}

/// Writes the data, name, control bytes and lengths of a received message.
/// Linux echoes MSG_CMSG_CLOEXEC of the call in msg_flags.
pub(super) fn recv_write(mm: &mut Mm, h: &RecvHeader, r: Received, control: &[u8], controllen: u64, flags: u32) -> IoResult {
    let namelen = (r.name.len() as u32).to_le_bytes();
    let controllen = controllen.to_le_bytes();
    let extra = if r.rights.dropped() { MSG_CTRUNC } else { 0 };
    let msgflags = (r.flags | extra | flags & MSG_CMSG_CLOEXEC).to_le_bytes();
    let outputs = scatter(&h.iov, &r.data)
        .chain([(h.name, &r.name[..(h.cap as usize).min(r.name.len())]), (h.control, control),
                (h.ptr + 8, namelen.as_slice()), (h.ptr + 40, controllen.as_slice()), (h.ptr + 48, msgflags.as_slice())]);
    Ok((r.reported, io::copy_outputs(mm, outputs)?))
}

fn scatter<'a>(iov: &'a [(u64, u64)], mut remaining: &'a [u8]) -> impl Iterator<Item = (u64, &'a [u8])> + Clone {
    iov.iter().map(move |&(addr, len)| {
        let (piece, rest) = remaining.split_at((len as usize).min(remaining.len()));
        remaining = rest;
        (addr, piece)
    })
}

fn receive(s: Receiver<'_>, iov: &[(u64, u64)], flags: u32, want_name: bool) -> Result<Received, IoError> {
    if flags & !(1 | PEEK | TRUNC | NONBLOCK | 0x4000_0000) != 0 { return Err(ENOTSUP.into()); }
    let cap = iov_len(iov).min(SOCKET_CAP) as usize;
    let s = match s {
        Receiver::Inet(s) => s,
        Receiver::Local(s) => return s.receive(cap, flags),
    };
    // Read the whole packet when the caller asks for its original length.
    // Darwin's recvmsg reports only the bytes that would fit in the iovec.
    let full = s.datagram && flags & TRUNC != 0;
    let mut buf = io::buffer(if full { SOCKET_CAP as usize } else { cap })?;
    let (n, from, mut output) = s.io(s.host.recv(&mut buf, flags), false, flags)?;
    if n > cap { output |= TRUNC; }
    buf.truncate(n.min(cap));
    Ok(Received { reported: (if full { n } else { buf.len() }) as u64, data: buf,
        name: if want_name { from.linux()? } else { Vec::new() }, flags: output, rights: local::Rights::None })
}

fn check_receive_data(mm: &Mm, iov: &[(u64, u64)]) -> Result<(), Fail> {
    let mut cap = SOCKET_CAP as usize;
    // recv consumes data, so check the bounded span before calling it. Other
    // read sources either defer consumption or retain bytes across a retry.
    for &(addr, len) in iov {
        let n = cap.min(len as usize);
        mm.check_copy_out(addr, n)?;
        cap -= n;
        if cap == 0 { break; }
    }
    Ok(())
}

pub(in crate::syscall) fn read_socket(s: Receiver<'_>, mm: &mut Mm, iov: &[(u64, u64)]) -> IoResult {
    if iov_len(iov) == 0 { return Ok((0, Change::default())); }
    check_receive_data(mm, iov)?;
    let r = receive(s, iov, 0, false)?;
    Ok((r.reported, io::copy_outputs(mm, scatter(iov, &r.data))?))
}
