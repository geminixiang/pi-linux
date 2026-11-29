use super::*;
use std::any::Any;
use std::fs::File;
use super::held::Held;

/// Why a call on an instance did not succeed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// The instance has failed or is closing and runs nothing more (pilinux.h: PL_E_FAILED).
    /// `Instance::failure` has the reason.
    Failed,
    /// The guest kernel answered with a Linux errno.
    Errno(Errno),
}

impl From<Errno> for Error {
    fn from(errno: Errno) -> Self { Self::Errno(errno) }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Failed => f.write_str("instance closed or failed"),
            Self::Errno(errno) => write!(f, "Linux errno {errno}"),
        }
    }
}

/// The kinds of `pl_test_fault` (PL_TEST_PANIC and PL_TEST_WILD in pilinux.h).
pub(crate) const TEST_PANIC: i32 = 1;
pub(crate) const TEST_WILD: i32 = 2;
const RUNNING: i32 = -1;

#[derive(Clone, Copy)]
pub(crate) struct Config {
    pub ram_bytes: usize,
    pub cpus: u32,
    pub max_tasks: u32,
    pub dual: bool,
    pub fault_guard: bool,
}
impl Default for Config {
    fn default() -> Self {
        let bytes = crate::host::pool::mem_total().unwrap_or(8 << 30);
        let cpus = std::thread::available_parallelism().map_or(1, |n| n.get().min(4)) as u32;
        Self { ram_bytes: (bytes / 8).clamp(256 << 20, 1 << 30) as usize, cpus, max_tasks: 512, dual: false, fault_guard: false }
    }
}

/// What an instance is opened with, beyond the sizes in `Config`.
#[derive(Default)]
pub(crate) struct Setup<'a> {
    /// Mount /tmp, /run, /dev and /proc beside the root (`Vfs::attach_system`).
    pub system: bool,
    /// Replaces every program's PT_INTERP (`pilinux run --interp`).
    pub interpreter: Option<&'a [u8]>,
    /// `pilinux run --strace`.
    pub trace: bool,
    /// `pilinux run --regprof`.
    pub regprof: bool,
    pub config: Config,
    /// Where the instance's own messages go (`pl_config.log_fd`).
    pub log: Option<File>,
}

/// One program to start: `pl_spawn`, or `pilinux run`.
pub(crate) struct Command<'a> {
    pub argv: &'a [&'a [u8]],
    pub env: &'a [&'a [u8]],
    pub cwd: Option<&'a [u8]>,
    /// Host descriptors for the guest's 0, 1 and 2.
    pub stdio: [i32; 3],
    /// The C ABI's rules for them (`Syscalls::with_stdio`): -1 is /dev/null and a closed
    /// descriptor is EBADF. Without it a closed descriptor is closed in the guest too.
    pub strict_stdio: bool,
    /// Keep the leader's CPU time for `pl_test_cpu_ns`.
    pub measure_cpu: bool,
}

pub(crate) struct Proc {
    pub instance: Arc<Instance>,
    group: u32,
    done: Arc<Completion>,
}

impl Instance {
    pub(crate) fn new(mut fs: Vfs, setup: Setup<'_>) -> Result<Arc<Self>, Errno> {
        let Setup { system, interpreter: interp, trace, regprof, config, log: log_fd } = setup;
        let pool = crate::mm::Mm::new(config.ram_bytes)?;
        if system { fs.attach_system(&pool, config.ram_bytes)?; }
        let xlat_trace = profile::xlat::Trace::start().map_err(crate::host::map_error)?;
        if xlat_trace.is_some() && std::env::var_os("PL_WALL_PROFILE").is_some() { return Err(abi::EINVAL); }
        let profiler = profile::Profiler::start(config.max_tasks as usize);
        let memory = profile::memory::MemoryTrace::start().map_err(crate::host::map_error)?;
        if memory.is_some() { pool.enable_live_profile(); }
        let vdso = loader::vdso::Vdso::new(&pool)?;
        let inst = Arc::new(Self {
            k: Mutex::new(Kernel { fs, store_sync: Instant::now(), started: Instant::now(), pool, vdso, failure: None, files: Files::default(), procs: BTreeMap::new(), threads: BTreeMap::new(),
                next_pid: REAPER_PID + 1, stopping: false, log: Vec::new(), stats: [0; 2], regprof: [0; 32], caches: cache::Caches::default(), spaces: space::Spaces::default(),
                futexes: futex::Futexes::default() }),
            wake: Default::default(), timer_wake: Condvar::new(), timer_worker: Mutex::new(None), interpreter: interp.map(<[u8]>::to_vec), trace, regprof, config, profiler, memory, xlat_trace, log_fd: Mutex::new(log_fd),
            fast: super::fastfault::FastFaults::from_env(),
        });
        inst.init_timer_worker()?;
        Ok(inst)
    }

    pub(crate) fn spawn(self: &Arc<Self>, command: Command<'_>) -> Result<Proc, Error> {
        let Command { argv, env, cwd, stdio: fds, strict_stdio: strict, measure_cpu } = command;
        let _worker = self.profiler.as_ref().and_then(|p| p.worker());
        let _phase = profile::scope(profile::SYSCALL + abi::EXECVE as usize);
        let path = *argv.first().ok_or(abi::EINVAL)?;
        let mut k = self.lock_at(|| profile::lock::Caller::Spawn);
        Self::live(&k)?;
        if !k.has_task_capacity(self.config.max_tasks) { return Err(abi::EAGAIN.into()); }
        let id = k.next_pid;
        let next = id.checked_add(1).filter(|n| *n <= i32::MAX as u32).ok_or(abi::EAGAIN)?;
        k.fs.set_pid(id);
        let cwd = cwd.map(|p| k.fs.open(None, p, abi::O_DIRECTORY, 0)).transpose()?.and_then(|f| f.dir);
        k.fs.set_pid(0);
        if let Some(vdso) = &mut k.vdso { vdso.refresh(); self.timer_wake.notify_one(); }
        let mut image = loader::load_in(k.pool.empty_peer()?, &k.fs, loader::Exec {
            cwd: cwd.as_ref(), path, argv, env, interpreter: self.interpreter.as_deref(),
            opened: None, ids: [0; 4], vvar: k.vdso.as_ref().map(|v| &v.mapping),
        })?;
        signal::map_trampoline(&mut image.mm)?;
        let cached = k.caches.take(&image);
        let reuse = cached.is_some();
        let arena = match cached { Some(arena) => arena, None => cache::fresh(self.config.dual, self.regprof, self.memory.as_ref(), self.xlat_trace.is_some())? };
        let state = Arc::new(xl::State::new(self.config.fault_guard)?);
        let mut syscalls = Syscalls::with_stdio(&mut k.files, fds, strict)?;
        syscalls.cwd = cwd;
        syscalls.pid = id;
        syscalls.exe = absolute_exe(&k.fs, syscalls.cwd.as_ref(), &image.path);
        let inst = self.clone();
        if Self::worker(id).spawn(move || inst.run_task(id)).is_err() {
            let mut syscalls = syscalls;
            syscalls.close_all(&mut k.files);
            return Err(abi::EAGAIN.into());
        }
        let image = image.map_mm(|mm| k.spaces.insert(mm, arena));
        let task = Task { image, state, deadline: None, fifo_wait: None, clear_child_tid: 0 };
        let space = &mut k.spaces[task.image.mm];
        if let Some(trace) = &self.memory { trace.record(format_args!("image\t{id}\t{:?}", String::from_utf8_lossy(path))); }
        space.attach(id, id, &task.state, xl::Cpu { pc: task.image.pc, sp: task.image.sp, ..xl::Cpu::default() });
        if reuse { space.reuse(&task); }
        let done = Arc::new(Completion {
            status: AtomicI32::new(RUNNING),
            cpu_ns: measure_cpu.then(|| AtomicU64::new(u64::MAX)),
        });
        k.procs.insert(id, Process::new(id, Family { ppid: REAPER_PID, group: id, session: id }, &task, procview::command_name(path), syscalls, Some(done.clone())));
        k.threads.insert(id, Thread::new(id, id, task, Signals::default(), control::name_bytes(&procview::command_name(path))));
        k.update_proc(id);
        k.next_pid = next;
        #[expect(clippy::print_stderr, reason = "`pilinux run --strace` asks for the trace on its stderr")]
        if self.trace { eprintln!("[{id}] execve({:?}, ...) = 0", String::from_utf8_lossy(path)); }
        Ok(Proc { instance: self.clone(), group: id, done })
    }

    pub(super) fn worker(pid: u32) -> std::thread::Builder {
        std::thread::Builder::new().name(format!("pl-{pid}")).stack_size(512 * 1024)
    }

    pub(crate) fn close(&self) -> Result<(), Errno> {
        let _worker = self.profiler.as_ref().and_then(|p| p.worker());
        let mut k = self.lock_at(|| profile::lock::Caller::Close);
        k.stopping = true;
        self.timer_wake.notify_one();
        k.procs.retain(|_, p| p.zombie.is_none());
        k.reap_proc_view();
        self.kick_all(&k);
        while !k.procs.is_empty() { k = self.wait_lock(k); }
        k.caches.clear_idle();
        k.vdso = None;
        let reliable = k.failure.is_none();
        let result = k.fs.close(reliable).and_then(|()| {
            if reliable && std::env::var_os("PL_CHECK_POOL").is_some() {
                let pages = k.pool.audit_idle_pool(None)?;
                #[expect(clippy::print_stderr, reason = "PL_CHECK_POOL=1 is the test audit; its result line is read from stderr")]
                { eprintln!("pool references consistent: {pages} retained frames"); }
            }
            Ok(())
        });
        drop(k);
        if let Some(worker) = self.timer_worker.lock().unwrap().take() { let _ = worker.join(); }
        if let Some(profiler) = &self.profiler { profiler.finish(); }
        if let Some(trace) = &self.xlat_trace { trace.finish().map_err(crate::host::map_error)?; }
        if let Some(trace) = &self.memory {
            let k = self.lock();
            trace.finish(k.pool.peak_pool_bytes(), k.pool.live_stats()).map_err(crate::host::map_error)?;
        }
        result
    }

    fn kick_all(&self, k: &Kernel) {
        for t in k.threads.values() { t.kick(); }
        self.wake.notify_all();
    }

    pub(crate) fn fail(&self, message: String) {
        let mut k = self.lock();
        self.fail_locked(&mut k, message);
        self.discard_failed_files(&mut k);
    }

    pub(super) fn fail_locked(&self, k: &mut Kernel, message: String) {
        k.failure.get_or_insert(message);
        k.stopping = true;
        self.timer_wake.notify_one();
        k.caches.clear_idle();
        k.procs.retain(|_, p| p.zombie.is_none());
        k.reap_proc_view();
        self.kick_all(k);
    }

    pub(super) fn discard_failed_files(&self, k: &mut Kernel) {
        if k.failure.is_some() && k.procs.is_empty() { k.files = Files::default(); }
    }

    pub(crate) fn failure(&self) -> Option<String> { self.lock().failure.clone() }

    pub(crate) fn check(&self) -> Result<(), Error> { Self::live(&self.lock()) }

    pub(crate) fn test_pool(&self, audit: bool) -> Result<[u64; 2], Error> {
        let k = self.lock();
        Self::live(&k)?;
        if !k.threads.is_empty() { return Err(abi::EBUSY.into()); }
        let used = if audit { k.pool.audit_idle_pool(k.vdso.as_ref().map(|v| v.frame()))? * crate::mm::PAGE as usize }
                   else { k.pool.pool_bounds().1 - k.pool.pool_free() };
        Ok([used as u64, k.pool.peak_pool_bytes() as u64])
    }

    pub(crate) fn with_fs<T>(&self, f: impl FnOnce(&mut Vfs) -> Result<T, Errno>) -> Result<T, Error> {
        let mut k = self.lock();
        Self::live(&k)?;
        k.maintain_store()?;
        Ok(f(&mut k.fs)?)
    }
}

impl Kernel {
    pub(super) fn maintain_store(&mut self) -> Result<(), Errno> {
        let periodic = self.store_sync.elapsed() >= Duration::from_secs(1);
        self.fs.maintain(periodic)?;
        if periodic { self.store_sync = Instant::now(); }
        Ok(())
    }
}

impl Instance {

    fn live(k: &Kernel) -> Result<(), Error> {
        if k.failure.is_some() || k.stopping { Err(Error::Failed) } else { Ok(()) }
    }

    pub(super) fn recover<T>(&self, r: std::sync::LockResult<T>, guard: impl FnOnce(&mut T) -> &mut Kernel) -> T {
        match r {
            Ok(v) => v,
            Err(poison) => {
                let mut v = poison.into_inner();
                self.fail_locked(guard(&mut v), "panic while holding the kernel lock".into());
                self.k.clear_poison();
                v
            }
        }
    }
    /// Profile only: time a step inside a long hold (`profile::steps`).
    pub(super) fn step(&self, step: profile::Step) -> Option<profile::StepTimer<'_>> {
        self.profiler.as_deref().map(|p| p.step(step))
    }
    pub(super) fn lock(&self) -> Held<'_> {
        self.lock_at(|| profile::lock::Caller::Other)
    }
    pub(super) fn lock_at(&self, caller: impl FnOnce() -> profile::lock::Caller) -> Held<'_> {
        super::mmlock::assert_none_held();
        if let Some(p) = &self.profiler {
            let caller = caller();
            let _phase = profile::lock_scope(caller);
            let k = match self.k.try_lock() {
                Ok(k) => k,
                Err(std::sync::TryLockError::Poisoned(e)) => self.recover(Err(e), |g| g),
                Err(std::sync::TryLockError::WouldBlock) => {
                    let holder = p.holder();
                    let start = Instant::now();
                    let k = self.recover(self.k.lock(), |g| g);
                    p.lock_wait(caller, holder, start.elapsed());
                    k
                }
            };
            return Held::new(k, Some((p, caller)));
        }
        Held::new(self.recover(self.k.lock(), |g| g), None)
    }
    pub(super) fn wait_lock<'a>(&self, k: Held<'a>) -> Held<'a> {
        let _phase = profile::park();
        self.wait_wake(k)
    }
    pub(super) fn wait_wake<'a>(&self, k: Held<'a>) -> Held<'a> {
        k.wait(|k| self.recover(self.wake.wait(k), |g| g))
    }
    pub(super) fn park<'a>(&self, k: Held<'a>, tid: u32, pipe: Option<usize>, parker: &Arc<Condvar>,
        until: Option<Instant>) -> Held<'a> {
        let _phase = profile::park();
        let timeout = until.map(|at| at.saturating_duration_since(Instant::now()));
        k.wait(|k| self.recover(self.wake.park(k, tid, pipe, parker, timeout), |g| g))
    }
    pub(super) fn wait_until<'a>(&self, k: Held<'a>, at: Instant) -> Held<'a> {
        let _phase = profile::park();
        k.wait(|k| self.recover(self.wake.wait_timeout(k, at.saturating_duration_since(Instant::now())), |g| &mut g.0).0)
    }
}

impl Proc {
    pub(crate) fn wait(&self, timeout: Option<Duration>) -> Result<i32, Error> {
        let inst = &self.instance;
        let mut k = inst.lock_at(|| profile::lock::Caller::Wait);
        let start = Instant::now();
        loop {
            if k.failure.is_some() { return Err(Error::Failed); }
            let status = self.done.status.load(Relaxed);
            if status != RUNNING { return Ok(status); }
            k = if let Some(timeout) = timeout {
                let left = timeout.checked_sub(start.elapsed()).filter(|d| !d.is_zero()).ok_or(abi::ETIMEDOUT)?;
                k.wait(|k| inst.recover(inst.wake.wait_timeout(k, left), |p| &mut p.0).0)
            } else { inst.wait_lock(k) };
        }
    }

    pub(crate) fn cpu_ns(&self) -> Result<u64, Errno> {
        self.done.cpu_ns.as_ref().map(|v| v.load(Relaxed)).filter(|&ns| ns != u64::MAX).ok_or(abi::EIO)
    }

    pub(crate) fn kill(&self, signo: u8) -> Result<(), Error> {
        let inst = &self.instance;
        let mut k = inst.lock();
        Instance::live(&k)?;
        let mut found = false;
        let groups: Vec<_> = k.procs.iter().filter_map(|(&id, p)| (p.group == self.group && p.zombie.is_none()).then_some(id)).collect();
        for pid in groups {
            found = true;
            if signo != 0 { k.post_process(pid, Event::simple(signo)); }
        }
        inst.wake.notify_all();
        if found { Ok(()) } else { Err(abi::ESRCH.into()) }
    }
}

pub(crate) fn panic_message(panic: &Box<dyn Any + Send>) -> String {
    let msg = panic.downcast_ref::<String>().map(String::as_str)
        .or_else(|| panic.downcast_ref::<&str>().copied()).unwrap_or("non-string Rust panic");
    format!("Rust panic: {msg}")
}

impl Instance {
    pub(crate) fn write_log(&self, data: &[u8]) {
        if data.is_empty() { return; }
        if let Some(fd) = &mut *self.log_fd.lock().unwrap_or_else(std::sync::PoisonError::into_inner) {
            for line in String::from_utf8_lossy(data).lines() {
                let msg = line.replace('\\', "\\\\").replace('"', "\\\"")
                    .replace(|c: char| c.is_ascii_control(), " ");
                let _ = writeln!(fd, "{{\"message\":\"{msg}\"}}");
            }
        }
    }

    pub(crate) fn test_fault(self: &Arc<Self>, kind: i32) -> Result<(), Error> {
        self.check()?;
        let inst = self.clone();
        Self::worker(0).spawn(move || {
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| match kind {
                TEST_PANIC => panic!("injected Linux-layer panic"),
                TEST_WILD => {
                    let arena = cache::fresh(inst.config.dual, false, None, false)?;
                    let state = xl::State::new(inst.config.fault_guard)?;
                    // SAFETY: a new CPU and arena, used by this thread only and both alive to the
                    // end of the test; xl_test_wild needs no page table.
                    unsafe { xl::xl_cpu_bind(state.cpu.as_ptr(), std::ptr::null(), arena.as_ptr()); }
                    let mut detail = 0;
                    // SAFETY: as for the bind; C writes `detail`, an int of this frame.
                    match unsafe { xl::xl_test_wild(state.cpu.as_ptr(), &mut detail) } {
                        xl::GUARD_FAULT => {
                            inst.fail(format!("fault guard caught host signal {detail} in generated code"));
                            Err(Error::Failed)
                        }
                        xl::HOST_ERROR => Err(crate::host::map_error(std::io::Error::from_raw_os_error(detail)).into()),
                        _ => Err(abi::EIO.into()),
                    }
                }
                _ => Err(abi::EINVAL.into()),
            }));
            match result {
                Ok(r) => r,
                Err(panic) => { inst.fail(panic_message(&panic)); Err(Error::Failed) }
            }
        }).map_err(|_| abi::EAGAIN)?.join().map_err(|_| Error::Failed)?
    }
}
