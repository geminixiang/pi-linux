//! Guest path walk and open descriptions shared by all filesystem backends.
use crate::abi::{self, Stat};
use crate::host::{HostDirent, HostFile};
use crate::mm::{FileReader, FileSource};
use std::{collections::VecDeque, path::Path, sync::Arc};

mod hostfs;
mod mutate;
mod open;
pub(crate) mod store;
use hostfs::{HostFs, HostNode};
pub(crate) use open::OpenNode;
use open::OpenData;
use store::{SetAttr, StoreFs};

pub(crate) const S_IFMT: u32 = 0o170000;
pub(crate) const S_IFDIR: u32 = 0o040000;
pub(crate) const S_IFLNK: u32 = 0o120000;
pub(crate) const S_IFREG: u32 = 0o100000;

#[derive(Clone)]
pub(crate) enum Node { Host(HostNode), Inode(u64) }
pub(crate) type DirPath = Node;

trait Fs: Send {
    fn root(&self) -> Node;
    fn lookup(&self, dir: &Node, name: &[u8]) -> Result<Node, i32>;
    fn getattr(&self, n: &Node) -> Result<Stat, i32>;
    fn path(&self, n: &Node) -> Result<Vec<u8>, i32>;
    fn readlink(&self, n: &Node) -> Result<Vec<u8>, i32>;
    fn open(&self, n: Node, ty: u32) -> Result<(Node, OpenData), i32>;
    fn writable(&self) -> bool { false }
    fn create(&mut self, _: &Node, _: &[u8], _: u32, _: Vec<u8>, _: u64) -> Result<Node, i32> { Err(abi::EROFS) }
    fn unlink(&mut self, _: &Node, _: &[u8], _: bool) -> Result<(), i32> { Err(abi::EROFS) }
    fn rename(&mut self, _: &Node, _: &[u8], _: &Node, _: &[u8]) -> Result<(), i32> { Err(abi::EROFS) }
    fn link(&mut self, _: &Node, _: &Node, _: &[u8]) -> Result<(), i32> { Err(abi::EROFS) }
    fn setattr(&mut self, _: &Node, _: SetAttr) -> Result<(), i32> { Err(abi::EROFS) }
    fn list(&self, _: &Node) -> Result<Vec<HostDirent>, i32> { Err(abi::ENOTDIR) }
    fn map_file(&self, _: &Node) -> Result<FileReader, i32> { Err(abi::ENOTSUP) }
    fn read_at(&self, _: &Node, _: &mut [u8], _: u64) -> Result<usize, i32> { Err(abi::EBADF) }
    fn write_at(&mut self, _: &Node, _: &[u8], _: u64) -> Result<usize, i32> { Err(abi::EROFS) }
    fn truncate(&mut self, _: &Node, _: u64) -> Result<(), i32> { Err(abi::EROFS) }
    fn sync(&mut self) -> Result<(), i32> { Ok(()) }
    fn maintain(&mut self, _: bool) -> Result<(), i32> { Ok(()) }
    fn close(&mut self, _: bool) -> Result<(), i32> { Ok(()) }
}

pub(crate) struct Vfs { backend: Box<dyn Fs> }
enum Walk { Found(Node), Missing(Node, Vec<u8>) }

impl Vfs {
    pub(crate) fn open_root(path: &Path) -> Result<Self, i32> {
        Ok(Self { backend: Box::new(HostFs::new(path)?) })
    }
    pub(crate) fn open_store(path: &Path) -> Result<(Self, store::Recovery), i32> {
        let (store, recovery) = StoreFs::open(path)?;
        Ok((Self { backend: Box::new(store) }, recovery))
    }

    fn walk(&self, base: Option<&Node>, path: &[u8], follow: bool, create: bool) -> Result<Walk, i32> {
        if path.is_empty() { return Err(abi::ENOENT); }
        if path.len() >= abi::PATH_MAX { return Err(abi::ENAMETOOLONG); }
        if path.contains(&0) { return Err(abi::EINVAL); }
        let root = self.backend.root();
        let mut dir = if path[0] == b'/' { root.clone() } else { base.unwrap_or(&root).clone() };
        let mut todo = VecDeque::new();
        prepend(&mut todo, path);
        let mut links = 0;
        while let Some(component) = todo.pop_front() {
            let child = match self.backend.lookup(&dir, &component) {
                Ok(n) => n,
                Err(abi::ENOENT) if create && todo.is_empty() && !matches!(component.as_slice(), b"." | b"..") => {
                    return Ok(Walk::Missing(dir, component));
                }
                Err(e) => return Err(e),
            };
            if (follow || !todo.is_empty()) && self.backend.getattr(&child)?.mode & S_IFMT == S_IFLNK {
                links += 1;
                if links > 40 { return Err(abi::ELOOP); }
                let target = self.backend.readlink(&child)?;
                if target.is_empty() { return Err(abi::ENOENT); }
                if target[0] == b'/' { dir = root.clone(); }
                prepend(&mut todo, &target);
            } else { dir = child; }
        }
        Ok(Walk::Found(dir))
    }

    pub(crate) fn resolve(&self, base: Option<&Node>, path: &[u8], follow: bool) -> Result<Node, i32> {
        match self.walk(base, path, follow, false)? {
            Walk::Found(n) => Ok(n),
            Walk::Missing(..) => unreachable!(),
        }
    }

    pub(crate) fn stat(&self, base: Option<&Node>, path: &[u8], follow: bool) -> Result<Stat, i32> {
        self.backend.getattr(&self.resolve(base, path, follow)?)
    }
    pub(crate) fn readlink(&self, base: Option<&Node>, path: &[u8]) -> Result<Vec<u8>, i32> {
        self.backend.readlink(&self.resolve(base, path, false)?)
    }
    pub(crate) fn read_elf(&self, base: Option<&Node>, path: &[u8]) -> Result<(Vec<u8>, Arc<FileSource>), i32> {
        let node = self.resolve(base, path, true)?;
        let st = self.backend.getattr(&node)?;
        if st.mode & S_IFMT != S_IFREG { return Err(abi::EACCES); }
        let (node, data) = self.backend.open(node, S_IFREG)?;
        let (st, source) = match data {
            OpenData::Host(file) => (file.stat()?, FileReader::Host(file)),
            OpenData::Virtual => (st, self.backend.map_file(&node)?),
        };
        let source = FileSource::new(source, st);
        let size = usize::try_from(st.size).ok().filter(|&n| n <= 128 << 20).ok_or(abi::EOVERFLOW)?;
        let mut bytes = Vec::new();
        bytes.try_reserve_exact(size).map_err(|_| abi::ENOMEM)?;
        bytes.resize(size, 0);
        let mut off = 0;
        while off < size {
            let n = source.read_at(&mut bytes[off..], off as u64)?;
            if n == 0 { return Err(abi::EIO); }
            off += n;
        }
        Ok((bytes, source))
    }
    pub(crate) fn cwd(&self, base: Option<&Node>) -> Result<Vec<u8>, i32> {
        base.map_or_else(|| Ok(b"/".to_vec()), |n| self.backend.path(n))
    }
    pub(crate) fn maintain(&mut self, periodic: bool) -> Result<(), i32> { self.backend.maintain(periodic) }
    pub(crate) fn close(&mut self, reliable: bool) -> Result<(), i32> { self.backend.close(reliable) }
    pub(crate) fn sync(&mut self) -> Result<(), i32> { self.backend.sync() }
}

fn prepend(todo: &mut VecDeque<Vec<u8>>, path: &[u8]) {
    // `file/` must fail ENOTDIR; an explicit final `.` forces directory lookup.
    if path.ends_with(b"/") { todo.push_front(b".".to_vec()); }
    for part in path.rsplit(|b| *b == b'/').filter(|p| !p.is_empty()) { todo.push_front(part.to_vec()); }
}
