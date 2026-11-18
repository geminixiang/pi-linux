use crate::{abi, fs::HostFs, loader, mm::Change, syscall::{self, Outcome, Syscalls}, xl};
use std::io::Write;
use std::path::Path;
use std::time::{Duration, Instant};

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

pub fn run(opts: Options<'_>, argv: &[&[u8]], env: &[&[u8]]) -> Result<Report, i32> {
    let start = Instant::now();
    let path = *argv.first().ok_or(abi::EINVAL)?;
    let fs = HostFs::open_root(opts.root)?;
    let mut image = loader::load(&fs, path, argv, env, opts.interpreter)?;
    let state = xl::State::new()?;
    let cpu = state.cpu.as_ptr();
    let cache = state.cache.as_ptr();
    let mut syscalls = Syscalls::new()?;
    let (base, len) = image.mm.pool_bounds();
    unsafe {
        (*cpu).pc = image.pc;
        (*cpu).sp = image.sp;
        xl::xl_cpu_set_pool(cpu, base.cast(), len);
        xl::xl_cpu_bind(cpu, image.mm.root(), cache);
        xl::xl_cache_set_regprof(cache, opts.regprof.into());
    }
    if opts.trace { eprintln!("execve({:?}, ...) = 0", String::from_utf8_lossy(path)); }
    let status = loop {
        let event = unsafe { xl::xl_run(cpu) };
        let regs = unsafe { &mut *cpu };
        let change = match event {
            xl::SYSCALL => {
                let nr = regs.x[8];
                let args = regs.x[..6].try_into().unwrap();
                let result = syscalls.call(&mut image.mm, &fs, nr, args);
                if opts.trace {
                    let ret = match result {
                        Outcome::Return(v, _) => v.to_string(), Outcome::Exit(_) => "?".into(),
                        Outcome::Unsupported => "-1 ENOSYS".into(),
                    };
                    eprintln!("{}({:#x}, {:#x}, {:#x}, {:#x}, {:#x}, {:#x}) = {ret}", syscall::name(nr), args[0], args[1], args[2], args[3], args[4], args[5]);
                }
                match result {
                    Outcome::Return(v, change) => { regs.x[0] = v as u64; change }
                    Outcome::Exit(status) => break status,
                    Outcome::Unsupported => {
                        let _ = writeln!(opts.log, "ENOSYS nr={nr} pc={:#x}", regs.pc - 4);
                        regs.x[0] = (-i64::from(abi::ENOSYS)) as u64;
                        Change::default()
                    }
                }
            }
            xl::FAULT | xl::CODE_WRITABLE => {
                if regs.fault_access & xl::ALIGN_FAULT != 0 {
                    let _ = writeln!(opts.log, "SIGBUS pc={:#x} addr={:#x} alignment", regs.pc, regs.fault_addr);
                    break 135;
                }
                let fix = if event == xl::FAULT {
                    image.mm.fault(regs.fault_addr, regs.fault_access as u8)
                } else { image.mm.protect_code(regs.fault_addr) };
                match fix {
                    Ok(change) => change,
                    Err(e) => {
                        let _ = writeln!(opts.log, "fault pc={:#x} addr={:#x} access={} errno={e}", regs.pc, regs.fault_addr, regs.fault_access);
                        break if e == abi::ENOMEM { 137 } else { 139 };
                    }
                }
            }
            xl::UNDEF | xl::BRK => {
                let loc = image.main.file_offset(regs.pc).map(|offset| (path, offset)).or_else(|| {
                    image.interpreter.as_ref()?.file_offset(regs.pc).map(|offset| (
                        opts.interpreter.unwrap_or(image.interpreter_path.as_deref().unwrap_or(b"<interpreter>")), offset))
                });
                let _ = writeln!(opts.log, "{} pc={:#x} word={:#010x} file={:?} offset={:#x}",
                    if event == xl::UNDEF { "SIGILL" } else { "SIGTRAP" }, regs.pc, regs.insn,
                    String::from_utf8_lossy(loc.map_or(b"?", |l| l.0)), loc.map_or(0, |l| l.1));
                break if event == xl::UNDEF { 132 } else { 133 };
            }
            xl::CACHE_FULL => Change { flush_code: true, flush_tlb: false },
            xl::POLL => Change::default(),
            _ => return Err(abi::EIO),
        };
        unsafe {
            if change.flush_tlb { xl::xl_tlb_flush(cpu); }
            if change.flush_code { xl::xl_cache_flush(cache); }
        }
    };
    let elapsed = start.elapsed();
    let mut stats = [0; 2];
    let mut regprof = [0; 32];
    unsafe {
        xl::xl_cache_stats(cache, stats.as_mut_ptr());
        if opts.regprof { xl::xl_regprof(cache, regprof.as_mut_ptr()); }
    }
    Ok(Report { status, blocks: stats[0], bytes: stats[1], regprof, elapsed })
}
