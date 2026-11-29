use super::table::*;
use crate::abi::{self, Errno};

pub(in crate::fs) fn entry(dir: u64, name: &[u8], ino: u64) -> Edit {
    Edit::Entry { dir, name: name.to_vec(), ino }
}

impl Table {
    fn changed_dir(&self, ino: u64, now: Time) -> Result<Attr, Errno> {
        let mut a = self.attr(ino)?.clone();
        a.times[1..].fill(now);
        Ok(a)
    }

    pub fn create(&self, dir: u64, name: &[u8], attr: Attr) -> Result<Vec<Edit>, Errno> {
        if self.live_dir(dir, name)?.contains_key(name) { return Err(abi::EEXIST); }
        if self.next == u64::MAX { return Err(abi::ENOSPC); }
        let mut parent = self.changed_dir(dir, attr.times[2])?;
        if attr.kind() == DIR {
            parent.links = parent.links.checked_add(1).ok_or(abi::EMLINK)?;
        }
        Ok(vec![Edit::Put(self.next, attr), entry(dir, name, self.next), Edit::Put(dir, parent)])
    }

    pub fn link(&self, ino: u64, dir: u64, name: &[u8], now: Time) -> Result<Vec<Edit>, Errno> {
        let mut a = self.attr(ino)?.clone();
        if a.kind() == DIR { return Err(abi::EPERM); }
        if a.links == 0 { return Err(abi::ENOENT); }
        if self.live_dir(dir, name)?.contains_key(name) { return Err(abi::EEXIST); }
        a.links = a.links.checked_add(1).ok_or(abi::EMLINK)?;
        a.times[2] = now;
        Ok(vec![entry(dir, name, ino), Edit::Put(ino, a), Edit::Put(dir, self.changed_dir(dir, now)?)])
    }

    pub fn unlink(&self, dir: u64, name: &[u8], rmdir: bool, now: Time) -> Result<Vec<Edit>, Errno> {
        let ino = *self.live_dir(dir, name)?.get(name).ok_or(abi::ENOENT)?;
        let is_dir = self.attr(ino)?.kind() == DIR;
        if is_dir != rmdir { return Err(if is_dir { abi::EISDIR } else { abi::ENOTDIR }); }
        let a = self.detached(ino, now)?;
        let mut p = self.changed_dir(dir, now)?;
        if is_dir { p.links -= 1; }
        Ok(vec![entry(dir, name, 0), Edit::Put(ino, a), Edit::Put(dir, p)])
    }

    fn detached(&self, ino: u64, now: Time) -> Result<Attr, Errno> {
        let mut a = self.attr(ino)?.clone();
        if a.kind() == DIR {
            if !self.names(ino)?.is_empty() { return Err(abi::ENOTEMPTY); }
            a.links = 0;
        } else {
            a.links -= 1;
        }
        a.times[2] = now;
        Ok(a)
    }

    pub fn rename(&self, from: u64, src: &[u8], to: u64, dst: &[u8], now: Time) -> Result<Vec<Edit>, Errno> {
        let ino = *self.live_dir(from, src)?.get(src).ok_or(abi::ENOENT)?;
        let old = self.live_dir(to, dst)?.get(dst).copied();
        if old == Some(ino) { return Ok(Vec::new()); }
        let mut a = self.attr(ino)?.clone();
        let is_dir = a.kind() == DIR;
        if is_dir {
            let mut dir = to;
            loop {
                if dir == ino { return Err(abi::EINVAL); }
                if dir == ROOT { break; }
                dir = self.attr(dir)?.parent;
            }
            a.parent = to;
        }
        a.times[2] = now;
        let mut f = self.changed_dir(from, now)?;
        let mut t = self.changed_dir(to, now)?;
        let mut edits = vec![entry(from, src, 0), entry(to, dst, ino), Edit::Put(ino, a)];
        if let Some(old) = old {
            let old_is_dir = self.attr(old)?.kind() == DIR;
            if is_dir != old_is_dir { return Err(if is_dir { abi::ENOTDIR } else { abi::EISDIR }); }
            edits.push(Edit::Put(old, self.detached(old, now)?));
            t.links -= u32::from(old_is_dir);
        }
        if from == to {
            edits.push(Edit::Put(to, t));
        } else {
            f.links -= u32::from(is_dir);
            t.links = t.links.checked_add(u32::from(is_dir)).ok_or(abi::EMLINK)?;
            edits.extend([Edit::Put(from, f), Edit::Put(to, t)]);
        }
        Ok(edits)
    }
}
