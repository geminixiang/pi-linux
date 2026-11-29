use super::*;
use crate::abi::*;
use crate::mm::{Fault, Mm};

pub(super) enum Call {
    Io(Outcome),
    Gone,
    Vfork(u32),
    Killed(u8),
    ThreadExit(u8),
}

pub(super) fn ret(v: i64) -> Call { Call::Io(Outcome::Return(v, Change::default())) }
/// A call that failed: its errno in x0, or the retry that the task loop performs.
pub(super) fn fail(e: impl Into<Fail>) -> Call {
    match e.into() {
        Fail::Errno(errno) => ret(errno.ret()),
        Fail::RetryStopped => Call::Io(Outcome::RetryStopped),
    }
}
fn result(r: Result<Change, impl Into<Fail>>) -> Call {
    match r { Ok(change) => Call::Io(Outcome::Return(0, change)), Err(e) => fail(e) }
}

// Retry only audited handlers: validate all outputs before committing any
// guest bytes or consuming an irreversible result. Inherited host stdio
// preserves bytes already read for the retry.
pub(super) fn retryable_copy_out(nr: u64) -> bool { has_fact(nr, fact::COPY_OUT) }

pub(super) fn may_change_mm(mm: &Mm, nr: u64, args: [u64; 6]) -> bool {
    match nr {
        CLONE => args[0] & !0xff != 0x4100, // vfork only attaches another CPU
        // Guest-buffer writes can break COW or invalidate translated code,
        // regardless of whether the syscall itself is a VM operation.
        // The kernel lock protects VMA inspection through the syscall. An
        // additive change must not narrow a PTE or detach a shared code arena.
        MMAP => !mm.mmap_preserves_access(args[0], args[1], args[2] as u8, args[3] as u32 & MAP_FIXED != 0),
        MPROTECT => !mm.mprotect_preserves_access(args[0], args[1], args[2] as u8),
        BRK => !mm.brk_preserves_access(args[0]),
        MUNMAP | MADVISE | MREMAP | EXECVE => true,
        MEMBARRIER => control::is_barrier(args),
        _ => false,
    }
}

impl Instance {
    pub(super) fn syscall(self: &Arc<Self>, k: &mut Kernel, pid: u32, task: &mut Task, nr: u64, a: [u64; 6]) -> Call {
        let tgid = k.threads[&pid].pid;
        match nr {
            GETPID => ret(i64::from(tgid)),
            GETTID => ret(i64::from(k.threads[&pid].visible_tid)),
            PRLIMIT64 | GETRLIMIT | SETRLIMIT => {
                let (target, resource, new, old) = match nr {
                    PRLIMIT64 => (if a[0] as u32 == 0 { tgid } else { a[0] as u32 }, a[1], a[2], a[3]),
                    GETRLIMIT => (tgid, a[0], 0, a[1]),
                    _ => (tgid, a[0], a[1], 0),
                };
                if nr != PRLIMIT64 && a[1] == 0 { return fail(EFAULT); }
                let owner = k.lookup_tid(target).map_or(target, |tid| k.threads[&tid].pid);
                let Some(target) = k.procs.get_mut(&owner) else { return fail(ESRCH); };
                result(target.syscalls.limits.update(&mut k.spaces[task.image.mm].mm.lock(), resource, new, old))
            }
            PRCTL => match Self::prctl(k, pid, task.image.mm, a) { Ok((v, change)) => Call::Io(Outcome::Return(v, change)), Err(e) => fail(e) },
            SCHED_GETSCHEDULER | SCHED_GETPARAM => {
                if (a[0] as i32) < 0 { return fail(EINVAL); }
                if a[0] as u32 != 0 && k.lookup_tid(a[0] as u32).is_none() { return fail(ESRCH); }
                // Guest tasks use SCHED_OTHER, with no real-time priority.
                if nr == SCHED_GETSCHEDULER { ret(0) }
                else { result(k.spaces[task.image.mm].mm.lock().copy_out(a[1], &0i32.to_le_bytes())) }
            }
            SCHED_GETAFFINITY | SCHED_SETAFFINITY => match self.affinity(k, pid, task.image.mm, nr, a) {
                Ok((n, change)) => Call::Io(Outcome::Return(n, change)), Err(e) => fail(e),
            },
            SYSINFO => result(Self::sysinfo(k, task.image.mm, a[0])),
            GETPRIORITY | SETPRIORITY => ret(Self::priority(k, pid, nr, a).unwrap_or_else(Errno::ret)),
            MEMBARRIER => ret(Self::membarrier(k, task.image.mm, a)),
            GETITIMER | SETITIMER => {
                let r = k.procs.get_mut(&tgid).unwrap().timers.call(&mut k.spaces[task.image.mm].mm.lock(), nr, a);
                if nr == SETITIMER && r.is_ok() { self.timer_wake.notify_one(); }
                result(r)
            }
            EXIT => Call::ThreadExit(a[0] as u8),
            TIMES | GETRUSAGE => match k.cpu_call(pid, task.image.mm, nr, a) { Ok((v, change)) => Call::Io(Outcome::Return(v, change)), Err(e) => fail(e) },
            CLOCK_GETTIME if a[0] == 2 || (a[0] as i32) < 0 => match k.cpu_call(pid, task.image.mm, nr, a) { Ok((v, change)) => Call::Io(Outcome::Return(v, change)), Err(e) => fail(e) },
            CLOCK_GETRES if (a[0] as i32) < 0 => match k.cpu_call(pid, task.image.mm, nr, a) { Ok((v, change)) => Call::Io(Outcome::Return(v, change)), Err(e) => fail(e) },
            // The guest may not set the host's clocks: Linux without CAP_SYS_TIME,
            // which refuses before it looks at the clock id.
            CLOCK_SETTIME => fail(EPERM),
            PIDFD_OPEN => ret(k.pidfd_open(tgid, a).unwrap_or_else(Errno::ret)),
            GETPPID => ret(i64::from(k.procs[&tgid].ppid)),
            GETPGID | GETSID | SETPGID | SETSID | KILL => {
                let n = k.groups(tgid, nr, a[0] as i32, a[1] as i32);
                if nr == KILL && n.is_ok() { self.wake.notify_all(); }
                ret(n.map_or_else(Errno::ret, i64::from))
            }
            SET_TID_ADDRESS => { task.clear_child_tid = a[0]; ret(i64::from(k.threads[&pid].visible_tid)) }
            CLONE if a[0] & clone::CLONE_THREAD != 0 => ret(self.clone_thread(k, pid, task, a).map_or_else(Errno::ret, i64::from)),
            CLONE => match self.fork(k, pid, task, a) {
                Ok((child, true)) => Call::Vfork(child),
                Ok((child, false)) => ret(i64::from(child)),
                Err(e) => fail(e),
            },
            FUTEX => {
                let (outcome, woke) = k.futexes.call(pid, task.image.mm, &mut k.spaces[task.image.mm].mm.lock(), a);
                if woke { self.wake.notify_tids(&k.futexes.take_notify()); }
                Call::Io(outcome)
            }
            WAIT4 | WAITID => {
                let before = k.procs.len();
                let call = if nr == WAIT4 { k.wait4(tgid, task.image.mm, a) } else { k.waitid(tgid, task.image.mm, a) };
                // The reaped child is gone for a sibling parked on it, too.
                if k.procs.len() < before { self.wake.notify_all(); }
                call
            }
            EXECVE => match self.exec(k, pid, task, a) {
                Ok(()) => Call::Gone,
                Err(e) => fail(e),
            },
            RT_SIGACTION => {
                let r = k.procs.get_mut(&tgid).unwrap().actions.action(&mut k.spaces[task.image.mm].mm.lock(), a);
                if r.is_ok() {
                    if a[1] != 0 { k.discard_ignored(tgid, a[0] as u8); k.update_proc(tgid); }
                    if k.procs[&tgid].actions.auto_reap() {
                        k.procs.retain(|_, child| child.ppid != tgid || child.zombie.is_none());
                        k.reap_proc_view();
                        // A sibling parked in wait4 may have no child left to wait for.
                        self.wake.notify_all();
                    }
                }
                result(r)
            }
            TGKILL | TKILL => {
                let (target, sig) = if nr == TGKILL { (a[1] as i32, a[2] as i32) } else { (a[0] as i32, a[1] as i32) };
                if target <= 0 || !(0..=64).contains(&sig) || nr == TGKILL && a[0] as i32 <= 0 { return fail(EINVAL); }
                let Some(target) = k.lookup_tid(target as u32) else { return fail(ESRCH); };
                if nr == TGKILL && k.threads[&target].pid != a[0] as u32 { return fail(ESRCH); }
                if sig != 0 { k.post_thread(target, Event::thread(sig as u8, tgid)); self.wake.notify_task(target); }
                ret(0)
            }
            SIGALTSTACK => {
                // SAFETY: the calling task's registers, on its worker, without a lease (`Task::state`).
                let sp = unsafe { (*task.state.cpu.as_ptr()).sp };
                result(k.threads.get_mut(&pid).unwrap().signals.sigaltstack(&mut k.spaces[task.image.mm].mm.lock(), sp, a[0], a[1]))
            }
            RT_SIGTIMEDWAIT => Self::sigtimedwait(k, tgid, pid, task.image.mm, &mut task.deadline, a),
            RT_SIGPROCMASK => result(k.threads.get_mut(&pid).unwrap().signals.procmask(&mut k.spaces[task.image.mm].mm.lock(), a)),
            RT_SIGRETURN => {
                let cpu = task.state.cpu.as_ptr();
                // SAFETY: as for SIGALTSTACK; the reference ends with the call.
                match k.threads.get_mut(&pid).unwrap().signals.sigreturn(&mut k.spaces[task.image.mm].mm.lock(), unsafe { &mut *cpu }) {
                    // SAFETY: as above.
                    Ok(()) => { unsafe { xl::xl_clear_exclusive(cpu); } Call::Gone }
                    Err(_) => Call::Killed(signal::SIGSEGV),
                }
            }
            _ => {
                if let Err(e) = k.maintain_store() { return fail(e); }
                k.fs.set_pid(tgid);
                let io = &mut k.procs.get_mut(&tgid).unwrap().syscalls;
                io.deadline = task.deadline.take();
                io.fifo_wait = task.fifo_wait.take();
                let mut r = io.call(&mut k.files, &mut k.spaces[task.image.mm].mm.lock(), &mut k.fs, nr, a);
                // A socket timeout bounds the whole call, across its retries.
                if let Outcome::HostWait(wait) = &mut r && let Some(timeout) = wait.2 {
                    let now = std::time::Instant::now();
                    let at = *io.deadline.get_or_insert(now + timeout);
                    if now >= at { r = Outcome::Return(EAGAIN.ret(), Change::default()); } else { wait.3 = Some(at); }
                }
                task.deadline = io.deadline.take();
                task.fifo_wait = io.fifo_wait.take();
                if matches!(r, Outcome::Return(v, _) if v >= 0) {
                    if nr == TIMERFD_SETTIME { self.timer_wake.notify_one(); }
                    if has_fact(nr, fact::CREDENTIALS) { k.update_proc(tgid); }
                    if has_fact(nr, fact::EPOLL_REFRESH) && k.files.has_pollers() {
                        let _ = k.files.refresh_epoll();
                        self.wake.notify_shared(); // epoll waiters park on the shared condition variable
                    }
                }
                k.fs.set_pid(0);
                Call::Io(r)
            }
        }
    }

    fn fork(self: &Arc<Self>, k: &mut Kernel, pid: u32, task: &mut Task, a: [u64; 6]) -> Result<(u32, bool), Errno> {
        let flags = a[0] & !0xff;
        let vfork = flags == 0x4100;
        if a[0] & 0xff != u64::from(signal::SIGCHLD) || (!vfork && (flags != 0 || a[1] != 0)) { return Err(EINVAL); }
        if !k.has_task_capacity(self.config.max_tasks) { return Err(EAGAIN); }
        let tgid = k.threads[&pid].pid;
        let (group, session) = (k.procs[&tgid].group, k.procs[&tgid].session);
        let child = k.next_pid;
        let next = child.checked_add(1).filter(|n| *n <= i32::MAX as u32).ok_or(EAGAIN)?;
        let state = Arc::new(xl::State::new(self.config.fault_guard)?);
        let parent_space = task.image.mm;
        let fork_mm = if vfork { None } else {
            let space = &mut k.spaces[parent_space];
            let share = !self.regprof;
            let arena = if share { space.arena.clone() } else { cache::fresh(self.config.dual, self.regprof, self.memory.as_ref(), self.xlat_trace.is_some())? };
            let mut mm = space.mm.lock().fork()?;
            // The parent lost W even if the host-thread allocation below fails.
            space.flush(Change::TLB, self.config.dual, self.regprof, profile::stops::Cause::Syscall(abi::CLONE))?;
            if share { space.mm.lock().share_code(true); mm.share_code(true); }
            Some((mm, arena))
        };
        // SAFETY: the calling task's registers (`Task::state`).
        let mut regs = unsafe { *task.state.cpu.as_ptr() };
        regs.x[0] = 0;
        if vfork && a[1] != 0 { regs.sp = a[1]; }
        let inst = self.clone();
        // The worker cannot take its initial Task until we release the lock.
        Self::worker(child)
            .spawn(move || inst.run_task(child)).map_err(|_| EAGAIN)?;
        let mut syscalls = k.procs[&tgid].syscalls.fork(&mut k.files);
        syscalls.pid = child;
        let mut image = task.image.clone();
        image.mm = fork_mm.map_or(parent_space, |(mm, arena)| k.spaces.insert(mm, arena));
        let child_task = Task { image, state, deadline: None, fifo_wait: None, clear_child_tid: 0 };
        if let Some(trace) = &self.memory { trace.record(format_args!("fork\t{child}\t{tgid}")); }
        k.spaces[child_task.image.mm].attach(child, child, &child_task.state, regs);
        let parent = &k.procs[&tgid];
        let mut p = Process::new(child, Family { ppid: tgid, group, session }, &child_task, parent.comm.clone(), syscalls, None);
        p.actions = parent.actions.clone();
        p.vfork_parent = vfork.then_some(pid);
        k.procs.insert(child, p);
        let parent = &k.threads[&pid];
        let mut thread = Thread::new(child, child, child_task, parent.signals.fork(false), parent.comm);
        thread.sched = parent.sched;
        k.threads.insert(child, thread);
        k.update_proc(child);
        k.next_pid = next;
        Ok((child, vfork))
    }

    fn exec(&self, k: &mut Kernel, pid: u32, task: &mut Task, a: [u64; 6]) -> Result<(), Errno> {
        use profile::Step;
        let prior = task.image.mm;
        let load = self.step(Step::ExecLoad);
        let mut guard = k.spaces[prior].mm.lock();
        let mm = &mut *guard;
        let path = syscall::user_path(mm, a[0])?;
        let comm = procview::command_name(&path);
        let mut left = (2 << 20) - (path.len() + 1);
        let argv = read_strings(mm, a[1], &mut left)?;
        let env = read_strings(mm, a[2], &mut left)?;
        let argv: Vec<_> = argv.iter().map(Vec::as_slice).collect();
        let env: Vec<_> = env.iter().map(Vec::as_slice).collect();
        let tgid = k.threads[&pid].pid;
        let io = &k.procs[&tgid].syscalls;
        let source = io.exec_source(&k.files, &k.fs, &path)?;
        let path = if io.proc_exe(&path) { &io.exe } else { &path };
        let mm = mm.empty_peer()?;
        drop(guard);
        let [uid, euid, _] = io.creds.uid;
        let [gid, egid, _] = io.creds.gid;
        let mut image = loader::load_in(mm, &k.fs, loader::Exec {
            cwd: io.cwd.as_ref(), path, argv: &argv, env: &env, interpreter: self.interpreter.as_deref(),
            opened: source, ids: [uid, euid, gid, egid], vvar: k.vdso.as_ref().map(|v| &v.mapping),
        })?;
        signal::map_trampoline(&mut image.mm)?;
        drop(load);
        let cache = self.step(Step::ExecCache);
        let saved = k.caches.take(&image);
        let space = &k.spaces[prior];
        let alone = space.exclusive_arena();
        let same = saved.is_none() && alone && cache::matches(&task.image, &image)
            // SAFETY: the caller's CPU, which alone uses the arena (`alone`) and is not running.
            && unsafe { xl::xl_cache_snapshot(task.state.cpu.as_ptr()) } != 0;
        let reuse = saved.is_some() || same;
        let arena = match saved {
            Some(arena) => arena,
            None if same => space.arena.clone(),
            None => cache::fresh(self.config.dual, self.regprof, self.memory.as_ref(), self.xlat_trace.is_some())?,
        };
        if alone { account(&mut k.stats, &mut k.regprof, &k.spaces[prior].arena, self.regprof); }
        if !same { k.caches.save(task, &k.spaces[prior]); }
        drop(cache);
        let switch = self.step(Step::ExecSwitch);
        // No guest-visible changes until the complete new image is viable.
        // The old mm is stopped. Retire the other tasks before publishing the
        // replacement image; their workers may still need to discard state.
        for &tid in &k.procs[&tgid].tids {
            if tid != pid { k.threads.get_mut(&tid).unwrap().dying = true; k.threads[&tid].kick(); }
        }
        task.image = image.map_mm(|mm| k.spaces.insert(mm, arena));
        let proc = k.procs.get_mut(&tgid).unwrap();
        proc.syscalls.close_on_exec(&mut k.files);
        (proc.syscalls.creds.undumpable, proc.syscalls.creds.keep_caps) = (false, false);
        task.clear_child_tid = 0;
        proc.syscalls.exe = absolute_exe(&k.fs, proc.syscalls.cwd.as_ref(), &task.image.path);
        proc.execed = true;
        proc.leader_exit = None;
        proc.comm = comm;
        proc.exe = proc.syscalls.exe.clone();
        proc.cmdline = task.image.cmdline.clone();
        proc.auxv = task.image.auxv.clone();
        proc.actions.exec();
        let thread = k.threads.get_mut(&pid).unwrap();
        thread.signals.exec();
        thread.visible_tid = tgid;
        thread.comm = control::name_bytes(&proc.comm);
        k.update_proc(tgid);
        let space = &mut k.spaces[task.image.mm];
        if let Some(trace) = &self.memory { trace.record(format_args!("image\t{tgid}\t{:?}", String::from_utf8_lossy(&task.image.path))); }
        space.attach(pid, tgid, &task.state, xl::Cpu { pc: task.image.pc, sp: task.image.sp, ..xl::Cpu::default() });
        drop(switch);
        if reuse { let _reuse = self.step(Step::ExecReuse); space.reuse(task); }
        { let _drop = self.step(Step::ExecDrop); k.spaces.remove_task(prior, pid); }
        k.procs.get_mut(&tgid).unwrap().vfork_parent = None;
        self.wake.notify_all();
        Ok(())
    }

    /// The first part of a task's exit. If the task was the last one in its
    /// address space, the space is returned for the caller to drop after the
    /// unlock (A1 of docs/kernel-lock.md), before `finish` publishes the exit:
    /// Linux too releases the mm before it notifies the parent.
    /// A task alone in its arena also has the arena's statistics and its
    /// snapshot for the idle cache taken after the unlock (A2): `Exited::release`.
    pub(super) fn finish_space(&self, k: &mut Kernel, tid: u32, task: &Task) -> Option<Exited> {
        k.futexes.remove(tid);
        let alone = k.failure.is_none() && k.spaces[task.image.mm].exclusive_arena();
        // After a failure the instance is going away: drop it here, as before.
        let space = k.spaces.remove_task(task.image.mm, tid).filter(|_| k.failure.is_none())?;
        Some(Exited { space, alone, snapshot: alone && !k.stopping })
    }

    pub(super) fn finish(&self, k: &mut Kernel, tid: u32, status: i32) {
        use profile::Step;
        let pid = k.threads[&tid].pid;
        if k.failure.is_some() {
            k.remove_failed_thread(tid);
            self.wake.notify_all();
            return;
        }
        let thread = k.threads.remove(&tid).unwrap();
        let process = k.procs.get_mut(&pid).unwrap();
        process.tids.remove(&tid);
        if thread.visible_tid == pid && !thread.dying { process.leader_exit = Some(status); }
        if !process.tids.is_empty() {
            k.update_proc(pid);
            self.wake.notify_all();
            return;
        }
        process.vfork_parent = None;
        if let Some(flag) = &process.exit_flag { flag.store(true, Relaxed); }
        { let _files = self.step(Step::ExitFiles); process.syscalls.close_all(&mut k.files); }
        k.procs.retain(|_, p| {
            if p.ppid != pid { return true; }
            p.ppid = REAPER_PID;
            p.zombie.is_none()
        });
        let proc = &k.procs[&pid];
        let status = proc.group_exit.or(proc.leader_exit).unwrap_or(status);
        if let Some(done) = &proc.completion { done.status.store(status, Relaxed); }
        let parent = proc.ppid;
        let keep = k.procs.get(&parent).is_some_and(|p| !p.tids.is_empty() && !p.actions.auto_reap());
        k.post_process(parent, Event::child(pid, status));
        if keep { k.procs.get_mut(&pid).unwrap().zombie = Some(status); }
        else { k.procs.remove(&pid); }
        k.update_proc(pid);
        k.reap_proc_view();
        self.wake.notify_all();
    }
}

/// An exited task's address space, out of `Spaces`, handled without the lock.
pub(super) struct Exited { space: space::Space, alone: bool, snapshot: bool }

/// What `Exited::release` leaves for the second hold of the exit.
pub(super) struct Released { stats: [u64; 2], regprof: [u64; 32], saved: Option<cache::Arena> }

impl Exited {
    pub(super) fn release(self, inst: &Instance, task: &Task) -> Released {
        use profile::Step;
        let mut done = Released { stats: [0; 2], regprof: [0; 32], saved: None };
        let space::Space { mm, arena, .. } = self.space;
        if self.alone {
            let _snapshot = inst.step(Step::ExitSnapshot);
            account(&mut done.stats, &mut done.regprof, &arena, inst.regprof);
            if self.snapshot && cache::snapshot(task, &arena) { done.saved = Some(arena); }
        }
        { let _drop = inst.step(Step::ExitDrop); drop(mm); }
        done
    }
}

impl Released {
    /// Under the lock again. An arena that is not kept is returned, to be
    /// dropped after the unlock.
    pub(super) fn publish(self, k: &mut Kernel, task: &Task) -> Option<cache::Arena> {
        for (total, n) in k.stats.iter_mut().zip(self.stats) { *total += n; }
        for (total, n) in k.regprof.iter_mut().zip(self.regprof) { *total += n; }
        let arena = self.saved?;
        if k.stopping || k.failure.is_some() { return Some(arena); }
        k.caches.insert(task, arena);
        None
    }
}

fn account(totals: &mut [u64; 2], reg_totals: &mut [u64; 32], cache: &cache::Arena, profile: bool) {
    let mut stats = [0; 2];
    // SAFETY: C writes two words to `stats`. The counters are words that runners on a shared
    // arena may advance meanwhile; a total read during that is approximate, not invalid.
    unsafe { xl::xl_cache_stats(cache.as_ptr(), stats.as_mut_ptr()); }
    for (total, n) in totals.iter_mut().zip(stats) { *total += n; }
    if profile {
        let mut regs = [0; 32];
        // SAFETY: C writes 32 words to `regs`, read as for the stats.
        unsafe { xl::xl_regprof(cache.as_ptr(), regs.as_mut_ptr()); }
        for (total, n) in reg_totals.iter_mut().zip(regs) { *total += n; }
    }
}

impl Kernel {
    pub(super) fn has_task_capacity(&self, max: u32) -> bool {
        self.threads.len() + self.procs.values().filter(|p| p.zombie.is_some()).count() < max as usize
    }

    pub(super) fn remove_failed_thread(&mut self, tid: u32) {
        if let Some(thread) = self.threads.remove(&tid) {
            let proc = self.procs.get_mut(&thread.pid).unwrap();
            proc.tids.remove(&tid);
            if proc.tids.is_empty() { self.procs.remove(&thread.pid); }
            self.update_proc(thread.pid);
        }
    }

    pub(super) fn lookup_tid(&self, visible: u32) -> Option<u32> {
        if self.threads.get(&visible).is_some_and(|t| t.visible_tid == visible && !t.dying) { return Some(visible); }
        self.procs.get(&visible)?.tids.iter().copied().find(|tid| {
            let thread = &self.threads[tid];
            thread.visible_tid == visible && !thread.dying
        })
    }

    pub(super) fn signal_ready(&self, tid: u32) -> bool {
        let t = &self.threads[&tid];
        t.signals.ready(&self.procs[&t.pid].actions)
    }

    pub(super) fn post_thread(&mut self, tid: u32, event: Event) {
        let t = self.threads.get_mut(&tid).unwrap();
        let actions = &self.procs[&t.pid].actions;
        let stopped = t.signals.stopped();
        t.signals.post(actions, event);
        if t.signals.ready(actions) || stopped && !t.signals.stopped() { t.kick(); }
    }

    pub(super) fn post_process(&mut self, pid: u32, event: Event) {
        let Some(p) = self.procs.get_mut(&pid) else { return; };
        if event.signo == signal::SIGCONT {
            for tid in &p.tids {
                let t = self.threads.get_mut(tid).unwrap();
                t.signals.continue_();
                t.kick();
            }
        }
        if p.tids.is_empty() { return; }
        if let Some(&tid) = p.tids.iter().find(|tid| !self.threads[tid].dying && !self.threads[tid].signals.blocks(event)) {
            self.post_thread(tid, event);
        } else if event.signo >= 32 || !p.pending.iter().any(|e| e.signo == event.signo) {
            p.pending.push_back(event);
        }
    }

    pub(super) fn take_process_signals(&mut self, pid: u32, tid: u32) {
        let p = self.procs.get_mut(&pid).unwrap();
        let task = &mut self.threads.get_mut(&tid).unwrap().signals;
        p.pending.retain(|&e| {
            if task.blocks(e) { true } else { task.post(&p.actions, e); false }
        });
    }

    fn discard_ignored(&mut self, pid: u32, signo: u8) {
        let p = self.procs.get_mut(&pid).unwrap();
        if !p.actions.ignored(signo) { return; }
        p.pending.retain(|e| e.signo != signo);
        for tid in &p.tids { self.threads.get_mut(tid).unwrap().signals.discard_ignored(&p.actions, Event::simple(signo)); }
    }

    fn wait4(&mut self, pid: u32, space: space::SpaceId, [selector, status, flags, usage, ..]: [u64; 6]) -> Call {
        let selector = selector as i32;
        const WNOHANG: u32 = 1;
        if (flags as u32) & !(WNOHANG | 2 | 8) != 0 { return fail(EINVAL); }
        let group = self.procs[&pid].group;
        let mut live = false;
        let mut zombie = None;
        for (&id, child) in &self.procs {
            let matches = match selector {
                -1 => true,
                0 => child.group == group,
                ..=-2 => child.group == selector.unsigned_abs(),
                _ => id == selector as u32,
            };
            if child.ppid != pid || !matches { continue; }
            if let Some(code) = child.zombie { zombie = Some((id, code)); break; }
            live = true;
        }
        let Some((child, code)) = zombie else {
            return if !live { fail(ECHILD) }
                else if flags as u32 & WNOHANG != 0 { ret(0) }
                else { Call::Io(Outcome::Block) };
        };
        let status_bytes = code.to_le_bytes();
        let usage_bytes = self.child_usage(child);
        let outputs = [(status, status_bytes.as_slice()), (usage, usage_bytes.as_slice())];
        let mut mm = self.spaces[space].mm.lock();
        for (addr, data) in outputs.into_iter().filter(|(addr, _)| *addr != 0) {
            if let Err(e) = mm.check_copy_out(addr, data.len()) { return fail(e); }
        }
        let mut change = Change::default();
        for (addr, data) in outputs {
            if addr == 0 { continue; }
            match mm.copy_out(addr, data) {
                Ok(next) => change.merge(next),
                Err(Fail::Errno(e)) => return Call::Io(Outcome::Return(e.ret(), change)),
                // Each output passed check_copy_out above, so no retry starts here.
                Err(Fail::RetryStopped) => return Call::Io(Outcome::RetryStopped),
            }
        }
        drop(mm);
        self.reap_cpu(pid, child);
        self.procs.remove(&child);
        self.update_proc(child);
        Call::Io(Outcome::Return(i64::from(child), change))
    }
}

impl Kernel {
    /// waitid for exits only: P_ALL, P_PID, P_PGID; WNOHANG and WNOWAIT. Stops
    /// and continues are never reported, as by wait4.
    fn waitid(&mut self, pid: u32, space: space::SpaceId, [idtype, id, info, options, usage, _]: [u64; 6]) -> Call {
        const WNOHANG: u32 = 1;
        const WEXITED: u32 = 4;
        const WNOWAIT: u32 = 0x100_0000;
        let options = options as u32;
        if options & !(WNOHANG | 2 | WEXITED | 8 | WNOWAIT | 0xe000_0000) != 0 || options & (2 | WEXITED | 8) == 0 || idtype > 2 {
            return fail(EINVAL);
        }
        let group = id as u32;
        let mut live = false;
        let mut zombie = None;
        for (&child_id, child) in &self.procs {
            let matches = match idtype { 0 => true, 1 => child_id == id as u32, _ => child.group == if group == 0 { self.procs[&pid].group } else { group } };
            if child.ppid != pid || !matches { continue; }
            if let (Some(code), true) = (child.zombie, options & WEXITED != 0) { zombie = Some((child_id, code, child.syscalls.creds.uid[0])); break; }
            live = true;
        }
        if zombie.is_none() && !live { return fail(ECHILD); }
        if zombie.is_none() && options & WNOHANG == 0 { return Call::Io(Outcome::Block); }
        // siginfo_t: signo, errno, code, then pid, uid and status at 16, 20 and 24.
        let mut si = [0u8; 128];
        if let Some((child, code, uid)) = zombie {
            let (kind, status) = match code & 0x7f { 0 => (1i32, (code >> 8) & 0xff), sig => (if code & 0x80 != 0 { 3 } else { 2 }, sig) };
            si[..4].copy_from_slice(&17i32.to_le_bytes()); // SIGCHLD
            si[8..12].copy_from_slice(&kind.to_le_bytes());
            si[16..20].copy_from_slice(&(child as i32).to_le_bytes());
            si[20..24].copy_from_slice(&uid.to_le_bytes());
            si[24..28].copy_from_slice(&status.to_le_bytes());
        }
        let usage_bytes = zombie.map_or([0; 144], |(child, ..)| self.child_usage(child));
        let outputs = [(info, si.as_slice()), (usage, usage_bytes.as_slice())];
        let mut mm = self.spaces[space].mm.lock();
        for (addr, data) in outputs.into_iter().filter(|(addr, _)| *addr != 0) {
            if let Err(e) = mm.check_copy_out(addr, data.len()) { return fail(e); }
        }
        let mut change = Change::default();
        for (addr, data) in outputs {
            if addr == 0 { continue; }
            match mm.copy_out(addr, data) {
                Ok(next) => change.merge(next),
                Err(Fail::Errno(e)) => return Call::Io(Outcome::Return(e.ret(), change)),
                // Each output passed check_copy_out above, so no retry starts here.
                Err(Fail::RetryStopped) => return Call::Io(Outcome::RetryStopped),
            }
        }
        drop(mm);
        if let Some((child, ..)) = zombie.filter(|_| options & WNOWAIT == 0) {
            self.reap_cpu(pid, child);
            self.procs.remove(&child);
            self.update_proc(child);
        }
        Call::Io(Outcome::Return(0, change))
    }
}

fn read_strings(mm: &mut Mm, mut addr: u64, left: &mut usize) -> Result<Vec<Vec<u8>>, Errno> {
    let mut out = Vec::new();
    if addr == 0 { return Ok(out); }
    loop {
        let mut word = [0; 8];
        mm.copy_in(addr, &mut word)?;
        let mut ptr = u64::from_le_bytes(word);
        if ptr == 0 { return Ok(out); }
        *left = left.checked_sub(8).ok_or(E2BIG)?;
        let mut s = Vec::new();
        loop {
            let n = (4096 - (ptr as usize & 4095)).min(131072 - s.len()).min(*left);
            if n == 0 { return Err(E2BIG); }
            let mut page = [0; 4096];
            mm.copy_in(ptr, &mut page[..n])?;
            if let Some(end) = page[..n].iter().position(|&b| b == 0) {
                *left -= end + 1;
                s.extend_from_slice(&page[..end]);
                break;
            }
            *left -= n;
            s.extend_from_slice(&page[..n]);
            ptr = ptr.checked_add(n as u64).ok_or(EFAULT)?;
        }
        out.push(s);
        addr = addr.checked_add(8).ok_or(EFAULT)?;
    }
}

pub(super) fn trace(pid: u32, nr: u64, args: [u64; 6], result: &Call) {
    let ret = match result {
        Call::Io(Outcome::Return(v, _)) => v.to_string(),
        Call::Io(Outcome::Unsupported) => "-1 ENOSYS".into(),
        Call::Io(Outcome::Sigpipe) => "-1 EPIPE".into(),
        Call::Io(Outcome::Block | Outcome::BlockUnlocked | Outcome::Until(_) | Outcome::HostWait(_)) => "<blocked>".into(),
        Call::Io(Outcome::RetryStopped) => "<retried>".into(),
        Call::Io(Outcome::Exit(_)) | Call::Killed(_) | Call::ThreadExit(_) => "?".into(),
        Call::Gone => "0".into(),
        Call::Vfork(child) => child.to_string(),
    };
    let [a, b, c, d, e, f] = args;
    #[expect(clippy::print_stderr, reason = "`pilinux run --strace` asks for the trace on its stderr")]
    { eprintln!("[{pid}] {}({a:#x}, {b:#x}, {c:#x}, {d:#x}, {e:#x}, {f:#x}) = {ret}", syscall::name(nr)); }
}

impl Instance {
    pub(super) fn translator_exit(&self, k: &mut Kernel, pid: u32, task: &mut Task, event: i32) {
        // SAFETY: the task is this worker's, back from translated code (`Task::state`); the
        // shared reference is not used after the calls below that write the registers.
        let regs = unsafe { &*task.state.cpu.as_ptr() };
        let signal = match event {
            xl::FAULT | xl::CODE_WRITABLE => {
                if regs.fault_access & xl::ALIGN_FAULT != 0 {
                    let _ = writeln!(k.log, "SIGBUS pc={:#x} addr={:#x} alignment", regs.pc, regs.fault_addr);
                    Event::fault(signal::SIGBUS, 1, regs.fault_addr)
                } else {
                    let space = &mut k.spaces[task.image.mm];
                    let mut mm = space.mm.lock();
                    // A store into the page that holds the storing instruction.
                    // Translating that page again would take the write away
                    // and the store would fault for ever; once the write is
                    // enabled, the task runs that one instruction unpublished.
                    let own_page = event == xl::FAULT && crate::mm::page_down(regs.pc) == crate::mm::page_down(regs.fault_addr)
                        && mm.code_write_fault(regs.fault_addr, regs.fault_access as u8);
                    let fix = if event == xl::FAULT { mm.fault(regs.fault_addr, regs.fault_access as u8) }
                        else { mm.protect_code(regs.fault_addr).map_err(Fault::from) };
                    drop(mm);
                    match fix {
                        Ok(change) => {
                            let cause = if event == xl::FAULT { profile::stops::Cause::WriteFault }
                                else { profile::stops::Cause::CodePrepare };
                            if space.flush(change, self.config.dual, self.regprof, cause).is_err() {
                                self.fail_locked(k, "failed to invalidate code after page fault".into());
                            }
                            // SAFETY: as for `regs`.
                            if own_page { unsafe { xl::xl_cpu_step(task.state.cpu.as_ptr()); } }
                            return;
                        }
                        Err(e) => {
                            let _ = writeln!(k.log, "fault pc={:#x} addr={:#x} access={} {e}", regs.pc, regs.fault_addr, regs.fault_access);
                            match e {
                                Fault::Errno(ENOMEM) => Event::simple(signal::SIGKILL),
                                Fault::BeyondEof => Event::fault(signal::SIGBUS, 2, regs.fault_addr), // BUS_ADRERR
                                Fault::Errno(_) => Event::fault(signal::SIGSEGV, 1, regs.fault_addr),
                            }
                        }
                    }
                }
            }
            xl::UNDEF | xl::BRK => {
                let image = &task.image;
                let loc = image.main.file_offset(regs.pc).map(|off| (image.path.as_slice(), off)).or_else(|| {
                    image.interpreter.as_ref()?.file_offset(regs.pc).map(|off| (
                        self.interpreter.as_deref().or(image.interpreter_path.as_deref()).unwrap_or(b"<interpreter>"), off))
                });
                let _ = writeln!(k.log, "{} pc={:#x} word={:#010x} file={:?} offset={:#x}",
                    if event == xl::UNDEF { "SIGILL" } else { "SIGTRAP" }, regs.pc, regs.insn,
                    String::from_utf8_lossy(loc.map_or(b"?", |l| l.0)), loc.map_or(0, |l| l.1));
                Event::fault(if event == xl::UNDEF { signal::SIGILL } else { signal::SIGTRAP }, 1, regs.pc)
            }
            xl::CACHE_FULL => {
                if k.spaces[task.image.mm].flush(Change::ALL_CODE, self.config.dual, self.regprof, profile::stops::Cause::CacheFull).is_err() {
                    self.fail_locked(k, "failed to reset a full code arena".into());
                }
                return;
            }
            xl::POLL => return,
            xl::GUARD_FAULT => {
                // SAFETY: as for `regs`; C only reads.
                let signal = unsafe { xl::xl_cpu_error(task.state.cpu.as_ptr()) };
                self.fail_locked(k, format!("fault guard caught host signal {signal} in translator"));
                return;
            }
            xl::HOST_ERROR => {
                // SAFETY: as for `regs`; C only reads.
                let errno = unsafe { xl::xl_cpu_error(task.state.cpu.as_ptr()) };
                self.fail_locked(k, format!("translator failed: host errno {errno}"));
                return;
            }
            _ => { let _ = writeln!(k.log, "translator error {event} pc={:#x}", regs.pc); Event::simple(signal::SIGKILL) }
        };
        k.post_thread(pid, signal);
    }
}
