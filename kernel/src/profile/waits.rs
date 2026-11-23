//! How often a syscall attempt completes, parks, or parks again right after a wake-up.
use std::io::{self, Write};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

const NR_LIMIT: usize = 513;

#[derive(Default)]
struct Row { done: AtomicU64, parked: AtomicU64, futile: AtomicU64 }

pub(super) struct Attempts(Box<[Row]>);
impl Default for Attempts {
    fn default() -> Self { Self((0..NR_LIMIT).map(|_| Row::default()).collect()) }
}

impl Attempts {
    /// `parks`: the attempt ended in a wait on the kernel's condition variable.
    /// `woken`: this attempt is the retry after such a wait.
    pub(super) fn record(&self, nr: u64, parks: bool, woken: bool) {
        let row = &self.0[nr.min(NR_LIMIT as u64 - 1) as usize];
        if parks {
            row.parked.fetch_add(1, Relaxed);
            // Woken and nothing to do: the wake-up was for somebody else.
            if woken { row.futile.fetch_add(1, Relaxed); }
        } else {
            row.done.fetch_add(1, Relaxed);
        }
    }

    pub(super) fn write(&self, out: &mut impl Write) -> io::Result<()> {
        for (nr, row) in self.0.iter().enumerate() {
            let (done, parked, futile) = (row.done.load(Relaxed), row.parked.load(Relaxed), row.futile.load(Relaxed));
            if done + parked == 0 { continue; }
            let name = crate::syscall::name(nr as u64);
            writeln!(out, "syscall_done:{nr}:{name}\t{done}")?;
            if parked != 0 { writeln!(out, "syscall_parked:{nr}:{name}\t{parked}")?; }
            if futile != 0 { writeln!(out, "syscall_futile_wake:{nr}:{name}\t{futile}")?; }
        }
        Ok(())
    }
}
