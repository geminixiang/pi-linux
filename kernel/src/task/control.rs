use super::*;
use crate::abi::{EINVAL, ENOSYS, EPERM, ESRCH};
use std::sync::atomic::{Ordering, fence};

const PRIVATE_EXPEDITED: u64 = 1 << 3;
const REGISTER_PRIVATE_EXPEDITED: u64 = 1 << 4;
pub(super) const PR_SET_NAME: u64 = 15;
pub(super) const PR_GET_NAME: u64 = 16;

pub(super) fn is_barrier(args: [u64; 6]) -> bool { args[0] == PRIVATE_EXPEDITED && args[1] == 0 }

impl Instance {
    pub(super) fn membarrier(k: &mut Kernel, id: space::SpaceId, [cmd, flags, ..]: [u64; 6]) -> i64 {
        if flags != 0 { return neg(EINVAL); }
        let space = &mut k.spaces[id];
        match cmd {
            0 => (PRIVATE_EXPEDITED | REGISTER_PRIVATE_EXPEDITED) as i64,
            REGISTER_PRIVATE_EXPEDITED => { space.membarrier = true; 0 }
            PRIVATE_EXPEDITED => {
                if !space.membarrier { return neg(EPERM); }
                assert!(space.leases.drained());
                fence(Ordering::SeqCst);
                0
            }
            _ => neg(EINVAL),
        }
    }

    pub(super) fn affinity(&self, k: &mut Kernel, id: space::SpaceId, [tid, size, addr, ..]: [u64; 6]) -> Result<(i64, Change), i32> {
        let tid = tid as u32;
        if tid != 0 && k.lookup_tid(tid).is_none() { return Err(ESRCH); }
        if size < 8 || size % 8 != 0 { return Err(EINVAL); }
        let mask = u64::MAX >> (64 - self.config.cpus);
        Ok((8, k.spaces[id].mm.copy_out(addr, &mask.to_le_bytes())?))
    }

    pub(super) fn prctl(k: &mut Kernel, tid: u32, id: space::SpaceId, [op, addr, ..]: [u64; 6]) -> Result<Change, i32> {
        let t = k.threads.get_mut(&tid).unwrap();
        let mm = &mut k.spaces[id].mm;
        match op {
            PR_GET_NAME => mm.copy_out(addr, &t.comm),
            PR_SET_NAME => {
                let mut comm = [0; 16];
                for (i, b) in comm[..15].iter_mut().enumerate() {
                    mm.copy_in(addr.checked_add(i as u64).ok_or(crate::abi::EFAULT)?, std::slice::from_mut(b))?;
                    if *b == 0 { break; }
                }
                t.comm = comm;
                if t.pid == t.visible_tid {
                    let len = comm.iter().position(|&b| b == 0).unwrap_or(comm.len());
                    let pid = t.pid;
                    k.procs.get_mut(&pid).unwrap().comm = comm[..len].to_vec();
                    k.update_proc(pid);
                }
                Ok(Change::default())
            }
            _ => Err(ENOSYS),
        }
    }
}

pub(super) fn name_bytes(comm: &[u8]) -> [u8; 16] {
    let mut raw = [0; 16];
    let n = comm.len().min(15);
    raw[..n].copy_from_slice(&comm[..n]);
    raw
}
