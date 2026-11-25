//! Attribute explicit kernel-lock acquisitions to the caller, not the owner.
use std::io::{self, Write};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

#[derive(Clone, Copy)]
pub(crate) enum Caller {
    Other, Spawn, Wait, Close, WorkerStart, Timer, HostWait,
    Fault(u32), CodePrepare, Poll, OtherExit, TaskExit, Syscall(u64),
}

const LABELS: &[&str] = &[
    "other", "spawn", "wait", "close", "worker_start", "timer", "host_wait",
    "fault_read", "fault_write", "fault_exec", "code_prepare", "poll", "other_exit", "task_exit",
];
pub(super) const COUNT: usize = LABELS.len() + 513;

pub(super) fn label(id: usize) -> String {
    if let Some(&label) = LABELS.get(id) { return label.to_owned(); }
    let nr = (id - LABELS.len()) as u64;
    format!("syscall:{nr}:{}", crate::syscall::name(nr))
}

impl Caller {
    pub(super) fn id(self) -> usize {
        match self {
            Self::Other => 0, Self::Spawn => 1, Self::Wait => 2, Self::Close => 3,
            Self::WorkerStart => 4, Self::Timer => 5, Self::HostWait => 6,
            Self::Fault(a) if a & u32::from(crate::mm::EXEC) != 0 => 9,
            Self::Fault(a) if a & u32::from(crate::mm::WRITE) != 0 => 8,
            Self::Fault(_) => 7,
            Self::CodePrepare => 10, Self::Poll => 11, Self::OtherExit => 12, Self::TaskExit => 13,
            Self::Syscall(nr) => LABELS.len() + nr.min(512) as usize,
        }
    }
}

#[derive(Default)]
struct Wait { count: AtomicU64, ns: AtomicU64 }

pub(super) struct Waits(Box<[Wait]>);
impl Default for Waits {
    fn default() -> Self { Self((0..COUNT).map(|_| Wait::default()).collect()) }
}

impl Waits {
    pub(super) fn record(&self, caller: Caller, ns: u64) {
        let row = &self.0[caller.id()];
        row.count.fetch_add(1, Relaxed);
        row.ns.fetch_add(ns, Relaxed);
    }

    pub(super) fn write(&self, out: &mut impl Write, samples: &[f64; COUNT]) -> io::Result<()> {
        for (i, (row, &wall)) in self.0.iter().zip(samples).enumerate() {
            let count = row.count.load(Relaxed);
            if count == 0 && wall == 0.0 { continue; }
            let name = label(i);
            writeln!(out, "lock_caller_wall:{name}\t{wall:.6}")?;
            writeln!(out, "lock_caller_count:{name}\t{count}")?;
            writeln!(out, "lock_caller_wait:{name}\t{:.9}", row.ns.load(Relaxed) as f64 / 1e9)?;
        }
        Ok(())
    }
}
