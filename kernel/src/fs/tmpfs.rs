use super::{Fs, Node, OpenData, SetAttr, S_IFDIR, S_IFLNK, S_IFMT, S_IFREG};
use super::store::{now, table::*};
use crate::{abi, host::HostDirent, mm::{FileReader, PoolFrames, TmpObject}};
use std::{collections::BTreeMap, sync::Arc};

pub(super) struct TmpFs {
    dev: u64,
    pool: PoolFrames,
    table: Table,
    objects: BTreeMap<u64, Arc<TmpObject>>,
}

fn ino(n: &Node) -> Result<u64, i32> { if let Node::Inode(i) = n { Ok(*i) } else { Err(abi::EIO) } }

impl TmpFs {
    pub fn new(dev: u64, pool: PoolFrames, mode: u32) -> Self {
        let mut table = Table::new(now());
        table.nodes.get_mut(&ROOT).unwrap().attr.mode = S_IFDIR | mode;
        Self { dev, pool, table, objects: BTreeMap::new() }
    }

    fn object(&self, i: u64) -> Result<&Arc<TmpObject>, i32> {
        self.objects.get(&i).ok_or(if self.table.attr(i)?.kind() == S_IFDIR { abi::EISDIR } else { abi::ENXIO })
    }

    fn attr(&mut self, i: u64) -> Result<&mut Attr, i32> {
        Ok(&mut self.table.nodes.get_mut(&i).ok_or(abi::ENOENT)?.attr)
    }
}

impl Fs for TmpFs {
    fn root(&self) -> Node { Node::Inode(ROOT) }
    fn lookup(&self, n: &Node, name: &[u8]) -> Result<Node, i32> { self.table.lookup(ino(n)?, name).map(Node::Inode) }
    fn getattr(&self, n: &Node) -> Result<abi::Stat, i32> { let i = ino(n)?; Ok(self.table.attr(i)?.stat(i, self.dev)) }
    fn path(&self, n: &Node) -> Result<Vec<u8>, i32> { self.table.path(ino(n)?) }
    fn readlink(&self, n: &Node) -> Result<Vec<u8>, i32> {
        let a = self.table.attr(ino(n)?)?;
        if a.kind() != S_IFLNK { return Err(abi::EINVAL); }
        Ok(a.target.clone())
    }
    fn open(&self, n: Node, ty: u32) -> Result<(Node, OpenData), i32> {
        if !matches!(ty, S_IFDIR | S_IFREG) { return Err(abi::ENXIO); }
        Ok((n, OpenData::Virtual))
    }
    fn writable(&self) -> bool { true }
    fn create(&mut self, dir: &Node, name: &[u8], mode: u32, target: Vec<u8>, rdev: u64) -> Result<Node, i32> {
        let ty = mode & S_IFMT;
        if ty == S_IFLNK && (target.is_empty() || target.contains(&0)) { return Err(abi::ENOENT); }
        if !matches!(ty, S_IFDIR | S_IFREG | S_IFLNK | 0o010000 | 0o020000 | 0o060000 | 0o140000) { return Err(abi::EINVAL); }
        let dir = ino(dir)?;
        let i = self.table.next;
        self.table.apply(self.table.create(dir, name, Attr::new(mode, dir, target, rdev, now()))?)?;
        if ty == S_IFREG { self.objects.insert(i, Arc::new(TmpObject::default())); }
        Ok(Node::Inode(i))
    }
    fn unlink(&mut self, dir: &Node, name: &[u8], rmdir: bool) -> Result<(), i32> {
        self.table.apply(self.table.unlink(ino(dir)?, name, rmdir, now())?)
    }
    fn rename(&mut self, from: &Node, src: &[u8], to: &Node, dst: &[u8]) -> Result<(), i32> {
        self.table.apply(self.table.rename(ino(from)?, src, ino(to)?, dst, now())?)
    }
    fn link(&mut self, n: &Node, dir: &Node, name: &[u8]) -> Result<(), i32> {
        self.table.apply(self.table.link(ino(n)?, ino(dir)?, name, now())?)
    }
    fn setattr(&mut self, n: &Node, a: SetAttr) -> Result<(), i32> { self.attr(ino(n)?)?.set(a, now()); Ok(()) }
    fn list(&self, n: &Node) -> Result<Vec<HostDirent>, i32> { self.table.dirents(ino(n)?) }
    fn map_file(&self, n: &Node) -> Result<FileReader, i32> { Ok(FileReader::Tmp(self.object(ino(n)?)?.clone())) }
    fn read_at(&self, n: &Node, out: &mut [u8], off: u64) -> Result<usize, i32> {
        let i = ino(n)?;
        let size = self.table.attr(i)?.size;
        let len = size.saturating_sub(off).min(out.len() as u64) as usize;
        Ok(self.object(i)?.read_at(&mut out[..len], off))
    }
    fn write_at(&mut self, n: &Node, data: &[u8], off: u64) -> Result<usize, i32> {
        let i = ino(n)?;
        let wrote = self.object(i)?.write_at(&self.pool, data, off)?;
        if wrote != 0 {
            let a = self.attr(i)?;
            a.size = a.size.max(off + wrote as u64);
            a.times[1..].fill(now());
        }
        Ok(wrote)
    }
    fn truncate(&mut self, n: &Node, len: u64) -> Result<(), i32> {
        if len > i64::MAX as u64 { return Err(abi::EOVERFLOW); }
        let i = ino(n)?;
        self.object(i)?.truncate(len);
        let a = self.attr(i)?;
        a.size = len;
        a.times[1..].fill(now());
        Ok(())
    }
}
