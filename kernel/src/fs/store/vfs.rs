use super::{StoreFs, table::ROOT};
use crate::{abi::{self, Errno}, fs::{Fs, Node, OpenData}, host::{HostDirent, map_error}, mm::{LiveFile, PoolFrames}};
use std::sync::Arc;

fn pin(n: &Node) -> Result<&Arc<u64>, Errno> { if let Node::Store(i) = n { Ok(i) } else { Err(abi::EIO) } }
fn ino(n: &Node) -> Result<u64, Errno> { Ok(**pin(n)?) }

impl StoreFs {
    pub(super) fn live_file(&self, n: &Node, pool: PoolFrames) -> Result<Arc<LiveFile>, Errno> {
        let inode = pin(n)?;
        let mut live = self.live.borrow_mut();
        let slot = live.entry(**inode).or_default();
        if let Some(file) = slot.upgrade() { return Ok(file); }
        let size = self.regular(**inode)?.size;
        let file = self.object(**inode, false).map_err(map_error)?;
        let file = Arc::new(LiveFile::store(super::DEV, inode.clone(), size, file, pool));
        *slot = Arc::downgrade(&file);
        Ok(file)
    }

    pub(super) fn pinned_node(&self, ino: u64) -> Node {
        let mut pins = self.pins.borrow_mut();
        let pin = pins.entry(ino).or_default();
        Node::Store(pin.upgrade().unwrap_or_else(|| {
            let node = Arc::new(ino);
            *pin = Arc::downgrade(&node);
            node
        }))
    }
}

impl Fs for StoreFs {
    fn root(&self) -> Node { self.pinned_node(ROOT) }
    fn lookup(&self, dir: &Node, name: &[u8]) -> Result<Node, Errno> {
        self.lookup(ino(dir)?, name).map(|ino| self.pinned_node(ino))
    }
    fn getattr(&self, node: &Node) -> Result<abi::Stat, Errno> { self.stat(ino(node)?) }
    fn path(&self, node: &Node) -> Result<Vec<u8>, Errno> { self.table.path(ino(node)?) }
    fn readlink(&self, node: &Node) -> Result<Vec<u8>, Errno> { Ok(self.readlink(ino(node)?)?.to_vec()) }
    fn open(&self, n: Node, _: u32) -> Result<(Node, OpenData), Errno> { Ok((n, OpenData::Virtual)) }
    fn writable(&self) -> bool { true }
    fn statfs(&self) -> (u64, u64) { (0xef53, 1 << 20) }
    /// The host file system that holds the store: its space is the store's.
    fn space(&self) -> Option<[u64; 5]> { self.disk.host_space() }
    fn fs_type(&self) -> &'static str { "ext4" }
    fn create(&mut self, dir: &Node, name: &[u8], mode: u32, target: Vec<u8>, rdev: u64) -> Result<Node, Errno> {
        self.create(ino(dir)?, name, mode, target, rdev).map(|ino| self.pinned_node(ino))
    }
    fn unlink(&mut self, dir: &Node, name: &[u8], rmdir: bool) -> Result<(), Errno> { self.unlink(ino(dir)?, name, rmdir) }
    fn rename(&mut self, from: &Node, src: &[u8], to: &Node, dst: &[u8]) -> Result<(), Errno> {
        self.rename(ino(from)?, src, ino(to)?, dst)
    }
    fn link(&mut self, node: &Node, dir: &Node, name: &[u8]) -> Result<(), Errno> { self.link(ino(node)?, ino(dir)?, name) }
    fn setattr(&mut self, n: &Node, a: super::SetAttr) -> Result<(), Errno> { self.setattr(ino(n)?, a) }
    fn list(&self, dir: &Node) -> Result<Vec<HostDirent>, Errno> { self.table.dirents(ino(dir)?) }
    fn map_file(&self, n: &Node) -> Result<crate::mm::FileReader, Errno> {
        let inode = pin(n)?;
        let file = self.object(**inode, false).map_err(crate::host::map_error)?;
        Ok(crate::mm::FileReader::Store { file, _inode: inode.clone() })
    }
    fn map_live(&self, n: &Node, pool: PoolFrames) -> Result<Arc<LiveFile>, Errno> { self.live_file(n, pool) }
    fn read_at(&self, n: &Node, buf: &mut [u8], off: u64) -> Result<usize, Errno> { self.read_at(ino(n)?, buf, off) }
    fn reader(&self, n: &Node) -> Option<crate::fs::Reader> {
        let ino = ino(n).ok()?;
        self.regular(ino).ok()?;
        Some(self.unlocked_reader(ino))
    }
    fn keep_reader(&self, n: &Node, file: Arc<std::fs::File>) {
        if let Ok(ino) = ino(n) { self.readers.borrow_mut().keep(ino, file); }
    }
    fn write_at(&mut self, n: &Node, buf: &[u8], off: u64) -> Result<usize, Errno> { self.write_at(ino(n)?, buf, off) }
    fn truncate(&mut self, n: &Node, size: u64) -> Result<(), Errno> { self.truncate(ino(n)?, size) }
    fn allocate(&mut self, n: &Node, off: u64, end: u64) -> Result<(), Errno> { self.allocate(ino(n)?, off, end) }
    fn sync(&mut self) -> Result<(), Errno> { self.sync() }
    fn maintain(&mut self, periodic: bool) -> Result<(), Errno> { self.maintain(periodic) }
    fn close(&mut self, reliable: bool) -> Result<(), Errno> {
        let result = if reliable { self.seal_close() } else { Ok(()) };
        self.readers.get_mut().clear();
        self.disk.lock = None;
        result
    }
}
