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
    #[allow(dead_code)] // Wired to StoreFs next, then to mmap.
    pub(crate) fn store(dev: u64, inode: Arc<u64>, size: u64, file: File, pool: PoolFrames) -> Self {
        Self { dev, inode, size: AtomicU64::new(size), file, pool }
    }

    fn key(&self, off: u64) -> LiveKey { (self.dev, *self.inode, off / PAGE) }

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
        let keys: Vec<_> = pool.live.range(self.key(0)..=(self.dev, *self.inode, u64::MAX))
            .map(|(&key, _)| key).collect();
        for key in keys {
            let frame = pool.live.remove(&key).unwrap();
            pool.release(frame);
        }
    }
}

#[cfg(test)]
mod tests;
