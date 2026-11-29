//! Page faults without the kernel lock (docs/kernel-lock.md §2 B).
//!
//! A task whose translated code faults keeps its run lease and takes only its
//! address space's lock (`mmlock.rs`) if the fault is one that already today
//! leaves siblings running and does not touch translated code
//! (`Mm::fault_alone`). To the lease protocol the fault is part of running:
//! a stopper kicks the task and waits for it as for any runner, and a kick
//! that arrives during the fault is seen when `xl_run` is entered again (its
//! first check), which then exits to the locked path. So no fault handled
//! here overlaps a stop, and no wake-up is added or lost: this path neither
//! parks nor notifies, and never takes the kernel lock.
use super::mmlock::MmLock;
use crate::mm::Change;
use crate::xl;
use std::time::Duration;

pub(super) enum Fast {
    /// Handled; run translated code again.
    Done,
    /// Not handled, nothing changed: the locked path as before.
    Locked,
    /// Handled, but the change needs a flush: the locked path flushes it under a stop.
    Flush(Change),
}

/// Switches read once per instance: `PL_FAULT_FAST=0` turns the fast path
/// off (for A/B runs); `PL_TEST_FAULT_HOLD_US` holds the address space's lock
/// that long inside every fast fault (only for the stop-race test).
#[derive(Clone, Copy)]
pub(super) struct FastFaults { pub on: bool, hold: Duration }

impl FastFaults {
    pub(super) fn from_env() -> Self {
        let on = std::env::var_os("PL_FAULT_FAST").is_none_or(|v| v != "0");
        let hold = std::env::var("PL_TEST_FAULT_HOLD_US").ok().and_then(|v| v.parse().ok()).map_or(Duration::ZERO, Duration::from_micros);
        Self { on, hold }
    }

    pub(super) fn fault(&self, mm: &MmLock, cpu: *mut xl::Cpu) -> Fast {
        // No other worker writes the fault fields while this task holds its lease.
        // SAFETY: `cpu` is this worker's task, just returned from xl_run: translated code is
        // not running, and other threads only kick it.
        let (addr, access) = unsafe { ((*cpu).fault_addr, (*cpu).fault_access) };
        if access & xl::ALIGN_FAULT != 0 { return Fast::Locked; }
        let _phase = crate::profile::scope(crate::profile::FAULT);
        let mut mm = mm.lock();
        let change = mm.fault_alone(addr, access as u8);
        if !self.hold.is_zero() && change.is_some() { std::thread::sleep(self.hold); }
        drop(mm);
        match change {
            None => Fast::Locked,
            Some(c) if !c.code.any() && !c.flush_tlb => Fast::Done,
            Some(c) => Fast::Flush(c),
        }
    }
}
