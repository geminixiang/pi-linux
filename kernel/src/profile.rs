//! Opt-in wall sampler. Each live worker publishes its innermost activity.
use std::cell::Cell;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::time::{Duration, Instant};

const WAIT: usize = 1;
pub(crate) const OTHER: usize = 2;
pub(crate) const CODE: usize = 3;
pub(crate) const TRANSLATE: usize = 4;
pub(crate) const FAULT: usize = 5;
pub(crate) const STORE: usize = 6;
pub(crate) const LOCK: usize = 7;
pub(crate) const LEASE: usize = 8;
const PROTECT: usize = 9;
const DISPATCH: usize = 10;
pub(crate) const SYSCALL: usize = 16;
const MAX: usize = SYSCALL + 513;

thread_local! { static SLOT: Cell<*const AtomicUsize> = const { Cell::new(std::ptr::null()) }; }

pub(crate) struct Scope(*const AtomicUsize, usize);
impl Drop for Scope {
    fn drop(&mut self) { if let Some(slot) = unsafe { self.0.as_ref() } { slot.store(self.1, Relaxed); } }
}

pub(crate) fn scope(id: usize) -> Scope {
    let p = SLOT.with(Cell::get);
    Scope(p, unsafe { p.as_ref() }.map_or(0, |slot| slot.swap(id, Relaxed)))
}

pub(crate) fn park() -> Scope { scope(WAIT) }

pub(crate) extern "C" fn translation(active: i32) {
    SLOT.with(|p| {
        if let Some(slot) = unsafe { p.get().as_ref() } { slot.store(match active { 1 => TRANSLATE, 2 => PROTECT, 3 => CODE, _ => DISPATCH }, Relaxed); }
    });
}

pub(crate) struct Worker<'a>(&'a AtomicUsize);
impl Drop for Worker<'_> {
    fn drop(&mut self) { SLOT.with(|p| p.set(std::ptr::null())); self.0.store(0, Relaxed); }
}

pub(crate) struct Profiler {
    // Only referenced by registered workers, which borrow the instance's Arc.
    slots: std::sync::Arc<[AtomicUsize]>,
    thread: Option<std::thread::JoinHandle<()>>,
    stop: std::sync::Arc<AtomicUsize>,
}

impl Profiler {
    pub(crate) fn start(tasks: usize) -> Option<std::sync::Arc<Self>> {
        let path = std::env::var_os("PL_WALL_PROFILE")?;
        let stop = std::sync::Arc::new(AtomicUsize::new(0));
        let start = Instant::now();
        let slots: std::sync::Arc<[_]> = (0..tasks.min(4096).saturating_add(2)).map(|_| AtomicUsize::new(0)).collect();
        let registry = slots.clone();
        let done = stop.clone();
        let thread = std::thread::Builder::new().name("pl-wall-sampler".into()).spawn(move || {
            let mut times = [0.0; MAX];
            let mut last = start;
            while done.load(Relaxed) == 0 {
                std::thread::park_timeout(Duration::from_micros(997));
                let now = Instant::now();
                let seconds = now.duration_since(last).as_secs_f64();
                last = now;
                let mut counts = [0u16; MAX];
                let mut active = 0usize;
                for slot in registry.iter() {
                    let id = slot.load(Relaxed);
                    if id > WAIT { counts[id] += 1; active += 1; }
                }
                if active == 0 { times[WAIT] += seconds; }
                else {
                    for (time, count) in times.iter_mut().zip(counts) { *time += seconds * f64::from(count) / active as f64; }
                }
            }
            if let Ok(mut f) = std::fs::File::create(path) {
                use std::io::Write;
                let _ = writeln!(f, "category\tseconds\nwall\t{:.6}", last.duration_since(start).as_secs_f64());
                for (id, seconds) in times.iter().enumerate().filter(|(_, t)| **t > 0.0) {
                    let name = match id {
                        WAIT => "no_active_worker", OTHER => "kernel_other", CODE => "translated_code",
                        TRANSLATE => "translation", FAULT => "fault_cow", STORE => "store_io",
                        LOCK => "kernel_lock", LEASE => "cache_lease", PROTECT => "translation_mprotect", DISPATCH => "dispatcher", n if n >= SYSCALL => {
                            let _ = writeln!(f, "syscall:{}\t{seconds:.6}", n - SYSCALL);
                            continue;
                        }
                        _ => continue,
                    };
                    let _ = writeln!(f, "{name}\t{seconds:.6}");
                }
            }
        }).ok()?;
        Some(std::sync::Arc::new(Self { slots, thread: Some(thread), stop }))
    }
    pub(crate) fn worker(&self) -> Option<Worker<'_>> {
        let slot = self.slots.iter().find(|a| a.compare_exchange(0, OTHER, Relaxed, Relaxed).is_ok())?;
        SLOT.with(|p| p.set(slot));
        Some(Worker(slot))
    }
}

impl Drop for Profiler {
    fn drop(&mut self) {
        self.stop.store(1, Relaxed);
        if let Some(t) = self.thread.take() { t.thread().unpark(); let _ = t.join(); }
    }
}
