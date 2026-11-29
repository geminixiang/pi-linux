use std::collections::BTreeMap;
use super::{FLOOR, PAGE, file::Backing, live::LiveBacking, shared::Shared};

#[derive(Clone)]
pub(super) struct Vma {
    pub end: u64,
    pub prot: u8,
    pub file: Option<Backing>,
    pub shared: Option<Shared>,
    pub live: Option<LiveBacking>,
}

impl Vma {
    fn anonymous_private(&self) -> bool { self.file.is_none() && self.shared.is_none() && self.live.is_none() }

    pub(super) fn shared_file(&self) -> bool { self.live.is_some() || self.file.as_ref().is_some_and(|f| f.shared) }

    pub(super) fn is_shared(&self) -> bool { self.shared.is_some() || self.shared_file() }

    pub(super) fn read_only_shared_file(&self) -> bool {
        self.shared_file() && self.live.as_ref().is_none_or(|live| !live.may_write)
    }

    /// (dev, inode) of a MAP_SHARED file mapping, for futex keys.
    pub(super) fn file_futex_id(&self) -> Option<(u64, u64)> {
        if let Some(live) = &self.live { return Some(live.file.id()); }
        self.file.as_ref().filter(|f| f.shared).map(|f| f.file.id())
    }

    pub(super) fn file_offset(&self) -> Option<u64> {
        self.file.as_ref().map(|f| f.offset).or_else(|| self.live.as_ref().map(|l| l.offset))
    }

    fn clip(&self, base: u64, start: u64, end: u64) -> Self {
        let mut v = self.clone();
        v.end = end;
        if let Some(f) = &mut v.file { f.offset += start - base; }
        if let Some(s) = &mut v.shared { s.offset += start - base; }
        if let Some(l) = &mut v.live { l.offset += start - base; }
        v
    }
}

#[derive(Clone, Default)]
pub(super) struct Vmas(BTreeMap<u64, Vma>);

impl Vmas {
    pub(super) fn get(&self, addr: u64) -> Option<(u64, &Vma)> {
        let (&base, vma) = self.0.range(..=addr).next_back()?;
        (addr < vma.end).then_some((base, vma))
    }

    pub(super) fn prot(&self, addr: u64) -> Option<u8> { self.get(addr).map(|(_, v)| v.prot) }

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
            let Some((_, v)) = self.get(start) else { return false; };
            start = v.end;
        }
        true
    }

    pub(super) fn insert(&mut self, start: u64, end: u64, prot: u8) {
        self.insert_vma(start, Vma { end, prot, file: None, shared: None, live: None });
    }

    pub(super) fn insert_vma(&mut self, mut start: u64, mut vma: Vma) {
        let end = vma.end;
        debug_assert!(start < end && start % PAGE == 0 && end % PAGE == 0);
        debug_assert!(self.free(start, end));
        if vma.anonymous_private() {
            if let Some((&prev, v)) = self.0.range(..start).next_back() {
                if v.end == start && v.prot == vma.prot && v.anonymous_private() {
                    start = prev;
                    self.0.remove(&prev);
                }
            }
            if let Some(v) = self.0.get(&end) {
                if v.prot == vma.prot && v.anonymous_private() {
                    vma.end = v.end;
                    self.0.remove(&end);
                }
            }
        }
        self.0.insert(start, vma);
    }

    pub(super) fn private_writable_bytes(&self, start: u64, end: u64) -> u64 {
        if start >= end { return 0; }
        let first = self.get(start).map_or(start, |(i, _)| i);
        self.0.range(first..end).filter(|(_, v)| !v.is_shared() && v.prot & super::WRITE != 0)
            .map(|(&base, v)| v.end.min(end) - base.max(start)).sum()
    }

    pub(super) fn executable(&self, start: u64, end: u64) -> bool {
        let first = self.get(start).map_or(start, |(i, _)| i);
        self.0.range(first..end).any(|(_, v)| v.prot & super::EXEC != 0)
    }

    pub(super) fn slice(&self, start: u64, end: u64) -> Vec<(u64, Vma)> {
        let first = self.get(start).map_or(start, |(i, _)| i);
        self.0.range(first..end).map(|(&i, v)| (i.max(start), v.clip(i, i.max(start), v.end.min(end)))).collect()
    }

    pub(super) fn remove(&mut self, start: u64, end: u64) {
        debug_assert!(start < end && start % PAGE == 0 && end % PAGE == 0);
        while let Some((&base, vma)) = self.0.range(..end).next_back() {
            if vma.end <= start { break; }
            let vma = vma.clone();
            self.0.remove(&base);
            if base < start { self.0.insert(base, vma.clip(base, base, start)); }
            if vma.end > end { self.0.insert(end, vma.clip(base, end, vma.end)); }
        }
    }
}
