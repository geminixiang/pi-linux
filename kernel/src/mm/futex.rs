use super::*;
use std::sync::atomic::{AtomicU32, Ordering::{Acquire, Release}};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Key {
    Private { mm: u64, address: u64 },
    Shared { frame: u64, offset: u64 },
    /// A word in a MAP_SHARED file mapping: the file and the byte offset, as
    /// Linux keys it, so that processes mapping one file meet (POSIX named
    /// semaphores map /dev/shm files in each process).
    File { dev: u64, ino: u64, offset: u64 },
}

#[derive(Clone)]
pub(crate) struct HeldKey {
    pub key: Key,
    // A shared frame address cannot be recycled while the queue uses it.
    _frame: Option<Arc<OwnedPage>>,
}

fn check_alignment(addr: u64) -> Result<(), Errno> {
    if addr & 3 != 0 { return Err(abi::EINVAL); }
    if !(FLOOR..LIMIT).contains(&addr) { return Err(abi::EFAULT); }
    Ok(())
}

impl Mm {
    pub(crate) fn futex_key(&mut self, id: u64, addr: u64, private: bool) -> Result<HeldKey, Errno> {
        check_alignment(addr)?;
        // One lookup: anonymous shared memory keys by frame, a shared file mapping by file and offset.
        // A private futex (Go, threads) skips the lookup entirely.
        let (anon_shared, file) = match if private { None } else { self.vmas.get(addr) } {
            Some((start, v)) => (v.shared.is_some(), v.file_futex_id().zip(v.file_offset()).map(|(id, off)| (id, off + (addr - start)))),
            None => (false, None),
        };
        if anon_shared {
            let prot = self.check(addr, READ)?;
            let frame = self.ensure(addr, prot).map_err(Fault::for_kernel)? & !FLAGS;
            Ok(HeldKey { key: Key::Shared { frame, offset: addr & FLAGS }, _frame: Some(Arc::new(OwnedPage::retain(&self.pt.pool, frame))) })
        } else if let Some(((dev, ino), offset)) = file {
            // The key names the file, not a frame: nothing to retain while queued. Linux faults
            // the page in to key it, so a word beyond the end of the file is EFAULT, for a wake
            // as for a wait (tests/boundary-args.c, futex_wake_beyond_eof).
            let prot = self.check(addr, READ)?;
            self.ensure(addr, prot).map_err(Fault::for_kernel)?;
            Ok(HeldKey { key: Key::File { dev, ino, offset }, _frame: None })
        } else {
            if !private { self.check(addr, READ)?; }
            Ok(HeldKey { key: Key::Private { mm: id, address: addr }, _frame: None })
        }
    }

    pub(crate) fn futex_value(&mut self, addr: u64) -> Result<u32, Errno> {
        check_alignment(addr)?;
        let prot = self.check(addr, READ)?;
        self.ensure(addr, prot).map_err(Fault::for_kernel)?;
        // An aligned Linux futex word can change in translated code while we
        // own the kernel lock. Load it as a single host atomic word.
        // SAFETY: the address is aligned (checked) and its page present (`ensure`), so the
        // word is inside one pool frame, which the page table keeps while `self` is borrowed.
        // Guest accesses to it are host word accesses, single-copy atomic when aligned.
        Ok(unsafe { AtomicU32::from_ptr(self.host_addr(addr).cast()).load(Acquire) })
    }

    pub(crate) fn futex_store(&mut self, addr: u64, value: u32) -> Result<Change, Errno> {
        check_alignment(addr)?;
        let change = self.fault(addr, WRITE).map_err(Fault::for_kernel)?;
        // SAFETY: as in futex_value; the fault made the page present and writable.
        unsafe { AtomicU32::from_ptr(self.host_addr(addr).cast()).store(value, Release); }
        Ok(change)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn private_key_survives_cow_and_shared_key_survives_unmap_while_held() {
        let mut mm = Mm::new(64 * PAGE as usize).unwrap();
        let (anon, _) = mm.mmap(FLOOR, PAGE, READ | WRITE, MAP_PRIVATE | MAP_ANON).unwrap();
        let (shared, _) = mm.mmap(0, PAGE, READ | WRITE, MAP_SHARED | MAP_ANON).unwrap();
        let saved = mm.futex_key(1, anon, false).unwrap().key;
        mm.copy_out(anon, &[0; 4]).unwrap();
        let mut child = mm.fork().unwrap();
        mm.copy_out(anon, &1u32.to_le_bytes()).unwrap();
        assert_eq!(mm.futex_key(1, anon, false).unwrap().key, saved);
        assert_ne!(child.futex_key(2, anon, false).unwrap().key, saved);
        let held = mm.futex_key(1, shared + 4, false).unwrap();
        assert_eq!(child.futex_key(2, shared + 4, false).unwrap().key, held.key);
        assert_ne!(child.futex_key(2, shared + 4, true).unwrap().key, held.key);
        mm.munmap(shared, PAGE).unwrap();
        child.munmap(shared, PAGE).unwrap();
        let (replacement, _) = mm.mmap(shared, PAGE, READ | WRITE, MAP_SHARED | MAP_ANON).unwrap();
        assert_ne!(mm.futex_key(1, replacement + 4, false).unwrap().key, held.key);
        assert_eq!(mm.futex_value(anon).unwrap(), 1);
    }
}
