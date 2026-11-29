use super::{Fs, Node, OpenData, SetAttr, S_IFDIR, S_IFLNK, S_IFMT, S_IFREG};
use super::store::{now, table::*};
use crate::{abi::{self, Errno}, host::HostDirent, mm::{FileReader, LiveFile, PoolFrames, TmpObject}};
use std::{collections::{BTreeMap, BTreeSet}, sync::{Arc, Weak}};

pub(super) struct TmpFs {
    dev: u64,
    pool: PoolFrames,
    table: Table,
    objects: BTreeMap<u64, Arc<TmpObject>>,
    live: std::cell::RefCell<BTreeMap<u64, Weak<LiveFile>>>,
    orphans: BTreeSet<u64>,
}

fn ino(n: &Node) -> Result<u64, Errno> { if let Node::Inode(i) = n { Ok(*i) } else { Err(abi::EIO) } }

impl TmpFs {
    pub fn new(dev: u64, pool: PoolFrames, mode: u32) -> Self {
        let mut table = Table::new(now());
        table.nodes.get_mut(&ROOT).unwrap().attr.mode = S_IFDIR | mode;
        Self { dev, pool, table, objects: BTreeMap::new(), live: Default::default(), orphans: BTreeSet::new() }
    }

    fn object(&self, i: u64) -> Result<&Arc<TmpObject>, Errno> {
        self.objects.get(&i).ok_or(if self.table.attr(i)?.kind() == S_IFDIR { abi::EISDIR } else { abi::ENXIO })
    }

    fn orphan(&mut self, i: u64) {
        if self.objects.contains_key(&i) && self.table.attr(i).is_ok_and(|a| a.links == 0) { self.orphans.insert(i); }
    }

    fn collect_orphans(&mut self) {
        self.orphans.retain(|i| {
            if Arc::strong_count(&self.objects[i]) != 1 { return true; }
            self.objects.remove(i);
            self.live.get_mut().remove(i);
            self.table.forget_orphan(*i);
            false
        });
    }

    fn set_size(&mut self, i: u64, size: u64) -> Result<(), Errno> {
        let a = self.attr(i)?;
        a.size = size;
        a.times[1..].fill(now());
        if let Some(file) = self.live.get_mut().get(&i).and_then(Weak::upgrade) { file.resize(size); }
        Ok(())
    }

    fn attr(&mut self, i: u64) -> Result<&mut Attr, Errno> {
        Ok(&mut self.table.nodes.get_mut(&i).ok_or(abi::ENOENT)?.attr)
    }
}

impl Fs for TmpFs {
    /// TmpFs pages come from the guest pool: its size and what is free in it.
    fn space(&self) -> Option<[u64; 5]> {
        let (total, free) = self.pool.pages();
        Some([total as u64, free as u64, free as u64, total as u64, free as u64])
    }
    fn root(&self) -> Node { Node::Inode(ROOT) }
    fn lookup(&self, n: &Node, name: &[u8]) -> Result<Node, Errno> { self.table.lookup(ino(n)?, name).map(Node::Inode) }
    fn getattr(&self, n: &Node) -> Result<abi::Stat, Errno> { let i = ino(n)?; Ok(self.table.attr(i)?.stat(i, self.dev)) }
    fn path(&self, n: &Node) -> Result<Vec<u8>, Errno> { self.table.path(ino(n)?) }
    fn readlink(&self, n: &Node) -> Result<Vec<u8>, Errno> {
        let a = self.table.attr(ino(n)?)?;
        if a.kind() != S_IFLNK { return Err(abi::EINVAL); }
        Ok(a.target.clone())
    }
    fn open(&self, n: Node, ty: u32) -> Result<(Node, OpenData), Errno> {
        if !matches!(ty, S_IFDIR | S_IFREG) { return Err(abi::ENXIO); }
        Ok((n, OpenData::Virtual))
    }
    fn writable(&self) -> bool { true }
    fn writable_shared_maps(&self) -> bool { true }
    fn pin(&self, n: &Node) -> Option<Arc<TmpObject>> { self.objects.get(&ino(n).ok()?).cloned() }
    fn anonymous(&mut self) -> Result<Node, Errno> {
        self.collect_orphans();
        let i = self.table.next;
        if i == u64::MAX { return Err(abi::ENOSPC); }
        let mut a = Attr::new(S_IFREG | 0o777, 0, vec![], 0, now());
        a.links = 0;
        self.table.apply(vec![Edit::Put(i, a)])?;
        self.objects.insert(i, Arc::new(TmpObject::default()));
        self.orphans.insert(i);
        Ok(Node::Inode(i))
    }
    fn maintain(&mut self, periodic: bool) -> Result<(), Errno> {
        if periodic {
            self.collect_orphans();
            self.live.get_mut().retain(|_, file| file.strong_count() != 0);
        }
        Ok(())
    }
    fn close(&mut self, _: bool) -> Result<(), Errno> {
        // A memfd or an unlinked shared mapping may have lost its last pin
        // since periodic maintenance. Sweep it before the idle pool audit.
        self.collect_orphans();
        Ok(())
    }
    fn create(&mut self, dir: &Node, name: &[u8], mode: u32, target: Vec<u8>, rdev: u64) -> Result<Node, Errno> {
        let ty = mode & S_IFMT;
        if ty == S_IFLNK && (target.is_empty() || target.contains(&0)) { return Err(abi::ENOENT); }
        if !matches!(ty, S_IFDIR | S_IFREG | S_IFLNK | 0o010000 | 0o020000 | 0o060000 | 0o140000) { return Err(abi::EINVAL); }
        let dir = ino(dir)?;
        let i = self.table.next;
        self.table.apply(self.table.create(dir, name, Attr::new(mode, dir, target, rdev, now()))?)?;
        if ty == S_IFREG { self.objects.insert(i, Arc::new(TmpObject::default())); }
        Ok(Node::Inode(i))
    }
    fn unlink(&mut self, dir: &Node, name: &[u8], rmdir: bool) -> Result<(), Errno> {
        let dir = ino(dir)?;
        let i = self.table.lookup(dir, name)?;
        self.table.apply(self.table.unlink(dir, name, rmdir, now())?)?;
        self.orphan(i);
        self.collect_orphans();
        Ok(())
    }
    fn rename(&mut self, from: &Node, src: &[u8], to: &Node, dst: &[u8]) -> Result<(), Errno> {
        let to = ino(to)?;
        let prev = self.table.lookup(to, dst).ok();
        self.table.apply(self.table.rename(ino(from)?, src, to, dst, now())?)?;
        if let Some(i) = prev { self.orphan(i); self.collect_orphans(); }
        Ok(())
    }
    fn link(&mut self, n: &Node, dir: &Node, name: &[u8]) -> Result<(), Errno> {
        self.table.apply(self.table.link(ino(n)?, ino(dir)?, name, now())?)
    }
    fn setattr(&mut self, n: &Node, a: SetAttr) -> Result<(), Errno> { self.attr(ino(n)?)?.set(a, now()); Ok(()) }
    fn list(&self, n: &Node) -> Result<Vec<HostDirent>, Errno> { self.table.dirents(ino(n)?) }
    fn map_file(&self, n: &Node) -> Result<FileReader, Errno> { Ok(FileReader::Tmp(self.object(ino(n)?)?.clone())) }
    fn map_live(&self, n: &Node, pool: PoolFrames) -> Result<Arc<LiveFile>, Errno> {
        let i = ino(n)?;
        let mut live = self.live.borrow_mut();
        let slot = live.entry(i).or_default();
        if let Some(file) = slot.upgrade() { return Ok(file); }
        let file = Arc::new(LiveFile::tmp(self.dev, i, self.table.attr(i)?.size, self.object(i)?.clone(), pool));
        *slot = Arc::downgrade(&file);
        Ok(file)
    }
    fn read_at(&self, n: &Node, out: &mut [u8], off: u64) -> Result<usize, Errno> {
        let i = ino(n)?;
        let size = self.table.attr(i)?.size;
        let len = size.saturating_sub(off).min(out.len() as u64) as usize;
        Ok(self.object(i)?.read_at(&mut out[..len], off))
    }
    fn write_at(&mut self, n: &Node, data: &[u8], off: u64) -> Result<usize, Errno> {
        let i = ino(n)?;
        let size = self.table.attr(i)?.size;
        let wrote = self.object(i)?.write_at(&self.pool, data, off, size)?;
        if wrote != 0 { self.set_size(i, size.max(off + wrote as u64))?; }
        Ok(wrote)
    }
    fn truncate(&mut self, n: &Node, len: u64) -> Result<(), Errno> {
        if len > i64::MAX as u64 { return Err(abi::EOVERFLOW); }
        let i = ino(n)?;
        self.object(i)?.truncate(self.table.attr(i)?.size, len);
        self.set_size(i, len)
    }

    fn allocate(&mut self, n: &Node, off: u64, end: u64) -> Result<(), Errno> {
        let i = ino(n)?;
        let size = self.table.attr(i)?.size;
        self.object(i)?.allocate(&self.pool, off, end, size)?;
        self.set_size(i, size.max(end))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mm::{FLOOR, Mm, PAGE, READ};

    #[test]
    fn tmpfs_resident_frames_follow_write_and_truncate_model() {
        let mut mm = Mm::new(64 * PAGE as usize).unwrap();
        let mut fs = TmpFs::new(19, mm.pool_frames(), 0o777);
        let node = fs.create(&fs.root(), b"live", S_IFREG | 0o600, vec![], 0).unwrap();
        let live = fs.map_live(&node, mm.pool_frames()).unwrap();
        mm.mmap_live(FLOOR, 8 * PAGE, READ, true, live.clone(), 0, false).unwrap();
        super::super::store::tests::live::exercise(&mut fs, &node, &live, &mut mm);
    }

    #[test]
    fn failed_preallocation_leaves_tmpfs_bytes_size_and_frames_unchanged() {
        let mm = Mm::new(4 * PAGE as usize).unwrap();
        let mut fs = TmpFs::new(19, mm.pool_frames(), 0o777);
        let node = fs.create(&fs.root(), b"live", S_IFREG | 0o600, vec![], 0).unwrap();
        assert_eq!(fs.write_at(&node, b"keep", 0).unwrap(), 4);
        assert_eq!(fs.allocate(&node, PAGE, 4 * PAGE), Err(abi::ENOSPC));
        assert_eq!(fs.getattr(&node).unwrap().size, 4);
        let live = fs.map_live(&node, mm.pool_frames()).unwrap();
        let mut pages = 0;
        live.inspect(|_, _, _| pages += 1);
        assert_eq!(pages, 1);
        assert_eq!(fs.allocate(&node, PAGE, 3 * PAGE), Ok(()));
        assert_eq!(fs.getattr(&node).unwrap().size, 3 * PAGE as i64);
        let mut got = [0; 4];
        assert_eq!(fs.read_at(&node, &mut got, 0).unwrap(), 4);
        assert_eq!(&got, b"keep");
    }
}
