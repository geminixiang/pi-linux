use super::*;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

impl Syscalls {
    pub(super) fn ppoll(&mut self, files: &Files, mm: &mut Mm, [ptr, count, limit, ..]: [u64; 6]) -> IoResult {
        if count > 1024 { return Err(EINVAL.into()); }
        let deadline = if limit != 0 { Some(self.wait_deadline(mm, limit, None)?) } else { None };
        let mut buf = vec![0; count as usize * 8];
        mm.copy_in(ptr, &mut buf)?;
        let mut ready = 0;
        let mut host = false;
        for fd in buf.chunks_exact_mut(8) {
            let n = i32::from_le_bytes(fd[..4].try_into().unwrap());
            let events = u16::from_le_bytes(fd[4..6].try_into().unwrap());
            let got = if n < 0 { 0 } else if let Ok(d) = self.fd(n as u64) {
                let (got, external) = files.poll_kind(files.kind(d), events)?;
                host |= external;
                got
            } else { 32 };
            if got != 0 { ready += 1; }
            fd[6..].copy_from_slice(&got.to_le_bytes());
        }
        poll_ready(ready, host, deadline)?;
        finish_poll(mm, ready, limit, deadline, [(ptr, buf.as_slice())])
    }

    pub(super) fn pselect(&mut self, files: &Files, mm: &mut Mm, [nfds, r, w, x, limit, _]: [u64; 6]) -> IoResult {
        if nfds as u32 > 1024 { return Err(EINVAL.into()); }
        let nfds = nfds as u32 as usize;
        let deadline = if limit != 0 { Some(self.wait_deadline(mm, limit, None)?) } else { None };
        let size = nfds.div_ceil(64) * 8;
        let ptrs = [r, w, x];
        let mut sets = ptrs.map(|ptr| if ptr != 0 { vec![0; size] } else { Vec::new() });
        for (&ptr, buf) in ptrs.iter().zip(&mut sets) { mm.copy_in(ptr, buf)?; }
        let events = [1, 4, 2];
        let filters = [1 | 8 | 16, 4 | 8, 2];
        let mut ready = 0;
        let mut host = false;
        for fd in 0..size * 8 {
            let (index, bit) = (fd / 8, 1u8 << (fd % 8));
            let interest = sets.iter().zip(events).fold(0, |mask, (s, event)|
                if fd < nfds && s.get(index).is_some_and(|v| v & bit != 0) { mask | event } else { mask });
            let got = if interest != 0 {
                let desc = self.fd(fd as u64)?;
                let (got, external) = files.poll_kind(files.kind(desc), interest)?;
                host |= external;
                got
            } else { 0 };
            for (i, set) in sets.iter_mut().enumerate() {
                let Some(byte) = set.get_mut(index) else { continue; };
                if interest & events[i] != 0 && got & filters[i] != 0 { ready += 1; }
                else { *byte &= !bit; }
            }
        }
        poll_ready(ready, host, deadline)?;
        finish_poll(mm, ready, limit, deadline, ptrs.into_iter().zip(sets.iter().map(Vec::as_slice)))
    }

    pub(super) fn wait_deadline(&mut self, mm: &mut Mm, ptr: u64, absolute: Option<u64>) -> Result<Instant, i32> {
        if let Some(until) = self.deadline { return Ok(until); }
        let until = deadline(mm, ptr, absolute)?;
        self.deadline = Some(until);
        Ok(until)
    }

    pub(super) fn sleep(&mut self, mm: &mut Mm, nr: u64, [a, b, c, _, _, _]: [u64; 6]) -> IoResult {
        let at = if nr == NANOSLEEP { self.wait_deadline(mm, a, None)? } else {
            if b & !1 != 0 || !matches!(a, 0 | 1 | 7) { return Err(EINVAL.into()); }
            self.wait_deadline(mm, c, (b == 1).then_some(a))?
        };
        if at <= Instant::now() { Ok((0, Change::default())) } else { Err(IoError::Until(at)) }
    }
}

fn poll_ready(ready: u64, host: bool, deadline: Option<Instant>) -> Result<(), IoError> {
    let now = Instant::now();
    if ready != 0 || deadline.is_some_and(|d| d <= now) { return Ok(()); }
    // External readiness may change without a guest notification. Waits may
    // mix host and virtual fds, so don't park exclusively on either side.
    if host {
        let next = now + Duration::from_millis(2);
        return Err(IoError::Until(deadline.map_or(next, |end| end.min(next))));
    }
    Err(deadline.map_or(IoError::Block, IoError::Until))
}

fn finish_poll<'a>(mm: &mut Mm, ready: u64, limit: u64, deadline: Option<Instant>,
    outputs: impl IntoIterator<Item = (u64, &'a [u8])>,
) -> IoResult {
    let mut time = [0; 16];
    if let Some(remaining) = deadline.map(|at| at.saturating_duration_since(Instant::now())) {
        time[..8].copy_from_slice(&remaining.as_secs().to_le_bytes());
        time[8..].copy_from_slice(&u64::from(remaining.subsec_nanos()).to_le_bytes());
    }
    let mut buffers: Vec<(u64, &[u8])> = outputs.into_iter().collect();
    if limit != 0 { buffers.push((limit, &time)); }
    Ok((ready, io::copy_outputs(mm, buffers)?))
}

#[cfg(feature = "xlat")]
pub(crate) fn poll_mask(mm: &mut Mm, nr: u64, args: [u64; 6]) -> Result<Option<u64>, i32> {
    let mut wire = [0; 16];
    let (ptr, size) = if nr == PPOLL { (args[3], args[4]) }
    else if args[5] == 0 { return Ok(None); }
    else {
        mm.copy_in(args[5], &mut wire)?;
        (u64::from_le_bytes(wire[..8].try_into().unwrap()), u64::from_le_bytes(wire[8..].try_into().unwrap()))
    };
    if ptr == 0 { return Ok(None); }
    if size != 8 { return Err(EINVAL); }
    mm.copy_in(ptr, &mut wire[..8])?;
    Ok(Some(u64::from_le_bytes(wire[..8].try_into().unwrap())))
}

impl Files {
    pub(super) fn poll_kind(&self, fd: &Fd, events: u16) -> Result<(u16, bool), i32> {
        let mut host = false;
        let ready = match fd {
            Fd::File(_) => events & 5,
            Fd::Host(s, pending) => {
                host = true;
                s.ready(events)? | u16::from(!pending.is_empty() && events & 1 != 0)
            }
            Fd::Inet(s) => { host = true; s.ready(events)? },
            Fd::Local(s) => s.ready(events),
            Fd::Pipe { id, write, .. } => self.pipes[*id].as_ref().unwrap().poll(*write, events),
            Fd::Event(e) => e.poll() & events,
            Fd::Timer(t) => u16::from(t.timer.expirations != 0) & events,
            Fd::Epoll(e) => u16::from(e.readable()) & events,
        };
        Ok((ready, host))
    }
}

pub(crate) fn deadline(mm: &mut Mm, ptr: u64, absolute: Option<u64>) -> Result<Instant, i32> {
    let mut b = [0; 16];
    mm.copy_in(ptr, &mut b)?;
    let sec = i64::from_le_bytes(b[..8].try_into().unwrap());
    let nsec = i64::from_le_bytes(b[8..].try_into().unwrap());
    if sec < 0 || !(0..1_000_000_000).contains(&nsec) { return Err(EINVAL); }
    let when = Duration::new(sec as u64, nsec as u32);
    let after = match absolute { None => when, Some(clock) => when.saturating_sub(time(clock)?) };
    Instant::now().checked_add(after).ok_or(EINVAL)
}

pub(super) fn time(clock: u64) -> Result<Duration, i32> {
    if matches!(clock, 0 | 5) { return SystemTime::now().duration_since(UNIX_EPOCH).map_err(|_| EIO); }
    host_clock(clock, false)
}

fn host_clock(clock: u64, resolution: bool) -> Result<Duration, i32> {
    let id = match clock {
        0 | 5 => libc::CLOCK_REALTIME,
        1 | 4 | 6 | 7 => libc::CLOCK_MONOTONIC,
        2 => libc::CLOCK_PROCESS_CPUTIME_ID,
        3 => libc::CLOCK_THREAD_CPUTIME_ID,
        _ => return Err(EINVAL),
    };
    let call = if resolution { libc::clock_getres } else { libc::clock_gettime };
    let mut ts = std::mem::MaybeUninit::<libc::timespec>::uninit();
    if unsafe { call(id, ts.as_mut_ptr()) } != 0 { return Err(EINVAL); }
    let ts = unsafe { ts.assume_init() };
    Ok(Duration::new(ts.tv_sec as u64, ts.tv_nsec as u32))
}

pub(super) fn system_info(mm: &mut Mm, nr: u64, [a, b, ..]: [u64; 6]) -> Result<(u64, Change), i32> {
    let ch = if nr == UNAME {
        let mut buf = [0; 65 * 6];
        for (field, data) in buf.chunks_exact_mut(65).zip([b"Linux".as_slice(), b"pilinux", b"6.6.0-pilinux", b"#1", b"aarch64", b"(none)"]) {
            field[..data.len()].copy_from_slice(data);
        }
        mm.copy_out(a, &buf)?
    } else {
        let t = if nr == CLOCK_GETRES { host_clock(a, true)? } else { time(if nr == GETTIMEOFDAY { 0 } else { a })? };
        let nano = if nr == GETTIMEOFDAY { t.subsec_micros() } else { t.subsec_nanos() };
        let mut buf = [0; 16];
        buf[..8].copy_from_slice(&t.as_secs().to_le_bytes());
        buf[8..].copy_from_slice(&u64::from(nano).to_le_bytes());
        let addr = if nr == GETTIMEOFDAY { a } else { b };
        if matches!(nr, GETTIMEOFDAY | CLOCK_GETRES) && addr == 0 { Change::default() } else { mm.copy_out(addr, &buf)? }
    };
    Ok((0, ch))
}
