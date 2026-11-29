use super::*;
use std::time::{Duration, Instant};

#[derive(Default)]
pub(crate) struct Timer {
    pub at: Option<Instant>,
    pub every: Duration,
    pub expirations: u64,
}

impl Timer {
    pub fn renew(&mut self, now: Instant) -> bool {
        let Some(at) = self.at.filter(|&at| at <= now) else { return false; };
        let mut count = 1;
        self.at = if self.every.is_zero() { None } else {
            let late = now.duration_since(at).as_nanos();
            let interval = self.every.as_nanos();
            count = 1 + late / interval;
            let next = interval - late % interval;
            now.checked_add(Duration::new((next / 1_000_000_000) as u64, (next % 1_000_000_000) as u32))
        };
        self.expirations = self.expirations.saturating_add(count.min(u128::from(u64::MAX)) as u64);
        true
    }

    pub fn remaining(&self, now: Instant) -> Duration { self.at.map_or(Duration::ZERO, |at| at.saturating_duration_since(now)) }
}

pub(super) struct TimerFd {
    pub timer: Timer,
    pub nonblock: bool,
    clock: u64,
}

impl TimerFd {
    pub fn read(&mut self, mm: &mut Mm, addr: u64, count: u64) -> IoResult {
        if count < 8 { return Err(EINVAL.into()); }
        if self.timer.expirations == 0 { return Err(IoError::would_block(self.nonblock)); }
        let change = mm.copy_out(addr, &self.timer.expirations.to_le_bytes())?;
        self.timer.expirations = 0;
        Ok((8, change))
    }
}

impl Files {
    pub(crate) fn tick_timerfds(&mut self, now: Instant) -> (Option<Instant>, bool) {
        if self.timerfd_count == 0 { return (None, false); }
        let mut earliest = None;
        let mut fired = false;
        for fd in self.open_kinds_mut() {
            if let Fd::Timer(t) = fd {
                fired |= t.timer.renew(now);
                if let Some(at) = t.timer.at { earliest = Some(earliest.map_or(at, |old: Instant| old.min(at))); }
            }
        }
        (earliest, fired)
    }
}

impl Syscalls {
    /// A pidfd (task/cputime.rs): always close-on-exec, as on Linux.
    pub(crate) fn pidfd(&mut self, files: &mut Files, exited: Arc<std::sync::atomic::AtomicBool>, nonblock: bool) -> Result<u64, Errno> {
        let [slot] = self.slots()?;
        self.set(slot, files.new_open(Fd::Pidfd { exited, nonblock }, true));
        Ok(slot as u64)
    }

    pub(super) fn timerfd(&mut self, files: &mut Files, mm: &mut Mm, nr: u64, [fd, flags, new, old, ..]: [u64; 6]) -> Result<(u64, Change), Fail> {
        if nr == TIMERFD_CREATE {
            if !matches!(fd, 0 | 1 | 7) || flags & !u64::from(O_NONBLOCK | O_CLOEXEC) != 0 { return Err(EINVAL.into()); }
            let [slot] = self.slots()?;
            let timer = TimerFd { timer: Timer::default(), nonblock: flags & u64::from(O_NONBLOCK) != 0, clock: fd };
            self.set(slot, files.new_open(Fd::Timer(timer), flags & u64::from(O_CLOEXEC) != 0));
            return Ok((slot as u64, Change::default()));
        }
        let Fd::Timer(t) = files.kind_mut(self.fd(fd)?) else { return Err(EINVAL.into()); };
        let now = Instant::now();
        let next = if nr == TIMERFD_SETTIME {
            if flags & !1 != 0 { return Err(EINVAL.into()); }
            let mut wire = [0; 32];
            mm.copy_in(new, &mut wire)?;
            let every = timespec(&wire[..16])?;
            let value = timespec(&wire[16..])?;
            let at = if value.is_zero() { None } else {
                let delay = if flags & 1 != 0 { value.saturating_sub(poll::time(t.clock)?) } else { value };
                Some(now.checked_add(delay).ok_or(EINVAL)?)
            };
            Some(Timer { at, every, expirations: 0 })
        } else { None };
        let addr = if nr == TIMERFD_GETTIME { flags } else { old };
        let change = if addr != 0 || nr == TIMERFD_GETTIME {
            let mut wire = [0; 32];
            write_time(&mut wire[..16], t.timer.every);
            write_time(&mut wire[16..], t.timer.remaining(now));
            mm.copy_out(addr, &wire)?
        } else { Change::default() };
        if let Some(next) = next { t.timer = next; }
        Ok((0, change))
    }
}

fn timespec(buf: &[u8]) -> Result<Duration, Errno> {
    let sec = i64::from_le_bytes(buf[..8].try_into().unwrap());
    let ns = i64::from_le_bytes(buf[8..16].try_into().unwrap());
    if sec < 0 || !(0..1_000_000_000).contains(&ns) { return Err(EINVAL); }
    Ok(Duration::new(sec as u64, ns as u32))
}

fn write_time(buf: &mut [u8], time: Duration) {
    buf[..8].copy_from_slice(&time.as_secs().to_le_bytes());
    buf[8..16].copy_from_slice(&u64::from(time.subsec_nanos()).to_le_bytes());
}
