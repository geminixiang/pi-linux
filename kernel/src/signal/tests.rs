use super::*;
use crate::mm::PAGE;

fn fixture() -> (Signals, Mm, u64) {
    let mut mm = Mm::new(32 * PAGE as usize).unwrap();
    let (addr, _) = mm.mmap(0, 4 * PAGE, 3, 0x22).unwrap();
    (Signals::default(), mm, addr)
}

#[test]
fn child_signal_is_masked_coalesced_and_not_inherited_pending() {
    let (mut s, mut mm, a) = fixture();
    let mut action = [0; 32];
    put(&mut action, 0, 0x400000);
    put(&mut action, 8, SA_RESTART);
    mm.copy_out(a, &action).unwrap();
    s.action(&mut mm, [SIGCHLD.into(), a, 0, 8, 0, 0]).unwrap();
    mm.copy_out(a, &(bit(SIGCHLD) | bit(SIGKILL)).to_le_bytes()).unwrap();
    s.procmask(&mut mm, [0, a, 0, 8, 0, 0]).unwrap();
    assert_eq!(s.mask, bit(SIGCHLD));
    s.post(Event::child(123, 4 << 8));
    s.post(Event::child(124, 2));
    assert!(!s.ready());
    assert_eq!(s.pending.len(), 1);
    let child = s.fork();
    assert_eq!(child.mask, s.mask);
    assert_eq!(child.get(SIGCHLD).handler, 0x400000);
    assert!(child.pending.is_empty());
    s.procmask(&mut mm, [1, a, 0, 8, 0, 0]).unwrap();
    assert!(s.ready());
    let (event, disposition) = s.take().unwrap();
    assert!(disposition == Disposition::Catch);
    assert!(matches!(event.data, Data::Child { pid: 123, status: 4 }));
    assert!(!s.ready());
}

#[test]
fn exec_resets_caught_dispositions_and_keeps_ignores_and_mask() {
    let mut s = Signals::default();
    s.actions[usize::from(SIGCHLD - 1)].handler = 0x1000;
    s.actions[usize::from(SIGPIPE - 1)].handler = 1;
    s.mask = bit(SIGCHLD);
    s.post(Event::child(12, 0));
    s.exec();
    assert_eq!(s.get(SIGCHLD).handler, 0);
    assert_eq!(s.get(SIGPIPE).handler, 1);
    assert_eq!(s.mask, bit(SIGCHLD));
    assert_eq!(s.pending.len(), 1);
    s.post(Event::fault(SIGSEGV, 1, 0x1234));
    assert!(s.ready());
    assert!(matches!(s.take(), Some((_, Disposition::Terminate))));
}

#[cfg(feature = "xlat")]
#[test]
fn aarch64_frame_round_trip_restores_guest_edits_and_syscall_restart_pc() {
    use crate::xl;
    let (mut s, mut mm, a) = fixture();
    let state = xl::State::new(false).unwrap();
    // This state is not runnable and owned exclusively here.
    let cpu = unsafe { &mut *state.cpu.as_ptr() };
    cpu.sp = a + 4 * PAGE;
    cpu.pc = 0x104;
    cpu.nzcv = 0xa000_0000;
    cpu.x[0] = 314;
    cpu.x[30] = 111;
    cpu.v[9] = [99; 16];
    s.actions[usize::from(SIGCHLD - 1)] = Action { handler: 0x300, flags: SA_RESTART, ..Action::default() };
    s.post(Event::child(20, 7 << 8));
    assert!(matches!(s.deliver(&mut mm, cpu, true), Delivery::Handler(_)));
    assert_eq!((cpu.pc, cpu.x[0], cpu.x[1], cpu.x[2]), (0x300, 17, cpu.sp, cpu.sp + 128));
    let mut info = [0; 32];
    mm.copy_in(cpu.x[1], &mut info).unwrap();
    assert_eq!(&info[16..20], &20u32.to_le_bytes());
    assert_eq!(&info[24..28], &7u32.to_le_bytes());
    let mut ctx = [0; 464];
    mm.copy_in(cpu.x[2], &mut ctx).unwrap();
    assert_eq!(word(&ctx, 184), 314);
    assert_eq!(word(&ctx, 440), 0x100);
    mm.copy_out(cpu.x[2] + 184, &700u64.to_le_bytes()).unwrap();
    cpu.v[9] = [0; 16];
    s.sigreturn(&mut mm, cpu).unwrap();
    assert_eq!((cpu.pc, cpu.x[0], cpu.x[30]), (0x100, 700, 111));
    assert_eq!(cpu.nzcv, 0xa000_0000);
    assert_eq!(cpu.v[9], [99; 16]);
    assert_eq!(cpu.sp, a + 4 * PAGE);
    assert_eq!(s.mask, 0);
}
