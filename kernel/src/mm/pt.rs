use std::cmp::Reverse;
use std::collections::BinaryHeap;
use std::ptr;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

use crate::host::pool::Mapping;

use super::{errno, PAGE};

pub(super) const FLAGS: u64 = PAGE - 1;

struct FramePool {
    mapping: Mapping,
    next: usize,
    free: BinaryHeap<Reverse<usize>>,
}

impl FramePool {
    fn new(bytes: usize) -> Result<Self, i32> {
        let bytes = bytes & !(FLAGS as usize);
        if bytes == 0 || bytes > isize::MAX as usize {
            return Err(errno::EINVAL);
        }
        let mapping = Mapping::new(bytes).map_err(|_| errno::ENOMEM)?;
        if mapping.base.as_ptr().addr() & FLAGS as usize != 0 {
            return Err(errno::ENOMEM);
        }
        Ok(Self { mapping, next: 0, free: BinaryHeap::new() })
    }

    fn alloc(&mut self) -> Result<u64, i32> {
        if let Some(Reverse(offset)) = self.free.pop() {
            let frame = unsafe { self.mapping.base.as_ptr().add(offset) };
            unsafe { ptr::write_bytes(frame, 0, PAGE as usize) };
            return Ok(frame as u64);
        }
        if self.next == self.mapping.len {
            return Err(errno::ENOMEM);
        }
        let frame = unsafe { self.mapping.base.as_ptr().add(self.next) };
        self.next += PAGE as usize;
        Ok(frame as u64)
    }

    fn free(&mut self, frame: u64) {
        let offset = frame as usize - self.mapping.base.as_ptr().addr();
        debug_assert!(offset < self.next && offset & FLAGS as usize == 0);
        self.free.push(Reverse(offset));
    }
}

pub(super) struct PageTable {
    pool: FramePool,
    root: u64,
}

impl PageTable {
    pub(super) fn new(bytes: usize) -> Result<Self, i32> {
        let mut pool = FramePool::new(bytes)?;
        let root = pool.alloc()?;
        Ok(Self { pool, root })
    }

    pub(super) fn root(&self) -> *mut u64 {
        self.root as *mut u64
    }

    pub(super) fn bounds(&self) -> (*mut u8, usize) {
        (self.pool.mapping.base.as_ptr(), self.pool.mapping.len)
    }

    pub(super) fn get(&self, va: u64) -> u64 {
        let l1 = slot(self.root, va >> 30).load(Relaxed);
        if l1 == 0 { return 0; }
        let l2 = slot(l1, va >> 21).load(Relaxed);
        if l2 == 0 { return 0; }
        slot(l2, va >> 12).load(Relaxed)
    }

    fn path(&mut self, va: u64) -> Result<u64, i32> {
        let mut table = self.root;
        for shift in [30, 21] {
            let entry = slot(table, va >> shift);
            let mut child = entry.load(Relaxed);
            if child == 0 {
                child = self.pool.alloc()?;
                entry.store(child, Relaxed);
            }
            table = child;
        }
        Ok(table)
    }

    pub(super) fn ensure(&mut self, va: u64, perms: u8) -> Result<u64, i32> {
        let l2 = self.path(va)?;
        let pte = slot(l2, va >> 12);
        let old = pte.load(Relaxed);
        if old != 0 { return Ok(old); }
        let new = self.pool.alloc()? | u64::from(perms);
        pte.store(new, Relaxed);
        Ok(new)
    }

    pub(super) fn change(&mut self, va: u64, f: impl FnOnce(u64) -> u64) {
        let l1 = slot(self.root, va >> 30).load(Relaxed);
        if l1 == 0 { return; }
        let l2 = slot(l1, va >> 21).load(Relaxed);
        if l2 == 0 { return; }
        let pte = slot(l2, va >> 12);
        let old = pte.load(Relaxed);
        if old != 0 { pte.store(f(old), Relaxed); }
    }

    /// Visit only allocated page-table subtrees. Zero returned by `f` frees the leaf.
    pub(super) fn change_range(&mut self, start: u64, end: u64, mut f: impl FnMut(u64) -> u64) {
        let mut va = start;
        while va < end {
            let l1 = slot(self.root, va >> 30).load(Relaxed);
            if l1 == 0 {
                va = ((va >> 30) + 1) << 30;
                continue;
            }
            let l2 = slot(l1, va >> 21).load(Relaxed);
            let limit = end.min(((va >> 21) + 1) << 21);
            if l2 == 0 {
                va = limit;
                continue;
            }
            while va < limit {
                let pte = slot(l2, va >> 12);
                let old = pte.load(Relaxed);
                if old != 0 {
                    let new = f(old);
                    pte.store(new, Relaxed);
                    if new == 0 { self.pool.free(old & !FLAGS); }
                }
                va += PAGE;
            }
        }
    }
}

// Used only on installed table frames, retained until PageTable drops. Every slot
// is zero-initialized and naturally aligned. C atomically sets the CODE bit; the
// single-task kernel never runs or frees an mm concurrently with an xl_run call.
fn slot(table: u64, index: u64) -> &'static AtomicU64 {
    unsafe { &*(table as *const AtomicU64).add((index & 511) as usize) }
}
