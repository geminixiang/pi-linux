use super::*;

pub(super) fn recvfrom(s: &Inet, mm: &mut Mm, [addr, len, flags, name, namelen]: [u64; 5]) -> IoResult {
    let out = AddressOut::optional(mm, name, namelen)?;
    let flags = flags as u32;
    let (reported, data, from, _) = receive(s, &[(addr, len)], flags)?;
    let bytes = if out.len != 0 { from.linux()? } else { Vec::new() };
    let actual = (bytes.len() as u32).to_le_bytes();
    let outputs = [(addr, data.as_slice()), (out.ptr, &bytes[..out.cap.min(bytes.len())]), (out.len, &actual)];
    let n = if out.len == 0 { 1 } else { outputs.len() };
    Ok((reported, io::copy_outputs(mm, outputs.into_iter().take(n))?))
}

pub(super) fn recvmsg(s: &Inet, mm: &mut Mm, ptr: u64, flags: u32) -> IoResult {
    // Linux AArch64 msghdr: pointer, socklen+pad, pointer, size_t,
    // pointer, size_t, int+pad. Never hand the guest layout to libc.
    let mut header = [0; 56];
    mm.copy_in(ptr, &mut header)?;
    let word = |i| u64::from_le_bytes(header[i..i + 8].try_into().unwrap());
    let (name, cap, count) = (word(0), word(8) as u32, word(24));
    if count > 1024 || name != 0 && cap > i32::MAX as u32 { return Err(EINVAL.into()); }
    let iov = io::iovecs(mm, word(16), count as i32)?;
    let (reported, data, from, msgflags) = receive(s, &iov, flags)?;
    let bytes = if name != 0 { from.linux()? } else { Vec::new() };
    let namelen = (bytes.len() as u32).to_le_bytes();
    let controllen = 0u64.to_le_bytes();
    let msgflags = msgflags.to_le_bytes();
    let mut left = data.as_slice();
    let outputs = iov.into_iter().map(|(addr, len)| {
        let (piece, rest) = left.split_at((len as usize).min(left.len()));
        left = rest;
        (addr, piece)
    }).chain([(name, &bytes[..(cap as usize).min(bytes.len())]), (ptr + 8, namelen.as_slice()),
              (ptr + 40, controllen.as_slice()), (ptr + 48, msgflags.as_slice())]);
    Ok((reported, io::copy_outputs(mm, outputs)?))
}

fn receive(s: &Inet, iov: &[(u64, u64)], flags: u32) -> Result<(u64, Vec<u8>, Address, u32), IoError> {
    if flags & !(1 | PEEK | TRUNC | NONBLOCK | 0x4000_0000) != 0 { return Err(ENOTSUP.into()); }
    let cap = iov_len(iov).min(SOCKET_CAP) as usize;
    // Read the whole packet when the caller asks for its original length.
    // Darwin's recvmsg reports only the bytes that would fit in the iovec.
    let full = s.datagram && flags & TRUNC != 0;
    let mut buf = io::buffer(if full { SOCKET_CAP as usize } else { cap })?;
    let (n, from, mut output) = s.io(s.host.recv(&mut buf, flags), false, flags)?;
    if n > cap { output |= TRUNC; }
    buf.truncate(n.min(cap));
    Ok(((if full { n } else { buf.len() }) as u64, buf, from, output))
}

pub(in crate::syscall) fn read_inet(s: &Inet, mm: &mut Mm, iov: &[(u64, u64)]) -> IoResult {
    if iov_len(iov) == 0 { return Ok((0, Change::default())); }
    let (_, buf, _, _) = receive(s, iov, 0)?;
    let mut left = buf.as_slice();
    let outputs = iov.iter().map(|&(addr, len)| {
        let (piece, rest) = left.split_at((len as usize).min(left.len()));
        left = rest;
        (addr, piece)
    });
    Ok((buf.len() as u64, io::copy_outputs(mm, outputs)?))
}
