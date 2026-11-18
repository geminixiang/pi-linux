use crate::{abi, fs::HostFs, host::WakeFd, loader, mm::Change, signal::{self, Delivery, Event, Signals}, syscall::{self, Files, Outcome, Syscalls}, xl};
use std::collections::BTreeMap;
use std::io::Write;
use std::path::Path;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

mod process;

pub struct Report {
    pub status: u8,
    pub blocks: u64,
    pub bytes: u64,
    pub regprof: [u64; 32],
    pub elapsed: Duration,
}

pub struct Options<'a> {
    pub root: &'a Path,
    pub interpreter: Option<&'a [u8]>,
    pub trace: bool,
    pub regprof: bool,
    pub log: &'a mut dyn Write,
}

pub const XL_ILLEGAL: i32 = 15; // enum XlClass in xlat.h
pub fn classify(word: u32) -> i32 { unsafe { xl::xl_classify(word) } }

const ROOT: u32 = 1;

struct Task {
    image: loader::Image,
    syscalls: Syscalls,
    state: xl::State,
    execed: bool,
}

// Only used by Process::running while the kernel lock is held. The Task
// withdraws the pointer before it can drop State; xl_kick only writes C's atomic.
struct Lease(*mut xl::Cpu);
unsafe impl Send for Lease {}

struct Process {
    ppid: u32,
    signals: Signals,
    starting: Option<Task>,
    running: Option<Lease>,
    host_wait: Option<Arc<WakeFd>>,
    zombie: Option<i32>,
}

impl Process {
    fn new(ppid: u32, task: Task, signals: Signals) -> Self {
        Self { ppid, signals, starting: Some(task), running: None, host_wait: None, zombie: None }
    }

    fn kick(&self) {
        if let Some(Lease(cpu)) = self.running { unsafe { xl::xl_kick(cpu); } }
        if let Some(wake) = &self.host_wait { wake.notify(); }
    }
}

struct Kernel {
    fs: HostFs,
    files: Files,
    procs: BTreeMap<u32, Process>,
    next_pid: u32,
    stopping: bool,
    log: Vec<u8>,
    stats: [u64; 2],
    regprof: [u64; 32],
    idle_cache: Option<(Vec<u8>, xl::CacheOwner)>,
}

struct Instance {
    k: Mutex<Kernel>,
    wake: Condvar,
    interpreter: Option<Vec<u8>>,
    trace: bool,
    regprof: bool,
}

impl Task {
    fn bind(&self, regprof: bool, regs: xl::Cpu) {
        let cpu = self.state.cpu.as_ptr();
        let cache = self.state.cache.as_ptr();
        let (base, len) = self.image.mm.pool_bounds();
        unsafe {
            *cpu = regs;
            xl::xl_cpu_set_pool(cpu, base.cast(), len);
            xl::xl_cpu_bind(cpu, self.image.mm.root(), cache);
            xl::xl_cache_set_regprof(cache, regprof.into());
        }
    }

    fn flush(&self, change: Change) {
        unsafe {
            if change.flush_tlb { xl::xl_tlb_flush(self.state.cpu.as_ptr()); }
            if change.flush_code { xl::xl_cache_flush(self.state.cache.as_ptr()); }
        }
    }
}

pub fn run(opts: Options<'_>, argv: &[&[u8]], env: &[&[u8]]) -> Result<Report, i32> {
    let start = Instant::now();
    let path = *argv.first().ok_or(abi::EINVAL)?;
    let fs = HostFs::open_root(opts.root)?;
    let mut image = loader::load(&fs, path, argv, env, opts.interpreter)?;
    signal::map_trampoline(&mut image.mm)?;
    let state = xl::State::new()?;
    let (syscalls, files) = Syscalls::new()?;
    let task = Task { image, syscalls, state, execed: false };
    task.bind(opts.regprof, xl::Cpu { pc: task.image.pc, sp: task.image.sp, ..xl::Cpu::default() });
    let inst = Arc::new(Instance {
        k: Mutex::new(Kernel { fs, files, procs: BTreeMap::from([(ROOT, Process::new(0, task, Signals::default()))]),
            next_pid: ROOT + 1, stopping: false, log: Vec::new(), stats: [0; 2], regprof: [0; 32], idle_cache: None }),
        wake: Condvar::new(), interpreter: opts.interpreter.map(<[u8]>::to_vec), trace: opts.trace, regprof: opts.regprof,
    });
    if opts.trace { eprintln!("[1] execve({:?}, ...) = 0", String::from_utf8_lossy(path)); }
    let status = inst.run_task(ROOT);
    let elapsed = start.elapsed();
    let mut k = inst.k.lock().unwrap();
    // This synchronous CLI has no instance handle to keep orphan tasks alive.
    while !k.procs.is_empty() { k = inst.wake.wait(k).unwrap(); }
    let _ = opts.log.write_all(&k.log);
    let status = if status & 0x7f == 0 { (status >> 8) as u8 } else { 128 + (status & 0x7f) as u8 };
    Ok(Report { status, blocks: k.stats[0], bytes: k.stats[1], regprof: k.regprof, elapsed })
}

impl Instance {
    fn run_task(self: &Arc<Self>, pid: u32) -> i32 {
        let mut k = self.k.lock().unwrap();
        let mut task = k.procs.get_mut(&pid).unwrap().starting.take().unwrap();
        let cpu = task.state.cpu.as_ptr();
        let mut blocked = false;
        let status = 'run: loop {
            if k.stopping { break i32::from(signal::SIGKILL); }
            let signals = &mut k.procs.get_mut(&pid).unwrap().signals;
            match signals.deliver(&mut task.image.mm, unsafe { &mut *cpu }, blocked) {
                Delivery::Handler(change) => {
                    unsafe { xl::xl_clear_exclusive(cpu); }
                    task.flush(change);
                }
                Delivery::Terminate(sig) => break i32::from(sig),
                Delivery::Stop => if blocked { unsafe { (*cpu).pc -= 4; } },
                Delivery::Idle => (),
            }
            blocked = false;
            if signals.stopped() { k = self.wake.wait(k).unwrap(); continue; }

            k.procs.get_mut(&pid).unwrap().running = Some(Lease(cpu));
            drop(k);
            let event = unsafe { xl::xl_run(cpu) };
            k = self.k.lock().unwrap();
            k.procs.get_mut(&pid).unwrap().running = None;
            if k.stopping { break i32::from(signal::SIGKILL); }
            if event == xl::SYSCALL {
                let nr = unsafe { (*cpu).x[8] };
                let args: [u64; 6] = unsafe { (&(*cpu).x)[..6].try_into().unwrap() };
                loop {
                    let outcome = self.syscall(&mut k, pid, &mut task, nr, args);
                    if self.trace { trace(pid, nr, args, &outcome); }
                    match outcome {
                        Call::Io(Outcome::Block) => {
                            if !k.procs[&pid].signals.ready() { k = self.wake.wait(k).unwrap(); }
                        }
                        Call::Io(Outcome::HostWait(wait)) => {
                            if !k.procs[&pid].signals.ready() {
                                let wake = match WakeFd::new() {
                                    Ok(wake) => Arc::new(wake),
                                    Err(e) => { unsafe { (*cpu).x[0] = neg(e) as u64; } break; }
                                };
                                k.procs.get_mut(&pid).unwrap().host_wait = Some(wake.clone());
                                drop(k);
                                let result = wait.wait(&wake);
                                k = self.k.lock().unwrap();
                                k.procs.get_mut(&pid).unwrap().host_wait = None;
                                if let Err(e) = result { unsafe { (*cpu).x[0] = neg(e) as u64; } break; }
                            }
                        }
                        Call::Io(Outcome::Return(v, change)) => {
                            unsafe { (*cpu).x[0] = v as u64; }
                            task.flush(change);
                            if v >= 0 && matches!(nr, abi::CLOSE | abi::DUP3 | abi::SYS_READ | abi::SYS_WRITE | abi::WRITEV) {
                                self.wake.notify_all();
                            }
                            break;
                        }
                        Call::Io(Outcome::Exit(code)) => break 'run i32::from(code) << 8,
                        Call::Io(Outcome::Sigpipe) => {
                            unsafe { (*cpu).x[0] = neg(abi::EPIPE) as u64; }
                            k.procs.get_mut(&pid).unwrap().signals.post(Event::simple(signal::SIGPIPE));
                            break;
                        }
                        Call::Io(Outcome::Unsupported) => {
                            let _ = writeln!(k.log, "ENOSYS nr={nr} pc={:#x}", unsafe { (*cpu).pc - 4 });
                            unsafe { (*cpu).x[0] = neg(abi::ENOSYS) as u64; }
                            break;
                        }
                        Call::Gone => break,
                        Call::Killed(sig) => break 'run i32::from(sig),
                    }
                    if k.stopping || k.procs[&pid].signals.ready() { blocked = true; break; }
                }
            } else {
                self.translator_exit(&mut k, pid, &mut task, event);
            }
        };
        self.finish(&mut k, pid, task, status);
        status
    }
}

fn neg(errno: i32) -> i64 { -i64::from(errno) }
use process::{Call, trace};
