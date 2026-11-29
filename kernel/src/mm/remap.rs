use super::*;

impl Mm {
    #[cfg(test)]
    pub(crate) fn mremap(&mut self, from: u64, old_len: u64, new_len: u64, flags: u32, to: u64) -> Result<(u64, Change), i32> {
        self.mremap_limited(from, old_len, new_len, flags, to, u64::MAX)
    }

    pub(crate) fn mremap_limited(&mut self, from: u64, old_len: u64, new_len: u64, flags: u32, to: u64, data_limit: u64) -> Result<(u64, Change), i32> {
        const MAYMOVE: u32 = 1;
        const FIXED: u32 = 2;
        let fixed = flags & FIXED != 0;
        if flags & !(MAYMOVE | FIXED) != 0 || fixed && flags & MAYMOVE == 0 || new_len == 0 {
            return Err(errno::EINVAL);
        }
        let old_end = user_range(from, old_len)?;
        // A new length that rounds up past 2^64 is a length of 0: EINVAL.
        let len = page_up(new_len).ok_or(errno::EINVAL)?;
        let keep = (old_end - from).min(len);
        let (_, old) = self.vmas.get(from).filter(|(_, v)| v.end >= old_end).ok_or(errno::EFAULT)?;
        if !old.is_shared() && old.prot & WRITE != 0 {
            self.check_data_mapping(data_limit, None, len.saturating_sub(old_end - from))?;
        }
        if !fixed && len <= old_end - from {
            let change = if from + len < old_end { self.remove(from + len, old_end) } else { Change::default() };
            return Ok((from, change));
        }
        let mut span = self.vmas.slice(from, old_end).pop().unwrap().1;
        if span.file_offset().is_some_and(|off| off.checked_add(len).is_none_or(|n| n > i64::MAX as u64)) ||
            span.shared.as_ref().is_some_and(|s| s.offset.checked_add(len).is_none()) {
            return Err(errno::EINVAL);
        }
        if !fixed && from.checked_add(len).is_some_and(|end| end <= LIMIT && self.vmas.free(old_end, end)) {
            self.vmas.remove(from, old_end);
            span.end = from + len;
            let mut change = Change::default();
            if self.code_shared && span.prot & EXEC != 0 { change.code.all(); }
            self.vmas.insert_vma(from, span);
            return Ok((from, change));
        }
        if flags & MAYMOVE == 0 { return Err(errno::ENOMEM); }
        let dst = if fixed {
            // Linux: past the user address space EINVAL, below mmap_min_addr
            // (FLOOR) EPERM; this space ends at LIMIT, short of Linux's.
            if to != page_down(to) || to.checked_add(len).is_none_or(|end| end > USER_TOP) { return Err(errno::EINVAL); }
            if to < FLOOR { return Err(errno::EPERM); }
            let end = range(to, len)?;
            if to < old_end && from < end { return Err(errno::EINVAL); }
            to
        } else { self.vmas.top_down(len, MMAP_TOP).ok_or(errno::ENOMEM)? };
        self.pt.prepare_move(from, from + keep, dst)?;
        let mut change = self.remove(dst, dst + len);
        // Moved entries arrive without CODE: the old addresses lose their blocks.
        if self.pt.move_present(from, from + keep, dst) { change.code.pages(from, from + keep); }
        change.merge(self.remove(from, old_end));
        change.flush_tlb = true;
        span.end = dst + len;
        self.vmas.insert_vma(dst, span);
        Ok((dst, change))
    }

    pub(crate) fn madvise(&mut self, addr: u64, len: u64, advice: u32) -> Result<Change, i32> {
        if addr != page_down(addr) { return Err(errno::EINVAL); }
        if len == 0 { return Ok(Change::default()); }
        let end = mapped_range(addr, page_up(len).ok_or(errno::EINVAL)?, errno::EINVAL)?;
        if !self.vmas.covered(addr, end) { return Err(errno::ENOMEM); }
        match advice {
            0..=3 | 8 | 16 | 17 => Ok(Change::default()), // hints do not change guest-visible bytes
            4 => { // MADV_DONTNEED keeps the backing VMA
                let mut change = self.remove_ptes(addr, end);
                if self.code_shared && self.vmas.executable(addr, end) { change.code.all(); }
                Ok(change)
            }
            _ => Err(errno::EINVAL),
        }
    }
}
