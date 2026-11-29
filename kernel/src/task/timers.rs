use super::*;
use crate::syscall::Timer;
use crate::abi::{EAGAIN, EINVAL, SETITIMER};

const CPU_SAMPLE: Duration = Duration::from_millis(4);

#[derive(Default)]
pub(super) struct IntervalTimers {
    real: Timer,
    cpu: [CpuTimer; 2],
}

#[derive(Default)]
struct CpuTimer { remaining: Duration, every: Duration }

impl CpuTimer {
    fn elapse(&mut self, delta: Duration) -> bool {
        if self.remaining.is_zero() { return false; }
        if delta < self.remaining { self.remaining -= delta; return false; }
        self.remaining = if self.every.is_zero() { Duration::ZERO } else {
            let ns = self.every.as_nanos() - (delta - self.remaining).as_nanos() % self.every.as_nanos();
            Duration::new((ns / 1_000_000_000) as u64, (ns % 1_000_000_000) as u32)
        };
        true
    }
}

impl IntervalTimers {
    pub fn cpu_active(&self) -> bool { self.cpu.iter().any(|t| !t.remaining.is_zero()) }
    fn charge(&mut self, delta: Duration) -> [bool; 2] { self.cpu.each_mut().map(|t| t.elapse(delta)) }

    pub fn call(&mut self, mm: &mut crate::mm::Mm, nr: u64, [which, new, old, ..]: [u64; 6]) -> Result<Change, Fail> {
        let now = Instant::now();
        let (interval, remaining) = match which {
            0 => (self.real.every, self.real.remaining(now)),
            1 | 2 => {
                let t = &self.cpu[which as usize - 1];
                (t.every, t.remaining)
            }
            _ => return Err(EINVAL.into()),
        };
        let next = if nr == SETITIMER {
            let mut wire = [0; 32];
            if new != 0 { mm.copy_in(new, &mut wire)?; }
            let every = timeval(&wire[..16])?;
            let value = timeval(&wire[16..])?;
            let at = if which == 0 && !value.is_zero() { Some(now.checked_add(value).ok_or(EINVAL)?) } else { None };
            Some((every, value, at))
        } else { None };
        let addr = if nr == SETITIMER { old } else { new };
        let change = if addr != 0 || nr != SETITIMER {
            let mut wire = [0; 32];
            put_timeval(&mut wire[..16], interval);
            put_timeval(&mut wire[16..], remaining);
            mm.copy_out(addr, &wire)?
        } else { Change::default() };
        if let Some((every, value, at)) = next {
            if which == 0 { self.real = Timer { at, every, expirations: 0 }; }
            else { self.cpu[which as usize - 1] = CpuTimer { remaining: value, every }; }
        }
        Ok(change)
    }
}

fn timeval(wire: &[u8]) -> Result<Duration, Errno> {
    let sec = i64::from_le_bytes(wire[..8].try_into().unwrap());
    let micros = i64::from_le_bytes(wire[8..16].try_into().unwrap());
    if sec < 0 || !(0..1_000_000).contains(&micros) { return Err(EINVAL); }
    Ok(Duration::new(sec as u64, micros as u32 * 1000))
}

fn put_timeval(wire: &mut [u8], value: Duration) {
    wire[..8].copy_from_slice(&value.as_secs().to_le_bytes());
    wire[8..16].copy_from_slice(&u64::from(value.subsec_micros()).to_le_bytes());
}

impl Kernel {
    pub(super) fn charge_timers(&mut self, pid: u32, nanos: u64) {
        let fired = self.procs.get_mut(&pid).unwrap().timers.charge(Duration::from_nanos(nanos));
        for (signal, fired) in [26, 27].into_iter().zip(fired) {
            if fired { self.post_process(pid, Event::simple(signal)); }
        }
    }
}

impl Instance {
    pub(super) fn init_timer_worker(self: &Arc<Self>) -> Result<(), Errno> {
        let instance = Arc::downgrade(self);
        let worker = std::thread::Builder::new().name("pl-timer".into()).spawn(move || {
            let mut refreshed = None;
            while let Some(inst) = instance.upgrade() {
                let step = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| inst.timer_step(&mut refreshed)));
                match step {
                    Ok(true) => (),
                    Ok(false) => return,
                    Err(panic) => { inst.fail(panic_message(&panic)); return; }
                }
            }
        }).map_err(|_| EAGAIN)?;
        *self.timer_worker.lock().unwrap() = Some(worker);
        Ok(())
    }

    fn timer_step(&self, refreshed: &mut Option<Instant>) -> bool {
        let mut k = self.lock_at(|| crate::profile::lock::Caller::Timer);
        if k.stopping { return false; }
        let now = Instant::now();
        let refresh_vdso = k.vdso.is_some() && !k.threads.is_empty();
        if refresh_vdso && let Some(vdso) = &mut k.vdso
            && refreshed.is_none_or(|at| now.duration_since(at) >= loader::vdso::REFRESH)
        {
            vdso.refresh();
            *refreshed = Some(now);
        }
        let (mut due, fd_ready) = k.files.tick_timerfds(now);
        let mut alarms = Vec::new();
        let mut cpu_active = false;
        let Kernel { threads, procs, .. } = &mut *k;
        for (&pid, p) in procs {
            if p.zombie.is_some() { continue; }
            let timer = &mut p.timers.real;
            if timer.renew(now) { alarms.push(pid); }
            if let Some(at) = timer.at { due = Some(due.map_or(at, |old| old.min(at))); }
            if p.timers.cpu_active() {
                cpu_active = true;
                for tid in &p.tids {
                    let t = &threads[tid];
                    // SAFETY: as in Thread::kick: a set lease is a live CPU, under the kernel lock.
                    if let Some(Lease(cpu)) = t.running { unsafe { xl::xl_kick(cpu); } }
                }
            }
        }
        let notify = !alarms.is_empty() || fd_ready;
        for pid in alarms { k.post_process(pid, Event::simple(14)); }
        if fd_ready { let _ = k.files.refresh_epoll(); }
        if notify { self.wake.notify_all(); }
        let max = if cpu_active { CPU_SAMPLE } else { Duration::from_secs(1) };
        let max = if refresh_vdso { max.min(loader::vdso::REFRESH) } else { max };
        let delay = due.map_or(max, |at| at.saturating_duration_since(Instant::now()).min(max));
        // Keep the weak worker from owning an abandoned instance indefinitely.
        drop(k.wait(|k| self.recover(self.timer_wake.wait_timeout(k, delay), |p| &mut p.0).0));
        true
    }
}
