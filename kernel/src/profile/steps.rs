//! Two questions for docs/kernel-lock.md §4 step 1, profile only:
//! - When a page fault waits for the kernel lock, was the holder in the same
//!   address space? Each worker names its space in a thread-local; the hold
//!   records the holder's, and the contended fault compares it with its own.
//! - What inside the long `execve` and task-exit holds takes the time? Steps
//!   are timed while the lock is held, without ending the hold.
use std::cell::Cell;
use std::io::{self, Write};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::Instant;

thread_local! { static SPACE: Cell<u64> = const { Cell::new(0) }; }

/// The address space this worker runs in; 0 is none (the embedding API, the timer worker).
pub(crate) fn set_space(id: u64) { SPACE.with(|s| s.set(id.saturating_add(1))); }
pub(super) fn space() -> u64 { SPACE.with(Cell::get) }

#[derive(Clone, Copy)]
pub(crate) enum Step { ExecLoad, ExecCache, ExecSwitch, ExecReuse, ExecDrop, ExitSnapshot, ExitDrop, ExitFiles }
const STEPS: [&str; 8] = ["exec_load", "exec_cache", "exec_switch", "exec_reuse", "exec_drop", "exit_snapshot", "exit_drop", "exit_files"];
const BEHIND: [&str; 3] = ["same_space", "other_space", "no_space"];

#[derive(Default)]
struct Row { count: AtomicU64, ns: AtomicU64, max: AtomicU64 }
impl Row {
    fn add(&self, ns: u64) {
        self.count.fetch_add(1, Relaxed);
        self.ns.fetch_add(ns, Relaxed);
        self.max.fetch_max(ns, Relaxed);
    }
    fn write(&self, out: &mut impl Write, kind: &str, name: &str) -> io::Result<()> {
        let count = self.count.load(Relaxed);
        if count == 0 { return Ok(()); }
        writeln!(out, "{kind}_count:{name}\t{count}")?;
        writeln!(out, "{kind}_sum:{name}\t{:.9}", self.ns.load(Relaxed) as f64 / 1e9)?;
        writeln!(out, "{kind}_max:{name}\t{:.9}", self.max.load(Relaxed) as f64 / 1e9)
    }
}

#[derive(Default)]
pub(super) struct Steps { steps: [Row; 8], behind: [Row; 3] }

impl Steps {
    pub(super) fn step(&self, step: Step, ns: u64) { self.steps[step as usize].add(ns); }

    /// A contended fault wait; `holder`: the holder's space when it began.
    pub(super) fn fault_wait(&self, holder: u64, ns: u64) {
        let own = space();
        let i = if holder == 0 || own == 0 { 2 } else if holder == own { 0 } else { 1 };
        self.behind[i].add(ns);
    }

    pub(super) fn write(&self, out: &mut impl Write) -> io::Result<()> {
        for (row, name) in self.steps.iter().zip(STEPS) { row.write(out, "lock_step", name)?; }
        for (row, name) in self.behind.iter().zip(BEHIND) { row.write(out, "fault_wait", name)?; }
        Ok(())
    }
}

/// Times one step until dropped.
pub(crate) struct StepTimer<'a> { steps: &'a Steps, step: Step, start: Instant }
impl<'a> StepTimer<'a> {
    pub(super) fn new(steps: &'a Steps, step: Step) -> Self { Self { steps, step, start: Instant::now() } }
}
impl Drop for StepTimer<'_> {
    fn drop(&mut self) { self.steps.step(self.step, self.start.elapsed().as_nanos() as u64); }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fault_waits_are_split_by_the_holders_space() {
        let steps = Steps::default();
        set_space(4);
        steps.fault_wait(5, 10); // the holder ran in space 4 too
        steps.fault_wait(9, 20);
        steps.fault_wait(0, 30);
        drop(StepTimer::new(&steps, Step::ExitDrop));
        let mut out = Vec::new();
        steps.write(&mut out).unwrap();
        let text = String::from_utf8(out).unwrap();
        assert!(text.contains("fault_wait_sum:same_space\t0.000000010\n"), "{text}");
        assert!(text.contains("fault_wait_sum:other_space\t0.000000020\n"), "{text}");
        assert!(text.contains("fault_wait_sum:no_space\t0.000000030\n"), "{text}");
        assert!(text.contains("lock_step_count:exit_drop\t1\n"), "{text}");
    }
}
