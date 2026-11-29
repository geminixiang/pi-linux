//! Opt-in wall sampler. Each live worker publishes its innermost activity.
mod holds;
mod pcs;
mod steps;
pub(crate) use steps::{set_space, Step, StepTimer};
pub(crate) mod lock;
pub(crate) mod memory;
pub(crate) mod stops;
mod waits;
pub(crate) mod xlat;

use std::cell::Cell;
use std::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::time::{Duration, Instant};

const WAIT: usize = 1;
pub(crate) const OTHER: usize = 2;
pub(crate) const CODE: usize = 3;
pub(crate) const TRANSLATE: usize = 4;
pub(crate) const FAULT: usize = 5;
pub(crate) const STORE: usize = 6;
const LOCK: usize = 7;
pub(crate) const DRAIN: usize = 8;
const TRANSLATOR_LOCK: usize = 9;
const DISPATCH: usize = 10;
const FAULT_FIRST: usize = 11;
const PHASE_BITS: usize = 10;
const PHASE_MASK: usize = (1 << PHASE_BITS) - 1;

#[derive(Clone, Copy)]
pub(crate) enum Fault { Anon, File, Cow }
pub(crate) const SYSCALL: usize = 16;
const MAX: usize = SYSCALL + 513;

#[derive(Default)]
struct Slot { phase: AtomicUsize, faults: [AtomicU64; 3], thread: AtomicU32 }

thread_local! { static SLOT: Cell<*const Slot> = const { Cell::new(std::ptr::null()) }; }

pub(crate) struct Scope(*const AtomicUsize, usize);
impl Drop for Scope {
    fn drop(&mut self) {
        // SAFETY: null, or the phase of this thread's slot, made by `scope` while the thread was
        // registered. Scopes are locals of the worker, which drops them before its Worker,
        // and the Profiler (with its slots) outlives the worker through the instance's Arc.
        if let Some(slot) = unsafe { self.0.as_ref() } { slot.store(self.1, Relaxed); }
    }
}

pub(crate) fn scope(id: usize) -> Scope {
    // SAFETY: SLOT is null, or this thread's slot while its Worker lives (`Profiler::worker`
    // sets it, Worker's drop clears it), and the slots outlive every worker.
    let Some(slot) = (unsafe { SLOT.with(Cell::get).as_ref() }) else { return Scope(std::ptr::null(), 0); };
    let old = slot.phase.load(Relaxed);
    let outer = old & PHASE_MASK;
    // Keep file-fault I/O under the fault and keep the syscall number for
    // nested StoreFs work, without double counting either in the wall total.
    if id == STORE && (outer == STORE || (FAULT_FIRST..SYSCALL).contains(&outer)) {
        return Scope(std::ptr::null(), 0);
    }
    slot.phase.store(if id == STORE && outer >= SYSCALL { id | (outer << PHASE_BITS) } else { id }, Relaxed);
    Scope(&slot.phase, old)
}

pub(crate) fn fault(kind: Fault) -> Scope {
    // SAFETY: as in `scope`.
    let Some(slot) = (unsafe { SLOT.with(Cell::get).as_ref() }) else { return Scope(std::ptr::null(), 0); };
    if slot.phase.load(Relaxed) != FAULT { return Scope(std::ptr::null(), 0); }
    slot.faults[kind as usize].fetch_add(1, Relaxed);
    scope(FAULT_FIRST + kind as usize)
}

pub(crate) fn park() -> Scope { scope(WAIT) }
pub(crate) fn lock_scope(caller: lock::Caller) -> Scope { scope(LOCK | (caller.id() << PHASE_BITS)) }

pub(crate) extern "C" fn translation(active: i32) {
    SLOT.with(|p| {
        // SAFETY: as in `scope`; C calls this on the worker's own thread, inside xl_run_profile.
        if let Some(slot) = unsafe { p.get().as_ref() } { slot.phase.store(match active { 1 => TRANSLATE, 2 => TRANSLATOR_LOCK, 3 => CODE, _ => DISPATCH }, Relaxed); }
    });
}

pub(crate) struct Worker<'a>(&'a Slot);
impl Drop for Worker<'_> {
    fn drop(&mut self) { SLOT.with(|p| p.set(std::ptr::null())); self.0.phase.store(0, Relaxed); }
}

pub(crate) struct Profiler {
    // Only referenced by registered workers, which borrow the instance's Arc.
    slots: std::sync::Arc<[Slot]>,
    thread: std::sync::Mutex<Option<std::thread::JoinHandle<()>>>,
    stop: std::sync::Arc<AtomicUsize>,
    metrics: std::sync::Arc<Metrics>,
}

#[derive(Default)]
struct Metrics {
    lock_wait_ns: AtomicU64,
    lock_callers: lock::Waits,
    holds: holds::Holds,
    steps: steps::Steps,
    attempts: waits::Attempts,
    revocation_ns: AtomicU64,
    drain_ns: AtomicU64,
    drain_max_ns: AtomicU64,
    revocation_max_ns: AtomicU64,
    revocations: AtomicU64,
    with_runner: AtomicU64,
    code_prepare: AtomicU64,
    code_write: AtomicU64,
    code_stop_count: AtomicU64,
    code_stop_ns: AtomicU64,
    code_stop_max_ns: AtomicU64,
    code_drain_ns: AtomicU64,
    causes: stops::Causes,
}

impl Profiler {
    pub(crate) fn code_bit(&self, write: bool, stop: Option<(Duration, Duration)>) {
        let events = if write { &self.metrics.code_write } else { &self.metrics.code_prepare };
        events.fetch_add(1, Relaxed);
        if let Some((elapsed, drain)) = stop {
            let ns = elapsed.as_nanos() as u64;
            self.metrics.code_stop_count.fetch_add(1, Relaxed);
            self.metrics.code_stop_ns.fetch_add(ns, Relaxed);
            self.metrics.code_stop_max_ns.fetch_max(ns, Relaxed);
            self.metrics.code_drain_ns.fetch_add(drain.as_nanos() as u64, Relaxed);
        }
    }

    pub(crate) fn attempt(&self, nr: u64, parks: bool, woken: bool) { self.metrics.attempts.record(nr, parks, woken); }

    /// `holder`: what the holder came in for when this wait began, and its
    /// address space (`holder()`).
    pub(crate) fn lock_wait(&self, caller: lock::Caller, holder: (usize, u64), elapsed: Duration) {
        let ns = elapsed.as_nanos() as u64;
        self.metrics.lock_wait_ns.fetch_add(ns, Relaxed);
        self.metrics.lock_callers.record(caller, ns);
        self.metrics.holds.blocked(holder.0, ns);
        if matches!(caller, lock::Caller::Fault(_)) { self.metrics.steps.fault_wait(holder.1, ns); }
    }

    pub(crate) fn holder(&self) -> (usize, u64) { self.metrics.holds.holder() }
    pub(crate) fn step(&self, step: Step) -> StepTimer<'_> { StepTimer::new(&self.metrics.steps, step) }
    pub(crate) fn fast_fault(&self, how: usize) { self.metrics.steps.fast(how); }
    pub(crate) fn hold_begin(&self, caller: lock::Caller) { self.metrics.holds.begin(caller); }
    pub(crate) fn hold_end(&self, caller: lock::Caller, held: Duration) { self.metrics.holds.end(caller, held.as_nanos() as u64); }

    pub(crate) fn revocation(&self, cause: stops::Cause, elapsed: Duration, drain: Duration, with_runner: bool) {
        let elapsed = elapsed.as_nanos() as u64;
        let drain = drain.as_nanos() as u64;
        self.metrics.revocation_ns.fetch_add(elapsed, Relaxed);
        self.metrics.drain_ns.fetch_add(drain, Relaxed);
        self.metrics.revocation_max_ns.fetch_max(elapsed, Relaxed);
        self.metrics.drain_max_ns.fetch_max(drain, Relaxed);
        self.metrics.revocations.fetch_add(1, Relaxed);
        self.metrics.with_runner.fetch_add(u64::from(with_runner), Relaxed);
        self.metrics.causes.record(cause, with_runner, elapsed, drain);
    }

    pub(crate) fn start(tasks: usize) -> Option<std::sync::Arc<Self>> {
        let path = std::env::var_os("PL_WALL_PROFILE")?;
        let stop = std::sync::Arc::new(AtomicUsize::new(0));
        let start = Instant::now();
        let slots: std::sync::Arc<[_]> = (0..tasks.min(4096).saturating_add(2)).map(|_| Slot::default()).collect();
        let registry = slots.clone();
        let done = stop.clone();
        let metrics = std::sync::Arc::new(Metrics::default());
        let totals = metrics.clone();
        let thread = std::thread::Builder::new().name("pl-wall-sampler".into()).spawn(move || {
            let mut times = [0.0; MAX];
            let mut syscall_store = [0.0; MAX];
            let mut lock_callers = [0.0; lock::COUNT];
            let mut phases = vec![(0, 0); registry.len()];
            let mut pcs = pcs::Pcs::enabled().then(pcs::Pcs::default);
            let mut last = start;
            while done.load(Relaxed) == 0 {
                std::thread::park_timeout(Duration::from_micros(997));
                let now = Instant::now();
                let seconds = now.duration_since(last).as_secs_f64();
                last = now;
                let mut active = 0;
                for (i, slot) in registry.iter().enumerate() {
                    let raw = slot.phase.load(Relaxed);
                    if raw > WAIT { phases[active] = (raw, i); active += 1; }
                }
                if active == 0 { times[WAIT] += seconds; }
                else {
                    let share = seconds / active as f64;
                    for &(raw, i) in &phases[..active] {
                        let id = raw & PHASE_MASK;
                        if let Some(pcs) = pcs.as_mut().filter(|_| id == CODE) { pcs.sample(&registry[i].thread, &registry[i].phase, share); }
                        let label = raw >> PHASE_BITS;
                        times[id] += share;
                        match id {
                            STORE => syscall_store[label] += share,
                            LOCK => lock_callers[label] += share,
                            _ => (),
                        }
                    }
                }
            }
            if let Ok(mut f) = std::fs::File::create(path) {
                use std::io::Write;
                let _ = writeln!(f, "category\tseconds\nwall\t{:.6}", last.duration_since(start).as_secs_f64());
                let _ = writeln!(f, "kernel_contended_wait_sum\t{:.9}", totals.lock_wait_ns.load(Relaxed) as f64 / 1e9);
                let _ = writeln!(f, "mm_revocation_sum\t{:.9}", totals.revocation_ns.load(Relaxed) as f64 / 1e9);
                let _ = writeln!(f, "mm_drain_sum\t{:.9}", totals.drain_ns.load(Relaxed) as f64 / 1e9);
                let _ = writeln!(f, "mm_revocation_max\t{:.9}", totals.revocation_max_ns.load(Relaxed) as f64 / 1e9);
                let _ = writeln!(f, "mm_drain_max\t{:.9}", totals.drain_max_ns.load(Relaxed) as f64 / 1e9);
                let _ = writeln!(f, "mm_revocation_count\t{}", totals.revocations.load(Relaxed));
                let _ = writeln!(f, "mm_revocation_with_runner_count\t{}", totals.with_runner.load(Relaxed));
                let _ = writeln!(f, "code_bit_prepare_count\t{}", totals.code_prepare.load(Relaxed));
                let _ = writeln!(f, "code_bit_write_count\t{}", totals.code_write.load(Relaxed));
                let _ = writeln!(f, "code_bit_stop_count\t{}", totals.code_stop_count.load(Relaxed));
                let _ = writeln!(f, "code_bit_stop_sum\t{:.9}", totals.code_stop_ns.load(Relaxed) as f64 / 1e9);
                let _ = writeln!(f, "code_bit_stop_max\t{:.9}", totals.code_stop_max_ns.load(Relaxed) as f64 / 1e9);
                let _ = writeln!(f, "code_bit_drain_sum\t{:.9}", totals.code_drain_ns.load(Relaxed) as f64 / 1e9);
                let _ = totals.causes.write(&mut f);
                let _ = totals.lock_callers.write(&mut f, &lock_callers);
                let _ = totals.holds.write(&mut f);
                let _ = totals.steps.write(&mut f);
                let _ = totals.attempts.write(&mut f);
                if let Some(pcs) = &pcs { let _ = pcs.write(&mut f); }
                for (i, name) in ["anon", "file", "cow"].into_iter().enumerate() {
                    let count: u64 = registry.iter().map(|slot| slot.faults[i].load(Relaxed)).sum();
                    let _ = writeln!(f, "fault_count:{name}\t{count}");
                }
                for (id, seconds) in syscall_store.iter().enumerate().skip(SYSCALL).filter(|(_, t)| **t > 0.0) {
                    let _ = writeln!(f, "syscall_store:{}\t{seconds:.6}", id - SYSCALL);
                }
                for (id, seconds) in times.iter().enumerate().filter(|(_, t)| **t > 0.0) {
                    let name = match id {
                        WAIT => "no_active_worker", OTHER => "kernel_other", CODE => "translated_code",
                        TRANSLATE => "translation", FAULT => "fault_other", STORE => "store_io",
                        DRAIN => "lease_drain", 11 => "fault_anon", 12 => "fault_file", 13 => "fault_cow",
                        LOCK => "kernel_lock", TRANSLATOR_LOCK => "translator_lock", DISPATCH => "dispatcher", n if n >= SYSCALL => {
                            let _ = writeln!(f, "syscall:{}\t{seconds:.6}", n - SYSCALL);
                            continue;
                        }
                        _ => continue,
                    };
                    let _ = writeln!(f, "{name}\t{seconds:.6}");
                }
            }
        }).ok()?;
        Some(std::sync::Arc::new(Self { slots, thread: std::sync::Mutex::new(Some(thread)), stop, metrics }))
    }
    pub(crate) fn worker(&self) -> Option<Worker<'_>> {
        let slot = self.slots.iter().find(|a| a.phase.compare_exchange(0, OTHER, Relaxed, Relaxed).is_ok())?;
        SLOT.with(|p| p.set(slot));
        // SAFETY: no precondition; it names the calling thread.
        slot.thread.store(unsafe { crate::xl::xl_prof_thread_self() }, Relaxed);
        Some(Worker(slot))
    }
}

impl Profiler {
    pub(crate) fn finish(&self) {
        self.stop.store(1, Relaxed);
        if let Some(t) = self.thread.lock().unwrap().take() { t.thread().unpark(); let _ = t.join(); }
    }
}

impl Drop for Profiler {
    fn drop(&mut self) { self.finish(); }
}
