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
    pub(crate) fn label(self) -> std::borrow::Cow<'static, str> {
        match self {
            Self::Signal => "signal".into(),
            Self::ClearTid => "clear_tid".into(),
            Self::WriteFault => "write_fault".into(),
            Self::CodePrepare => "code_prepare".into(),
            Self::CacheFull => "cache_full".into(),
            Self::Syscall(nr) => format!("syscall:{nr}:{}", crate::syscall::name(nr)).into(),
        }
    }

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
        let causes = [Cause::Signal, Cause::ClearTid, Cause::WriteFault, Cause::CodePrepare, Cause::CacheFull];
        for (i, row) in self.0.iter().enumerate() {
            let n = row.count.load(Relaxed);
            if n == 0 { continue; }
            let cause = causes.get(i).copied().unwrap_or_else(|| Cause::Syscall((i - NON_SYSCALL) as u64));
            let label = cause.label();
            writeln!(out, "stop_count:{label}\t{n}")?;
            writeln!(out, "stop_with_runner:{label}\t{}", row.with_runner.load(Relaxed))?;
            writeln!(out, "stop_elapsed:{label}\t{:.9}", row.elapsed_ns.load(Relaxed) as f64 / 1e9)?;
            writeln!(out, "stop_drain:{label}\t{:.9}", row.drain_ns.load(Relaxed) as f64 / 1e9)?;
        }
        Ok(())
    }
}
