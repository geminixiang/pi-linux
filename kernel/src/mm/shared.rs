use crate::abi::Errno;
use super::{PAGE, OwnedPage, PoolFrames};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

/// Only the extents that have faulted a page occupy the pool. Forks and
/// pieces of a split VMA hold the same object and keep its offsets stable.
#[derive(Clone, Default)]
pub(super) struct Shared {
    pub offset: u64,
    pages: Arc<Mutex<BTreeMap<u64, OwnedPage>>>,
}

impl Shared {
    pub fn frame(&self, pool: &PoolFrames, delta: u64) -> Result<u64, Errno> {
        let index = (self.offset + delta) / PAGE;
        let mut pages = self.pages.lock().unwrap();
        if let Some(frame) = pages.get(&index) { return Ok(frame.addr()); }
        let page = pool.alloc()?;
        let frame = page.addr();
        pages.insert(index, page);
        Ok(frame)
    }
}
