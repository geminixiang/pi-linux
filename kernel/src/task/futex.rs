use super::*;
use crate::abi::{EAGAIN, EINVAL, ENOSYS, ETIMEDOUT};
use crate::mm::{Mm, futex::{HeldKey, Key}};
use std::collections::{BTreeSet, VecDeque};

const WAIT: u32 = 0;
const WAKE: u32 = 1;
const REQUEUE: u32 = 3;
const CMP_REQUEUE: u32 = 4;
const WAIT_BITSET: u32 = 9;
const WAKE_BITSET: u32 = 10;
const PRIVATE: u32 = 128;
const REALTIME: u32 = 256;

#[derive(Default)]
pub(super) struct Futexes {
    queue: VecDeque<Waiter>,
    woken: BTreeSet<u32>,
    // Tasks taken off the queue since the caller last asked whom to wake.
    notify: Vec<u32>,
}

struct Waiter {
    tid: u32,
    key: HeldKey,
    bits: u32,
    until: Option<Instant>,
}

impl Futexes {
    pub fn remove(&mut self, tid: u32) {
        self.woken.remove(&tid);
        self.queue.retain(|w| w.tid != tid);
    }

    pub fn wake(&mut self, key: Key, count: usize, bits: u32) -> usize {
        let mut woke = 0;
        self.queue.retain(|w| {
            if w.key.key != key || w.bits & bits == 0 || woke == count { return true; }
            self.woken.insert(w.tid);
            self.notify.push(w.tid);
            woke += 1;
            false
        });
        woke
    }

    /// The tasks the wakes since the last call took off the queue.
    pub fn take_notify(&mut self) -> Vec<u32> { std::mem::take(&mut self.notify) }

    pub fn call(&mut self, tid: u32, id: space::SpaceId, mm: &mut Mm, args: [u64; 6]) -> (Outcome, bool) {
        let r = self.dispatch(tid, id.0, mm, args);
        match r {
            Ok(result) => result,
            Err(errno) => (Outcome::Return(errno.ret(), Change::default()), false),
        }
    }

    fn dispatch(&mut self, tid: u32, id: u64, mm: &mut Mm, [addr, op, val, arg, to, val3]: [u64; 6]) -> Result<(Outcome, bool), Errno> {
        let op = op as u32;
        let cmd = op & !(PRIVATE | REALTIME);
        let private = op & PRIVATE != 0;
        if op & REALTIME != 0 && cmd != WAIT_BITSET { return Err(ENOSYS); }
        let bits = if matches!(cmd, WAIT_BITSET | WAKE_BITSET) { val3 as u32 } else { u32::MAX };
        if bits == 0 { return Err(EINVAL); }
        let ret = |n| Outcome::Return(n, Change::default());
        match cmd {
            WAIT | WAIT_BITSET => {
                if self.woken.remove(&tid) { return Ok((ret(0), false)); }
                let until = if let Some(w) = self.queue.iter().find(|w| w.tid == tid) { w.until } else {
                    let key = mm.futex_key(id, addr, private)?;
                    let until = if arg == 0 { None } else {
                        let clock = (cmd == WAIT_BITSET).then_some(if op & REALTIME != 0 { 0 } else { 1 });
                        Some(syscall::deadline(mm, arg, clock)?)
                    };
                    if mm.futex_value(addr)? != val as u32 { return Err(EAGAIN); }
                    self.queue.push_back(Waiter { tid, key, bits, until });
                    until
                };
                if until.is_some_and(|d| d <= Instant::now()) {
                    self.remove(tid);
                    return Err(ETIMEDOUT);
                }
                Ok((until.map_or(Outcome::Block, Outcome::Until), false))
            }
            WAKE | WAKE_BITSET => {
                // Linux reads the count as an int and wakes at least one waiter:
                // 0 and negative counts wake one (tests/boundary-args.c).
                let count = (val as i32).max(1) as usize;
                let key = mm.futex_key(id, addr, private)?;
                let woke = self.wake(key.key, count, bits);
                Ok((ret(woke as i64), woke != 0))
            }
            REQUEUE | CMP_REQUEUE => {
                if (val as i32) < 0 || (arg as i32) < 0 { return Err(EINVAL); }
                let from = mm.futex_key(id, addr, private)?;
                let target = mm.futex_key(id, to, private)?;
                if cmd == CMP_REQUEUE && mm.futex_value(addr)? != val3 as u32 { return Err(EAGAIN); }
                let woke = self.wake(from.key, val as u32 as usize, bits);
                let mut moved = 0;
                if target.key == from.key {
                    moved = self.queue.iter().filter(|w| w.key.key == from.key).take(arg as u32 as usize).count();
                } else {
                    let mut tail = VecDeque::new();
                    for _ in 0..self.queue.len() {
                        let mut w = self.queue.pop_front().unwrap();
                        if w.key.key == from.key && moved < arg as u32 as usize {
                            w.key = target.clone();
                            tail.push_back(w);
                            moved += 1;
                        } else {
                            self.queue.push_back(w);
                        }
                    }
                    self.queue.append(&mut tail);
                }
                Ok((ret((woke + moved) as i64), woke != 0))
            }
            _ => Err(ENOSYS),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mm::{FLOOR, MAP_ANON, MAP_PRIVATE, PAGE, READ, WRITE};

    #[test]
    fn requeue_moves_a_parked_waiter_without_waking_and_wake_respects_bits() {
        let mut mm = Mm::new(64 * PAGE as usize).unwrap();
        let (a, _) = mm.mmap(FLOOR, PAGE, READ | WRITE, MAP_PRIVATE | MAP_ANON).unwrap();
        let b = a + 4;
        let mut q = Futexes::default();
        let mut op = |tid, args| q.call(tid, space::SpaceId(1), &mut mm, args);
        assert!(matches!(op(1, [a, WAIT_BITSET.into(), 0, 0, 0, 4]), (Outcome::Block, false)));
        assert!(matches!(op(2, [a, CMP_REQUEUE.into(), 0, 1, b, 5]).0, Outcome::Return(v, _) if v == EAGAIN.ret()));
        assert!(matches!(op(2, [a, CMP_REQUEUE.into(), 0, 1, b, 0]), (Outcome::Return(1, _), false)));
        assert!(matches!(op(2, [b, WAKE_BITSET.into(), 1, 0, 0, 2]), (Outcome::Return(0, _), false)));
        assert!(matches!(op(2, [b, WAKE_BITSET.into(), 1, 0, 0, 4]), (Outcome::Return(1, _), true)));
        assert!(matches!(op(1, [a, WAIT_BITSET.into(), 0, 0, 0, 4]).0, Outcome::Return(0, _)));
    }
}
