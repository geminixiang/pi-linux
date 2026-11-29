use crate::abi::{self, Errno};
use std::cmp::Reverse;
use std::collections::{BTreeMap, BinaryHeap};
use std::ptr;
use std::sync::{Arc, Mutex};
use std::sync::atomic::{AtomicU64, Ordering::{AcqRel, Acquire, Relaxed, Release}};

use crate::host::pool::Mapping;

use super::{CODE, Fault, LIMIT, PAGE, WRITE, file::{Backing, PageKey}, live::{LiveKey, profile::LiveProfile}};

pub(super) const FLAGS: u64 = PAGE - 1;
const SHARED: u64 = 1 << 4;

pub(super) struct FramePool {
    mapping: Mapping,
    refs: Vec<u32>,
    free: BinaryHeap<Reverse<usize>>,
    pub(super) live: BTreeMap<LiveKey, u64>,
    pub(super) live_profile: Option<LiveProfile>,
    file: BTreeMap<PageKey, u64>,
}

// SAFETY: the reservation owns raw bytes, not Rust references. A frame cannot be
// recycled while any page table owns it. All allocation state is under the
// pool mutex; translated code accesses only frames already installed in its mm.
unsafe impl Send for FramePool {}

impl FramePool {
    fn new(bytes: usize) -> Result<Self, Errno> {
        let bytes = bytes & !(FLAGS as usize);
        if bytes == 0 || bytes > isize::MAX as usize {
            return Err(abi::EINVAL);
        }
        let mapping = Mapping::new(bytes).map_err(|_| abi::ENOMEM)?;
        if mapping.base.as_ptr().addr() & FLAGS as usize != 0 {
            return Err(abi::ENOMEM);
        }
        Ok(Self { mapping, refs: Vec::new(), free: BinaryHeap::new(), live: BTreeMap::new(), live_profile: None, file: BTreeMap::new() })
    }

    /// Frames in the pool and frames free.
    pub(super) fn pages(&self) -> (usize, usize) { (self.mapping.len / PAGE as usize, self.available()) }

    fn available(&self) -> usize {
        self.mapping.len / PAGE as usize - self.refs.len() + self.free.len()
    }

    fn reclaim(&mut self, n: usize) {
        if self.available() >= n { return; }
        let keys = self.live.iter().filter(|(_, frame)| !self.shared(**frame))
            .map(|(key, _)| *key).take(n - self.available()).collect::<Vec<_>>();
        for key in keys {
            let frame = self.live.remove(&key).unwrap();
            self.release(frame);
        }
        if self.available() >= n { return; }
        let keys = self.file.iter().filter(|(_, frame)| !self.shared(**frame))
            .map(|(key, _)| *key).take(n - self.available()).collect::<Vec<_>>();
        for key in keys {
            let frame = self.file.remove(&key).unwrap();
            self.release(frame);
        }
    }

    pub(super) fn alloc(&mut self) -> Result<u64, Errno> {
        self.reclaim(1);
        let index = if let Some(Reverse(index)) = self.free.pop() {
            debug_assert_eq!(self.refs[index], 0);
            self.refs[index] = 1;
            // SAFETY: `index` was a frame of the reservation (refs has one entry per frame made).
            let frame = unsafe { self.mapping.base.as_ptr().add(index * PAGE as usize) };
            // SAFETY: a free frame: no page table or OwnedPage holds it, so nothing else uses it.
            unsafe { ptr::write_bytes(frame, 0, PAGE as usize) };
            return Ok(frame as u64);
        } else {
            if self.available() == 0 { return Err(abi::ENOMEM); }
            self.refs.push(1);
            self.refs.len() - 1
        };
        // SAFETY: `available` counted a frame never handed out, so `index` is inside the
        // reservation; it is demand-zero, so it needs no clearing.
        Ok(unsafe { self.mapping.base.as_ptr().add(index * PAGE as usize) } as u64)
    }

    fn index(&self, pte: u64) -> usize {
        ((pte & !FLAGS) as usize - self.mapping.base.as_ptr().addr()) / PAGE as usize
    }

    pub(super) fn retain(&mut self, pte: u64) {
        let index = self.index(pte);
        debug_assert_ne!(self.refs[index], 0);
        self.refs[index] += 1;
    }

    fn retain_leaf(&mut self, pte: u64) {
        self.retain(pte);
        if LiveProfile::tagged(pte) { self.live_profile.as_mut().unwrap().retain(pte); }
    }

    fn release_leaf(&mut self, pte: u64) {
        if LiveProfile::tagged(pte) { self.live_profile.as_mut().unwrap().release(pte); }
        self.release(pte);
    }

    pub(super) fn release(&mut self, pte: u64) {
        let index = self.index(pte);
        self.refs[index] -= 1;
        if self.refs[index] == 0 { self.free.push(Reverse(index)); }
    }

    pub(super) fn shared(&self, pte: u64) -> bool { self.refs[self.index(pte)] > 1 }

    #[cfg(test)]
    pub(super) fn ref_count(&self, pte: u64) -> u32 { self.refs[self.index(pte)] }
    #[cfg(test)]
    pub(super) fn snapshot_count(&self) -> usize { self.file.len() }

    fn copy_frame(&mut self, old: u64) -> Result<u64, Errno> {
        let frame = self.alloc()?;
        // SAFETY: `old` is a frame of this pool the caller holds, `frame` a new one: whole pages,
        // distinct. Guests sharing `old` may access it meanwhile, by raw accesses only (design.md §2).
        unsafe { ptr::copy_nonoverlapping((old & !FLAGS) as *const u8, frame as *mut u8, PAGE as usize) };
        self.release(old);
        Ok(frame | (old & FLAGS))
    }
}

pub(super) struct PageTable {
    pub(super) pool: Arc<Mutex<FramePool>>,
    root: u64,
}

impl PageTable {
    pub(super) fn new(bytes: usize) -> Result<Self, Errno> {
        Self::with_pool(Arc::new(Mutex::new(FramePool::new(bytes)?)))
    }

    fn with_pool(pool: Arc<Mutex<FramePool>>) -> Result<Self, Errno> {
        let root = pool.lock().unwrap().alloc()?;
        Ok(Self { pool, root })
    }

    pub(super) fn empty_peer(&self) -> Result<Self, Errno> { Self::with_pool(self.pool.clone()) }

    pub(super) fn fork(&mut self) -> Result<Self, Errno> {
        let child = self.empty_peer()?;
        let mut pool = self.pool.lock().unwrap();
        // The parent's writable entries are untouched until the whole child
        // table is allocated; on ENOMEM the child's Drop unwinds all retains.
        visit(self.root, 0, LIMIT, |va, _, old| {
            let table = path(child.root, va, &mut pool)?;
            pool.retain_leaf(old);
            let keep_write = if old & SHARED != 0 { old } else { old & !u64::from(WRITE) };
            slot(table, va >> 12).store(keep_write & !CODE, Relaxed);
            Ok(())
        })?;
        visit(self.root, 0, LIMIT, |_, pte, old| {
            if old & SHARED == 0 { pte.store(old & !u64::from(WRITE), Relaxed); }
            Ok(())
        })?;
        Ok(child)
    }

    pub(super) fn peak_pool_bytes(&self) -> usize {
        // alloc grows refs only when the free heap is empty, so every index
        // was simultaneously owned at least once, including tables and cache.
        self.pool.lock().unwrap().refs.len() * PAGE as usize
    }

    pub(super) fn audit_idle(&self, pinned: Option<(u64, u32)>) -> Result<usize, Errno> {
        let pool = self.pool.lock().unwrap();
        if !pool.live.is_empty() || pool.live_profile.as_ref().is_some_and(|p| !p.idle()) { return Err(abi::EIO); }
        let mut expected = vec![0; pool.refs.len()];
        expected[pool.index(self.root)] = 1;
        if let Some((frame, refs)) = pinned { expected[pool.index(frame)] += refs; }
        for &frame in pool.file.values() { expected[pool.index(frame)] += 1; }
        let mut seen = vec![false; expected.len()];
        for &Reverse(i) in pool.free.iter() {
            if i >= seen.len() || seen[i] || expected[i] != 0 { return Err(abi::EIO); }
            seen[i] = true;
        }
        if pool.refs != expected || seen.iter().zip(&expected).any(|(&free, &refs)| free != (refs == 0)) {
            return Err(abi::EIO);
        }
        Ok(expected.iter().filter(|&&n| n != 0).count())
    }

    pub(super) fn root(&self) -> *mut u64 { self.root as *mut u64 }

    pub(super) fn free_bytes(&self) -> usize { self.pool.lock().unwrap().available() * PAGE as usize }

    pub(super) fn bounds(&self) -> (*mut u8, usize) {
        let pool = self.pool.lock().unwrap();
        (pool.mapping.base.as_ptr(), pool.mapping.len)
    }

    pub(super) fn get(&self, va: u64) -> u64 {
        self.leaf(va).map_or(0, |pte| pte.load(Relaxed))
    }

    fn leaf(&self, va: u64) -> Option<&AtomicU64> {
        let l1 = slot(self.root, va >> 30).load(Relaxed);
        if l1 == 0 { return None; }
        let l2 = slot(l1, va >> 21).load(Relaxed);
        if l2 == 0 { return None; }
        Some(slot(l2, va >> 12))
    }

    pub(super) fn private_writable(&self, addrs: impl Iterator<Item = u64>) -> bool {
        let pool = self.pool.lock().unwrap();
        let mask = u64::from(WRITE) | CODE | SHARED;
        addrs.into_iter().all(|addr| {
            let pte = self.get(addr);
            pte & mask == u64::from(WRITE) && !pool.shared(pte)
        })
    }

    pub(super) fn ensure(&mut self, va: u64, perms: u8) -> Result<u64, Errno> {
        let old = self.get(va);
        if old != 0 { return Ok(old); }
        let _phase = crate::profile::fault(crate::profile::Fault::Anon);
        let mut pool = self.pool.lock().unwrap();
        let l2 = path(self.root, va, &mut pool)?;
        let new = pool.alloc()? | u64::from(perms);
        slot(l2, va >> 12).store(new, Release);
        Ok(new)
    }

    pub(super) fn ensure_shared(&mut self, va: u64, perms: u8, frame: u64, live_tmp: Option<bool>) -> Result<u64, Errno> {
        let mut pool = self.pool.lock().unwrap();
        let l2 = path(self.root, va, &mut pool)?;
        let tag = if pool.live_profile.is_some() { live_tmp.map_or(0, LiveProfile::tag) } else { 0 };
        let pte = frame | SHARED | u64::from(perms) | tag;
        pool.retain_leaf(pte);
        slot(l2, va >> 12).store(pte, Release);
        Ok(pte)
    }

    pub(super) fn ensure_file(&mut self, va: u64, perms: u8, backing: &Backing, delta: u64) -> Result<u64, Fault> {
        let old = self.get(va);
        if old != 0 { return Ok(old); }
        let _phase = crate::profile::fault(crate::profile::Fault::File);
        let key = backing.page(delta).ok_or(abi::EFAULT)?;
        // Read outside the allocator lock: a TmpFs source may own pool frames.
        let mut pool = self.pool.lock().unwrap();
        let frame = if let Some(&frame) = pool.file.get(&key) { frame } else {
            drop(pool);
            let bytes = backing.load(key)?;
            pool = self.pool.lock().unwrap();
            if let Some(&frame) = pool.file.get(&key) { frame } else {
                let frame = pool.alloc()?;
                // The new frame is unobservable until installed in a page table.
                // SAFETY: as just said; `bytes` is at most one page (backing.load).
                unsafe { ptr::copy_nonoverlapping(bytes.as_ptr(), frame as *mut u8, bytes.len()); }
                pool.file.insert(key, frame);
                frame
            }
        };
        pool.retain(frame); // path allocation may otherwise recycle this frame
        let l2 = match path(self.root, va, &mut pool) {
            Ok(l2) => l2,
            Err(e) => { pool.release(frame); return Err(e.into()); }
        };
        let pte = frame | u64::from(perms & !WRITE);
        slot(l2, va >> 12).store(pte, Release);
        Ok(pte)
    }

    pub(super) fn prepare_move(&mut self, from: u64, end: u64, to: u64) -> Result<(), Errno> {
        let mut pool = self.pool.lock().unwrap();
        visit(self.root, from, end, |v, _, _| { path(self.root, to + v - from, &mut pool)?; Ok(()) })
    }

    pub(super) fn move_present(&mut self, from: u64, end: u64, to: u64) -> bool {
        let mut code = false;
        visit(self.root, from, end, |v, pte, old| {
            self.leaf(to + v - from).unwrap().store(old & !CODE, Relaxed);
            pte.store(0, Relaxed);
            code |= old & CODE != 0;
            Ok(())
        }).unwrap();
        code
    }

    pub(super) fn make_private(&mut self, start: u64, end: u64) -> Result<(), Errno> {
        let mut pool = self.pool.lock().unwrap();
        if end - start > PAGE {
            let mut needed = 0;
            visit(self.root, start, end, |_, _, old| {
                needed += usize::from(old & SHARED == 0 && pool.shared(old));
                Ok(())
            })?;
            pool.reclaim(needed);
            if needed > pool.available() { return Err(abi::ENOMEM); }
        }
        visit(self.root, start, end, |_, pte, old| {
            if old & SHARED == 0 && pool.shared(old) {
                let _phase = crate::profile::fault(crate::profile::Fault::Cow);
                pte.store(pool.copy_frame(old)?, Relaxed);
            }
            Ok(())
        })
    }

    /// The mm is stopped and no block survives in its bound arena. This
    /// changes no frame or guest permission, so it needs no TLB flush.
    pub(super) fn retire_code(&mut self) {
        visit(self.root, 0, LIMIT, |_, pte, old| {
            if old & CODE != 0 { pte.store(old & !CODE, Relaxed); }
            Ok(())
        }).unwrap();
    }

    /// A walker may mark CODE concurrently. Re-evaluate against the entry
    /// that won, rather than overwriting its decision with a stale load.
    pub(super) fn change(&mut self, va: u64, f: impl FnMut(u64) -> u64) {
        if let Some(pte) = self.leaf(va) { change_leaf(pte, pte.load(Acquire), f); }
    }

    /// Visit only allocated page-table subtrees. Zero returned by `f` frees the leaf.
    pub(super) fn change_range(&mut self, start: u64, end: u64, mut f: impl FnMut(u64) -> u64) {
        let mut pool = self.pool.lock().unwrap();
        visit(self.root, start, end, |_, pte, old| {
            let new = f(old);
            pte.store(new, Relaxed);
            if new == 0 { pool.release_leaf(old); }
            Ok(())
        }).unwrap();
    }
}

impl Drop for PageTable {
    fn drop(&mut self) {
        let mut pool = self.pool.lock().unwrap();
        fn drop_tree(pool: &mut FramePool, table: u64, depth: u8) {
            for index in 0..512 {
                let child = slot(table, index).load(Relaxed);
                if child == 0 { continue; }
                if depth == 0 { pool.release_leaf(child); } else { drop_tree(pool, child, depth - 1); }
            }
            pool.release(table);
        }
        drop_tree(&mut pool, self.root, 2);
    }
}

fn path(root: u64, va: u64, pool: &mut FramePool) -> Result<u64, Errno> {
    let mut table = root;
    for shift in [30, 21] {
        let entry = slot(table, va >> shift);
        let mut child = entry.load(Relaxed);
        if child == 0 {
            child = pool.alloc()?;
            entry.store(child, Release);
        }
        table = child;
    }
    Ok(table)
}

fn visit(
    root: u64, start: u64, end: u64, mut f: impl FnMut(u64, &AtomicU64, u64) -> Result<(), Errno>,
) -> Result<(), Errno> {
    let mut va = start;
    while va < end {
        let l1 = slot(root, va >> 30).load(Relaxed);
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
            if old != 0 { f(va, pte, old)?; }
            va += PAGE;
        }
    }
    Ok(())
}

// Installed table frames are aligned and retained until that table drops.
// C lock-free walkers can mark CODE. Destructive updates and reclamation
// require the mm's run leases to be drained.
fn slot(table: u64, index: u64) -> &'static AtomicU64 {
    // SAFETY: as just said: `table` is an installed table frame, so the 512 aligned words are
    // there; the 'static is wider than true, and every caller uses the slot within one walk.
    unsafe { &*(table as *const AtomicU64).add((index & 511) as usize) }
}

fn change_leaf(pte: &AtomicU64, mut old: u64, mut f: impl FnMut(u64) -> u64) {
    while old != 0 {
        match pte.compare_exchange(old, f(old), AcqRel, Acquire) {
            Ok(_) => break,
            Err(seen) => old = seen,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mm::{EXEC, READ};

    #[test]
    fn code_and_write_recheck_the_winner() {
        let rx = PAGE | u64::from(READ | EXEC);
        let pte = AtomicU64::new(rx);
        let writer_read = pte.load(Acquire);
        // Model xl_code_page claiming CODE while the writer is off-core.
        pte.compare_exchange(rx, rx | CODE, AcqRel, Acquire).unwrap();
        let mut flush = false;
        change_leaf(&pte, writer_read, |old| {
            flush |= old & CODE != 0;
            (old | u64::from(WRITE)) & !CODE
        });
        assert!(flush);
        assert_eq!(pte.load(Acquire), rx | u64::from(WRITE));

        pte.store(rx, Release);
        let translator_read = pte.load(Acquire);
        change_leaf(&pte, rx, |old| old | u64::from(WRITE));
        let observed = pte.compare_exchange(translator_read, translator_read | CODE, AcqRel, Acquire).unwrap_err();
        assert_ne!(observed & u64::from(WRITE), 0);
        assert_eq!(pte.load(Acquire) & CODE, 0);
    }
}
