use std::collections::BTreeMap;

// Reserved kernel PTE notes; no extra map accounting is done without a profile.
const TAG: u64 = 1 << 5;
const TMP: u64 = 1 << 6;

#[derive(Clone, Copy, Default)]
pub(crate) struct LiveStats {
    pub mapped_peak: usize,
    pub store_mapped_peak: usize,
    pub tmp_mapped_peak: usize,
    pub store_cached_peak: usize,
    pub store_fills: u64,
    pub tmp_hole_fills: u64,
    pub store_bytes_published: u64,
}

#[derive(Default)]
pub(in crate::mm) struct LiveProfile {
    mapped: BTreeMap<u64, u32>,
    by_fs: [usize; 2],
    pub(in crate::mm) stats: LiveStats,
}

impl LiveProfile {
    pub(in crate::mm) fn tag(tmp: bool) -> u64 { TAG | if tmp { TMP } else { 0 } }
    pub(in crate::mm) fn tagged(pte: u64) -> bool { pte & TAG != 0 }

    pub(in crate::mm) fn retain(&mut self, pte: u64) {
        let frame = pte & !super::super::FLAGS;
        let refs = self.mapped.entry(frame).or_default();
        *refs += 1;
        if *refs != 1 { return; }
        self.by_fs[usize::from(pte & TMP != 0)] += 1;
        self.stats.mapped_peak = self.stats.mapped_peak.max(self.mapped.len());
        self.stats.store_mapped_peak = self.stats.store_mapped_peak.max(self.by_fs[0]);
        self.stats.tmp_mapped_peak = self.stats.tmp_mapped_peak.max(self.by_fs[1]);
    }

    pub(in crate::mm) fn release(&mut self, pte: u64) {
        let frame = pte & !super::super::FLAGS;
        let refs = self.mapped.get_mut(&frame).unwrap();
        *refs -= 1;
        if *refs != 0 { return; }
        self.mapped.remove(&frame);
        self.by_fs[usize::from(pte & TMP != 0)] -= 1;
    }

    pub(in crate::mm) fn idle(&self) -> bool { self.mapped.is_empty() && self.by_fs == [0; 2] }
}
