use super::{PAGE, OwnedPage, PoolFrames, page_down, page_up};
use crate::abi::{self, Errno};
use std::{collections::{BTreeMap, btree_map::Entry}, sync::{Mutex, atomic::{AtomicU64, Ordering::Relaxed}}};

type Pages = BTreeMap<u64, OwnedPage>;

#[derive(Default)]
pub(crate) struct TmpObject {
    pages: Mutex<Pages>,
    // Zero until a mapping can get W. After that, snapshots cannot be reused:
    // generated stores to object frames need not cross the kernel or set mtime.
    snapshot: AtomicU64,
}

impl TmpObject {
    pub(super) fn mark_shared_writable(&self) {
        let _ = self.snapshot.compare_exchange(0, 1, Relaxed, Relaxed);
    }

    pub(super) fn snapshot_revision(&self) -> u64 {
        if self.snapshot.load(Relaxed) == 0 { 0 } else { self.snapshot.fetch_add(1, Relaxed) }
    }

    pub(crate) fn read_at(&self, out: &mut [u8], off: u64) -> usize {
        let pages = self.pages.lock().unwrap();
        let mut done = 0;
        while done < out.len() {
            let pos = off + done as u64;
            let base = page_down(pos);
            let at = (pos - base) as usize;
            let n = (out.len() - done).min(PAGE as usize - at);
            let chunk = &mut out[done..done+n];
            if let Some(page) = pages.get(&base) { page.read(at, chunk); } else { chunk.fill(0); }
            done += n;
        }
        done
    }

    pub(super) fn frame(&self, pool: &PoolFrames, base: u64) -> Result<OwnedPage, Errno> {
        let mut pages = self.pages.lock().unwrap();
        let page = match pages.entry(base) {
            Entry::Occupied(e) => e.into_mut(),
            Entry::Vacant(e) => {
                let page = pool.alloc()?;
                if let Some(p) = &mut pool.0.lock().unwrap().live_profile { p.stats.tmp_hole_fills += 1; }
                e.insert(page)
            }
        };
        Ok(OwnedPage::retain(&pool.0, page.addr()))
    }

    #[cfg(test)]
    pub(super) fn inspect(&self) -> Vec<(u64, u32, [u8; PAGE as usize])> {
        self.pages.lock().unwrap().iter().map(|(&off, page)| {
            let mut bytes = [0; PAGE as usize];
            page.read(0, &mut bytes);
            (off, page.ref_count(), bytes)
        }).collect()
    }

    pub(crate) fn write_at(&self, pool: &PoolFrames, data: &[u8], off: u64, old_size: u64) -> Result<usize, Errno> {
        if off.checked_add(data.len() as u64).is_none_or(|n| n > i64::MAX as u64) { return Err(abi::EOVERFLOW); }
        let mut pages = self.pages.lock().unwrap();
        let mut done = 0;
        while done < data.len() {
            let pos = off + done as u64;
            let base = page_down(pos);
            let at = (pos - base) as usize;
            let n = (data.len() - done).min(PAGE as usize - at);
            let page = match pages.entry(base) {
                Entry::Occupied(e) => e.into_mut(),
                Entry::Vacant(e) => match pool.alloc() {
                    Ok(page) => e.insert(page),
                    Err(err) if done == 0 => return Err(err),
                    Err(_) => break,
                },
            };
            page.write(at, &data[done..done+n]);
            done += n;
        }
        if done != 0 { self.clear_new_range(&mut pages, old_size, off); }
        Ok(done)
    }

    pub(crate) fn allocate(&self, pool: &PoolFrames, off: u64, end: u64, old_size: u64) -> Result<(), Errno> {
        let mut pages = self.pages.lock().unwrap();
        // Reserve the whole range before publishing pages or changing EOF.
        let mut reserved = Vec::new();
        for base in (page_down(off)..end).step_by(PAGE as usize) {
            if !pages.contains_key(&base) {
                reserved.push((base, pool.alloc().map_err(|e| if e == abi::ENOMEM { abi::ENOSPC } else { e })?));
            }
        }
        pages.extend(reserved);
        self.clear_new_range(&mut pages, old_size, end);
        Ok(())
    }

    fn clear_new_range(&self, pages: &mut Pages, start: u64, end: u64) {
        // A retained writable PTE, or the padding in the last writable page,
        // can be stored to outside EOF. Don't promote those bytes on growth.
        if start >= end || self.snapshot.load(Relaxed) == 0 { return; }
        for (&base, page) in pages.range_mut(page_down(start)..end) {
            page.zero(start.saturating_sub(base) as usize, (end - base).min(PAGE) as usize);
        }
    }

    pub(crate) fn truncate(&self, old_size: u64, len: u64) {
        let mut pages = self.pages.lock().unwrap();
        if len >= old_size {
            self.clear_new_range(&mut pages, old_size, len);
            return;
        }
        let base = page_down(len);
        let mut tail = pages.split_off(&page_up(len).unwrap());
        if len != base && let Some(p) = pages.get_mut(&base) { p.clear_tail((len - base) as usize); }
        tail.retain(|_, page| {
            if !page.is_mapped() { return false; }
            page.clear_tail(0);
            true
        });
        pages.extend(tail);
    }
}
