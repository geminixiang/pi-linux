use super::{PAGE, PoolFrames, page_down, file::read_page, owned::OwnedPage};
use crate::host::map_error;
use std::{fs::File, os::unix::fs::FileExt, sync::{Arc, atomic::{AtomicU64, Ordering::Relaxed}}};

pub(super) type LiveKey = (u64, u64, u64);

#[derive(Clone)]
pub(super) struct LiveBacking { pub file: Arc<LiveFile>, pub offset: u64 }

// The kernel lock serializes file writes and faults across all address spaces.
// The pool lock only protects the index and frame ownership, not the file I/O.
pub(crate) struct LiveFile {
    dev: u64,
    inode: Arc<u64>, // same node pin used by open descriptions and private mappings
    size: AtomicU64,
    file: File,
    pool: PoolFrames,
}

impl LiveFile {
    pub(crate) fn store(dev: u64, inode: Arc<u64>, size: u64, file: File, pool: PoolFrames) -> Self {
        Self { dev, inode, size: AtomicU64::new(size), file, pool }
    }

    fn key(&self, off: u64) -> LiveKey { (self.dev, *self.inode, off / PAGE) }
    fn end_key(&self) -> LiveKey { (self.dev, *self.inode, u64::MAX) }

    pub(crate) fn publish(&self, off: u64, bytes: &[u8], size: u64) {
        let len = size.saturating_sub(off).min(bytes.len() as u64);
        if len != 0 {
            let end = off + len;
            let pool = self.pool.0.lock().unwrap();
            for (&(_, _, index), &frame) in pool.live.range(self.key(off)..=self.key(end - 1)) {
                let base = index * PAGE;
                let at = off.max(base);
                let n = (end.min(base + PAGE) - at) as usize;
                unsafe {
                    std::ptr::copy_nonoverlapping(bytes.as_ptr().add((at - off) as usize),
                        (frame as *mut u8).add((at - base) as usize), n);
                }
            }
        }
        self.size.store(size, Relaxed);
    }

    pub(crate) fn resize(&self, size: u64) {
        let old = self.size.swap(size, Relaxed);
        if size >= old { return; }
        let mut pool = self.pool.0.lock().unwrap();
        let tail = (size % PAGE) as usize;
        if tail != 0 && let Some(&frame) = pool.live.get(&self.key(size)) {
            unsafe { std::ptr::write_bytes((frame as *mut u8).add(tail), 0, PAGE as usize - tail); }
        }
        let mut discard = Vec::new();
        for (&key, &frame) in pool.live.range(self.key(super::page_up(size).unwrap())..=self.end_key()) {
            if pool.shared(frame) {
                // A retained zero page must stay indexed so regrowth publishes into it.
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
        let pool = self.pool.0.lock().unwrap();
        for (&(_, _, index), &frame) in pool.live.range(self.key(0)..=self.end_key()) {
            let mut bytes = [0; PAGE as usize];
            unsafe { std::ptr::copy_nonoverlapping(frame as *const u8, bytes.as_mut_ptr(), bytes.len()); }
            page(index * PAGE, pool.ref_count(frame), &bytes);
        }
        self.size.load(Relaxed)
    }

    pub(super) fn frame(&self, off: u64) -> Result<OwnedPage, i32> {
        let off = page_down(off);
        let size = self.size.load(Relaxed);
        if off >= size { return Err(super::FILE_BUS); }
        let key = self.key(off);
        let mut pool = self.pool.0.lock().unwrap();
        let frame = if let Some(&frame) = pool.live.get(&key) { frame } else {
            drop(pool);
            let bytes = read_page(off, size, |buf, at| self.file.read_at(buf, at).map_err(map_error))?;
            pool = self.pool.0.lock().unwrap();
            if let Some(&frame) = pool.live.get(&key) { frame } else {
                let frame = pool.alloc()?;
                unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), frame as *mut u8, bytes.len()); }
                pool.live.insert(key, frame);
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
