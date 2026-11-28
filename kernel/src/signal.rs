//! Linux arm64 process dispositions and per-task signal state.
use crate::{abi, mm::{Change, Mm}};
use std::collections::VecDeque;

mod altstack;
use altstack::AltStack;

#[cfg(feature = "xlat")]
mod frame;
#[cfg(feature = "xlat")]
pub(crate) use frame::{Delivery, map_trampoline, siginfo};
#[cfg(test)]
mod tests;

pub(crate) const SIGILL: u8 = 4;
pub(crate) const SIGTRAP: u8 = 5;
pub(crate) const SIGBUS: u8 = 7;
pub(crate) const SIGKILL: u8 = 9;
pub(crate) const SIGSEGV: u8 = 11;
pub(crate) const SIGPIPE: u8 = 13;
pub(crate) const SIGCHLD: u8 = 17;
pub(crate) const SIGCONT: u8 = 18;
const SIGSTOP: u8 = 19;
const SIGURG: u8 = 23;
const SIGWINCH: u8 = 28;
const SIG_IGN: u64 = 1;
const SA_NOCLDSTOP: u64 = 1;
const SA_NOCLDWAIT: u64 = 2;
const SA_SIGINFO: u64 = 4;
const SA_EXPOSE_TAGBITS: u64 = 0x800;
const SA_RESTORER: u64 = 0x0400_0000;
const SA_ONSTACK: u64 = 0x0800_0000;
const SA_RESTART: u64 = 0x1000_0000;
const SA_NODEFER: u64 = 0x4000_0000;
const SA_RESETHAND: u64 = 0x8000_0000;
const KNOWN_FLAGS: u64 = SA_NOCLDSTOP | SA_NOCLDWAIT | SA_SIGINFO | SA_EXPOSE_TAGBITS
    | SA_RESTORER | SA_ONSTACK | SA_RESTART | SA_NODEFER | SA_RESETHAND;

const fn bit(signo: u8) -> u64 { 1 << (signo - 1) }

/// Remove the lowest-numbered pending signal in `set` (SIGKILL and SIGSTOP
/// cannot be waited for; a synchronous fault is never taken this way).
pub(crate) fn take_waited(queue: &mut VecDeque<Event>, set: u64) -> Option<Event> {
    let set = maskable(set);
    let (i, _) = queue.iter().enumerate().filter(|(_, e)| !e.synchronous() && set & bit(e.signo) != 0).min_by_key(|(_, e)| e.signo)?;
    queue.remove(i)
}
fn maskable(mask: u64) -> u64 { mask & !(bit(SIGKILL) | bit(SIGSTOP)) }
fn word(bytes: &[u8], off: usize) -> u64 { u64::from_le_bytes(bytes[off..off+8].try_into().unwrap()) }
fn put(bytes: &mut [u8], off: usize, value: u64) { bytes[off..off+8].copy_from_slice(&value.to_le_bytes()); }

#[derive(Clone, Copy, Default)]
struct Action {
    handler: u64,
    flags: u64,
    restorer: u64,
    mask: u64,
}

#[derive(Clone, Copy)]
pub(crate) struct Event {
    pub(crate) signo: u8,
    code: i32,
    data: Data,
}

#[derive(Clone, Copy)]
enum Data {
    None,
    Fault(u64),
    Child { pid: u32, status: i32 },
    Sender(u32),
}

impl Event {
    pub(crate) fn simple(signo: u8) -> Self { Self { signo, code: 0x80, data: Data::None } }
    pub(crate) fn thread(signo: u8, pid: u32) -> Self { Self { signo, code: -6, data: Data::Sender(pid) } }
    /// kill(2): SI_USER with the sender's pid.
    pub(crate) fn user(signo: u8, pid: u32) -> Self { Self { signo, code: 0, data: Data::Sender(pid) } }
    pub(crate) fn fault(signo: u8, code: i32, addr: u64) -> Self { Self { signo, code, data: Data::Fault(addr) } }
    pub(crate) fn child(pid: u32, wait_status: i32) -> Self {
        let signal = wait_status & 0x7f;
        let (code, status) = if signal == 0 { (1, (wait_status >> 8) & 0xff) } else { (2, signal) };
        Self { signo: SIGCHLD, code, data: Data::Child { pid, status } }
    }
    fn synchronous(self) -> bool { matches!(self.data, Data::Fault(_)) }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Disposition { Ignore, Stop, Terminate, Catch }

#[derive(Clone)]
pub(crate) struct Actions([Action; 64]);

impl Default for Actions {
    fn default() -> Self { Self([Action::default(); 64]) }
}

impl Actions {
    pub(crate) fn exec(&mut self) {
        for action in &mut self.0 {
            if action.handler != SIG_IGN { action.handler = 0; }
            action.flags = 0;
            action.restorer = 0;
            action.mask = 0;
        }
        // Exec preserves the current thread's signal mask and pending signals.
    }

    fn get(&self, signo: u8) -> Action { self.0[usize::from(signo - 1)] }

    pub(crate) fn ignored(&self, signo: u8) -> bool {
        let handler = self.get(signo).handler;
        handler == SIG_IGN || handler == 0 && matches!(signo, SIGCHLD | SIGCONT | SIGURG | SIGWINCH)
    }

    #[cfg(feature = "xlat")]
    pub(crate) fn disposition_masks(&self) -> (u64, u64) {
        self.0.iter().enumerate().fold((0, 0), |(ignore, caught), (n, a)| match a.handler {
            0 => (ignore, caught),
            SIG_IGN => (ignore | 1 << n, caught),
            _ => (ignore, caught | 1 << n),
        })
    }

    pub(crate) fn auto_reap(&self) -> bool {
        let action = self.get(SIGCHLD);
        action.handler == SIG_IGN || action.flags & SA_NOCLDWAIT != 0
    }

    pub(crate) fn action(&mut self, mm: &mut Mm, [signo, new, old, size, ..]: [u64; 6]) -> Result<Change, i32> {
        if size != 8 || !(1..=64).contains(&signo) || (new != 0 && matches!(signo as u8, SIGKILL | SIGSTOP)) {
            return Err(abi::EINVAL);
        }
        let signo = signo as u8;
        let mut wire = [0; 32];
        let mut change = Change::default();
        let updated = if new == 0 { None } else {
            mm.copy_in(new, &mut wire)?;
            Some(Action { handler: word(&wire, 0), flags: word(&wire, 8) & KNOWN_FLAGS,
                restorer: word(&wire, 16), mask: maskable(word(&wire, 24)) })
        };
        if old != 0 {
            let value = self.get(signo);
            for (i, x) in [value.handler, value.flags, value.restorer, value.mask].into_iter().enumerate() {
                put(&mut wire, i * 8, x);
            }
            change = mm.copy_out(old, &wire)?;
        }
        if let Some(value) = updated {
            self.0[usize::from(signo - 1)] = value;
        }
        Ok(change)
    }
}

#[derive(Default)]
pub(crate) struct Signals {
    pending: VecDeque<Event>,
    mask: u64,
    wait_saved_mask: Option<u64>,
    stopped: bool,
    altstack: AltStack,
}

impl Signals {
    pub(crate) fn fork(&self, share_vm: bool) -> Self {
        Self { mask: self.mask, altstack: if share_vm { AltStack::default() } else { self.altstack }, ..Self::default() }
    }

    pub(crate) fn exec(&mut self) { self.altstack = AltStack::default(); }

    pub(crate) fn begin_wait_mask(&mut self, mask: u64) {
        self.wait_saved_mask = Some(std::mem::replace(&mut self.mask, maskable(mask)));
    }

    pub(crate) fn end_wait_mask(&mut self) {
        if let Some(mask) = self.wait_saved_mask.take() { self.mask = mask; }
    }

    pub(crate) fn procmask(&mut self, mm: &mut Mm, [how, set, old, size, ..]: [u64; 6]) -> Result<Change, i32> {
        if size != 8 { return Err(abi::EINVAL); }
        let mut change = Change::default();
        let next = if set == 0 { self.mask } else {
            let mut value = [0; 8];
            mm.copy_in(set, &mut value)?;
            let value = maskable(u64::from_le_bytes(value));
            match how as i32 {
                0 => self.mask | value,
                1 => self.mask & !value,
                2 => value,
                _ => return Err(abi::EINVAL),
            }
        };
        if old != 0 { change = mm.copy_out(old, &self.mask.to_le_bytes())?; }
        self.mask = next;
        Ok(change)
    }

    fn disposition(&self, actions: &Actions, event: Event) -> Disposition {
        let handler = actions.get(event.signo).handler;
        if event.synchronous() && (handler == SIG_IGN || self.mask & bit(event.signo) != 0) {
            return Disposition::Terminate;
        }
        match handler {
            SIG_IGN => Disposition::Ignore,
            0 => match event.signo {
                SIGCHLD | SIGCONT | SIGURG | SIGWINCH => Disposition::Ignore,
                SIGSTOP | 20..=22 => Disposition::Stop,
                _ => Disposition::Terminate,
            },
            _ => Disposition::Catch,
        }
    }

    pub(crate) fn post(&mut self, actions: &Actions, event: Event) {
        match event.signo {
            SIGCONT => {
                self.stopped = false;
                self.pending.retain(|e| !matches!(e.signo, SIGSTOP | 20..=22));
            }
            SIGSTOP | 20..=22 => self.pending.retain(|e| e.signo != SIGCONT),
            _ => (),
        }
        // Keep a blocked signal even if currently ignored: it might be caught by
        // the time it is unblocked. Standard signals coalesce; RT signals do not.
        if !event.synchronous() {
            if self.mask & bit(event.signo) == 0 && self.disposition(actions, event) == Disposition::Ignore { return; }
            if event.signo < 32 && self.pending.iter().any(|e| e.signo == event.signo) { return; }
        }
        self.pending.push_back(event);
    }

    fn next_index(&self) -> Option<usize> {
        self.pending.iter().enumerate().filter(|&(_, event)| {
            (!self.stopped || event.signo == SIGKILL) &&
            (event.synchronous() || self.mask & bit(event.signo) == 0)
        }).min_by_key(|&(_, event)| (!event.synchronous(), event.signo)).map(|(i, _)| i)
    }

    fn next_action(&mut self, actions: &Actions) -> Option<(usize, Event, Disposition)> {
        while let Some(i) = self.next_index() {
            let event = self.pending[i];
            let disposition = self.disposition(actions, event);
            if disposition != Disposition::Ignore { return Some((i, event, disposition)); }
            self.pending.remove(i);
        }
        None
    }

    pub(crate) fn ready(&self, actions: &Actions) -> bool {
        self.pending.iter().any(|&event| {
            (!self.stopped || event.signo == SIGKILL) &&
            (event.synchronous() || self.mask & bit(event.signo) == 0) &&
            self.disposition(actions, event) != Disposition::Ignore
        })
    }

    pub(crate) fn discard_ignored(&mut self, actions: &Actions, event: Event) {
        if self.disposition(actions, event) == Disposition::Ignore {
            self.pending.retain(|e| e.signo != event.signo || e.synchronous());
        }
    }

    pub(crate) fn continue_(&mut self) {
        self.stopped = false;
        self.pending.retain(|e| !matches!(e.signo, SIGSTOP | 20..=22));
    }

    pub(crate) fn blocks(&self, event: Event) -> bool { self.mask & bit(event.signo) != 0 }
    /// rt_sigtimedwait: take this thread's pending signal from `set`.
    pub(crate) fn take_waited(&mut self, set: u64) -> Option<Event> { take_waited(&mut self.pending, set) }
    pub(crate) fn stopped(&self) -> bool { self.stopped }
}
