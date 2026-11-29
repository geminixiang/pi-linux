//! The worker's loop: one host thread runs one guest task until the task ends.
//!
//! Each pass waits out any stop of the address space, delivers the signals that are ready,
//! runs translated code under the run lease, and serves what made the code leave: a system
//! call, a fast fault's flush, or another exit of the translator. Every phase takes the
//! kernel lock (`Held`) and gives it back; a phase that ends the task returns its status
//! with it (`Step`), and `finish_task` tears the task down.
#![allow(clippy::undocumented_unsafe_blocks, reason = "the hot loop, left for its own change: \
    every block here reads or writes the task's registers on its own worker (`Task::state`), \
    or runs them under the run lease")]
use super::held::Held;
use super::space::SpaceId;
use super::*;
use profile::lock::Caller;
use std::ops::ControlFlow::{self, Break, Continue};

/// What one worker carries from phase to phase.
struct Run<'a> {
    pid: u32,
    tgid: u32,
    task: Task,
    /// The task's registers, in `task.state`. Code outside a run lease reads and writes them
    /// only while this worker holds no lease, so no other thread does (`Lease`).
    cpu: *mut xl::Cpu,
    /// Block counts (`PL_XLAT_PROFILE`); a counted task takes no fast faults.
    counted: Option<profile::xlat::Worker<'a>>,
    /// A signal cut the last system call short: a stop delivered now restarts it.
    blocked: bool,
    parker: Arc<Condvar>,
    /// The process's exit and CPU time, for its first thread only.
    completion: Option<Arc<Completion>>,
    cpu_start: Option<u64>,
}

/// The kernel after a phase, and whether the task goes on or ends with a status.
type Step<'a> = ControlFlow<(Held<'a>, i32), Held<'a>>;

/// What a system call's result leaves for its task.
enum Disposition {
    /// It waited for an event: attempt it again, unless a signal or an exit came first.
    Again,
    /// It is finished: back to translated code.
    Done,
    /// The task ends with this status.
    End(i32),
}

impl Instance {
    pub(super) fn run_task(self: &Arc<Self>, pid: u32) {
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
        let (mut k, mut run) = self.start_task(pid);
        let (k, status) = loop {
            let space_id = run.task.image.mm;
            if self.profiler.is_some() { profile::set_space(space_id.0); }
            k = self.await_resume(k, space_id);
            if let Some(status) = k.exit_status(run.tgid, run.pid) { break (k, status); }
            k = match self.deliver_signals(k, &mut run, space_id) { Continue(k) => k, Break(end) => break end };
            if let Some(status) = k.exit_status(run.tgid, run.pid) { break (k, status); }
            if k.threads[&run.pid].signals.stopped() { k = self.wait_lock(k); continue; }
            let (event, pending);
            (k, event, pending) = self.run_translated(k, &mut run, space_id);
            k = self.await_resume(k, space_id);
            if let Some(status) = k.exit_status(run.tgid, run.pid) { break (k, status); }
            k = if event == xl::SYSCALL {
                match self.serve_syscall(k, &mut run, space_id) { Continue(k) => k, Break(end) => break end }
            } else if let Some(change) = pending {
                self.flush_fast_fault(k, run.pid, space_id, change)
            } else {
                self.serve_translator_exit(k, &mut run, space_id, event)
            };
        };
        self.finish_task(k, run, status);
    }

    /// Take the task this worker was started for from its thread.
    fn start_task(&self, pid: u32) -> (Held<'_>, Run<'_>) {
        let mut k = self.lock_at(|| Caller::WorkerStart);
        let thread = k.threads.get_mut(&pid).unwrap();
        let tgid = thread.pid;
        let counted = self.xlat_trace.as_ref().map(|t| t.worker(tgid));
        let task = thread.starting.take().unwrap();
        thread.cpu = crate::host::CpuClock::current();
        let cpu = task.state.cpu.as_ptr();
        let completion = (pid == tgid).then(|| k.procs[&tgid].completion.clone()).flatten();
        let cpu_start = completion.as_ref().and_then(|c| c.cpu_ns.as_ref()).and_then(|_| crate::host::thread_cpu_ns());
        let parker = Arc::new(Condvar::new());
        (k, Run { pid, tgid, task, cpu, counted, blocked: false, parker, completion, cpu_start })
    }

    /// Deliver the signals ready for this task. A handler's frame is written by a direct
    /// copy-out while other runners share the space, and under a stop when that fails.
    fn deliver_signals<'a>(&'a self, mut k: Held<'a>, run: &mut Run<'a>, space_id: SpaceId) -> Step<'a> {
        let (pid, tgid, cpu) = (run.pid, run.tgid, run.cpu);
        k.take_process_signals(tgid, pid);
        if k.signal_ready(pid) {
            let mut revoked = None;
            let mut direct = k.spaces[space_id].cpus.len() > 1;
            let delivery = loop {
                let Kernel { procs, threads, spaces, .. } = &mut *k;
                let mut mm = spaces[space_id].mm.lock();
                mm.set_try_copy_out(direct);
                let delivery = threads.get_mut(&pid).unwrap().signals.deliver(&mut procs.get_mut(&tgid).unwrap().actions, &mut mm, unsafe { &mut *cpu }, run.blocked);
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
                Delivery::Terminate(sig) => {
                    let status = self.exit_group(&mut k, tgid, i32::from(sig));
                    return Break((k, status));
                }
                Delivery::Stop if run.blocked => unsafe { (*cpu).pc -= 4; },
                _ => (),
            }
        }
        run.blocked = false;
        Continue(k)
    }

    /// Run translated code under the run lease until it leaves for the kernel. Faults that
    /// need no stop are handled under the address space's own lock, without leaving the lease
    /// (task/fastfault.rs); the last of them may return a change to flush under a stop.
    fn run_translated<'a>(&'a self, mut k: Held<'a>, run: &mut Run<'a>, space_id: SpaceId) -> (Held<'a>, i32, Option<Change>) {
        let (pid, tgid, cpu) = (run.pid, run.tgid, run.cpu);
        assert!(k.spaces[space_id].leases.take(pid));
        k.threads.get_mut(&pid).unwrap().running = Some(Lease(cpu));
        let timer_sample = k.procs[&tgid].timers.cpu_active().then(crate::host::thread_cpu_ns).flatten();
        let fast = (self.fast.on && run.counted.is_none()).then(|| k.spaces[space_id].mm.clone());
        drop(k);
        let mut pending = None;
        let event = loop {
            let event = {
                let _phase = profile::scope(profile::CODE);
                unsafe {
                    if let Some(trace) = &mut run.counted { trace.run(cpu) }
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
        if let Some(trace) = &mut run.counted { trace.attribute(&k.spaces[space_id].mm.lock()); }
        k.threads.get_mut(&pid).unwrap().running = None;
        if let Some(ns) = elapsed_cpu { k.charge_timers(tgid, ns); }
        if k.spaces[space_id].leases.leave(pid) { self.wake.notify_shared(); } // the stopper drains there
        (k, event, pending)
    }

    /// Serve the system call the task left for: a wait's signal mask, a file read's host I/O
    /// without the kernel lock (syscall::ReadPlan), then attempts until one is final (a direct
    /// copy-out first, then under a stop), each followed by what its result asks for
    /// (`dispose`).
    fn serve_syscall<'a>(self: &'a Arc<Self>, mut k: Held<'a>, run: &mut Run<'a>, space_id: SpaceId) -> Step<'a> {
        let (pid, tgid, cpu) = (run.pid, run.tgid, run.cpu);
        let nr = unsafe { (*cpu).x[8] };
        let args: [u64; 6] = unsafe { (&(*cpu).x)[..6].try_into().unwrap() };
        let poll = abi::has_fact(nr, abi::fact::MASKED_WAIT);
        if poll {
            let mask = crate::syscall::poll_mask(&mut k.spaces[space_id].mm.lock(), nr, args);
            match mask {
                Ok(Some(mask)) => k.threads.get_mut(&pid).unwrap().signals.begin_wait_mask(mask),
                Ok(None) => {},
                Err(e) => { unsafe { (*cpu).x[0] = e.ret() as u64; } return Continue(k); }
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
            if let Some(status) = k.exit_status(tgid, pid) { return Break((k, status)); }
            let direct = retryable && !stopped_for_copy && k.spaces[space_id].cpus.len() > 1;
            (k, revoked) = if !direct && (retryable || process::may_change_mm(&k.spaces[space_id].mm.lock(), nr, args)) {
                self.revoke(k, space_id, pid, profile::stops::Cause::Syscall(nr))
            } else { (k, None) };
            if let Some(status) = k.exit_status(tgid, pid) {
                self.resume(&mut k, space_id, pid, revoked);
                return Break((k, status));
            }
            let outcome = {
                let _phase = profile::scope(profile::SYSCALL + nr.min(512) as usize);
                if direct { k.spaces[space_id].mm.lock().set_try_copy_out(true); }
                let _ = k.files.blocked_pipe(); // only this attempt may name the pipe it blocks on
                k.files.prefetch = prefetch.take();
                let outcome = self.syscall(&mut k, pid, &mut run.task, nr, args);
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
            if let Some(status) = k.exit_status(tgid, pid) { return Break((k, status)); }
            if self.trace { trace(pid, nr, args, &outcome); }
            if let Some(p) = &self.profiler {
                let parks = matches!(outcome, Call::Io(Outcome::Until(_) | Outcome::Block | Outcome::BlockUnlocked)) && !k.signal_ready(pid);
                p.attempt(nr, parks, woken);
                woken = parks;
            }
            let disposition;
            (k, disposition) = self.dispose(k, run, nr, args, outcome);
            match disposition {
                Disposition::Again => {}
                Disposition::Done => break,
                Disposition::End(status) => return Break((k, status)),
            }
            if k.exit_status(tgid, pid).is_some() || k.signal_ready(pid) {
                if poll {
                    // Linux never restarts these waits from a signal handler,
                    // even for SA_RESTART. Delivery saves the pre-wait mask.
                    unsafe { (*cpu).x[0] = abi::EINTR.ret() as u64; }
                    interrupted_poll = true;
                } else { run.blocked = true; }
                break;
            }
        }
        if poll && !interrupted_poll { k.threads.get_mut(&pid).unwrap().signals.end_wait_mask(); }
        if nr == abi::FUTEX { k.futexes.remove(pid); }
        run.task.deadline = None;
        if let Some(w) = run.task.fifo_wait.take() { k.files.abandon_fifo_wait(w); }
        Continue(k)
    }

    /// Act on one attempt's result: park the task until what it waits for can have happened,
    /// or set its return value and wake the tasks the call may let continue.
    fn dispose<'a>(&'a self, mut k: Held<'a>, run: &Run<'a>, nr: u64, args: [u64; 6], outcome: Call) -> (Held<'a>, Disposition) {
        let (pid, tgid, cpu) = (run.pid, run.tgid, run.cpu);
        // A wait that few events can end parks narrow, and the events
        // that name their targets skip it (docs/kernel-lock.md §1):
        // a child, a signal or the deadline; a futex wake naming this
        // task; or the one pipe a blocking read or write waits for.
        let blocked_pipe = k.files.blocked_pipe();
        let narrow = if abi::has_fact(nr, abi::fact::NARROW_WAIT) { Some(None) }
            else if abi::has_fact(nr, abi::fact::PIPE_WAIT) { blocked_pipe.map(Some) }
            else { None };
        let disposition = match outcome {
            Call::Io(Outcome::Until(at)) => {
                if !k.signal_ready(pid) {
                    k = match narrow {
                        Some(pipe) => self.park(k, pid, pipe, &run.parker, Some(at)),
                        None => self.wait_until(k, at),
                    };
                }
                Disposition::Again
            }
            Call::Io(Outcome::Block | Outcome::BlockUnlocked) => {
                if matches!(outcome, Call::Io(Outcome::BlockUnlocked)) { self.wake.notify_files(); }
                if !k.signal_ready(pid) {
                    k = match narrow {
                        Some(pipe) => self.park(k, pid, pipe, &run.parker, None),
                        None => self.wait_lock(k),
                    };
                }
                Disposition::Again
            }
            Call::Io(Outcome::HostWait(wait)) => {
                if !k.signal_ready(pid) {
                    let wake = match WakeFd::new() {
                        Ok(wake) => Arc::new(wake),
                        Err(e) => { unsafe { (*cpu).x[0] = e.ret() as u64; } return (k, Disposition::Done); }
                    };
                    k.threads.get_mut(&pid).unwrap().host_wait = Some(wake.clone());
                    drop(k);
                    let result = { let _phase = profile::park(); wait.wait(&wake) };
                    k = self.lock_at(|| Caller::HostWait);
                    k.threads.get_mut(&pid).unwrap().host_wait = None;
                    if let Err(e) = result { unsafe { (*cpu).x[0] = e.ret() as u64; } return (k, Disposition::Done); }
                }
                Disposition::Again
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
                Disposition::Done
            }
            Call::Vfork(child) => {
                while k.exit_status(tgid, pid).is_none() && k.procs.get(&child).is_some_and(|p| p.vfork_parent.is_some()) {
                    k = self.wait_lock(k);
                }
                if let Some(status) = k.exit_status(tgid, pid) { return (k, Disposition::End(status)); }
                unsafe { (*cpu).x[0] = u64::from(child); }
                Disposition::Done
            }
            Call::Io(Outcome::Exit(code)) => Disposition::End(self.exit_group(&mut k, tgid, i32::from(code) << 8)),
            Call::ThreadExit(code) => Disposition::End(i32::from(code) << 8),
            Call::Io(Outcome::Sigpipe) => {
                unsafe { (*cpu).x[0] = abi::EPIPE.ret() as u64; }
                k.post_thread(pid, Event::simple(signal::SIGPIPE));
                Disposition::Done
            }
            Call::Io(Outcome::RetryStopped) => unreachable!("the attempt was repeated above"),
            Call::Io(Outcome::Unsupported) => {
                if k.log.len() < 64 * 1024 {
                    let _ = writeln!(k.log, "ENOSYS nr={nr} pc={:#x}", unsafe { (*cpu).pc - 4 });
                }
                unsafe { (*cpu).x[0] = abi::ENOSYS.ret() as u64; }
                Disposition::Done
            }
            Call::Gone => Disposition::Done,
            Call::Killed(sig) => Disposition::End(self.exit_group(&mut k, tgid, i32::from(sig))),
        };
        (k, disposition)
    }

    /// A fast fault changed what other runners may have cached: flush under a stop.
    fn flush_fast_fault<'a>(&'a self, k: Held<'a>, pid: u32, space_id: SpaceId, change: Change) -> Held<'a> {
        let (mut k, revoked) = self.revoke(k, space_id, pid, profile::stops::Cause::WriteFault);
        if k.spaces[space_id].flush(change, self.config.dual, self.regprof, profile::stops::Cause::WriteFault).is_err() {
            self.fail_locked(&mut k, "failed to invalidate code after a page fault".into());
        }
        self.resume(&mut k, space_id, pid, revoked);
        k
    }

    /// Any other exit of the translator: a fault, a code page to prepare, a full cache, a
    /// poll. It is served under a stop when it may change what other runners use.
    fn serve_translator_exit<'a>(&'a self, k: Held<'a>, run: &mut Run<'a>, space_id: SpaceId, event: i32) -> Held<'a> {
        let (pid, cpu) = (run.pid, run.cpu);
        let needs_stop = match event {
            xl::CODE_WRITABLE | xl::CACHE_FULL => true,
            xl::FAULT => {
                let regs = unsafe { &*cpu };
                k.spaces[space_id].mm.lock().fault_needs_stop(regs.fault_addr, regs.fault_access as u8)
            }
            _ => false,
        };
        let (mut k, revoked) = if needs_stop {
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
        self.translator_exit(&mut k, pid, &mut run.task, event);
        if let Some((profiler, write)) = code_bit { profiler.code_bit(write, revoked.as_ref().map(space::Stop::times)); }
        self.resume(&mut k, space_id, pid, revoked);
        k
    }

    /// End the task: clear its child-tid word, record its CPU time, release its address space
    /// when it was the last task in it, and publish the exit.
    fn finish_task<'a>(&'a self, mut k: Held<'a>, run: Run<'a>, status: i32) {
        let Run { pid, mut task, counted, completion, cpu_start, .. } = run;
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
        let clock = completion.as_ref().and_then(|c| c.cpu_ns.as_ref());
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
