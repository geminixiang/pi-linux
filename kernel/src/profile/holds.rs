//! How long the kernel lock is held, by what the holder came in for (the
//! same labels as the callers of `lock.rs`), and whom a contended waiter
//! found holding it. A hold ends when the guard is dropped or the holder
//! waits on a condition variable; it starts again when the wait returns.
use super::lock::{self, Caller};
use std::io::{self, Write};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering::Relaxed};

/// Power-of-two buckets of nanoseconds: bucket `b` holds `[2^(b-1), 2^b)`.
const BUCKETS: usize = 40;

pub(super) fn bucket(ns: u64) -> usize { ((u64::BITS - ns.leading_zeros()) as usize).min(BUCKETS - 1) }

struct Row { count: AtomicU64, ns: AtomicU64, max: AtomicU64, blocked_ns: AtomicU64, hist: [AtomicU64; BUCKETS] }
impl Default for Row {
    fn default() -> Self {
        Self { count: AtomicU64::new(0), ns: AtomicU64::new(0), max: AtomicU64::new(0), blocked_ns: AtomicU64::new(0),
            hist: std::array::from_fn(|_| AtomicU64::new(0)) }
    }
}

/// `space`: the address space of the holder (`steps::space`), for fault waits.
pub(super) struct Holds { rows: Box<[Row]>, holder: AtomicUsize, space: AtomicU64 }
impl Default for Holds {
    fn default() -> Self {
        Self { rows: (0..lock::COUNT).map(|_| Row::default()).collect(), holder: AtomicUsize::new(0), space: AtomicU64::new(0) }
    }
}

impl Holds {
    pub(super) fn begin(&self, caller: Caller) {
        self.holder.store(caller.id(), Relaxed);
        self.space.store(super::steps::space(), Relaxed);
    }

    pub(super) fn end(&self, caller: Caller, ns: u64) {
        let row = &self.rows[caller.id()];
        row.count.fetch_add(1, Relaxed);
        row.ns.fetch_add(ns, Relaxed);
        row.max.fetch_max(ns, Relaxed);
        row.hist[bucket(ns)].fetch_add(1, Relaxed);
    }

    /// A contended wait, charged to whoever held the lock when it began
    /// (the holder may change during the wait; this names the first one).
    pub(super) fn blocked(&self, holder: usize, ns: u64) { self.rows[holder].blocked_ns.fetch_add(ns, Relaxed); }

    pub(super) fn holder(&self) -> (usize, u64) { (self.holder.load(Relaxed), self.space.load(Relaxed)) }

    pub(super) fn write(&self, out: &mut impl Write) -> io::Result<()> {
        for (i, row) in self.rows.iter().enumerate() {
            let count = row.count.load(Relaxed);
            let blocked = row.blocked_ns.load(Relaxed);
            if count == 0 && blocked == 0 { continue; }
            let name = lock::label(i);
            writeln!(out, "lock_hold_count:{name}\t{count}")?;
            writeln!(out, "lock_hold_sum:{name}\t{:.9}", row.ns.load(Relaxed) as f64 / 1e9)?;
            writeln!(out, "lock_hold_max:{name}\t{:.9}", row.max.load(Relaxed) as f64 / 1e9)?;
            writeln!(out, "lock_blocked_by:{name}\t{:.9}", blocked as f64 / 1e9)?;
            for (b, n) in row.hist.iter().enumerate() {
                let n = n.load(Relaxed);
                if n != 0 { writeln!(out, "lock_hold_hist:{name}:{}\t{n}", 1u64 << b)?; }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn buckets_are_powers_of_two_upper_bounds() {
        assert_eq!(bucket(0), 0);
        assert_eq!(bucket(1), 1);
        assert_eq!(bucket(1023), 10);
        assert_eq!(bucket(1024), 11);
        assert_eq!(bucket(u64::MAX), BUCKETS - 1);
        let holds = Holds::default();
        holds.begin(Caller::Syscall(63));
        holds.end(Caller::Syscall(63), 1500);
        holds.blocked(holds.holder().0, 7);
        let mut out = Vec::new();
        holds.write(&mut out).unwrap();
        let text = String::from_utf8(out).unwrap();
        assert!(text.contains("lock_hold_count:syscall:63:read\t1\n"), "{text}");
        assert!(text.contains("lock_hold_hist:syscall:63:read:2048\t1\n"), "{text}");
        assert!(text.contains("lock_blocked_by:syscall:63:read\t0.000000007\n"), "{text}");
    }
}
