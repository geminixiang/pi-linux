//! What a change to an address space asks of its tasks' TLBs and code arena.
use super::PAGE;

/// Translated code that stopped being valid. `Pages` is exact only in a space
/// that alone owns its arena; `Space::flush` widens it to `All` otherwise.
#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Code {
    #[default]
    Keep,
    Pages(Ranges),
    All,
}

/// A few page-aligned `[start, end)` ranges. One system call names at most
/// three (mremap: the destination, the moved pages, the source).
#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Ranges {
    len: u8,
    spans: [(u64, u64); 4],
}

impl Ranges {
    pub(crate) fn as_slice(&self) -> &[(u64, u64)] { &self.spans[..usize::from(self.len)] }
}

impl Code {
    pub(crate) fn any(&self) -> bool { *self != Self::Keep }

    pub(crate) fn all(&mut self) { *self = Self::All; }

    /// Adds the pages of `[start, end)`. Too many separate ranges become `All`.
    pub(crate) fn pages(&mut self, start: u64, end: u64) {
        debug_assert!(start < end && start % PAGE == 0 && end % PAGE == 0);
        let mut ranges = match *self {
            Self::All => return,
            Self::Keep => Ranges::default(),
            Self::Pages(ranges) => ranges,
        };
        let n = usize::from(ranges.len);
        if ranges.as_slice().iter().any(|&(s, e)| s <= start && end <= e) { return; }
        if let Some(last) = ranges.spans[..n].last_mut().filter(|last| last.1 == start) {
            last.1 = end; // a copy that runs across pages
        } else if n == ranges.spans.len() {
            return self.all();
        } else {
            ranges.spans[n] = (start, end);
            ranges.len += 1;
        }
        *self = Self::Pages(ranges);
    }

    pub(crate) fn merge(&mut self, other: Self) {
        match other {
            Self::Keep => (),
            Self::All => self.all(),
            Self::Pages(ranges) => for &(start, end) in ranges.as_slice() { self.pages(start, end); },
        }
    }
}

#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Change {
    pub(crate) flush_tlb: bool,
    pub(crate) code: Code,
}

impl Change {
    pub(crate) const TLB: Self = Self { flush_tlb: true, code: Code::Keep };
    pub(crate) const ALL_CODE: Self = Self { flush_tlb: false, code: Code::All };

    pub(crate) fn merge(&mut self, other: Self) {
        self.flush_tlb |= other.flush_tlb;
        self.code.merge(other.code);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranges_join_adjacent_pages_and_overflow_to_everything() {
        let mut code = Code::Keep;
        assert!(!code.any());
        code.pages(PAGE, 2 * PAGE);
        code.pages(2 * PAGE, 3 * PAGE);
        code.pages(PAGE, 2 * PAGE);
        let Code::Pages(ranges) = code else { panic!() };
        assert_eq!(ranges.as_slice(), [(PAGE, 3 * PAGE)]);
        let mut other = Code::Keep;
        for i in [10, 20, 30] { other.pages(i * PAGE, (i + 1) * PAGE); }
        code.merge(other);
        let Code::Pages(ranges) = code else { panic!() };
        assert_eq!(ranges.as_slice().len(), 4);
        code.pages(40 * PAGE, 41 * PAGE);
        assert_eq!(code, Code::All);
        code.pages(PAGE, 2 * PAGE);
        code.merge(Code::Keep);
        assert_eq!(code, Code::All);
    }
}
