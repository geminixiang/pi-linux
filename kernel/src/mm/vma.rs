use std::collections::BTreeMap;

use super::{FLOOR, PAGE};

#[derive(Clone, Copy)]
struct Vma {
    end: u64,
    prot: u8,
}

#[derive(Clone, Default)]
pub(super) struct Vmas(BTreeMap<u64, Vma>);

impl Vmas {
    pub(super) fn prot(&self, addr: u64) -> Option<u8> {
        let (_, vma) = self.0.range(..=addr).next_back()?;
        (addr < vma.end).then_some(vma.prot)
    }

    pub(super) fn free(&self, start: u64, end: u64) -> bool {
        self.0.range(..end).next_back().is_none_or(|(_, v)| v.end <= start)
    }

    pub(super) fn top_down(&self, len: u64, mut top: u64) -> Option<u64> {
        for (&start, vma) in self.0.range(..top).rev() {
            let candidate = top.checked_sub(len)?;
            if candidate < FLOOR { return None; }
            if vma.end <= candidate { return Some(candidate); }
            top = start;
        }
        top.checked_sub(len).filter(|&a| a >= FLOOR)
    }

    pub(super) fn covered(&self, mut start: u64, end: u64) -> bool {
        while start < end {
            let Some((_, vma)) = self.0.range(..=start).next_back() else { return false; };
            if start >= vma.end { return false; }
            start = vma.end;
        }
        true
    }

    pub(super) fn insert(&mut self, mut start: u64, mut end: u64, prot: u8) {
        debug_assert!(start < end && start % PAGE == 0 && end % PAGE == 0);
        debug_assert!(self.free(start, end));
        if let Some((&prev, v)) = self.0.range(..start).next_back() {
            if v.end == start && v.prot == prot {
                start = prev;
                self.0.remove(&prev);
            }
        }
        if let Some(v) = self.0.get(&end) {
            if v.prot == prot {
                let next_end = v.end;
                self.0.remove(&end);
                end = next_end;
            }
        }
        self.0.insert(start, Vma { end, prot });
    }

    pub(super) fn remove(&mut self, start: u64, end: u64) {
        debug_assert!(start < end && start % PAGE == 0 && end % PAGE == 0);
        while let Some((&base, &vma)) = self.0.range(..end).next_back() {
            if vma.end <= start { break; }
            self.0.remove(&base);
            if base < start {
                self.0.insert(base, Vma { end: start, ..vma });
            }
            if vma.end > end {
                self.0.insert(end, vma);
            }
        }
    }
}
