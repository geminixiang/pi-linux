//! Linux arm64 UAPI: siginfo_t, ucontext and the fpsimd_context record.
use super::*;
use crate::{mm::{EXEC, PAGE, READ}, xl};

const TRAMPOLINE: u64 = 0x7f_ffff_0000;
const INFO_SIZE: usize = 128;
const UC: usize = INFO_SIZE;
const STACK: usize = UC + 16;
const MASK: usize = UC + 40;
const MCONTEXT: usize = UC + 176;
const REGS: usize = MCONTEXT + 8;
const SP: usize = REGS + 31 * 8;
const PC: usize = SP + 8;
const PSTATE: usize = PC + 8;
const RECORDS: usize = MCONTEXT + 288;
const FRAME_SIZE: usize = RECORDS + 4096;
const FPSIMD_MAGIC: u32 = 0x4650_8001;
const FPSIMD_SIZE: u32 = 16 + 32 * 16;
const NZCV: u64 = 0xf000_0000;

pub(crate) fn map_trampoline(mm: &mut Mm) -> Result<(), Errno> {
    mm.map_elf(TRAMPOLINE, TRAMPOLINE + PAGE, READ | EXEC)?;
    // mov x8, #139; svc #0; brk #0 (rt_sigreturn never returns here).
    let code = [0xd280_1168u32, 0xd400_0001, 0xd420_0000].map(u32::to_le_bytes);
    mm.populate(TRAMPOLINE, code.as_flattened())
}

pub(crate) enum Delivery { Idle, Handler(Change), Terminate(u8), Stop, RetryStopped }

fn put32(bytes: &mut [u8], off: usize, value: u32) { bytes[off..off+4].copy_from_slice(&value.to_le_bytes()); }
fn word32(bytes: &[u8], off: usize) -> u32 { u32::from_le_bytes(bytes[off..off+4].try_into().unwrap()) }

/// siginfo_t: signo, errno (0), code, then the fault address, or the child's
/// pid and status, or the sender's pid.
pub(crate) fn siginfo(event: Event) -> [u8; INFO_SIZE] {
    let mut bytes = [0; INFO_SIZE];
    put32(&mut bytes, 0, u32::from(event.signo));
    put32(&mut bytes, 8, event.code as u32);
    match event.data {
        Data::Fault(addr) => put(&mut bytes, 16, addr),
        Data::Child { pid, status } => {
            put32(&mut bytes, 16, pid);
            put32(&mut bytes, 24, status as u32);
        }
        Data::Sender(pid) => put32(&mut bytes, 16, pid),
        Data::None => (),
    }
    bytes
}

fn frame(cpu: &xl::Cpu, event: Event, mask: u64, altstack: AltStack) -> [u8; FRAME_SIZE] {
    let mut bytes = [0; FRAME_SIZE];
    bytes[..INFO_SIZE].copy_from_slice(&siginfo(event));
    if let Data::Fault(addr) = event.data { put(&mut bytes, MCONTEXT, addr); }
    bytes[STACK..MASK].copy_from_slice(&altstack.encode(cpu.sp));
    put(&mut bytes, MASK, mask);
    for (i, value) in cpu.x.into_iter().enumerate() { put(&mut bytes, REGS + i * 8, value); }
    put(&mut bytes, SP, cpu.sp);
    put(&mut bytes, PC, cpu.pc);
    put(&mut bytes, PSTATE, cpu.nzcv & NZCV);
    put32(&mut bytes, RECORDS, FPSIMD_MAGIC);
    put32(&mut bytes, RECORDS + 4, FPSIMD_SIZE);
    put32(&mut bytes, RECORDS + 8, cpu.fpsr);
    put32(&mut bytes, RECORDS + 12, cpu.fpcr);
    bytes[RECORDS + 16..RECORDS + FPSIMD_SIZE as usize].copy_from_slice(cpu.v.as_flattened());
    bytes
}

impl Signals {
    // `cpu` is the kernel's live translator state, held without a run lease.
    pub(crate) fn deliver(&mut self, actions: &mut Actions, mm: &mut Mm, cpu: &mut xl::Cpu, blocked: bool) -> Delivery {
        let Some((index, event, disposition)) = self.next_action(actions) else { self.end_wait_mask(); return Delivery::Idle; };
        let action = actions.get(event.signo);
        let sp = if disposition == Disposition::Catch {
            self.altstack.top(cpu.sp, action.flags & SA_ONSTACK != 0).checked_sub(FRAME_SIZE as u64).map(|s| s & !15)
        } else { None };
        // A stopped retry must see the same pending signal and unchanged
        // regs/masks. Check the whole frame before committing anything.
        if let Some(sp) = sp && mm.check_copy_out(sp, FRAME_SIZE).is_err() { return Delivery::RetryStopped; }
        self.pending.remove(index);
        match disposition {
            Disposition::Ignore => unreachable!(),
            Disposition::Terminate => return Delivery::Terminate(event.signo),
            Disposition::Stop => { self.end_wait_mask(); self.stopped = true; return Delivery::Stop; }
            Disposition::Catch => (),
        }
        let Some(sp) = sp else { return Delivery::Terminate(SIGSEGV); };
        if blocked {
            if action.flags & SA_RESTART != 0 { cpu.pc -= 4; }
            else { cpu.x[0] = abi::EINTR.ret() as u64; }
        }
        let saved_mask = self.wait_saved_mask.take().unwrap_or(self.mask);
        let bytes = frame(cpu, event, saved_mask, self.altstack);
        let change = match mm.copy_out(sp, &bytes) {
            Ok(change) => change,
            Err(Fail::Errno(abi::ENOMEM)) => return Delivery::Terminate(SIGKILL),
            // No retry comes back here: the frame's range passed check_copy_out above.
            Err(_) => return Delivery::Terminate(SIGSEGV),
        };
        self.altstack = self.altstack.disarm();
        self.mask |= action.mask;
        if action.flags & SA_NODEFER == 0 { self.mask |= bit(event.signo); }
        if action.flags & SA_RESETHAND != 0 { actions.0[usize::from(event.signo - 1)].handler = 0; }
        cpu.x[0] = u64::from(event.signo);
        cpu.x[1] = sp;
        cpu.x[2] = sp + UC as u64;
        cpu.x[30] = if action.flags & SA_RESTORER != 0 { action.restorer } else { TRAMPOLINE };
        cpu.sp = sp;
        cpu.pc = action.handler;
        Delivery::Handler(change)
    }

    pub(crate) fn sigreturn(&mut self, mm: &mut Mm, cpu: &mut xl::Cpu) -> Result<(), Errno> {
        // The guest may change its saved registers and mask. Check the whole
        // frame before committing; reject non-EL0 state and malformed records.
        if cpu.sp & 15 != 0 { return Err(abi::EFAULT); }
        let mut bytes = [0; FRAME_SIZE];
        mm.copy_in(cpu.sp, &mut bytes)?;
        let pstate = word(&bytes, PSTATE);
        let terminator = RECORDS + FPSIMD_SIZE as usize;
        if pstate & 0x1f != 0 || word32(&bytes, RECORDS) != FPSIMD_MAGIC ||
            word32(&bytes, RECORDS + 4) != FPSIMD_SIZE || word(&bytes, terminator) != 0 {
            return Err(abi::EFAULT);
        }
        self.altstack = AltStack::decode(&bytes[STACK..MASK], true).map_err(|_| abi::EFAULT)?;
        self.mask = maskable(word(&bytes, MASK));
        for (i, value) in cpu.x.iter_mut().enumerate() { *value = word(&bytes, REGS + i * 8); }
        cpu.sp = word(&bytes, SP);
        cpu.pc = word(&bytes, PC);
        cpu.nzcv = pstate & NZCV;
        cpu.fpsr = word32(&bytes, RECORDS + 8);
        cpu.fpcr = word32(&bytes, RECORDS + 12);
        cpu.v.as_flattened_mut().copy_from_slice(&bytes[RECORDS + 16..terminator]);
        Ok(())
    }
}
