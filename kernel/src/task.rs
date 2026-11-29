use crate::{abi::{self, Errno}, fs::Vfs, host::WakeFd, loader, mm::{Change, Fail}, signal::{self, Actions, Delivery, Event, Signals}, syscall::{self, Files, Outcome, Syscalls}, xl};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::io::Write;
use std::path::Path;
use std::sync::{Arc, Condvar, Mutex};
use std::sync::atomic::{AtomicI32, AtomicU64, Ordering::Relaxed};
use std::time::{Duration, Instant};
use crate::profile;

mod process;
mod procview;
mod group;
mod cache;
mod instance;
mod held;
mod space;
mod mmlock;
mod fastfault;
mod futex;
mod clone;
mod control;
mod timers;
mod cputime;
mod waker;
pub use instance::Error;
pub(crate) use instance::{Command, Config, Proc, Setup, TEST_PANIC, TEST_WILD, panic_message};

pub struct Report {
    pub status: u8,
    pub blocks: u64,
    pub bytes: u64,
    pub regprof: [u64; 32],
    pub elapsed: Duration,
}

pub struct Options<'a> {
    pub root: &'a Path,
    pub store: Option<&'a Path>,
    pub raw_store: bool,
    pub dns: &'a [&'a [u8]],
    pub interpreter: Option<&'a [u8]>,
    pub trace: bool,
    pub regprof: bool,
    pub log: &'a mut dyn Write,
}

const REAPER_PID: u32 = 1;

pub const XL_ILLEGAL: i32 = 15; // enum XlClass in xlat.h
pub fn classify(word: u32) -> i32 { unsafe { xl::xl_classify(word) } }

struct Task {
    image: loader::Image<space::SpaceId>,
    state: Arc<xl::State>,
    deadline: Option<Instant>,
    /// A blocking FIFO open in progress (syscall::FifoWait), undone if abandoned.
    fifo_wait: Option<syscall::FifoWait>,
    clear_child_tid: u64,
}

// Only used by Process::running while the kernel lock is held. The Task
// withdraws the pointer before it can drop State; xl_kick only writes C's atomic.
struct Lease(*mut xl::Cpu);
unsafe impl Send for Lease {}

struct Completion {
    status: AtomicI32,
    cpu_ns: Option<AtomicU64>,
}

struct Process {
    ppid: u32,
    group: u32,
    session: u32,
    execed: bool,
    comm: Vec<u8>,
    exe: Vec<u8>,
    cmdline: Arc<[u8]>,
    auxv: Arc<[u8]>,
    completion: Option<Arc<Completion>>,
    syscalls: Syscalls,
    actions: Actions,
    pending: VecDeque<Event>,
    timers: timers::IntervalTimers,
    tids: BTreeSet<u32>,
    vfork_parent: Option<u32>,
    zombie: Option<i32>,
    group_exit: Option<i32>,
    leader_exit: Option<i32>,
    started: std::time::Instant, // fork or spawn; execve keeps it
    cpu: cputime::Cpu,
    /// Watched by pidfds; set when the last thread exits.
    exit_flag: Option<Arc<std::sync::atomic::AtomicBool>>,
}

/// Where a new process sits: its parent, process group and session.
struct Family { ppid: u32, group: u32, session: u32 }

impl Process {
    fn new(pid: u32, Family { ppid, group, session }: Family, task: &Task, comm: Vec<u8>, syscalls: Syscalls, completion: Option<Arc<Completion>>) -> Self {
        let exe = syscalls.exe.clone();
        let cmdline = task.image.cmdline.clone();
        let auxv = task.image.auxv.clone();
        Self { ppid, group, session, execed: false, comm, exe, cmdline, auxv, completion, syscalls,
            actions: Actions::default(), pending: VecDeque::new(), timers: timers::IntervalTimers::default(),
            tids: BTreeSet::from([pid]), vfork_parent: None, zombie: None, group_exit: None, leader_exit: None,
            started: std::time::Instant::now(), cpu: cputime::Cpu::default(), exit_flag: None }
    }
}

struct Thread {
    pid: u32,
    visible_tid: u32,
    dying: bool,
    comm: [u8; 16],
    sched: control::Schedule,
    signals: Signals,
    starting: Option<Task>,
    running: Option<Lease>,
    host_wait: Option<Arc<WakeFd>>,
    /// The host thread running this task, from its start until it banks its
    /// time at exit (task/cputime.rs).
    cpu: Option<crate::host::CpuClock>,
}

impl Thread {
    fn new(pid: u32, tid: u32, task: Task, signals: Signals, comm: [u8; 16]) -> Self {
        Self { pid, visible_tid: tid, dying: false, signals, comm, sched: control::Schedule::default(),
            starting: Some(task), running: None, host_wait: None, cpu: None }
    }

    fn kick(&self) {
        if let Some(Lease(cpu)) = self.running { unsafe { xl::xl_kick(cpu); } }
        if let Some(wake) = &self.host_wait { wake.notify(); }
    }
}

struct Kernel {
    fs: Vfs,
    store_sync: Instant,
    started: Instant,
    pool: crate::mm::Mm,
    vdso: Option<loader::vdso::Vdso>,
    failure: Option<String>,
    files: Files,
    procs: BTreeMap<u32, Process>,
    threads: BTreeMap<u32, Thread>,
    next_pid: u32,
    stopping: bool,
    log: Vec<u8>,
    stats: [u64; 2],
    regprof: [u64; 32],
    caches: cache::Caches,
    spaces: space::Spaces,
    futexes: futex::Futexes,
}

pub(crate) struct Instance {
    k: Mutex<Kernel>,
    wake: waker::Waker,
    timer_wake: Condvar,
    timer_worker: Mutex<Option<std::thread::JoinHandle<()>>>,
    interpreter: Option<Vec<u8>>,
    trace: bool,
    regprof: bool,
    config: Config,
    profiler: Option<Arc<profile::Profiler>>,
    memory: Option<Arc<profile::memory::MemoryTrace>>,
    xlat_trace: Option<profile::xlat::Trace>,
    log_fd: Mutex<Option<std::fs::File>>,
    fast: fastfault::FastFaults,
}

pub fn run(opts: Options<'_>, argv: &[&[u8]], env: &[&[u8]]) -> Result<Report, Error> {
    let start = Instant::now();
    let resolv = crate::fs::dns::resolv_conf(opts.dns.iter().copied())?;
    let mut fs = match opts.store { Some(path) => Vfs::open_store(path)?.0, None => Vfs::open_root(opts.root)? };
    fs.write_resolv_conf(&resolv)?;
    let inst = Instance::new(fs, Setup {
        system: opts.store.is_some() && !opts.raw_store, interpreter: opts.interpreter,
        trace: opts.trace, regprof: opts.regprof, ..Setup::default()
    })?;
    let proc = inst.spawn(Command { argv, env, cwd: None, stdio: [0, 1, 2], strict_stdio: false, measure_cpu: false })?;
    let status = proc.wait(None)?;
    let elapsed = start.elapsed();
    inst.close()?;
    let k = inst.lock();
    let _ = opts.log.write_all(&k.log);
    let status = if status & 0x7f == 0 { (status >> 8) as u8 } else { 128 + (status & 0x7f) as u8 };
    Ok(Report { status, blocks: k.stats[0], bytes: k.stats[1], regprof: k.regprof, elapsed })
}

impl Instance {
    fn run_task(self: &Arc<Self>, pid: u32) {
        let _worker = self.profiler.as_ref().and_then(|p| p.worker());
        crate::host::block_sigpipe();
        if let Err(panic) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.task_loop(pid))) {
            let mut k = self.k.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            self.k.clear_poison();
            self.fail_locked(&mut k, instance::panic_message(&panic));
            k.futexes.remove(pid);
            k.spaces.remove_failed_task(pid);
            k.remove_failed_thread(pid);
            self.discard_failed_files(&mut k);
            self.wake.notify_all();
        }
    }

    fn task_loop(self: &Arc<Self>, pid: u32) {
        use profile::lock::Caller;
        let mut k = self.lock_at(|| Caller::WorkerStart);
        let thread = k.threads.get_mut(&pid).unwrap();
        let tgid = thread.pid;
        let mut counted = self.xlat_trace.as_ref().map(|t| t.worker(tgid));
        let mut task = thread.starting.take().unwrap();
        thread.cpu = crate::host::CpuClock::current();
        let cpu = task.state.cpu.as_ptr();
        let completion = (pid == tgid).then(|| k.procs[&tgid].completion.clone()).flatten();
        let clock = completion.as_ref().and_then(|c| c.cpu_ns.as_ref());
        let cpu_start = clock.and_then(|_| crate::host::thread_cpu_ns());
        let mut blocked = false;
        let parker = Arc::new(Condvar::new());
        let status = 'run: loop {
            let space_id = task.image.mm;
            if self.profiler.is_some() { profile::set_space(space_id.0); }
            k = self.await_resume(k, space_id);
            if let Some(status) = k.exit_status(tgid, pid) { break status; }
            k.take_process_signals(tgid, pid);
            if k.signal_ready(pid) {
                let mut revoked = None;
                let mut direct = k.spaces[space_id].cpus.len() > 1;
                let delivery = loop {
                    let Kernel { procs, threads, spaces, .. } = &mut *k;
                    let mut mm = spaces[space_id].mm.lock();
                    mm.set_try_copy_out(direct);
                    let delivery = threads.get_mut(&pid).unwrap().signals.deliver(&mut procs.get_mut(&tgid).unwrap().actions, &mut mm, unsafe { &mut *cpu }, blocked);
                    mm.set_try_copy_out(false);
                    drop(mm);
                    if !matches!(delivery, Delivery::RetryStopped) { break delivery; }
                    debug_assert!(direct);
                    direct = false;
                    (k, revoked) = self.revoke(k, space_id, pid, profile::stops::Cause::Signal);
                };
                if let Delivery::Handler(change) = delivery {
                    unsafe { xl::xl_clear_exclusive(cpu); }
                    if k.spaces[space_id].flush(change, self.config.dual, self.regprof, profile::stops::Cause::Signal).is_err() {
                        self.fail_locked(&mut k, "failed to invalidate code on signal delivery".into());
                    }
                }
                self.resume(&mut k, space_id, pid, revoked);
                match delivery {
                    Delivery::Terminate(sig) => break self.exit_group(&mut k, tgid, i32::from(sig)),
                    Delivery::Stop if blocked => unsafe { (*cpu).pc -= 4; },
                    _ => (),
                }
            }
            blocked = false;
            if let Some(status) = k.exit_status(tgid, pid) { break status; }
            if k.threads[&pid].signals.stopped() { k = self.wait_lock(k); continue; }

            assert!(k.spaces[space_id].leases.take(pid));
            k.threads.get_mut(&pid).unwrap().running = Some(Lease(cpu));
            let timer_sample = k.procs[&tgid].timers.cpu_active().then(crate::host::thread_cpu_ns).flatten();
            // Faults that need no stop are handled under the address space's
            // own lock, without leaving the lease (task/fastfault.rs).
            let fast = (self.fast.on && counted.is_none()).then(|| k.spaces[space_id].mm.clone());
            drop(k);
            let mut pending = None;
            let event = loop {
                let event = {
                    let _phase = profile::scope(profile::CODE);
                    unsafe {
                        if let Some(trace) = &mut counted { trace.run(cpu) }
                        else if self.profiler.is_some() { xl::xl_run_profile(cpu, profile::translation) }
                        else { xl::xl_run(cpu) }
                    }
                };
                let (true, Some(mm)) = (event == xl::FAULT, &fast) else { break event };
                let how = self.fast.fault(mm, cpu);
                if let Some(p) = &self.profiler { p.fast_fault(match how { Fast::Done => 0, Fast::Locked => 1, Fast::Flush(_) => 2 }); }
                match how {
                    Fast::Done => continue,
                    Fast::Locked => break event,
                    Fast::Flush(change) => { pending = Some(change); break event; }
                }
            };
            let elapsed_cpu = timer_sample.and_then(|start| crate::host::thread_cpu_ns().map(|end| end.saturating_sub(start)));
            k = self.lock_at(|| match event {
                // No other worker can change the returned register/fault
                // fields until this worker relinquishes its run lease.
                xl::SYSCALL => Caller::Syscall(unsafe { (*cpu).x[8] }),
                xl::FAULT => Caller::Fault(unsafe { (*cpu).fault_access }),
                xl::CODE_WRITABLE => Caller::CodePrepare,
                xl::POLL => Caller::Poll,
                _ => Caller::OtherExit,
            });
            if let Some(trace) = &mut counted { trace.attribute(&k.spaces[space_id].mm.lock()); }
            k.threads.get_mut(&pid).unwrap().running = None;
            if let Some(ns) = elapsed_cpu { k.charge_timers(tgid, ns); }
            if k.spaces[space_id].leases.leave(pid) { self.wake.notify_shared(); } // the stopper drains there
            k = self.await_resume(k, space_id);
            if let Some(status) = k.exit_status(tgid, pid) { break status; }
            if event == xl::SYSCALL {
                let nr = unsafe { (*cpu).x[8] };
                let args: [u64; 6] = unsafe { (&(*cpu).x)[..6].try_into().unwrap() };
                let poll = abi::has_fact(nr, abi::fact::MASKED_WAIT);
                if poll {
                    let mask = crate::syscall::poll_mask(&mut k.spaces[space_id].mm.lock(), nr, args);
                    match mask {
                        Ok(Some(mask)) => k.threads.get_mut(&pid).unwrap().signals.begin_wait_mask(mask),
                        Ok(None) => {},
                        Err(e) => { unsafe { (*cpu).x[0] = e.ret() as u64; } continue 'run; }
                    }
                    k.take_process_signals(tgid, pid);
                }
                let retryable = process::retryable_copy_out(nr);
                // A file read does its host I/O without the kernel lock
                // (syscall::ReadPlan); the first attempt below uses the bytes.
                let mut prefetch = None;
                if matches!(nr, abi::SYS_READ | abi::PREAD64)
                    && let Some(plan) = k.procs[&tgid].syscalls.plan_read(&k.files, &k.fs, nr, args) {
                    drop(k);
                    prefetch = plan.read();
                    k = self.lock_at(|| Caller::Syscall(nr));
                }
                let mut stopped_for_copy = false;
                let mut interrupted_poll = false;
                let mut woken = false;
                loop {
                    let revoked;
                    k = self.await_resume(k, space_id);
                    if let Some(status) = k.exit_status(tgid, pid) { break 'run status; }
                    let direct = retryable && !stopped_for_copy && k.spaces[space_id].cpus.len() > 1;
                    (k, revoked) = if !direct && (retryable || process::may_change_mm(&k.spaces[space_id].mm.lock(), nr, args)) {
                        self.revoke(k, space_id, pid, profile::stops::Cause::Syscall(nr))
                    } else { (k, None) };
                    if let Some(status) = k.exit_status(tgid, pid) {
                        self.resume(&mut k, space_id, pid, revoked);
                        break 'run status;
                    }
                    let outcome = {
                        let _phase = profile::scope(profile::SYSCALL + nr.min(512) as usize);
                        if direct { k.spaces[space_id].mm.lock().set_try_copy_out(true); }
                        let _ = k.files.blocked_pipe(); // only this attempt may name the pipe it blocks on
                        k.files.prefetch = prefetch.take();
                        let outcome = self.syscall(&mut k, pid, &mut task, nr, args);
                        k.files.prefetch = None;
                        if direct { k.spaces[space_id].mm.lock().set_try_copy_out(false); }
                        outcome
                    };
                    if matches!(outcome, Call::Io(Outcome::RetryStopped)) {
                        assert!(direct && revoked.is_none());
                        stopped_for_copy = true;
                        continue;
                    }
                    stopped_for_copy = false;
                    if let Call::Io(Outcome::Return(_, change)) = outcome
                        && k.spaces[space_id].flush(change, self.config.dual, self.regprof, profile::stops::Cause::Syscall(nr)).is_err() {
                        self.fail_locked(&mut k, "failed to invalidate code after syscall".into());
                    }
                    self.resume(&mut k, space_id, pid, revoked);
                    if let Some(status) = k.exit_status(tgid, pid) { break 'run status; }
                    if self.trace { trace(pid, nr, args, &outcome); }
                    if let Some(p) = &self.profiler {
                        let parks = matches!(outcome, Call::Io(Outcome::Until(_) | Outcome::Block | Outcome::BlockUnlocked)) && !k.signal_ready(pid);
                        p.attempt(nr, parks, woken);
                        woken = parks;
                    }
                    // A wait that few events can end parks narrow, and the events
                    // that name their targets skip it (docs/kernel-lock.md §1):
                    // a child, a signal or the deadline; a futex wake naming this
                    // task; or the one pipe a blocking read or write waits for.
                    let blocked_pipe = k.files.blocked_pipe();
                    let narrow = if abi::has_fact(nr, abi::fact::NARROW_WAIT) { Some(None) }
                        else if abi::has_fact(nr, abi::fact::PIPE_WAIT) { blocked_pipe.map(Some) }
                        else { None };
                    match outcome {
                        Call::Io(Outcome::Until(at)) => {
                            if !k.signal_ready(pid) {
                                k = match narrow {
                                    Some(pipe) => self.park(k, pid, pipe, &parker, Some(at)),
                                    None => self.wait_until(k, at),
                                };
                            }
                        }
                        Call::Io(Outcome::Block | Outcome::BlockUnlocked) => {
                            if matches!(outcome, Call::Io(Outcome::BlockUnlocked)) { self.wake.notify_files(); }
                            if !k.signal_ready(pid) {
                                k = match narrow {
                                    Some(pipe) => self.park(k, pid, pipe, &parker, None),
                                    None => self.wait_lock(k),
                                };
                            }
                        }
                        Call::Io(Outcome::HostWait(wait)) => {
                            if !k.signal_ready(pid) {
                                let wake = match WakeFd::new() {
                                    Ok(wake) => Arc::new(wake),
                                    Err(e) => { unsafe { (*cpu).x[0] = e.ret() as u64; } break; }
                                };
                                k.threads.get_mut(&pid).unwrap().host_wait = Some(wake.clone());
                                drop(k);
                                let result = { let _phase = profile::park(); wait.wait(&wake) };
                                k = self.lock_at(|| Caller::HostWait);
                                k.threads.get_mut(&pid).unwrap().host_wait = None;
                                if let Err(e) = result { unsafe { (*cpu).x[0] = e.ret() as u64; } break; }
                            }
                        }
                        Call::Io(Outcome::Return(v, _)) => {
                            unsafe { (*cpu).x[0] = v as u64; }
                            let (descriptors, pipe) = k.files.pipe_wake();
                            // Of fcntl only a record lock can let another task continue
                            // (a resized pipe sets `descriptors` itself).
                            let lock = nr == abi::FLOCK || nr == abi::FCNTL && matches!(args[1] as u32, abi::F_SETLK | abi::F_SETLKW);
                            if descriptors || lock || v >= 0 && matches!(nr, abi::CLOSE | abi::DUP3) {
                                self.wake.notify_files();
                            } else if let Some(pipe) = pipe {
                                self.wake.notify_pipe(pipe);
                            }
                            break;
                        }
                        Call::Vfork(child) => {
                            while k.exit_status(tgid, pid).is_none() && k.procs.get(&child).is_some_and(|p| p.vfork_parent.is_some()) {
                                k = self.wait_lock(k);
                            }
                            if let Some(status) = k.exit_status(tgid, pid) { break 'run status; }
                            unsafe { (*cpu).x[0] = u64::from(child); }
                            break;
                        }
                        Call::Io(Outcome::Exit(code)) => break 'run self.exit_group(&mut k, tgid, i32::from(code) << 8),
                        Call::ThreadExit(code) => break 'run i32::from(code) << 8,
                        Call::Io(Outcome::Sigpipe) => {
                            unsafe { (*cpu).x[0] = abi::EPIPE.ret() as u64; }
                            k.post_thread(pid, Event::simple(signal::SIGPIPE));
                            break;
                        }
                        Call::Io(Outcome::RetryStopped) => unreachable!("the attempt was repeated above"),
                        Call::Io(Outcome::Unsupported) => {
                            if k.log.len() < 64 * 1024 {
                                let _ = writeln!(k.log, "ENOSYS nr={nr} pc={:#x}", unsafe { (*cpu).pc - 4 });
                            }
                            unsafe { (*cpu).x[0] = abi::ENOSYS.ret() as u64; }
                            break;
                        }
                        Call::Gone => break,
                        Call::Killed(sig) => break 'run self.exit_group(&mut k, tgid, i32::from(sig)),
                    }
                    if k.exit_status(tgid, pid).is_some() || k.signal_ready(pid) {
                        if poll {
                            // Linux never restarts these waits from a signal handler,
                            // even for SA_RESTART. Delivery saves the pre-wait mask.
                            unsafe { (*cpu).x[0] = abi::EINTR.ret() as u64; }
                            interrupted_poll = true;
                        } else { blocked = true; }
                        break;
                    }
                }
                if poll && !interrupted_poll { k.threads.get_mut(&pid).unwrap().signals.end_wait_mask(); }
                if nr == abi::FUTEX { k.futexes.remove(pid); }
                task.deadline = None;
                if let Some(w) = task.fifo_wait.take() { k.files.abandon_fifo_wait(w); }
            } else if let Some(change) = pending {
                // A fast fault changed what other runners may have cached: flush under a stop.
                let revoked;
                (k, revoked) = self.revoke(k, space_id, pid, profile::stops::Cause::WriteFault);
                if k.spaces[space_id].flush(change, self.config.dual, self.regprof, profile::stops::Cause::WriteFault).is_err() {
                    self.fail_locked(&mut k, "failed to invalidate code after a page fault".into());
                }
                self.resume(&mut k, space_id, pid, revoked);
            } else {
                let needs_stop = match event {
                    xl::CODE_WRITABLE | xl::CACHE_FULL => true,
                    xl::FAULT => {
                        let regs = unsafe { &*cpu };
                        k.spaces[space_id].mm.lock().fault_needs_stop(regs.fault_addr, regs.fault_access as u8)
                    }
                    _ => false,
                };
                let revoked;
                (k, revoked) = if needs_stop {
                    use profile::stops::Cause;
                    let cause = match event { xl::CODE_WRITABLE => Cause::CodePrepare, xl::CACHE_FULL => Cause::CacheFull, _ => Cause::WriteFault };
                    self.revoke(k, space_id, pid, cause)
                } else { (k, None) };
                let _phase = profile::scope(if matches!(event, xl::FAULT | xl::CODE_WRITABLE) { profile::FAULT } else { profile::OTHER });
                let code_bit = self.profiler.as_ref().and_then(|profiler| {
                    let write = event == xl::FAULT && {
                        let regs = unsafe { &*cpu };
                        k.spaces[space_id].mm.lock().code_write_fault(regs.fault_addr, regs.fault_access as u8)
                    };
                    (write || event == xl::CODE_WRITABLE).then_some((profiler, write))
                });
                self.translator_exit(&mut k, pid, &mut task, event);
                if let Some((profiler, write)) = code_bit { profiler.code_bit(write, revoked.as_ref().map(space::Stop::times)); }
                self.resume(&mut k, space_id, pid, revoked);
            }
        };
        k.relabel(Caller::TaskExit); // the hold that ends a task is its own row in the profile
        if let Some(w) = task.fifo_wait.take() { k.files.abandon_fifo_wait(w); }
        if task.clear_child_tid != 0 && !k.stopping && !k.threads[&pid].dying {
            let space = task.image.mm;
            k = self.await_resume(k, space);
            if !k.stopping {
                let revoked;
                (k, revoked) = self.revoke(k, space, pid, profile::stops::Cause::ClearTid);
                self.clear_tid(&mut k, &task);
                self.resume(&mut k, space, pid, revoked);
            }
        }
        if let (Some(start), Some(clock)) = (cpu_start, clock) && let Some(end) = crate::host::thread_cpu_ns() {
            clock.store(end.saturating_sub(start), Relaxed);
        }
        drop(counted);
        // A1 and A2 of docs/kernel-lock.md: the address space of the last task
        // in it is dropped, and its arena counted and snapshotted, with the
        // lock released; the exit is published after that.
        let mut unused_arena = None;
        if let Some(exited) = self.finish_space(&mut k, pid, &task) {
            drop(k);
            let released = exited.release(self, &task);
            k = self.lock_at(|| Caller::TaskExit);
            unused_arena = released.publish(&mut k, &task);
        }
        drop(task);
        k.bank_cpu(pid);
        self.finish(&mut k, pid, status);
        self.discard_failed_files(&mut k);
        let log = if self.trace || self.log_fd.lock().unwrap().is_some() {
            if self.trace { Vec::new() } else { std::mem::take(&mut k.log) }
        } else { Vec::new() };
        drop(k);
        drop(unused_arena);
        self.write_log(&log);
    }
}

fn absolute_exe(fs: &Vfs, cwd: Option<&crate::fs::DirPath>, path: &[u8]) -> Vec<u8> {
    if let Ok(resolved) = fs.executable_path(cwd, path) { return resolved; }
    if path.starts_with(b"/") { return path.to_vec(); }
    let Ok(mut base) = fs.cwd(cwd) else { return path.to_vec(); };
    if base.len() > 1 { base.push(b'/'); }
    base.extend(path);
    base
}

use process::{Call, trace};
use fastfault::Fast;
