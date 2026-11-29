mod change;
mod file;
#[cfg(feature = "xlat")]
pub(crate) mod futex;
pub(crate) mod leases;
mod live;
mod owned;
mod pt;
mod remap;
mod shared;
mod tmp;
mod vma;
#[cfg(feature = "xlat")]
mod vvar;
#[cfg(test)]
mod tests;

pub(crate) use change::{Change, Code};
pub(crate) use file::{FileId, FileSource, Reader as FileReader};
pub(crate) use owned::PoolFrames;
pub(crate) use live::LiveFile;
#[cfg(feature = "xlat")]
pub(crate) use live::profile::LiveStats;
pub(crate) use owned::OwnedPage;
pub(crate) use tmp::TmpObject;
use file::Backing;
use pt::{PageTable, FLAGS};
use std::sync::Arc;
use vma::{Vma, Vmas};

pub(crate) const PAGE: u64 = 4096;
pub(crate) const FLOOR: u64 = 0x1_0000;
pub(crate) const LIMIT: u64 = 1 << 39;
/// The top of the reference kernel's user address space (48-bit). The guest
/// maps nothing above `LIMIT`, but Linux judges ranges against this one:
/// munmap past it is EINVAL, and of a valid range with nothing mapped is 0.
pub(crate) const USER_TOP: u64 = 1 << 48;
pub(crate) const READ: u8 = 1;
pub(crate) const WRITE: u8 = 2;
pub(crate) const EXEC: u8 = 4;
const CODE: u64 = 8;
const PERMS: u8 = READ | WRITE | EXEC;
// Internal retry, outside Linux's errno range; never returned to a guest.
pub(crate) const RETRY_COPY_OUT: i32 = 4096;
// A read fault wholly beyond EOF; guest copies convert this to EFAULT.
pub(crate) const FILE_BUS: i32 = 4097;
const MMAP_TOP: u64 = 0x6f_ffff_f000;
const STACK_END: u64 = 0x7f_ffff_0000;
const STACK_LIMIT: u64 = 8 << 20;
pub(crate) const MAP_SHARED: u64 = 1;
pub(crate) const MAP_PRIVATE: u64 = 2;
pub(crate) const MAP_FIXED: u64 = 0x10;
pub(crate) const MAP_ANON: u64 = 0x20;

pub(crate) mod errno {
    pub(crate) const EIO: i32 = 5;
    pub(crate) const E2BIG: i32 = 7;
    pub(crate) const ENOMEM: i32 = 12;
    pub(crate) const EFAULT: i32 = 14;
    pub(crate) const EINVAL: i32 = 22;
    pub(crate) const EPERM: i32 = 1;
}

pub(crate) struct Mm {
    pt: PageTable,
    vmas: Vmas,
    code_shared: bool,
    try_copy_out: bool,
    brk_start: u64,
    brk: u64,
}

pub(crate) fn page_down(a: u64) -> u64 { a & !(PAGE - 1) }
pub(crate) fn page_up(a: u64) -> Option<u64> { a.checked_add(PAGE - 1).map(page_down) }

/// The end of a page-aligned range of the user address space, for munmap and
/// the old range of mremap: EINVAL if the rounded length is 0 or the range
/// passes `USER_TOP` (Linux, tests/boundary-args.c).
fn user_range(addr: u64, len: u64) -> Result<u64, i32> {
    if addr != page_down(addr) { return Err(errno::EINVAL); }
    let len = page_up(len).filter(|&n| n != 0).ok_or(errno::EINVAL)?;
    addr.checked_add(len).filter(|&end| end <= USER_TOP).ok_or(errno::EINVAL)
}

/// The end of a range madvise, msync and mprotect look at: only a range that
/// wraps around 2^64 is wrong in itself (`wrap`); otherwise what is not
/// mapped answers ENOMEM, wherever it lies.
fn mapped_range(addr: u64, len: u64, wrap: i32) -> Result<u64, i32> {
    addr.checked_add(len).ok_or(wrap)
}

fn range(addr: u64, len: u64) -> Result<u64, i32> {
    if addr < FLOOR || addr != page_down(addr) || len == 0 { return Err(errno::EINVAL); }
    addr.checked_add(len).filter(|&end| end <= LIMIT).ok_or(errno::ENOMEM)
}

impl Mm {
    pub(crate) fn new(ram_bytes: usize) -> Result<Self, i32> {
        Ok(Self { pt: PageTable::new(ram_bytes)?, vmas: Vmas::default(), code_shared: false, try_copy_out: false, brk_start: 0, brk: 0 })
    }

    /// Called with no run lease. Success revokes writable entries in the
    /// parent, so its TLB must be flushed before the next `xl_run`.
    #[allow(dead_code)] // Used by the step 2b process loop.
    pub(crate) fn fork(&mut self) -> Result<Self, i32> {
        Ok(Self { pt: self.pt.fork()?, vmas: self.vmas.clone(), code_shared: false, try_copy_out: false, brk_start: self.brk_start, brk: self.brk })
    }

    /// Build an exec image in the same pool without touching this mm.
    #[allow(dead_code)] // Used by the step 2b loader.
    pub(crate) fn empty_peer(&self) -> Result<Self, i32> {
        Ok(Self { pt: self.pt.empty_peer()?, vmas: Vmas::default(), code_shared: false, try_copy_out: false, brk_start: 0, brk: 0 })
    }

    pub(crate) fn share_code(&mut self, active: bool) { self.code_shared = active; }

    #[cfg(feature = "xlat")]
    pub(crate) fn code_shared(&self) -> bool { self.code_shared }

    #[cfg(feature = "xlat")]
    pub(crate) fn audit_idle_pool(&self, vvar: Option<&OwnedPage>) -> Result<usize, i32> {
        self.pt.audit_idle(vvar.map(|page| (page.addr(), 2)))
    }
    #[cfg(feature = "xlat")]
    pub(crate) fn peak_pool_bytes(&self) -> usize { self.pt.peak_pool_bytes() }

    #[cfg(feature = "xlat")]
    pub(crate) fn enable_live_profile(&self) { self.pt.pool.lock().unwrap().live_profile = Some(Default::default()); }
    #[cfg(feature = "xlat")]
    pub(crate) fn live_stats(&self) -> LiveStats {
        self.pt.pool.lock().unwrap().live_profile.as_ref().map_or_else(LiveStats::default, |p| p.stats)
    }

    pub(crate) fn root(&self) -> *mut u64 { self.pt.root() }
    pub(crate) fn pool_bounds(&self) -> (*mut u8, usize) { self.pt.bounds() }
    #[cfg(feature = "xlat")]
    pub(crate) fn pool_free(&self) -> usize { self.pt.free_bytes() }

    pub(crate) fn set_brk_start(&mut self, start: u64) -> Result<(), i32> {
        if !(FLOOR..MMAP_TOP).contains(&start) || start != page_down(start) {
            return Err(errno::EINVAL);
        }
        self.brk_start = start;
        self.brk = start;
        Ok(())
    }

    #[cfg(test)]
    pub(crate) fn brk(&mut self, addr: u64) -> (u64, Change) { self.brk_limited(addr, u64::MAX) }

    #[cfg(feature = "xlat")]
    pub(crate) fn brk_preserves_access(&self, addr: u64) -> bool {
        self.brk_start == 0 || !(self.brk_start..MMAP_TOP).contains(&addr)
            || page_down(addr + PAGE - 1) >= page_down(self.brk + PAGE - 1)
    }

    #[cfg(feature = "xlat")]
    pub(crate) fn mmap_preserves_access(&self, addr: u64, len: u64, prot: u8, fixed: bool) -> bool {
        if self.code_shared && prot & EXEC != 0 { return false; }
        !fixed || page_up(len).and_then(|n| range(addr, n).ok()).is_some_and(|end| self.vmas.free(addr, end))
    }

    #[cfg(feature = "xlat")]
    pub(crate) fn mprotect_preserves_access(&self, addr: u64, len: u64, prot: u8) -> bool {
        let Some(end) = page_up(len).and_then(|n| range(addr, n).ok()) else { return len == 0; };
        let mut pos = addr;
        while pos < end {
            let Some((_, v)) = self.vmas.get(pos) else { return false; };
            if v.prot & !prot != 0 || self.code_shared && (v.prot ^ prot) & EXEC != 0 { return false; }
            pos = v.end;
        }
        true
    }

    pub(crate) fn brk_limited(&mut self, addr: u64, data_limit: u64) -> (u64, Change) {
        let mut change = Change::default();
        if self.brk_start != 0 && (self.brk_start..MMAP_TOP).contains(&addr) {
            let (old, new) = (page_up(self.brk).unwrap(), page_up(addr).unwrap());
            if new > old {
                if !self.vmas.free(old, new) || self.check_data_mapping(data_limit, None, new - old).is_err() {
                    return (self.brk, change);
                }
                self.vmas.insert(old, new, READ | WRITE);
            } else if new < old {
                change = self.remove(new, old);
            }
            self.brk = addr;
        }
        (self.brk, change)
    }

    pub(crate) fn check_data_mapping(&self, limit: u64, replace_at: Option<u64>, len: u64) -> Result<(), i32> {
        if limit == u64::MAX || len == 0 { return Ok(()); }
        let len = page_up(len).ok_or(errno::ENOMEM)?;
        let stack = STACK_END - STACK_LIMIT;
        let used = self.vmas.private_writable_bytes(FLOOR, stack);
        let replaced = if let Some(at) = replace_at {
            let end = range(at, len)?.min(stack);
            self.vmas.private_writable_bytes(at, end)
        } else { 0 };
        if len > replaced && (used - replaced).saturating_add(len) > limit { return Err(errno::ENOMEM); }
        Ok(())
    }

    pub(crate) fn mmap(&mut self, addr: u64, len: u64, prot: u8, flags: u64) -> Result<(u64, Change), i32> {
        if flags & !(MAP_PRIVATE | MAP_SHARED | MAP_FIXED | MAP_ANON) != 0 || flags & MAP_ANON == 0 {
            return Err(errno::EINVAL);
        }
        let shared = match flags & (MAP_PRIVATE | MAP_SHARED) {
            MAP_PRIVATE => None,
            MAP_SHARED if prot & EXEC == 0 => Some(shared::Shared::default()),
            _ => return Err(errno::EINVAL),
        };
        self.map_range(addr, len, flags & MAP_FIXED != 0, Vma { end: 0, prot, file: None, shared, live: None })
    }

    pub(crate) fn mmap_file(&mut self, addr: u64, len: u64, prot: u8, fixed: bool, file: Arc<FileSource>, offset: u64) -> Result<(u64, Change), i32> {
        self.map_snapshot(addr, len, prot, fixed, Backing { file, offset, shared: false })
    }

    pub(crate) fn mmap_shared_snapshot(&mut self, addr: u64, len: u64, prot: u8, fixed: bool, file: Arc<FileSource>, offset: u64) -> Result<(u64, Change), i32> {
        self.map_snapshot(addr, len, prot, fixed, Backing { file, offset, shared: true })
    }

    fn map_snapshot(&mut self, addr: u64, len: u64, prot: u8, fixed: bool, file: Backing) -> Result<(u64, Change), i32> {
        if file.offset % PAGE != 0 || file.shared && prot & (WRITE | EXEC) != 0 { return Err(errno::EINVAL); }
        self.map_range(addr, len, fixed, Vma { end: 0, prot, file: Some(file), shared: None, live: None })
    }

    pub(crate) fn mmap_live(&mut self, addr: u64, len: u64, prot: u8, fixed: bool, file: Arc<LiveFile>, offset: u64, may_write: bool) -> Result<(u64, Change), i32> {
        if offset % PAGE != 0 || prot & EXEC != 0 || may_write && !file.is_tmp() || prot & WRITE != 0 && !may_write { return Err(errno::EINVAL); }
        let live = live::LiveBacking { file: file.clone(), offset, may_write };
        let mapped = self.map_range(addr, len, fixed, Vma { end: 0, prot, file: None, shared: None, live: Some(live) })?;
        if may_write { file.mark_shared_writable(); }
        Ok(mapped)
    }

    fn map_range(&mut self, addr: u64, len: u64, fixed: bool, mut vma: Vma) -> Result<(u64, Change), i32> {
        if vma.prot & !PERMS != 0 || len == 0 { return Err(errno::EINVAL); }
        let len = page_up(len).ok_or(errno::ENOMEM)?;
        if vma.file_offset().is_some_and(|off| off.checked_add(len).is_none_or(|n| n > i64::MAX as u64)) { return Err(errno::EINVAL); }
        let mut change = Change::default();
        let start = if fixed {
            let end = range(addr, len)?;
            if !self.vmas.free(addr, end) { change = self.remove(addr, end); }
            addr
        } else {
            let hint = page_down(addr);
            match range(hint, len) {
                Ok(end) if self.vmas.free(hint, end) => hint,
                _ => self.vmas.top_down(len, MMAP_TOP).ok_or(errno::ENOMEM)?,
            }
        };
        vma.end = start + len;
        if self.code_shared && vma.prot & EXEC != 0 { change.code.all(); }
        self.vmas.insert_vma(start, vma);
        Ok((start, change))
    }

    pub(crate) fn munmap(&mut self, addr: u64, len: u64) -> Result<Change, i32> {
        let end = user_range(addr, len)?;
        // Only [FLOOR, LIMIT) can hold a mapping; the rest is unmapped already.
        let (start, end) = (addr.max(FLOOR), end.min(LIMIT));
        Ok(if start < end { self.remove(start, end) } else { Change::default() })
    }

    fn remove(&mut self, start: u64, end: u64) -> Change {
        let executable = self.code_shared && self.vmas.executable(start, end);
        let mut change = self.remove_ptes(start, end);
        self.vmas.remove(start, end);
        if executable { change.code.all(); }
        change
    }

    /// Every page of the range loses its entry, so the range is exactly the
    /// pages whose blocks must go.
    fn remove_ptes(&mut self, start: u64, end: u64) -> Change {
        let mut change = Change::default();
        let mut code = false;
        self.pt.change_range(start, end, |old| {
            change.flush_tlb = true;
            code |= old & CODE != 0;
            0
        });
        if code { change.code.pages(start, end); }
        change
    }

    /// Nothing to write back: anonymous and private memory has no file, writable
    /// shared file maps exist only on TmpFs, and StoreFs shared maps are read-only.
    /// So msync only checks its arguments, as Linux does.
    pub(crate) fn msync(&self, addr: u64, len: u64, flags: u32) -> Result<(), i32> {
        const ASYNC: u32 = 1;
        const SYNC: u32 = 4;
        if flags & !(ASYNC | 2 | SYNC) != 0 || flags & (ASYNC | SYNC) == ASYNC | SYNC || addr != page_down(addr) {
            return Err(errno::EINVAL);
        }
        // A length that rounds up past 2^64 is a length of 0, as on Linux.
        let Some(len) = page_up(len).filter(|&n| n != 0) else { return Ok(()) };
        let end = mapped_range(addr, len, errno::ENOMEM)?;
        if !self.vmas.covered(addr, end) { return Err(errno::ENOMEM); }
        Ok(())
    }

    pub(crate) fn mprotect(&mut self, addr: u64, len: u64, prot: u8) -> Result<Change, i32> {
        if prot & !PERMS != 0 || addr != page_down(addr) { return Err(errno::EINVAL); }
        if len == 0 { return Ok(Change::default()); }
        let end = mapped_range(addr, page_up(len).ok_or(errno::ENOMEM)?, errno::ENOMEM)?;
        if !self.vmas.covered(addr, end) { return Err(errno::ENOMEM); }
        let spans = self.vmas.slice(addr, end);
        if prot & EXEC != 0 && spans.iter().any(|(_, vma)| vma.is_shared()) { return Err(errno::EINVAL); }
        if prot & WRITE != 0 && spans.iter().any(|(_, vma)| vma.read_only_shared_file()) { return Err(crate::abi::EACCES); }
        self.vmas.remove(addr, end);
        let mut change = Change::default();
        let mut weakens = false;
        for (base, mut vma) in spans {
            weakens |= vma.prot & !prot != 0;
            if self.code_shared && (vma.prot ^ prot) & EXEC != 0 { change.code.all(); }
            vma.prot = prot;
            self.vmas.insert_vma(base, vma);
        }
        // Do not even write an unchanged PTE: a runner is allowed to mark
        // CODE while this VMA-only path holds the kernel lock.
        if !weakens { return Ok(change); }
        let mut code = false;
        self.pt.change_range(addr, end, |old| {
            // Keep the backing frame across PROT_NONE. Permission additions are lazy.
            let mut new = old & !(u64::from(PERMS & !prot));
            if prot & EXEC == 0 && old & CODE != 0 {
                new &= !CODE;
                code = true;
            }
            change.flush_tlb |= new != old;
            new
        });
        // No page of the range can be executed any more.
        if code { change.code.pages(addr, end); }
        Ok(change)
    }

    pub(crate) fn map_elf(&mut self, start: u64, end: u64, prot: u8) -> Result<(), i32> {
        let len = end.checked_sub(start).ok_or(errno::EINVAL)?;
        range(start, len)?;
        if end != page_down(end) || !self.vmas.free(start, end) { return Err(errno::EINVAL); }
        self.vmas.insert(start, end, prot);
        Ok(())
    }

    pub(crate) fn map_stack(&mut self) -> Result<(u64, u64), i32> {
        let start = STACK_END - STACK_LIMIT;
        self.map_elf(start, STACK_END, READ | WRITE)?;
        Ok((start, STACK_END))
    }
}

impl Mm {
    #[cfg(feature = "xlat")]
    pub(crate) fn code_file_location(&self, pc: u64) -> Option<(FileId, u64)> {
        let (base, vma) = self.vmas.get(pc)?;
        let backing = vma.file.as_ref()?;
        Some((backing.file.identity(), backing.offset.checked_add(pc - base)?))
    }

    #[cfg(feature = "xlat")]
    pub(crate) fn retire_code(&mut self) {
        self.code_shared = false;
        self.pt.retire_code();
    }

    #[cfg(feature = "xlat")]
    pub(crate) fn code_write_fault(&self, addr: u64, access: u8) -> bool {
        access == WRITE && self.pt.get(addr) & CODE != 0 && self.check(addr, WRITE).is_ok()
    }

    #[cfg(feature = "xlat")]
    pub(crate) fn fault_needs_stop(&self, addr: u64, access: u8) -> bool {
        if access != WRITE { return false; }
        let Some(prot) = self.vmas.prot(addr) else { return false; };
        if prot & WRITE == 0 { return false; }
        let pte = self.pt.get(addr);
        let file = self.vmas.get(addr).is_some_and(|(_, v)| v.file.is_some());
        self.code_shared && prot & EXEC != 0 || pte == 0 && file || pte != 0 && pte & u64::from(WRITE) == 0
    }

    /// A fault that today already leaves siblings running (no stop) and does
    /// not touch translated code, handled under this mm's own lock while the
    /// task keeps its run lease (docs/kernel-lock.md §2 B). `None`: nothing
    /// was done; the task loop takes the kernel lock and handles it as before,
    /// including a fault that fails and becomes a signal. A returned change is
    /// not expected; the caller flushes it under a stop if there is one.
    #[cfg(feature = "xlat")]
    pub(crate) fn fault_alone(&mut self, addr: u64, access: u8) -> Option<Change> {
        if !matches!(access, READ | WRITE | EXEC) || self.fault_needs_stop(addr, access) || self.code_write_fault(addr, access) {
            return None;
        }
        let prot = self.check(addr, access).ok()?;
        if self.code_shared && access == WRITE && prot & EXEC != 0 { return None; }
        self.fault(addr, access).ok()
    }

    pub(crate) fn fault(&mut self, addr: u64, access: u8) -> Result<Change, i32> {
        if !matches!(access, READ | WRITE | EXEC) { return Err(errno::EINVAL); }
        let prot = self.check(addr, access)?;
        let pte = self.ensure(addr, prot)?;
        let mut change = Change::default();
        if self.code_shared && access == WRITE && prot & EXEC != 0 { change.code.all(); }
        if pte & u64::from(access) == 0 {
            if access == WRITE {
                self.pt.make_private(page_down(addr), page_down(addr) + PAGE)?;
                self.enable_write(addr, &mut change);
            } else {
                // An older TLB entry lacks this permission and must refill on
                // demand, so it can safely stay without a stop or flush.
                self.pt.change(addr, |p| p | u64::from(access));
            }
        }
        Ok(change)
    }

    pub(crate) fn protect_code(&mut self, addr: u64) -> Result<Change, i32> {
        self.check(addr, EXEC)?;
        if self.pt.get(addr) == 0 { return Err(errno::EFAULT); }
        self.pt.change(addr, |old| (old | CODE) & !u64::from(WRITE));
        Ok(Change::TLB)
    }

    fn ensure(&mut self, addr: u64, prot: u8) -> Result<u64, i32> {
        if let Some((start, v)) = self.vmas.get(addr) {
            if let Some(backing) = &v.file { return self.pt.ensure_file(addr, prot, backing, addr - start); }
            if let Some(backing) = &v.live {
                let pte = self.pt.get(addr);
                if pte != 0 { return Ok(pte); }
                #[cfg(feature = "xlat")]
                let _phase = crate::profile::fault(crate::profile::Fault::File);
                let frame = backing.file.frame(backing.offset + addr - start)?;
                return self.pt.ensure_shared(addr, prot, frame.addr(), Some(backing.file.is_tmp()));
            }
            if let Some(backing) = &v.shared {
                let pte = self.pt.get(addr);
                if pte != 0 { return Ok(pte); }
                #[cfg(feature = "xlat")]
                let _phase = crate::profile::fault(crate::profile::Fault::Anon);
                let frame = backing.frame(&self.pool_frames(), addr - start)?;
                return self.pt.ensure_shared(addr, prot, frame, None);
            }
        }
        self.pt.ensure(addr, prot)
    }

    fn check(&self, addr: u64, access: u8) -> Result<u8, i32> {
        self.vmas.prot(addr).filter(|&prot| prot & access == access).ok_or(errno::EFAULT)
    }

    fn segments(addr: u64, len: usize) -> Result<impl Iterator<Item = (u64, usize, usize)>, i32> {
        let mut cursor = 0;
        if len != 0 && (addr < FLOOR || addr.checked_add(len as u64).is_none_or(|a| a > LIMIT)) {
            return Err(errno::EFAULT);
        }
        Ok(std::iter::from_fn(move || {
            if cursor == len { return None; }
            let a = addr + cursor as u64;
            let n = (len - cursor).min((PAGE - (a & FLAGS)) as usize);
            let chunk = (a, cursor, n);
            cursor += n;
            Some(chunk)
        }))
    }

    /// Prepare all pages before copies so an invalid suffix cannot change an earlier
    /// page or clear CODE without returning the associated cache invalidation.
    fn prepare(&mut self, addr: u64, len: usize, access: u8) -> Result<(), i32> {
        for (a, _, _) in Self::segments(addr, len)? {
            self.check(a, access)?;
        }
        for (a, _, _) in Self::segments(addr, len)? {
            let prot = self.check(a, access)?;
            self.ensure(a, prot).map_err(|e| if e == errno::ENOMEM { e } else { errno::EFAULT })?;
        }
        Ok(())
    }

    pub(crate) fn copy_in(&mut self, addr: u64, out: &mut [u8]) -> Result<(), i32> {
        self.prepare(addr, out.len(), READ)?;
        for (a, offset, n) in Self::segments(addr, out.len())? {
            let src = self.host_addr(a);
            unsafe { std::ptr::copy_nonoverlapping(src, out.as_mut_ptr().add(offset), n) };
        }
        Ok(())
    }

    fn enable_write(&mut self, addr: u64, change: &mut Change) {
        let mut code = false;
        self.pt.change(addr, |old| {
            change.flush_tlb |= old & u64::from(WRITE) == 0;
            code |= old & CODE != 0;
            (old | u64::from(WRITE)) & !CODE
        });
        if code { change.code.pages(page_down(addr), page_down(addr) + PAGE); }
    }

    #[cfg(feature = "xlat")]
    pub(crate) fn set_try_copy_out(&mut self, active: bool) { self.try_copy_out = active; }

    // Decide under the kernel lock, before any output bytes are written or an
    // irrevocable syscall result is consumed. Any uncertainty uses the old
    // stopped path, which still checks permissions and returns normal errnos.
    pub(crate) fn check_copy_out(&self, addr: u64, len: usize) -> Result<(), i32> {
        if !self.try_copy_out || len == 0 { return Ok(()); }
        let spans = Self::segments(addr, len).map_err(|_| RETRY_COPY_OUT)?;
        if !self.pt.private_writable(spans.map(|(a, _, _)| a)) { return Err(RETRY_COPY_OUT); }
        if self.code_shared && self.vmas.executable(page_down(addr), addr + len as u64) {
            return Err(RETRY_COPY_OUT);
        }
        Ok(())
    }

    pub(crate) fn copy_out(&mut self, addr: u64, bytes: &[u8]) -> Result<Change, i32> {
        if bytes.is_empty() { return Ok(Change::default()); }
        if self.try_copy_out {
            self.check_copy_out(addr, bytes.len())?;
            for (a, offset, n) in Self::segments(addr, bytes.len())? {
                // Only generated code may access the same raw bytes in parallel.
                // In particular it cannot mark CODE while this PTE has W.
                unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr().add(offset), self.host_addr(a), n); }
            }
            return Ok(Change::default());
        }
        self.prepare(addr, bytes.len(), WRITE)?;
        // Reserve every COW copy before changing any page or guest bytes.
        self.pt.make_private(page_down(addr), page_up(addr + bytes.len() as u64).unwrap())?;
        let mut change = Change::default();
        for (a, offset, n) in Self::segments(addr, bytes.len())? {
            if self.code_shared && self.vmas.prot(a).is_some_and(|p| p & EXEC != 0) { change.code.all(); }
            self.enable_write(a, &mut change);
            let dst = self.host_addr(a);
            unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr().add(offset), dst, n) };
        }
        Ok(change)
    }

    /// ELF initialization, before giving a task a run lease. Can write RX pages.
    pub(crate) fn populate(&mut self, addr: u64, bytes: &[u8]) -> Result<(), i32> {
        if bytes.is_empty() { return Ok(()); }
        self.prepare(addr, bytes.len(), 0)?;
        self.pt.make_private(page_down(addr), page_up(addr + bytes.len() as u64).unwrap())?;
        for (a, offset, n) in Self::segments(addr, bytes.len())? {
            let dst = self.host_addr(a);
            unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr().add(offset), dst, n) };
        }
        Ok(())
    }

    fn host_addr(&self, addr: u64) -> *mut u8 {
        ((self.pt.get(addr) & !FLAGS) | (addr & FLAGS)) as *mut u8
    }
}
