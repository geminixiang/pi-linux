//! CPU time per task and process (times, getrusage, CLOCK_PROCESS_CPUTIME_ID
//! and the clocks of one thread or process, the rusage of wait4 and waitid)
//! and pidfd_open.
//!
//! Each guest task runs on its own host thread, so a task's CPU time is that
//! thread's host CPU clock, read only when asked: nothing is added to the run
//! loop. A process is the sum of its live threads plus what its exited threads
//! banked; a child's total joins its parent's children time when it is reaped,
//! as times(2) and getrusage(2) describe. All of it is reported as user time:
//! the guest kernel runs in host user mode too, and the host's own split is
//! not the guest's. Memory, fault and switch counts in rusage stay zero.
use super::*;
use crate::abi::*;
use std::sync::atomic::AtomicBool;

const TICK_NS: u64 = 10_000_000; // USER_HZ 100, as AT_CLKTCK and /proc

impl Kernel {
    /// The process's CPU time now: its live threads plus its exited ones.
    pub(super) fn process_cpu_ns(&self, tgid: u32) -> u64 {
        let p = &self.procs[&tgid];
        let live: u64 = p.tids.iter().filter_map(|t| self.threads.get(t)?.cpu?.ns()).sum();
        p.cpu.exited + live
    }

    /// A task that is ending adds its time to its process and stops being read
    /// (its host thread exits after the lock is released).
    pub(super) fn bank_cpu(&mut self, tid: u32) {
        let Some(thread) = self.threads.get_mut(&tid) else { return };
        let Some(clock) = thread.cpu.take() else { return };
        let ns = clock.ns().unwrap_or(0);
        if let Some(p) = self.procs.get_mut(&thread.pid) { p.cpu.exited += ns; }
    }

    /// The rusage wait4 and waitid report for an exited child: its own time
    /// and its children's.
    pub(super) fn child_usage(&self, child: u32) -> [u8; 144] {
        let c = self.procs[&child].cpu;
        rusage(c.exited + c.children)
    }

    /// The parent reaps an exited child: the child's total joins the parent's
    /// children time.
    pub(super) fn reap_cpu(&mut self, parent: u32, child: u32) {
        let c = self.procs[&child].cpu;
        if let Some(p) = self.procs.get_mut(&parent) { p.cpu.children += c.exited + c.children; }
    }

    /// The CPU clock a negative clock id names, as clock_getcpuclockid and
    /// pthread_getcpuclockid make them: `(-id - 1) * 8` plus a type (0 PROF,
    /// 1 VIRT, 2 SCHED; all three are the same total here) and 4 for one
    /// thread; id 0 is the caller. A thread clock names a thread of the
    /// caller's process.
    fn clock_ns(&self, tid: u32, clock: i32) -> Result<u64, Errno> {
        if clock & 3 == 3 { return Err(EINVAL); }
        let id = (!(clock >> 3)) as u32;
        if clock & 4 != 0 {
            let caller = self.threads[&tid].pid;
            let t = if id == 0 { tid } else { self.lookup_tid(id).ok_or(EINVAL)? };
            let thread = &self.threads[&t];
            if thread.pid != caller { return Err(EINVAL); }
            return Ok(thread.cpu.and_then(|c| c.ns()).unwrap_or(0));
        }
        let pid = if id == 0 { self.threads[&tid].pid } else { id };
        if !self.procs.contains_key(&pid) { return Err(EINVAL); }
        Ok(self.process_cpu_ns(pid))
    }

    /// times, getrusage, clock_gettime and clock_getres of the CPU clocks.
    pub(super) fn cpu_call(&mut self, tid: u32, space: space::SpaceId, nr: u64, [a, b, ..]: [u64; 6]) -> Result<(i64, Change), Fail> {
        let tgid = self.threads[&tid].pid;
        let own = || self.threads[&tid].cpu.and_then(|c| c.ns()).unwrap_or(0);
        let (value, bytes) = match nr {
            TIMES => {
                let ticks = |ns: u64| (ns / TICK_NS).to_le_bytes();
                let mut tms = [0u8; 32];
                tms[..8].copy_from_slice(&ticks(self.process_cpu_ns(tgid)));
                tms[16..24].copy_from_slice(&ticks(self.procs[&tgid].cpu.children));
                // times(2), NOTES: Linux counts from 2^32/HZ - 300 s before boot.
                let now = (1u64 << 32) - 300 * 100 + self.started.elapsed().as_nanos() as u64 / TICK_NS;
                (now as i64, (a, tms.to_vec()))
            }
            GETRUSAGE => {
                let ns = match a as i32 {
                    0 => self.process_cpu_ns(tgid),
                    1 => own(),
                    -1 => self.procs[&tgid].cpu.children,
                    _ => return Err(EINVAL.into()),
                };
                (0, (b, rusage(ns).to_vec()))
            }
            CLOCK_GETRES => {
                self.clock_ns(tid, a as i32)?;
                if b == 0 { return Ok((0, Change::default())); }
                (0, (b, [0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0].to_vec())) // 1 ns
            }
            _ => {
                let ns = if a == 2 { self.process_cpu_ns(tgid) } else { self.clock_ns(tid, a as i32)? };
                let mut ts = [0u8; 16];
                ts[..8].copy_from_slice(&(ns / 1_000_000_000).to_le_bytes());
                ts[8..].copy_from_slice(&(ns % 1_000_000_000).to_le_bytes());
                (0, (b, ts.to_vec()))
            }
        };
        let (addr, data) = bytes;
        if addr == 0 && nr == TIMES { return Ok((value, Change::default())); }
        let change = self.spaces[space].mm.lock().copy_out(addr, &data)?;
        Ok((value, change))
    }

    /// pidfd_open: a descriptor for a process that reads as ready once the
    /// process has exited (and stays so after it is reaped).
    pub(super) fn pidfd_open(&mut self, tgid: u32, [pid, flags, ..]: [u64; 6]) -> Result<i64, Errno> {
        const PIDFD_NONBLOCK: u64 = O_NONBLOCK as u64;
        if flags & !PIDFD_NONBLOCK != 0 || pid as i32 <= 0 { return Err(EINVAL); }
        let target = self.procs.get_mut(&(pid as u32)).ok_or(ESRCH)?;
        let exited = target.cpu_exit_flag();
        let Kernel { procs, files, .. } = self;
        let fd = procs.get_mut(&tgid).unwrap().syscalls.pidfd(files, exited, flags & PIDFD_NONBLOCK != 0)?;
        Ok(fd as i64)
    }
}

/// Exit state and CPU time kept with a process.
#[derive(Clone, Copy, Default)]
pub(super) struct Cpu {
    /// Time of the process's threads that have exited.
    pub exited: u64,
    /// Time of its waited-for children (and theirs).
    pub children: u64,
}

impl Process {
    /// The flag pidfds of this process watch; set when its last thread exits.
    fn cpu_exit_flag(&mut self) -> Arc<AtomicBool> {
        let gone = self.tids.is_empty() || self.zombie.is_some();
        self.exit_flag.get_or_insert_with(|| Arc::new(AtomicBool::new(gone))).clone()
    }
}

fn rusage(ns: u64) -> [u8; 144] {
    let mut r = [0u8; 144];
    r[..8].copy_from_slice(&(ns / 1_000_000_000).to_le_bytes());
    r[8..16].copy_from_slice(&(ns % 1_000_000_000 / 1000).to_le_bytes());
    r
}
