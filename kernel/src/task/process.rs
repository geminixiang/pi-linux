use super::*;
use crate::abi::*;
use crate::mm::Mm;

pub(super) enum Call {
    Io(Outcome),
    Gone,
    Vfork(u32),
    Killed(u8),
}

pub(super) fn ret(v: i64) -> Call { Call::Io(Outcome::Return(v, Change::default())) }
fn result(r: Result<Change, i32>) -> Call {
    match r { Ok(change) => Call::Io(Outcome::Return(0, change)), Err(e) => ret(neg(e)) }
}

pub(super) fn may_change_mm(nr: u64, args: [u64; 6]) -> bool {
    match nr {
        CLONE => args[0] & !0xff != 0x4100, // vfork only attaches another CPU
        // Guest-buffer writes can break COW or invalidate translated code,
        // regardless of whether the syscall itself is a VM operation.
        BRK | MMAP | MUNMAP | MPROTECT | MADVISE | MREMAP | EXECVE | WAIT4 | RT_SIGACTION | RT_SIGPROCMASK
        | PIPE2 | SYS_READ | READV | PREAD64 | PPOLL | FSTAT | NEWFSTATAT | GETDENTS64 | GETCWD | READLINKAT
        | STATFS | FSTATFS | CLOCK_GETTIME | GETTIMEOFDAY | UNAME => true,
        FCNTL => args[1] as u32 == F_GETLK,
        _ => false,
    }
}

impl Instance {
    pub(super) fn syscall(self: &Arc<Self>, k: &mut Kernel, pid: u32, task: &mut Task, nr: u64, a: [u64; 6]) -> Call {
        match nr {
            GETPID => ret(i64::from(pid)),
            GETPPID => ret(i64::from(k.procs[&pid].ppid)),
            GETPGID | GETSID | SETPGID | SETSID | KILL => {
                let n = k.groups(pid, nr, a[0] as i32, a[1] as i32);
                if nr == KILL && n.is_ok() { self.wake.notify_all(); }
                ret(n.map_or_else(neg, i64::from))
            }
            SET_TID_ADDRESS => { task.syscalls.clear_child_tid = a[0]; ret(i64::from(pid)) }
            CLONE => match self.fork(k, pid, task, a) {
                Ok((child, true)) => Call::Vfork(child),
                Ok((child, false)) => ret(i64::from(child)),
                Err(e) => ret(neg(e)),
            },
            FUTEX => {
                let (outcome, woke) = k.futexes.call(pid, task.image.mm, &mut k.spaces[task.image.mm].mm, a);
                if woke { self.wake.notify_all(); }
                Call::Io(outcome)
            }
            WAIT4 => k.wait4(pid, task.image.mm, a),
            EXECVE => match self.exec(k, pid, task, a) {
                Ok(()) => Call::Gone,
                Err(e) => ret(neg(e)),
            },
            RT_SIGACTION => {
                let p = k.procs.get_mut(&pid).unwrap();
                let r = p.signals.action(&mut k.spaces[task.image.mm].mm, a);
                if r.is_ok() && p.signals.auto_reap() {
                    k.procs.retain(|_, child| child.ppid != pid || child.zombie.is_none());
                    k.reap_proc_view();
                }
                result(r)
            }
            RT_SIGPROCMASK => result(k.procs.get_mut(&pid).unwrap().signals.procmask(&mut k.spaces[task.image.mm].mm, a)),
            RT_SIGRETURN => {
                let cpu = task.state.cpu.as_ptr();
                match k.procs.get_mut(&pid).unwrap().signals.sigreturn(&mut k.spaces[task.image.mm].mm, unsafe { &mut *cpu }) {
                    Ok(()) => { unsafe { xl::xl_clear_exclusive(cpu); } Call::Gone }
                    Err(_) => Call::Killed(signal::SIGSEGV),
                }
            }
            _ => {
                if let Err(e) = k.maintain_store() { return ret(neg(e)); }
                k.fs.set_pid(pid);
                let r = task.syscalls.call(&mut k.files, &mut k.spaces[task.image.mm].mm, &mut k.fs, nr, a);
                k.fs.set_pid(0);
                Call::Io(r)
            }
        }
    }

    fn fork(self: &Arc<Self>, k: &mut Kernel, pid: u32, task: &mut Task, a: [u64; 6]) -> Result<(u32, bool), i32> {
        let flags = a[0] & !0xff;
        let vfork = flags == 0x4100;
        if a[0] & 0xff != u64::from(signal::SIGCHLD) || (!vfork && (flags != 0 || a[1] != 0)) { return Err(EINVAL); }
        if k.procs.len() >= self.config.max_tasks as usize { return Err(EAGAIN); }
        let (group, session) = (k.procs[&pid].group, k.procs[&pid].session);
        let child = k.next_pid;
        let next = child.checked_add(1).filter(|n| *n <= i32::MAX as u32).ok_or(EAGAIN)?;
        let state = Arc::new(xl::State::new(self.config.fault_guard)?);
        let parent_space = task.image.mm;
        let fork_mm = if vfork { None } else {
            let space = &mut k.spaces[parent_space];
            let share = !self.regprof;
            let arena = if share { space.arena.clone() } else { cache::fresh(self.config.dual, self.regprof)? };
            let mut mm = space.mm.fork()?;
            // The parent lost W even if the host-thread allocation below fails.
            space.flush(Change { flush_tlb: true, flush_code: false }, self.config.dual, self.regprof)?;
            if share { space.mm.share_code(true); mm.share_code(true); }
            Some((mm, arena))
        };
        let mut regs = unsafe { *task.state.cpu.as_ptr() };
        regs.x[0] = 0;
        if vfork && a[1] != 0 { regs.sp = a[1]; }
        let inst = self.clone();
        // The worker cannot take its initial Task until we release the lock.
        Self::worker(child)
            .spawn(move || inst.run_task(child)).map_err(|_| EAGAIN)?;
        let mut syscalls = task.syscalls.fork(&mut k.files);
        syscalls.pid = child;
        let mut image = task.image.clone();
        image.mm = fork_mm.map_or(parent_space, |(mm, arena)| k.spaces.insert(mm, arena));
        let child_task = Task { image, syscalls, state };
        k.spaces[child_task.image.mm].attach(child, &child_task.state, regs);
        let parent = &k.procs[&pid];
        let mut p = Process::new(pid, group, session, child_task, parent.comm.clone(), parent.signals.fork(), None);
        p.vfork_parent = vfork.then_some(pid);
        k.procs.insert(child, p);
        k.update_proc(child);
        k.next_pid = next;
        Ok((child, vfork))
    }

    fn exec(&self, k: &mut Kernel, pid: u32, task: &mut Task, a: [u64; 6]) -> Result<(), i32> {
        let prior = task.image.mm;
        let mm = &mut k.spaces[prior].mm;
        let path = syscall::user_path(mm, a[0])?;
        let comm = procview::command_name(&path);
        let mut left = (2 << 20) - (path.len() + 1);
        let argv = read_strings(mm, a[1], &mut left)?;
        let env = read_strings(mm, a[2], &mut left)?;
        let argv: Vec<_> = argv.iter().map(Vec::as_slice).collect();
        let env: Vec<_> = env.iter().map(Vec::as_slice).collect();
        let source = task.syscalls.exec_source(&k.files, &k.fs, &path)?;
        let path = if task.syscalls.proc_exe(&path) { &task.syscalls.exe } else { &path };
        let mm = mm.empty_peer()?;
        let mut image = loader::load_in(mm, &k.fs, task.syscalls.cwd.as_ref(), path, &argv, &env, self.interpreter.as_deref(), source)?;
        signal::map_trampoline(&mut image.mm)?;
        let saved = k.caches.take(&image);
        let space = &k.spaces[prior];
        let alone = space.exclusive_arena();
        let same = saved.is_none() && alone && cache::matches(&task.image, &image)
            && unsafe { xl::xl_cache_snapshot(task.state.cpu.as_ptr()) } != 0;
        let reuse = saved.is_some() || same;
        let arena = match saved {
            Some(arena) => arena,
            None if same => space.arena.clone(),
            None => cache::fresh(self.config.dual, self.regprof)?,
        };
        if alone { account(&mut k.stats, &mut k.regprof, &k.spaces[prior].arena, self.regprof); }
        if !same { k.caches.save(task, &k.spaces[prior]); }
        // No guest-visible changes until the complete new image is viable.
        task.image = image.map_mm(|mm| k.spaces.insert(mm, arena));
        task.syscalls.close_on_exec(&mut k.files);
        task.syscalls.clear_child_tid = 0;
        task.syscalls.exe = absolute_exe(&k.fs, task.syscalls.cwd.as_ref(), &task.image.path);
        let proc = k.procs.get_mut(&pid).unwrap();
        proc.execed = true;
        proc.comm = comm;
        proc.exe = task.syscalls.exe.clone();
        proc.cmdline = task.image.cmdline.clone();
        proc.signals.exec();
        k.update_proc(pid);
        let space = &mut k.spaces[task.image.mm];
        space.attach(pid, &task.state, xl::Cpu { pc: task.image.pc, sp: task.image.sp, ..xl::Cpu::default() });
        if reuse { space.reuse(task); }
        k.spaces.remove_task(prior, pid);
        k.procs.get_mut(&pid).unwrap().vfork_parent = None;
        self.wake.notify_all();
        Ok(())
    }

    pub(super) fn finish(&self, k: &mut Kernel, pid: u32, mut task: Task, status: i32) {
        k.futexes.remove(pid);
        let space = &k.spaces[task.image.mm];
        if k.failure.is_some() {
            k.spaces.remove_task(task.image.mm, pid);
            k.procs.remove(&pid);
            k.update_proc(pid);
            self.wake.notify_all();
            return;
        }
        if space.exclusive_arena() {
            account(&mut k.stats, &mut k.regprof, &space.arena, self.regprof);
            if !k.stopping { k.caches.save(&task, space); }
        }
        task.syscalls.close_all(&mut k.files);
        k.spaces.remove_task(task.image.mm, pid);
        k.procs.get_mut(&pid).unwrap().vfork_parent = None;
        k.procs.retain(|_, p| {
            if p.ppid != pid { return true; }
            p.ppid = 0;
            p.zombie.is_none()
        });
        let proc = &k.procs[&pid];
        if let Some(done) = &proc.completion { done.status.store(status, Relaxed); }
        let parent = proc.ppid;
        let keep = if let Some(p) = k.procs.get_mut(&parent) {
            p.signals.post(Event::child(pid, status));
            if p.signals.ready() { p.kick(); }
            !p.signals.auto_reap()
        } else { false };
        if keep { k.procs.get_mut(&pid).unwrap().zombie = Some(status); }
        else { k.procs.remove(&pid); }
        k.update_proc(pid);
        k.reap_proc_view();
        self.wake.notify_all();
    }
}

fn account(totals: &mut [u64; 2], reg_totals: &mut [u64; 32], cache: &cache::Arena, profile: bool) {
    let mut stats = [0; 2];
    unsafe { xl::xl_cache_stats(cache.as_ptr(), stats.as_mut_ptr()); }
    for (total, n) in totals.iter_mut().zip(stats) { *total += n; }
    if profile {
        let mut regs = [0; 32];
        unsafe { xl::xl_regprof(cache.as_ptr(), regs.as_mut_ptr()); }
        for (total, n) in reg_totals.iter_mut().zip(regs) { *total += n; }
    }
}

impl Kernel {
    fn wait4(&mut self, pid: u32, space: space::SpaceId, [selector, status, flags, usage, ..]: [u64; 6]) -> Call {
        let selector = selector as i32;
        const WNOHANG: u32 = 1;
        if (flags as u32) & !(WNOHANG | 2 | 8) != 0 { return ret(neg(EINVAL)); }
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
            return if !live { ret(neg(ECHILD)) }
                else if flags as u32 & WNOHANG != 0 { ret(0) }
                else { Call::Io(Outcome::Block) };
        };
        let mut change = Change::default();
        for (addr, data) in [(status, code.to_le_bytes().as_slice()), (usage, &[0u8; 144])] {
            if addr == 0 { continue; }
            match self.spaces[space].mm.copy_out(addr, data) {
                Ok(next) => { change.flush_tlb |= next.flush_tlb; change.flush_code |= next.flush_code; }
                Err(e) => return Call::Io(Outcome::Return(neg(e), change)),
            }
        }
        self.procs.remove(&child);
        self.update_proc(child);
        Call::Io(Outcome::Return(i64::from(child), change))
    }
}

fn read_strings(mm: &mut Mm, mut addr: u64, left: &mut usize) -> Result<Vec<Vec<u8>>, i32> {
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
        Call::Io(Outcome::Exit(_)) | Call::Killed(_) => "?".into(),
        Call::Gone => "0".into(),
        Call::Vfork(child) => child.to_string(),
    };
    let [a, b, c, d, e, f] = args;
    eprintln!("[{pid}] {}({a:#x}, {b:#x}, {c:#x}, {d:#x}, {e:#x}, {f:#x}) = {ret}", syscall::name(nr));
}

impl Instance {
    pub(super) fn translator_exit(&self, k: &mut Kernel, pid: u32, task: &mut Task, event: i32) {
        let regs = unsafe { &*task.state.cpu.as_ptr() };
        let signal = match event {
            xl::FAULT | xl::CODE_WRITABLE => {
                if regs.fault_access & xl::ALIGN_FAULT != 0 {
                    let _ = writeln!(k.log, "SIGBUS pc={:#x} addr={:#x} alignment", regs.pc, regs.fault_addr);
                    Event::fault(signal::SIGBUS, 1, regs.fault_addr)
                } else {
                    let space = &mut k.spaces[task.image.mm];
                    let fix = if event == xl::FAULT { space.mm.fault(regs.fault_addr, regs.fault_access as u8) }
                        else { space.mm.protect_code(regs.fault_addr) };
                    match fix {
                        Ok(change) => {
                            if space.flush(change, self.config.dual, self.regprof).is_err() {
                                self.fail_locked(k, "failed to invalidate code after page fault".into());
                            }
                            return;
                        }
                        Err(e) => {
                            let _ = writeln!(k.log, "fault pc={:#x} addr={:#x} access={} errno={e}", regs.pc, regs.fault_addr, regs.fault_access);
                            if e == ENOMEM { Event::simple(signal::SIGKILL) }
                            else { Event::fault(signal::SIGSEGV, 1, regs.fault_addr) }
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
                if k.spaces[task.image.mm].flush(Change { flush_code: true, flush_tlb: false }, self.config.dual, self.regprof).is_err() {
                    self.fail_locked(k, "failed to reset a full code arena".into());
                }
                return;
            }
            xl::POLL => return,
            xl::GUARD_FAULT => {
                let signal = unsafe { xl::xl_cpu_error(task.state.cpu.as_ptr()) };
                self.fail_locked(k, format!("fault guard caught host signal {signal} in translator"));
                return;
            }
            xl::HOST_ERROR => {
                let errno = unsafe { xl::xl_cpu_error(task.state.cpu.as_ptr()) };
                self.fail_locked(k, format!("executable memory transition failed: host errno {errno}"));
                return;
            }
            _ => { let _ = writeln!(k.log, "translator error {event} pc={:#x}", regs.pc); Event::simple(signal::SIGKILL) }
        };
        k.procs.get_mut(&pid).unwrap().signals.post(signal);
    }
}
