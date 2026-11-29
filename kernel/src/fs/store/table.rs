use crate::{abi::{self, Errno, Stat}, host::HostDirent};
use super::SetAttr;
use std::collections::{BTreeMap, BTreeSet};

pub(in crate::fs) const ROOT: u64 = 1;
pub(in crate::fs) const TYPE: u32 = 0o170000;
pub(in crate::fs) const DIR: u32 = 0o040000;
pub(in crate::fs) const FILE: u32 = 0o100000;
pub(in crate::fs) const LINK: u32 = 0o120000;
pub(in crate::fs) type Time = (i64, i64);
pub(in crate::fs) type Names = BTreeMap<Vec<u8>, u64>;

#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::fs) struct Attr {
    pub mode: u32,
    pub uid: u32,
    pub gid: u32,
    pub links: u32,
    pub size: u64,
    pub rdev: u64,
    pub times: [Time; 3],
    pub parent: u64, // directory only; non-directories may have multiple parents
    pub target: Vec<u8>,
}

impl Attr {
    pub fn new(mode: u32, parent: u64, target: Vec<u8>, rdev: u64, now: Time) -> Self {
        let dir = mode & TYPE == DIR;
        Self {
            mode, uid: 0, gid: 0, links: if dir { 2 } else { 1 }, size: target.len() as u64,
            rdev, times: [now; 3], parent: if dir { parent } else { 0 }, target,
        }
    }

    pub fn kind(&self) -> u32 { self.mode & TYPE }

    pub fn set(&mut self, a: SetAttr, now: Time) {
        if let Some(mode) = a.mode { self.mode = self.kind() | (mode & 0o7777); }
        if let Some(uid) = a.uid { self.uid = uid; }
        if let Some(gid) = a.gid { self.gid = gid; }
        if let Some(t) = a.atime { self.times[0] = t; }
        if let Some(t) = a.mtime { self.times[1] = t; }
        self.times[2] = now;
    }

    pub fn stat(&self, ino: u64, dev: u64) -> Stat {
        let size = if self.kind() == DIR { 4096 } else { self.size };
        Stat {
            ino, dev, mode: self.mode, nlink: self.links, uid: self.uid, gid: self.gid,
            rdev: self.rdev, size: size as i64, blksize: 4096, blocks: size.div_ceil(512) as i64,
            times: self.times,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::fs) struct Node {
    pub attr: Attr,
    pub names: Names,
}

// A journal record is a transaction over a few keys, not a copy of a directory.
// In particular a rename's source, replacement and link counts commit together.
#[derive(Debug)]
pub(in crate::fs) enum Edit {
    Put(u64, Attr),
    Entry { dir: u64, name: Vec<u8>, ino: u64 }, // ino=0 deletes this name
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::fs) struct Table {
    pub next: u64,
    pub nodes: BTreeMap<u64, Node>,
    // Zero-link Put entries are the on-disk orphan list. This index is
    // reconstructed by the same apply path for journal and snapshot.
    orphans: BTreeSet<u64>,
}

pub(in crate::fs) fn check_name(name: &[u8]) -> Result<(), Errno> {
    if name.len() > 255 { return Err(abi::ENAMETOOLONG); }
    if matches!(name, b"" | b"." | b"..") || name.contains(&0) || name.contains(&b'/') {
        return Err(abi::EINVAL);
    }
    Ok(())
}

impl Table {
    pub fn empty() -> Self { Self { next: ROOT + 1, nodes: BTreeMap::new(), orphans: BTreeSet::new() } }

    pub fn orphans(&self) -> &BTreeSet<u64> { &self.orphans }

    pub fn forget_orphan(&mut self, ino: u64) {
        assert!(self.orphans.remove(&ino));
        assert!(self.nodes.remove(&ino).is_some_and(|n| n.attr.links == 0));
    }

    pub fn new(now: Time) -> Self {
        let mut table = Self::empty();
        table.put(ROOT, Attr::new(DIR | 0o755, ROOT, Vec::new(), 0, now));
        table
    }

    fn put(&mut self, ino: u64, attr: Attr) {
        self.next = self.next.max(ino.saturating_add(1));
        if attr.links == 0 { self.orphans.insert(ino); }
        else { self.orphans.remove(&ino); }
        if let Some(node) = self.nodes.get_mut(&ino) { node.attr = attr; }
        else { self.nodes.insert(ino, Node { attr, names: Names::new() }); }
    }

    pub fn apply(&mut self, edits: Vec<Edit>) -> Result<(), Errno> {
        for e in edits {
            match e {
                Edit::Put(ino, attr) if ino != 0 && ino != u64::MAX => self.put(ino, attr),
                Edit::Put(..) => return Err(abi::EIO),
                Edit::Entry { dir, name, ino } => {
                    check_name(&name).map_err(|_| abi::EIO)?;
                    if ino != 0 && !self.nodes.contains_key(&ino) { return Err(abi::EIO); }
                    let node = self.nodes.get_mut(&dir).filter(|n| n.attr.kind() == DIR).ok_or(abi::EIO)?;
                    if ino != 0 { node.names.insert(name, ino); }
                    else { node.names.remove(&name); }
                }
            }
        }
        Ok(())
    }

    pub fn attr(&self, ino: u64) -> Result<&Attr, Errno> {
        self.nodes.get(&ino).map(|n| &n.attr).ok_or(abi::ENOENT)
    }

    pub fn names(&self, ino: u64) -> Result<&Names, Errno> {
        let node = self.nodes.get(&ino).ok_or(abi::ENOENT)?;
        if node.attr.kind() != DIR { return Err(abi::ENOTDIR); }
        Ok(&node.names)
    }

    pub fn lookup(&self, dir: u64, name: &[u8]) -> Result<u64, Errno> {
        let names = self.names(dir)?;
        match name {
            b"." => Ok(dir),
            b".." => Ok(self.attr(dir)?.parent),
            _ => names.get(name).copied().ok_or(abi::ENOENT),
        }
    }

    pub fn path(&self, mut dir: u64) -> Result<Vec<u8>, Errno> {
        let mut parts = Vec::new();
        while dir != ROOT {
            let a = self.attr(dir)?;
            if a.kind() != DIR { return Err(abi::ENOTDIR); }
            if a.links == 0 { return Err(abi::ENOENT); }
            let parent = a.parent;
            let (name, _) = self.names(parent)?.iter().find(|(_, i)| **i == dir).ok_or(abi::ENOENT)?;
            parts.push(name);
            dir = parent;
        }
        let mut full = vec![b'/'];
        for part in parts.into_iter().rev() {
            if full.len() > 1 { full.push(b'/'); }
            full.extend(part);
        }
        Ok(full)
    }

    pub fn dirents(&self, dir: u64) -> Result<Vec<HostDirent>, Errno> {
        let fixed = [(b".".as_slice(), dir), (b"..".as_slice(), self.lookup(dir, b"..")?)];
        fixed.into_iter().chain(self.names(dir)?.iter().map(|(n, &i)| (n.as_slice(), i)))
            .map(|(name, ino)| Ok(HostDirent { ino, kind: (self.attr(ino)?.kind() >> 12) as u8, name: name.to_vec() }))
            .collect()
    }

    pub fn live_dir(&self, dir: u64, name: &[u8]) -> Result<&Names, Errno> {
        check_name(name)?;
        let names = self.names(dir)?;
        if self.attr(dir)?.links == 0 { return Err(abi::ENOENT); }
        Ok(names)
    }
}
