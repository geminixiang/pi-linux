use super::{StoreFs, table::ROOT};
use crate::{abi, fs::{Fs, Node, OpenData}, host::HostDirent};

fn ino(n: &Node) -> Result<u64, i32> { if let Node::Inode(i) = n { Ok(*i) } else { Err(abi::EIO) } }

impl Fs for StoreFs {
    fn root(&self) -> Node { Node::Inode(ROOT) }
    fn lookup(&self, dir: &Node, name: &[u8]) -> Result<Node, i32> { self.lookup(ino(dir)?, name).map(Node::Inode) }
    fn getattr(&self, node: &Node) -> Result<abi::Stat, i32> { self.stat(ino(node)?) }
    fn path(&self, node: &Node) -> Result<Vec<u8>, i32> { self.table.path(ino(node)?) }
    fn readlink(&self, node: &Node) -> Result<Vec<u8>, i32> { Ok(self.readlink(ino(node)?)?.to_vec()) }
    fn open(&self, n: Node, _: u32) -> Result<(Node, OpenData), i32> { Ok((n, OpenData::Virtual)) }
    fn writable(&self) -> bool { true }
    fn statfs(&self) -> (u64, u64) { (0xef53, 1 << 20) }
    fn create(&mut self, dir: &Node, name: &[u8], mode: u32, target: Vec<u8>, rdev: u64) -> Result<Node, i32> {
        self.create(ino(dir)?, name, mode, target, rdev).map(Node::Inode)
    }
    fn unlink(&mut self, dir: &Node, name: &[u8], rmdir: bool) -> Result<(), i32> { self.unlink(ino(dir)?, name, rmdir) }
    fn rename(&mut self, from: &Node, src: &[u8], to: &Node, dst: &[u8]) -> Result<(), i32> {
        self.rename(ino(from)?, src, ino(to)?, dst)
    }
    fn link(&mut self, node: &Node, dir: &Node, name: &[u8]) -> Result<(), i32> { self.link(ino(node)?, ino(dir)?, name) }
    fn setattr(&mut self, n: &Node, a: super::SetAttr) -> Result<(), i32> { self.setattr(ino(n)?, a) }
    fn list(&self, dir: &Node) -> Result<Vec<HostDirent>, i32> { self.table.dirents(ino(dir)?) }
    fn map_file(&self, n: &Node) -> Result<crate::mm::FileReader, i32> {
        self.object(ino(n)?, false).map(crate::mm::FileReader::Store).map_err(crate::host::map_error)
    }
    fn read_at(&self, n: &Node, buf: &mut [u8], off: u64) -> Result<usize, i32> { self.read_at(ino(n)?, buf, off) }
    fn write_at(&mut self, n: &Node, buf: &[u8], off: u64) -> Result<usize, i32> { self.write_at(ino(n)?, buf, off) }
    fn truncate(&mut self, n: &Node, size: u64) -> Result<(), i32> { self.truncate(ino(n)?, size) }
    fn sync(&mut self) -> Result<(), i32> { self.sync() }
    fn maintain(&mut self, periodic: bool) -> Result<(), i32> { self.maintain(periodic) }
    fn close(&mut self, reliable: bool) -> Result<(), i32> {
        let result = if reliable { self.snapshot() } else { Ok(()) };
        self.disk.lock = None;
        result
    }
}
