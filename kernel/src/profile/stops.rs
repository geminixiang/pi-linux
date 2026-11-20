use std::io::Write;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

#[derive(Clone, Copy)]
pub(crate) enum Cause {
    Syscall(u64),
    Signal,
    ClearTid,
    WriteFault,
    CodePrepare,
    CacheFull,
}

const NON_SYSCALL: usize = 5;
const NR_LIMIT: usize = 513;

impl Cause {
    fn index(self) -> usize {
        match self {
            Self::Signal => 0, Self::ClearTid => 1, Self::WriteFault => 2,
            Self::CodePrepare => 3, Self::CacheFull => 4,
            Self::Syscall(nr) => NON_SYSCALL + nr.min(NR_LIMIT as u64 - 1) as usize,
        }
    }
}

#[derive(Default)]
struct Count { count: AtomicU64, with_runner: AtomicU64, elapsed_ns: AtomicU64, drain_ns: AtomicU64 }

pub(super) struct Causes(Box<[Count]>);

impl Default for Causes {
    fn default() -> Self { Self((0..NON_SYSCALL + NR_LIMIT).map(|_| Count::default()).collect()) }
}

impl Causes {
    pub(super) fn record(&self, cause: Cause, with_runner: bool, elapsed: u64, drain: u64) {
        let row = &self.0[cause.index()];
        row.count.fetch_add(1, Relaxed);
        row.with_runner.fetch_add(u64::from(with_runner), Relaxed);
        row.elapsed_ns.fetch_add(elapsed, Relaxed);
        row.drain_ns.fetch_add(drain, Relaxed);
    }

    pub(super) fn write(&self, out: &mut impl Write) -> std::io::Result<()> {
        let labels = ["signal", "clear_tid", "write_fault", "code_prepare", "cache_full"];
        for (i, row) in self.0.iter().enumerate() {
            let n = row.count.load(Relaxed);
            if n == 0 { continue; }
            let label = if let Some(&label) = labels.get(i) { label.to_owned() } else {
                let nr = (i - NON_SYSCALL) as u64;
                format!("syscall:{nr}:{}", crate::syscall::name(nr))
            };
            writeln!(out, "stop_count:{label}\t{n}")?;
            writeln!(out, "stop_with_runner:{label}\t{}", row.with_runner.load(Relaxed))?;
            writeln!(out, "stop_elapsed:{label}\t{:.9}", row.elapsed_ns.load(Relaxed) as f64 / 1e9)?;
            writeln!(out, "stop_drain:{label}\t{:.9}", row.drain_ns.load(Relaxed) as f64 / 1e9)?;
        }
        Ok(())
    }
}
