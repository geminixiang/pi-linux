//! A metadata journal over plain regular-file objects with inode-derived paths.
//! Callers serialize all operations under the instance's kernel lock.
mod check;
mod codec;
mod data;
mod disk;
pub(super) mod ops;
mod orphans;
pub(super) mod table;
mod vfs;
#[cfg(test)]
pub(super) mod tests;

use crate::{abi::{self, Errno, Stat}, host::map_error, mm::LiveFile};
use disk::Disk;
use std::{cell::RefCell, collections::{BTreeMap, BTreeSet}, sync::Weak};
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};
use table::{Attr, DIR, Edit, FILE, LINK, Table, Time};

const DEV: u64 = 1;

#[derive(Debug, Default)]
pub struct Recovery {
    pub journal_tail: u64,
    pub torn: Vec<u64>,
    pub missing: Vec<u64>,
    pub garbage: u64,
}

pub(crate) struct StoreFs {
    disk: Disk,
    table: Table,
    dirty: BTreeSet<u64>,
    // Lookup and handle creation run under the instance lock; outside it a
    // reference may drop, but an orphan cannot acquire a new first reference.
    pins: RefCell<BTreeMap<u64, Weak<u64>>>,
    live: RefCell<BTreeMap<u64, Weak<LiveFile>>>,
    readers: RefCell<data::Readers>,
    failed: bool,
    pruned: bool,
}

pub(crate) fn now() -> Time {
    let t = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    (t.as_secs() as i64, i64::from(t.subsec_nanos()))
}

#[derive(Default)]
pub(crate) struct SetAttr {
    pub mode: Option<u32>,
    pub uid: Option<u32>,
    pub gid: Option<u32>,
    pub atime: Option<Time>,
    pub mtime: Option<Time>,
}

impl StoreFs {
    pub(crate) fn open(path: &Path) -> Result<(Self, Recovery), Errno> {
        Self::open_mode(path, false)
    }

    pub(crate) fn fsck(path: &Path) -> Result<Recovery, Errno> {
        std::fs::metadata(path.join("meta/snapshot")).map_err(map_error)?;
        Self::open_mode(path, true).map(|(_, report)| report)
    }

    fn open_mode(path: &Path, scrub: bool) -> Result<(Self, Recovery), Errno> {
        let (disk, table, mut report, clean) = Disk::open(path, || Table::new(now()))?;
        table.validate()?;
        let mut this = Self { disk, table, dirty: BTreeSet::new(), pins: RefCell::default(), live: RefCell::default(), readers: RefCell::default(), failed: false, pruned: false };
        if clean && !scrub {
            report.garbage += this.reap_orphans()?;
        } else {
            // Recovery must remain required if interrupted after trimming an
            // old journal tail or applying only part of the object repair.
            this.disk.before_object_changes()?;
            this.disk.trim_tail()?;
            this.recover_objects(&mut report)?;
        }
        Ok((this, report))
    }

    pub(crate) fn lookup(&self, dir: u64, name: &[u8]) -> Result<u64, Errno> { self.table.lookup(dir, name) }
    pub(crate) fn stat(&self, ino: u64) -> Result<Stat, Errno> { Ok(self.table.attr(ino)?.stat(ino, DEV)) }
    pub(crate) fn readlink(&self, ino: u64) -> Result<&[u8], Errno> {
        let a = self.table.attr(ino)?;
        if a.kind() != LINK { return Err(abi::EINVAL); }
        Ok(&a.target)
    }
    #[cfg(test)]
    fn names(&self, dir: u64) -> Result<impl Iterator<Item = (&[u8], u64)> + '_, Errno> {
        Ok(self.table.names(dir)?.iter().map(|(n, &ino)| (n.as_slice(), ino)))
    }

    pub(crate) fn create(&mut self, dir: u64, name: &[u8], mode: u32, target: Vec<u8>, rdev: u64) -> Result<u64, Errno> {
        self.writable()?;
        let kind = mode & table::TYPE;
        let special = matches!(kind, 0o010000 | 0o020000 | 0o060000 | 0o140000);
        if !matches!(kind, FILE | DIR | LINK) && !special { return Err(abi::EINVAL); }
        if mode & !0o177777 != 0 || kind == LINK && (target.is_empty() || target.contains(&0))
            || kind != LINK && !target.is_empty() || target.len() >= abi::PATH_MAX
        { return Err(abi::EINVAL); }
        let ino = self.table.next;
        let edits = self.table.create(dir, name, Attr::new(mode, dir, target, rdev, now()))?;
        if kind == FILE {
            self.disk.before_object_changes()?;
            self.create_object(ino).map_err(map_error)?;
        }
        if let Err(e) = self.commit(edits) {
            if kind == FILE && self.rm_object(ino).is_err() { self.failed = true; }
            return Err(e);
        }
        if kind == FILE { self.dirty.insert(ino); }
        Ok(ino)
    }

    pub(crate) fn link(&mut self, ino: u64, dir: u64, name: &[u8]) -> Result<(), Errno> {
        self.commit(self.table.link(ino, dir, name, now())?)
    }
    pub(crate) fn unlink(&mut self, dir: u64, name: &[u8], rmdir: bool) -> Result<(), Errno> {
        self.commit(self.table.unlink(dir, name, rmdir, now())?)
    }
    pub(crate) fn rename(&mut self, from: u64, src: &[u8], to: u64, dst: &[u8]) -> Result<(), Errno> {
        self.commit(self.table.rename(from, src, to, dst, now())?)
    }
    pub(crate) fn setattr(&mut self, ino: u64, a: SetAttr) -> Result<(), Errno> {
        let mut attr = self.table.attr(ino)?.clone();
        attr.set(a, now());
        self.commit(vec![Edit::Put(ino, attr)])
    }

    fn writable(&self) -> Result<(), Errno> { if self.failed { Err(abi::EIO) } else { Ok(()) } }

    fn commit(&mut self, edits: Vec<Edit>) -> Result<(), Errno> {
        self.writable()?;
        if edits.is_empty() { return Ok(()); }
        self.disk.append(&edits)?;
        // Validated by construction. Mark unusable on any internal inconsistency.
        if let Err(e) = self.table.apply(edits) { self.failed = true; return Err(e); }
        Ok(())
    }

    pub(crate) fn maintain(&mut self, periodic_sync: bool) -> Result<(), Errno> {
        if self.disk.needs_checkpoint() { self.snapshot() }
        else if periodic_sync { self.sync() }
        else { Ok(()) }
    }

    fn seal_close(&mut self) -> Result<(), Errno> {
        self.writable()?;
        if self.dirty.is_empty() && self.disk.at_clean_close() { return Ok(()); }
        if self.disk.needs_checkpoint() { return self.snapshot(); }
        // The existing snapshot plus the small, ordered journal is enough
        // to recover. Reaped orphans can be forgotten again on replay.
        self.sync()?;
        self.disk.mark_clean()
    }

    pub(crate) fn snapshot(&mut self) -> Result<(), Errno> {
        self.writable()?;
        if self.dirty.is_empty() && !self.pruned && self.disk.at_clean_checkpoint() { return Ok(()); }
        self.sync()?;
        self.disk.checkpoint(&self.table)?;
        self.disk.mark_clean()?;
        self.pruned = false;
        self.live.get_mut().retain(|_, live| live.strong_count() != 0);
        self.pins.get_mut().retain(|_, pin| pin.strong_count() != 0);
        Ok(())
    }
}
