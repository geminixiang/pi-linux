pub(super) mod profile;

use super::{Fault, PAGE, PoolFrames, page_down, file::read_page, owned::OwnedPage};
use crate::host::map_error;
use std::{fs::File, os::unix::fs::FileExt, sync::{Arc, atomic::{AtomicU64, Ordering::Relaxed}}};

pub(super) type LiveKey = (u64, u64, u64);

#[derive(Clone)]
pub(super) struct LiveBacking { pub file: Arc<LiveFile>, pub offset: u64, pub may_write: bool }

// The kernel lock serializes file writes and faults across all address spaces.
// The pool lock only protects the index and frame ownership, not the file I/O.
pub(crate) struct LiveFile {
    dev: u64,
    inode: u64,
    size: AtomicU64,
    pages: LivePages,
    pool: PoolFrames,
}

enum LivePages {
    Store { file: File, _pin: Arc<u64> }, // the same node pin used by open descriptions
    Tmp(Arc<super::TmpObject>),
}

impl LiveFile {
    pub(crate) fn store(dev: u64, inode: Arc<u64>, size: u64, file: File, pool: PoolFrames) -> Self {
        Self { dev, inode: *inode, size: AtomicU64::new(size), pages: LivePages::Store { file, _pin: inode }, pool }
    }

    pub(crate) fn tmp(dev: u64, inode: u64, size: u64, object: Arc<super::TmpObject>, pool: PoolFrames) -> Self {
        Self { dev, inode, size: AtomicU64::new(size), pages: LivePages::Tmp(object), pool }
    }

    fn key(&self, off: u64) -> LiveKey { (self.dev, self.inode, off / PAGE) }
    pub(super) fn id(&self) -> (u64, u64) { (self.dev, self.inode) }
    fn end_key(&self) -> LiveKey { (self.dev, self.inode, u64::MAX) }

    pub(super) fn is_tmp(&self) -> bool { matches!(self.pages, LivePages::Tmp(_)) }

    pub(super) fn mark_shared_writable(&self) {
        if let LivePages::Tmp(object) = &self.pages { object.mark_shared_writable(); }
    }

    pub(crate) fn publish(&self, off: u64, bytes: &[u8], size: u64) {
        debug_assert!(!self.is_tmp());
        let len = size.saturating_sub(off).min(bytes.len() as u64);
        if len != 0 {
            let end = off + len;
            let mut pool = self.pool.0.lock().unwrap();
            let mut published = 0;
            for (&(_, _, index), &frame) in pool.live.range(self.key(off)..=self.key(end - 1)) {
                let base = index * PAGE;
                let at = off.max(base);
                let n = (end.min(base + PAGE) - at) as usize;
                published += n as u64;
                // SAFETY: `frame` is a live page of the pool, kept by the pool's index while its
                // mutex is held; the `n` bytes stay inside it and inside `bytes`. Guests that map
                // the file may read the page meanwhile, through raw accesses only (design.md §2).
                unsafe {
                    std::ptr::copy_nonoverlapping(bytes.as_ptr().add((at - off) as usize),
                        (frame as *mut u8).add((at - base) as usize), n);
                }
            }
            if let Some(p) = &mut pool.live_profile { p.stats.store_bytes_published += published; }
        }
        self.size.store(size, Relaxed);
    }

    pub(crate) fn resize(&self, size: u64) {
        let old = self.size.swap(size, Relaxed);
        if size >= old || self.is_tmp() { return; } // TmpObject owns and truncates its own pages.
        let mut pool = self.pool.0.lock().unwrap();
        let tail = (size % PAGE) as usize;
        if tail != 0 && let Some(&frame) = pool.live.get(&self.key(size)) {
            // SAFETY: as in publish: an indexed frame under the mutex; `tail` < PAGE.
            unsafe { std::ptr::write_bytes((frame as *mut u8).add(tail), 0, PAGE as usize - tail); }
        }
        let mut discard = Vec::new();
        for (&key, &frame) in pool.live.range(self.key(super::page_up(size).unwrap())..=self.end_key()) {
            if pool.shared(frame) {
                // A retained zero page must stay indexed so regrowth publishes into it.
                // SAFETY: as in publish.
                unsafe { std::ptr::write_bytes(frame as *mut u8, 0, PAGE as usize); }
            } else { discard.push(key); }
        }
        for key in discard {
            let frame = pool.live.remove(&key).unwrap();
            pool.release(frame);
        }
    }

    #[cfg(test)]
    pub(crate) fn inspect(&self, mut page: impl FnMut(u64, u32, &[u8; PAGE as usize])) -> u64 {
        let pages = match &self.pages {
            LivePages::Tmp(object) => object.inspect(),
            LivePages::Store { .. } => {
                let pool = self.pool.0.lock().unwrap();
                pool.live.range(self.key(0)..=self.end_key()).map(|(&(_, _, index), &frame)| {
                    let mut bytes = [0; PAGE as usize];
                    // SAFETY: as in publish; one whole frame into a page-sized array.
                    unsafe { std::ptr::copy_nonoverlapping(frame as *const u8, bytes.as_mut_ptr(), bytes.len()); }
                    (index * PAGE, pool.ref_count(frame), bytes)
                }).collect()
            }
        };
        for (off, refs, bytes) in pages { page(off, refs, &bytes); }
        self.size.load(Relaxed)
    }

    pub(super) fn frame(&self, off: u64) -> Result<OwnedPage, Fault> {
        let off = page_down(off);
        let size = self.size.load(Relaxed);
        if off >= size { return Err(Fault::BeyondEof); }
        let file = match &self.pages {
            LivePages::Tmp(object) => return Ok(object.frame(&self.pool, off)?),
            LivePages::Store { file, .. } => file,
        };
        let key = self.key(off);
        let mut pool = self.pool.0.lock().unwrap();
        let frame = if let Some(&frame) = pool.live.get(&key) { frame } else {
            drop(pool);
            let bytes = read_page(off, size, |buf, at| file.read_at(buf, at).map_err(map_error))?;
            pool = self.pool.0.lock().unwrap();
            if let Some(&frame) = pool.live.get(&key) { frame } else {
                let frame = pool.alloc()?;
                // SAFETY: a new frame, which no page table has yet; `bytes` is one page.
                unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), frame as *mut u8, bytes.len()); }
                pool.live.insert(key, frame);
                let cached = pool.live.len();
                if let Some(p) = &mut pool.live_profile {
                    p.stats.store_fills += 1;
                    p.stats.store_cached_peak = p.stats.store_cached_peak.max(cached);
                }
                frame
            }
        };
        // Pin before dropping the allocator lock: allocating the PTE path can reclaim.
        pool.retain(frame);
        Ok(OwnedPage::from_retained(&self.pool.0, frame))
    }
}

impl Drop for LiveFile {
    fn drop(&mut self) {
        if self.is_tmp() { return; }
        let mut pool = self.pool.0.lock().unwrap();
        let keys: Vec<_> = pool.live.range(self.key(0)..=self.end_key())
            .map(|(&key, _)| key).collect();
        for key in keys {
            let frame = pool.live.remove(&key).unwrap();
            pool.release(frame);
        }
    }
}

#[cfg(test)]
mod tests;
