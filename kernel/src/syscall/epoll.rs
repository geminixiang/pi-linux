use super::*;
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

const EDGE: u32 = 1 << 31;
const ONESHOT: u32 = 1 << 30;
const ALWAYS: u32 = 8 | 16;

#[derive(Default)]
pub(super) struct Epoll {
    watches: BTreeMap<(u32, usize), Watch>,
    previous: Option<(u32, usize)>,
}

struct Watch {
    flags: u32,
    data: u64,
    observed: u32,
    pending: u32,
    enabled: bool,
    io: u64,
}

impl Files {
    pub(crate) fn refresh_epoll(&mut self) -> Result<(), Errno> {
        if self.epoll_count == 0 { return Ok(()); }
        for i in 0..self.open_len() {
            let Some(Fd::Epoll(_)) = self.kind_at(i) else { continue; };
            let Fd::Epoll(mut e) = self.take_epoll(i) else { unreachable!() };
            let r = e.refresh(self);
            self.put_epoll(i, Fd::Epoll(e));
            r?;
        }
        Ok(())
    }
}

impl Epoll {
    pub fn forget(&mut self, open: usize) { self.watches.retain(|&(_, id), _| id != open); }
    pub fn readable(&self) -> bool { self.watches.values().any(|w| w.enabled && w.pending != 0) }

    fn refresh(&mut self, files: &Files) -> Result<(), Errno> {
        for (&(_, open), w) in self.watches.iter_mut().filter(|(_, w)| w.enabled) {
            let Some(fd) = files.kind_at(open) else { continue; };
            let (ready, _) = files.poll_kind(fd, w.flags as u16)?;
            let ready = u32::from(ready) & (w.flags | ALWAYS);
            // Linux reports an edge at every wake of the file: new data, an
            // eventfd written while nonzero. After the guest read or wrote the
            // file, whatever is ready again counts as new (tokio clears its
            // readiness after a short read and waits for that edge).
            let io = files.io_count(open);
            let seen = if io != w.io { 0 } else { w.observed };
            if w.flags & EDGE != 0 { w.pending |= ready & !seen; }
            else { w.pending = ready; }
            w.io = io;
            w.observed = ready;
        }
        Ok(())
    }
}

impl Syscalls {
    pub(super) fn epoll(&mut self, files: &mut Files, mm: &mut Mm, nr: u64, [ep, arg, num, timeout, mask, _]: [u64; 6]) -> IoResult {
        if nr == EPOLL_CREATE1 {
            if ep & !u64::from(O_CLOEXEC) != 0 { return Err(EINVAL.into()); }
            let [fd] = self.slots()?;
            self.set(fd, files.new_open(Fd::Epoll(Epoll::default()), ep != 0));
            return Ok((fd as u64, Change::default()));
        }
        let ep = self.fd(ep)?;
        if !matches!(files.kind(ep), Fd::Epoll(_)) { return Err(EINVAL.into()); }
        if nr == EPOLL_CTL {
            let d = self.fd(num)?;
            if ep.open == d.open { return Err(EINVAL.into()); }
            // Nested epoll needs cycle detection and transitive wake tracking.
            if matches!(files.kind(d), Fd::File(_) | Fd::Epoll(_)) { return Err(EPERM.into()); }
            let Fd::Epoll(e) = files.kind_mut(ep) else { unreachable!() };
            let key = (num as u32, d.open);
            if arg == 2 {
                e.watches.remove(&key).ok_or(ENOENT)?;
            } else {
                if arg == 1 && e.watches.contains_key(&key) { return Err(EEXIST.into()); }
                if arg == 3 && !e.watches.contains_key(&key) { return Err(ENOENT.into()); }
                if !matches!(arg, 1 | 3) { return Err(EINVAL.into()); }
                let mut wire = [0; 16]; // arm64 epoll_event has 64-bit-aligned data
                mm.copy_in(timeout, &mut wire)?;
                let flags = u32::from_le_bytes(wire[..4].try_into().unwrap());
                let data = u64::from_le_bytes(wire[8..].try_into().unwrap());
                e.watches.insert(key, Watch { flags, data, observed: 0, pending: 0, enabled: true, io: 0 });
            }
            files.refresh_epoll()?;
            return Ok((0, Change::default()));
        }
        // maxevents is an int, at most INT_MAX / 16 events of 16 bytes, and the
        // whole buffer must lie in the address space before anything waits.
        let num = num as i32;
        if mask != 0 || !(1..=i32::MAX / 16).contains(&num) { return Err(EINVAL.into()); }
        let num = num as u64;
        io::user_range(arg, num * 16)?;
        let due = if nr == EPOLL_PWAIT2 {
            if timeout == 0 { None } else { Some(self.wait_deadline(mm, timeout, None)?) }
        } else if (timeout as i32) < 0 { None } else {
            Some(*self.deadline.get_or_insert_with(|| Instant::now() + Duration::from_millis(timeout as u32 as u64)))
        };
        files.refresh_epoll()?;
        let Fd::Epoll(e) = files.kind(ep) else { unreachable!() };
        let mut ready = e.watches.iter().filter(|(_, w)| w.enabled && w.pending != 0).collect::<Vec<_>>();
        if let Some(previous) = e.previous {
            let next = ready.partition_point(|&(&k, _)| k <= previous);
            ready.rotate_left(next);
        }
        ready.truncate(num as usize);
        if ready.is_empty() {
            let host = e.watches.iter().any(|(&(_, id), w)| w.enabled && files.kind_at(id).is_some_and(Fd::host_polled));
            super::poll::poll_ready(0, host, due)?;
            return Ok((0, Change::default()));
        }
        let mut wire = Vec::with_capacity(16 * ready.len());
        let mut delivered = Vec::with_capacity(ready.len());
        for (&id, w) in ready {
            wire.extend_from_slice(&u64::from(w.pending).to_le_bytes());
            wire.extend_from_slice(&w.data.to_le_bytes());
            delivered.push(id);
        }
        let change = mm.copy_out(arg, &wire)?;
        let Fd::Epoll(e) = files.kind_mut(ep) else { unreachable!() };
        for id in &delivered {
            let w = e.watches.get_mut(id).unwrap();
            if w.flags & EDGE != 0 { w.pending = 0; }
            if w.flags & ONESHOT != 0 { w.enabled = false; }
            e.previous = Some(*id);
        }
        Ok((delivered.len() as u64, change))
    }
}
