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
    let mut actions = Actions::default();
    let mut action = [0; 32];
    put(&mut action, 0, 0x400000);
    put(&mut action, 8, SA_RESTART);
    mm.copy_out(a, &action).unwrap();
    actions.action(&mut mm, [SIGCHLD.into(), a, 0, 8, 0, 0]).unwrap();
    mm.copy_out(a, &(bit(SIGCHLD) | bit(SIGKILL)).to_le_bytes()).unwrap();
    s.procmask(&mut mm, [0, a, 0, 8, 0, 0]).unwrap();
    assert_eq!(s.mask, bit(SIGCHLD));
    s.post(&actions, Event::child(123, 4 << 8));
    s.post(&actions, Event::child(124, 2));
    assert!(!s.ready(&actions));
    assert_eq!(s.pending.len(), 1);
    let child = s.fork(false);
    assert_eq!(child.mask, s.mask);
    assert_eq!(actions.clone().get(SIGCHLD).handler, 0x400000);
    assert!(child.pending.is_empty());
    s.procmask(&mut mm, [1, a, 0, 8, 0, 0]).unwrap();
    assert!(s.ready(&actions));
    let (index, event, disposition) = s.next_action(&actions).unwrap();
    s.pending.remove(index);
    assert!(disposition == Disposition::Catch);
    assert!(matches!(event.data, Data::Child { pid: 123, status: 4 }));
    assert!(!s.ready(&actions));
}

#[test]
fn exec_resets_caught_dispositions_and_keeps_ignores_and_mask() {
    let mut s = Signals::default();
    let mut actions = Actions::default();
    actions.0[usize::from(SIGCHLD - 1)].handler = 0x1000;
    actions.0[usize::from(SIGPIPE - 1)].handler = 1;
    s.mask = bit(SIGCHLD);
    s.post(&actions, Event::child(12, 0));
    s.exec();
    actions.exec();
    assert_eq!(actions.get(SIGCHLD).handler, 0);
    assert_eq!(actions.get(SIGPIPE).handler, 1);
    assert_eq!(s.mask, bit(SIGCHLD));
    assert_eq!(s.pending.len(), 1);
    s.post(&actions, Event::fault(SIGSEGV, 1, 0x1234));
    assert!(s.ready(&actions));
    assert!(matches!(s.next_action(&actions), Some((_, _, Disposition::Terminate))));
}

#[test]
fn aarch64_frame_round_trip_restores_guest_edits_and_syscall_restart_pc() {
    use crate::xl;
    let (mut s, mut mm, a) = fixture();
    let mut actions = Actions::default();
    let state = xl::State::new(false).unwrap();
    // This state is not runnable and owned exclusively here.
    // SAFETY: as just said; the reference ends before `state` drops.
    let cpu = unsafe { &mut *state.cpu.as_ptr() };
    cpu.sp = a + 4 * PAGE;
    cpu.pc = 0x104;
    cpu.nzcv = 0xa000_0000;
    cpu.x[0] = 314;
    cpu.x[30] = 111;
    cpu.v[9] = [99; 16];
    actions.0[usize::from(SIGCHLD - 1)] = Action { handler: 0x300, flags: SA_RESTART | SA_ONSTACK, ..Action::default() };
    let mut alt = [0; 24];
    put(&mut alt, 0, a);
    put(&mut alt, 16, 2 * PAGE);
    mm.copy_out(a, &alt).unwrap();
    s.sigaltstack(&mut mm, cpu.sp, a, 0).unwrap();
    s.post(&actions, Event::child(20, 7 << 8));
    // The signal frame spans the present altstack page and an absent page.
    // A direct attempt must not consume the pending signal or adjust the
    // syscall PC until it knows both pages can be written without revocation.
    mm.set_try_copy_out(true);
    let _ = s.deliver(&mut actions, &mut mm, cpu, true);
    mm.set_try_copy_out(false);
    assert!(s.ready(&actions));
    assert_eq!((cpu.pc, cpu.x[0], cpu.sp, s.mask), (0x104, 314, a + 4 * PAGE, 0));
    mm.fault(a + PAGE, crate::mm::WRITE).unwrap();
    mm.set_try_copy_out(true);
    assert!(matches!(s.deliver(&mut actions, &mut mm, cpu, true), Delivery::Handler(change)
        if change == crate::mm::Change::default()));
    mm.set_try_copy_out(false);
    assert_eq!((cpu.pc, cpu.x[0], cpu.x[1], cpu.x[2]), (0x300, 17, cpu.sp, cpu.sp + 128));
    assert!((a..a + 2 * PAGE).contains(&cpu.sp));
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
