use super::*;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

impl Syscalls {
    pub(super) fn ppoll(&mut self, files: &Files, mm: &mut Mm, [ptr, count, limit, mask, _, _]: [u64; 6]) -> IoResult {
        if count > 1024 || mask != 0 { return Err(EINVAL.into()); }
        let started = Instant::now();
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
        if ready != 0 || deadline.is_some_and(|d| d <= Instant::now()) {
            return Ok((ready, mm.copy_out(ptr, &buf)?));
        }
        // Host fds can change without any guest notification. This first ppoll
        // path is only for inherited streams; keep retries bounded to 2 ms.
        if host {
            let next = started + Duration::from_millis(2);
            return Err(IoError::Until(deadline.map_or(next, |end| end.min(next))));
        }
        Err(deadline.map_or(IoError::Block, IoError::Until))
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
    let id = match clock {
        1 | 4 | 6 | 7 => libc::CLOCK_MONOTONIC,
        2 => libc::CLOCK_PROCESS_CPUTIME_ID,
        3 => libc::CLOCK_THREAD_CPUTIME_ID,
        _ => return Err(EINVAL),
    };
    let mut ts = std::mem::MaybeUninit::<libc::timespec>::uninit();
    if unsafe { libc::clock_gettime(id, ts.as_mut_ptr()) } != 0 { return Err(EINVAL); }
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
        let t = time(if nr == GETTIMEOFDAY { 0 } else { a })?;
        let nano = if nr == GETTIMEOFDAY { t.subsec_micros() } else { t.subsec_nanos() };
        let mut buf = [0; 16];
        buf[..8].copy_from_slice(&t.as_secs().to_le_bytes());
        buf[8..].copy_from_slice(&u64::from(nano).to_le_bytes());
        let addr = if nr == GETTIMEOFDAY { a } else { b };
        if nr == GETTIMEOFDAY && addr == 0 { Change::default() } else { mm.copy_out(addr, &buf)? }
    };
    Ok((0, ch))
}
