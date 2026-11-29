use crate::abi::Errno;
use super::{PAGE, pt::FramePool};
use std::sync::{Arc, Mutex};

// An owning frame reference independent of any guest page-table entry.
pub(crate) struct OwnedPage { pool: Arc<Mutex<FramePool>>, frame: u64 }

impl OwnedPage {
    pub(super) fn from_retained(pool: &Arc<Mutex<FramePool>>, frame: u64) -> Self {
        Self { pool: pool.clone(), frame }
    }

    fn new(pool: &Arc<Mutex<FramePool>>) -> Result<Self, Errno> {
        let frame = pool.lock().unwrap().alloc()?;
        Ok(Self { pool: pool.clone(), frame })
    }

    pub(super) fn retain(pool: &Arc<Mutex<FramePool>>, frame: u64) -> Self {
        pool.lock().unwrap().retain(frame);
        Self { pool: pool.clone(), frame }
    }

    pub(super) fn addr(&self) -> u64 { self.frame }
    pub(super) fn is_mapped(&self) -> bool { self.pool.lock().unwrap().shared(self.frame) }
    #[cfg(test)]
    pub(super) fn ref_count(&self) -> u32 { self.pool.lock().unwrap().ref_count(self.frame) }

    pub(crate) fn read(&self, offset: usize, out: &mut [u8]) {
        assert!(offset + out.len() <= PAGE as usize);
        // SAFETY: this value holds a reference on the frame, so it stays allocated; the range is
        // inside it (asserted). A guest mapping the page may access it meanwhile, through raw
        // accesses only (design.md §2).
        unsafe { std::ptr::copy_nonoverlapping((self.frame as *const u8).add(offset), out.as_mut_ptr(), out.len()); }
    }

    pub(crate) fn write(&mut self, offset: usize, bytes: &[u8]) {
        assert!(offset + bytes.len() <= PAGE as usize);
        // SAFETY: as in read.
        unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), (self.frame as *mut u8).add(offset), bytes.len()); }
    }

    pub(crate) fn clear_tail(&mut self, offset: usize) { self.zero(offset, PAGE as usize); }

    pub(super) fn zero(&mut self, start: usize, end: usize) {
        assert!(start <= end && end <= PAGE as usize);
        // SAFETY: as in read.
        unsafe { std::ptr::write_bytes((self.frame as *mut u8).add(start), 0, end - start); }
    }
}

impl Drop for OwnedPage {
    fn drop(&mut self) { self.pool.lock().unwrap().release(self.frame); }
}

#[derive(Clone)]
pub(crate) struct PoolFrames(pub(super) Arc<Mutex<FramePool>>);
impl PoolFrames {
    pub(crate) fn alloc(&self) -> Result<OwnedPage, Errno> { OwnedPage::new(&self.0) }
    /// Pages in the guest pool and pages free (TmpFs lives in it).
    pub(crate) fn pages(&self) -> (usize, usize) { self.0.lock().unwrap().pages() }
}
impl super::Mm {
    pub(crate) fn pool_frames(&self) -> PoolFrames { PoolFrames(self.pt.pool.clone()) }
}
