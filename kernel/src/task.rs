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
mod run;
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
pub fn classify(word: u32) -> i32 {
    // SAFETY: a pure function of the word.
    unsafe { xl::xl_classify(word) }
}

struct Task {
    image: loader::Image<space::SpaceId>,
    /// The task's registers. Only its own worker reads or writes them, and only while it holds
    /// no run lease: inside one they belong to translated code. Other threads only kick a
    /// running CPU (`Lease`), or bind or flush one whose runners are drained (space.rs).
    state: Arc<xl::State>,
    deadline: Option<Instant>,
    /// A blocking FIFO open in progress (syscall::FifoWait), undone if abandoned.
    fifo_wait: Option<syscall::FifoWait>,
    clear_child_tid: u64,
}

// Only used by Process::running while the kernel lock is held. The Task
// withdraws the pointer before it can drop State; xl_kick only writes C's atomic.
struct Lease(*mut xl::Cpu);
// SAFETY: as above: another thread only passes the pointer to xl_kick, under the kernel lock,
// while the lease is set and so the CPU alive.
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
        // SAFETY: a set lease is a live CPU (`Lease`), and xl_kick only stores to its atomic.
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
