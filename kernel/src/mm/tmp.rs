use super::{PAGE, OwnedPage, PoolFrames, page_down, page_up};
use crate::abi;
use std::{collections::BTreeMap, sync::Mutex};

#[derive(Default)]
pub(crate) struct TmpObject(Mutex<BTreeMap<u64, OwnedPage>>);

impl TmpObject {
    pub(crate) fn read_at(&self, out: &mut [u8], off: u64) -> usize {
        let pages = self.0.lock().unwrap();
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

    pub(crate) fn write_at(&self, pool: &PoolFrames, data: &[u8], off: u64) -> Result<usize, i32> {
        if off.checked_add(data.len() as u64).is_none_or(|n| n > i64::MAX as u64) { return Err(abi::EOVERFLOW); }
        let mut pages = self.0.lock().unwrap();
        let mut done = 0;
        while done < data.len() {
            let pos = off + done as u64;
            let base = page_down(pos);
            let at = (pos - base) as usize;
            let n = (data.len() - done).min(PAGE as usize - at);
            let page = match pages.entry(base) {
                std::collections::btree_map::Entry::Occupied(e) => e.into_mut(),
                std::collections::btree_map::Entry::Vacant(e) => match pool.alloc() {
                    Ok(page) => e.insert(page),
                    Err(err) if done == 0 => return Err(err),
                    Err(_) => break,
                },
            };
            page.write(at, &data[done..done+n]);
            done += n;
        }
        Ok(done)
    }

    pub(crate) fn truncate(&self, len: u64) {
        let mut pages = self.0.lock().unwrap();
        let base = page_down(len);
        drop(pages.split_off(&page_up(len).unwrap()));
        if let Some(p) = pages.get_mut(&base) { p.clear_tail((len - base) as usize); }
    }
}
