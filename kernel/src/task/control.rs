use super::*;
use crate::abi::{EACCES, EAGAIN, EINVAL, ENOSYS, EPERM, ESRCH, GETPRIORITY, SCHED_GETAFFINITY};
use std::sync::atomic::{Ordering, fence};
use super::process::fail;

const PRIVATE_EXPEDITED: u64 = 1 << 3;
const REGISTER_PRIVATE_EXPEDITED: u64 = 1 << 4;
pub(super) const PR_SET_NAME: u64 = 15;
pub(super) const PR_GET_NAME: u64 = 16;
const PR_GET_DUMPABLE: u64 = 3;
const PR_GET_KEEPCAPS: u64 = 7;
const PR_SET_KEEPCAPS: u64 = 8;
const PR_SET_DUMPABLE: u64 = 4;
const PR_SET_NO_NEW_PRIVS: u64 = 38;
const PR_GET_NO_NEW_PRIVS: u64 = 39;

pub(super) fn is_barrier(args: [u64; 6]) -> bool { args[0] == PRIVATE_EXPEDITED && args[1] == 0 }

#[derive(Clone, Copy, Default)]
pub(super) struct Schedule { mask: Option<u64>, nice: i32 }

impl Instance {
    pub(super) fn membarrier(k: &mut Kernel, id: space::SpaceId, [cmd, flags, ..]: [u64; 6]) -> i64 {
        if flags != 0 { return EINVAL.ret(); }
        let space = &mut k.spaces[id];
        match cmd {
            0 => (PRIVATE_EXPEDITED | REGISTER_PRIVATE_EXPEDITED) as i64,
            REGISTER_PRIVATE_EXPEDITED => { space.membarrier = true; 0 }
            PRIVATE_EXPEDITED => {
                if !space.membarrier { return EPERM.ret(); }
                assert!(space.leases.drained());
                fence(Ordering::SeqCst);
                0
            }
            _ => EINVAL.ret(),
        }
    }

    pub(super) fn affinity(&self, k: &mut Kernel, caller: u32, id: space::SpaceId, nr: u64,
        [tid, size, addr, ..]: [u64; 6]) -> Result<(i64, Change), Fail> {
        let target = if tid as u32 == 0 { caller } else { k.lookup_tid(tid as u32).ok_or(ESRCH)? };
        let available = u64::MAX >> (64 - self.config.cpus);
        if nr != SCHED_GETAFFINITY {
            let creds = &k.procs[&k.threads[&caller].pid].syscalls.creds;
            let owner = &k.procs[&k.threads[&target].pid].syscalls.creds;
            if creds.uid[1] != 0 && !owner.uid[..2].contains(&creds.uid[1]) { return Err(EPERM.into()); }
        }
        let sched = &mut k.threads.get_mut(&target).unwrap().sched;
        let mut mm = k.spaces[id].mm.lock();
        if nr == SCHED_GETAFFINITY {
            if size < 8 || size % 8 != 0 { return Err(EINVAL.into()); }
            return Ok((8, mm.copy_out(addr, &sched.mask.unwrap_or(available).to_le_bytes())?));
        }
        if size == 0 { return Err(EINVAL.into()); }
        let mut wire = [0; 8];
        mm.copy_in(addr, &mut wire[..size.min(8) as usize])?;
        let mask = u64::from_le_bytes(wire) & available;
        if mask == 0 { return Err(EINVAL.into()); }
        sched.mask = Some(mask);
        Ok((0, Change::default()))
    }

    pub(super) fn priority(k: &mut Kernel, caller: u32, nr: u64, [which, who, nice, ..]: [u64; 6]) -> Result<i64, Errno> {
        let who = who as u32;
        let proc = &k.procs[&k.threads[&caller].pid];
        let uid = proc.syscalls.creds.uid[1];
        let targets: Vec<_> = match which as u32 {
            0 => vec![if who == 0 { caller } else { k.lookup_tid(who).ok_or(ESRCH)? }],
            1 | 2 => k.threads.iter().filter_map(|(&tid, t)| {
                let p = &k.procs[&t.pid];
                let selected = if which as u32 == 1 { p.group == if who == 0 { proc.group } else { who } }
                    else { p.syscalls.creds.uid[0] == if who == 0 { uid } else { who } };
                (!t.dying && selected).then_some(tid)
            }).collect(),
            _ => return Err(EINVAL),
        };
        let min = targets.iter().map(|tid| k.threads[tid].sched.nice).min().ok_or(ESRCH)?;
        if nr == GETPRIORITY { return Ok(i64::from(20 - min)); }
        let nice = (nice as i32).clamp(-20, 19);
        for tid in &targets {
            let t = &k.threads[tid];
            let owner = k.procs[&t.pid].syscalls.creds.uid;
            if uid != 0 && !owner[..2].contains(&uid) { return Err(EPERM); }
            if uid != 0 && nice < t.sched.nice { return Err(EACCES); }
        }
        for tid in targets { k.threads.get_mut(&tid).unwrap().sched.nice = nice; }
        Ok(0)
    }

    pub(super) fn sysinfo(k: &mut Kernel, mm: space::SpaceId, ptr: u64) -> Result<Change, Fail> {
        let mut wire = [0; 112]; // Linux arm64 struct sysinfo
        let uptime = k.started.elapsed().as_secs();
        wire[..8].copy_from_slice(&uptime.to_le_bytes());
        wire[32..40].copy_from_slice(&(k.pool.pool_bounds().1 as u64).to_le_bytes());
        wire[40..48].copy_from_slice(&(k.pool.pool_free() as u64).to_le_bytes());
        wire[80..82].copy_from_slice(&(k.threads.len().min(u16::MAX as usize) as u16).to_le_bytes());
        wire[104..108].copy_from_slice(&1u32.to_le_bytes()); // memory values in bytes
        k.spaces[mm].mm.lock().copy_out(ptr, &wire)
    }

    /// rt_sigtimedwait(set, info, timeout, sigsetsize): take a pending signal
    /// from `set` (normally blocked), else wait for one until the timeout. The
    /// task loop treats it like sigsuspend: an unblocked signal ends the wait
    /// with EINTR and it is never restarted; any signal post wakes it to retry.
    pub(super) fn sigtimedwait(k: &mut Kernel, tgid: u32, tid: u32, id: space::SpaceId, deadline: &mut Option<std::time::Instant>,
        [set, info, timeout, size, ..]: [u64; 6]) -> Call {
        if size != 8 { return fail(EINVAL); }
        let mut mm = k.spaces[id].mm.lock();
        let mut wire = [0; 16];
        if let Err(e) = mm.copy_in(set, &mut wire[..8]) { return fail(e); }
        let set = u64::from_le_bytes(wire[..8].try_into().unwrap());
        let limit = if timeout == 0 { None } else {
            if let Err(e) = mm.copy_in(timeout, &mut wire) { return fail(e); }
            let (sec, nsec) = (i64::from_le_bytes(wire[..8].try_into().unwrap()), i64::from_le_bytes(wire[8..].try_into().unwrap()));
            if sec < 0 || !(0..1_000_000_000).contains(&nsec) { return fail(EINVAL); }
            Some(std::time::Duration::new(sec as u64, nsec as u32))
        };
        // Check the output before taking the signal, so a bad pointer leaves it pending.
        if info != 0 && let Err(e) = mm.check_copy_out(info, 128) { return fail(e); }
        let event = k.threads.get_mut(&tid).unwrap().signals.take_waited(set)
            .or_else(|| signal::take_waited(&mut k.procs.get_mut(&tgid).unwrap().pending, set));
        if let Some(event) = event {
            let change = if info == 0 { Change::default() } else {
                match mm.copy_out(info, &signal::siginfo(event)) { Ok(change) => change, Err(e) => return fail(e) }
            };
            return Call::Io(Outcome::Return(i64::from(event.signo), change));
        }
        let now = std::time::Instant::now();
        match limit {
            None => Call::Io(Outcome::Block),
            Some(limit) => {
                let at = *deadline.get_or_insert(now + limit);
                if now >= at { fail(EAGAIN) } else { Call::Io(Outcome::Until(at)) }
            }
        }
    }

    pub(super) fn prctl(k: &mut Kernel, tid: u32, id: space::SpaceId, [op, addr, c, d, e, _]: [u64; 6]) -> Result<(i64, Change), Fail> {
        let t = k.threads.get_mut(&tid).unwrap();
        let creds = &mut k.procs.get_mut(&t.pid).unwrap().syscalls.creds;
        match op {
            // Reported, not enforced: there is no core dump, set-uid exec or ptrace to restrict.
            PR_GET_DUMPABLE => return Ok((i64::from(!creds.undumpable), Change::default())),
            PR_SET_DUMPABLE if addr <= 1 => { creds.undumpable = addr == 0; return Ok((0, Change::default())); }
            PR_SET_DUMPABLE => return Err(EINVAL.into()),
            PR_GET_NO_NEW_PRIVS if addr | c | d | e == 0 => return Ok((i64::from(creds.no_new_privs), Change::default())),
            PR_SET_NO_NEW_PRIVS if addr == 1 && c | d | e == 0 => { creds.no_new_privs = true; return Ok((0, Change::default())); }
            PR_GET_NO_NEW_PRIVS | PR_SET_NO_NEW_PRIVS => return Err(EINVAL.into()),
            PR_GET_KEEPCAPS => return Ok((i64::from(creds.keep_caps), Change::default())),
            PR_SET_KEEPCAPS if addr <= 1 => { creds.keep_caps = addr == 1; return Ok((0, Change::default())); }
            PR_SET_KEEPCAPS => return Err(EINVAL.into()),
            _ => {}
        }
        let t = k.threads.get_mut(&tid).unwrap();
        let mut mm = k.spaces[id].mm.lock();
        let change = match op {
            PR_GET_NAME => mm.copy_out(addr, &t.comm),
            PR_SET_NAME => {
                let mut comm = [0; 16];
                for (i, b) in comm[..15].iter_mut().enumerate() {
                    mm.copy_in(addr.checked_add(i as u64).ok_or(crate::abi::EFAULT)?, std::slice::from_mut(b))?;
                    if *b == 0 { break; }
                }
                drop(mm);
                t.comm = comm;
                if t.pid == t.visible_tid {
                    let len = comm.iter().position(|&b| b == 0).unwrap_or(comm.len());
                    let pid = t.pid;
                    k.procs.get_mut(&pid).unwrap().comm = comm[..len].to_vec();
                    k.update_proc(pid);
                }
                Ok(Change::default())
            }
            _ => Err(ENOSYS.into()),
        }?;
        Ok((0, change))
    }
}

pub(super) fn name_bytes(comm: &[u8]) -> [u8; 16] {
    let mut raw = [0; 16];
    let n = comm.len().min(15);
    raw[..n].copy_from_slice(&comm[..n]);
    raw
}
