//! Guest path walk and open descriptions shared by all filesystem backends.
use crate::abi::{self, Errno, Stat};
use crate::host::{HostDirent, HostFile};
use crate::mm::{FileReader, FileSource, LiveFile, PoolFrames};
use std::{collections::{BTreeMap, VecDeque}, path::Path, sync::Arc};

mod dev;
pub(crate) mod dns;
mod hostfs;
mod mount;
mod mutate;
mod open;
mod procfs;
pub(crate) mod store;
mod tmpfs;
use hostfs::{HostFs, HostNode};
use mount::{CoverKey, Mount};
pub(crate) use open::{OpenNode, SharedFile};
use open::OpenData;
pub(crate) use procfs::ProcInfo;
use store::{SetAttr, StoreFs};

pub(crate) const S_IFMT: u32 = 0o170000;
pub(crate) const S_IFDIR: u32 = 0o040000;
pub(crate) const S_IFLNK: u32 = 0o120000;
pub(crate) const S_IFREG: u32 = 0o100000;

#[derive(Clone)]
pub(crate) enum Node { Host(HostNode), Inode(u64), Store(Arc<u64>), Attached(usize, Box<Node>) }
pub(crate) type DirPath = Node;

/// Where a read without the instance lock finds a node's bytes: an open
/// handle, or a path to open (the open is the slow part, so it runs unlocked
/// too; the node is open, so its file cannot go away).
pub(crate) enum Reader { Open(Arc<std::fs::File>), Path(std::path::PathBuf) }

trait Fs: Send {
    fn root(&self) -> Node;
    fn lookup(&self, dir: &Node, name: &[u8]) -> Result<Node, Errno>;
    fn getattr(&self, n: &Node) -> Result<Stat, Errno>;
    fn path(&self, n: &Node) -> Result<Vec<u8>, Errno>;
    fn readlink(&self, n: &Node) -> Result<Vec<u8>, Errno>;
    fn open(&self, n: Node, ty: u32) -> Result<(Node, OpenData), Errno>;
    fn writable(&self) -> bool { false }
    fn proc_table(&mut self) -> Option<&mut BTreeMap<u32, ProcInfo>> { None }
    fn statfs(&self) -> (u64, u64) { (0x01021994, 0) }
    /// Blocks, free blocks, blocks free to users, files and free files, in
    /// 4 KiB blocks, where a backend has real space to report.
    fn space(&self) -> Option<[u64; 5]> { None }
    /// The type /proc/mounts names, matching the statfs magic.
    fn fs_type(&self) -> &'static str { "tmpfs" }
    /// ProcFs keeps the mount table text; others ignore it.
    fn set_mounts(&mut self, _: Vec<u8>) {}
    fn anonymous(&mut self) -> Result<Node, Errno> { Err(abi::ENOSYS) }
    fn pin(&self, _: &Node) -> Option<Arc<crate::mm::TmpObject>> { None }
    fn create(&mut self, _: &Node, _: &[u8], _: u32, _: Vec<u8>, _: u64) -> Result<Node, Errno> { Err(abi::EROFS) }
    fn unlink(&mut self, _: &Node, _: &[u8], _: bool) -> Result<(), Errno> { Err(abi::EROFS) }
    fn rename(&mut self, _: &Node, _: &[u8], _: &Node, _: &[u8]) -> Result<(), Errno> { Err(abi::EROFS) }
    fn link(&mut self, _: &Node, _: &Node, _: &[u8]) -> Result<(), Errno> { Err(abi::EROFS) }
    fn setattr(&mut self, _: &Node, _: SetAttr) -> Result<(), Errno> { Err(abi::EROFS) }
    fn list(&self, _: &Node) -> Result<Vec<HostDirent>, Errno> { Err(abi::ENOTDIR) }
    fn map_file(&self, _: &Node) -> Result<FileReader, Errno> { Err(abi::ENOTSUP) }
    fn writable_shared_maps(&self) -> bool { false }
    fn map_live(&self, _: &Node, _: PoolFrames) -> Result<Arc<LiveFile>, Errno> { Err(abi::ENOTSUP) }
    fn read_at(&self, _: &Node, _: &mut [u8], _: u64) -> Result<usize, Errno> { Err(abi::EBADF) }
    /// A host file whose bytes from offset 0 are this node's, to read without
    /// the instance lock (`OpenNode::read_plan`); None if there is none.
    fn reader(&self, _: &Node) -> Option<Reader> { None }
    /// Keep a handle that a `Reader::Path` was opened to, for later reads.
    fn keep_reader(&self, _: &Node, _: Arc<std::fs::File>) {}
    fn write_at(&mut self, _: &Node, _: &[u8], _: u64) -> Result<usize, Errno> { Err(abi::EROFS) }
    fn truncate(&mut self, _: &Node, _: u64) -> Result<(), Errno> { Err(abi::EROFS) }
    fn allocate(&mut self, _: &Node, _: u64, _: u64) -> Result<(), Errno> { Err(abi::ENOTSUP) }
    fn sync(&mut self) -> Result<(), Errno> { Ok(()) }
    fn maintain(&mut self, _: bool) -> Result<(), Errno> { Ok(()) }
    fn close(&mut self, _: bool) -> Result<(), Errno> { Ok(()) }
}

pub(crate) struct Vfs { mounts: Vec<Mount>, covers: BTreeMap<CoverKey, usize>, pid: u32, anon_mount: Option<usize>, proc_mount: Option<usize> }
enum Walk { Found(Node), Missing(Node, Vec<u8>) }

impl Vfs {
    pub(crate) fn open_root(path: &Path) -> Result<Self, Errno> {
        Ok(Self::root_fs(HostFs::new_mode(path, false)?))
    }
    pub(crate) fn open_store(path: &Path) -> Result<(Self, store::Recovery), Errno> {
        let (store, recovery) = StoreFs::open(path)?;
        Ok((Self::root_fs(store), recovery))
    }

    fn walk(&self, base: Option<&Node>, path: &[u8], follow: bool, create: bool) -> Result<Walk, Errno> {
        if path.is_empty() { return Err(abi::ENOENT); }
        if path.len() >= abi::PATH_MAX { return Err(abi::ENAMETOOLONG); }
        if path.contains(&0) { return Err(abi::EINVAL); }
        let root = self.root_node(0);
        let mut dir = if path[0] == b'/' { root.clone() } else { base.unwrap_or(&root).clone() };
        let mut todo = VecDeque::new();
        prepend(&mut todo, path);
        let mut links = 0;
        while let Some(component) = todo.pop_front() {
            let child = match self.lookup_mounted(&dir, &component) {
                Ok(n) => n,
                Err(abi::ENOENT) if create && todo.is_empty() && !matches!(component.as_slice(), b"." | b"..") => {
                    return Ok(Walk::Missing(dir, component));
                }
                Err(e) => return Err(e),
            };
            if (follow || !todo.is_empty()) && self.getattr(&child)?.mode & S_IFMT == S_IFLNK {
                links += 1;
                if links > 40 { return Err(abi::ELOOP); }
                let target = self.link_target(&child)?;
                if target.is_empty() { return Err(abi::ENOENT); }
                if target[0] == b'/' { dir = root.clone(); }
                prepend(&mut todo, &target);
            } else { dir = child; }
        }
        Ok(Walk::Found(dir))
    }

    pub(crate) fn resolve(&self, base: Option<&Node>, path: &[u8], follow: bool) -> Result<Node, Errno> {
        match self.walk(base, path, follow, false)? {
            Walk::Found(n) => Ok(n),
            Walk::Missing(..) => unreachable!(),
        }
    }

    pub(crate) fn stat(&self, base: Option<&Node>, path: &[u8], follow: bool) -> Result<Stat, Errno> {
        self.getattr(&self.resolve(base, path, follow)?)
    }
    pub(crate) fn statfs(&self, base: Option<&Node>, path: &[u8]) -> Result<[u8; 120], Errno> {
        Ok(self.statfs_node(&self.resolve(base, path, true)?))
    }

    fn statfs_node(&self, node: &Node) -> [u8; 120] {
        let (ty, count) = self.backend(node).statfs();
        let [blocks, bfree, bavail, files, ffree] = self.backend(node).space().unwrap_or([count; 5]);
        let mut out = [0; 120];
        let flags = 0x20 | u64::from(!self.backend(node).writable()); // ST_VALID | ST_RDONLY
        for (at, value) in [(0, ty), (8, 4096), (16, blocks), (24, bfree), (32, bavail),
            (40, files), (48, ffree), (64, 255), (72, 4096), (80, flags)] {
            out[at..at+8].copy_from_slice(&value.to_le_bytes());
        }
        out
    }

    pub(crate) fn set_pid(&mut self, pid: u32) { self.pid = pid; }

    fn link_target(&self, node: &Node) -> Result<Vec<u8>, Errno> {
        let st = self.getattr(node)?;
        if procfs::is_self(st) { return Ok(self.pid.max(1).to_string().into_bytes()); }
        self.backend(node).readlink(node.local())
    }

    pub(crate) fn readlink(&self, base: Option<&Node>, path: &[u8]) -> Result<Vec<u8>, Errno> {
        self.link_target(&self.resolve(base, path, false)?)
    }
    pub(crate) fn read_elf(&self, base: Option<&Node>, path: &[u8]) -> Result<(Vec<u8>, Arc<FileSource>), Errno> {
        let node = self.resolve(base, path, true)?;
        let st = self.getattr(&node)?;
        if st.mode & S_IFMT != S_IFREG { return Err(abi::EACCES); }
        let fs = self.backend(&node);
        let (local, data) = fs.open(node.local().clone(), S_IFREG)?;
        let (st, source) = match data {
            OpenData::Host(file, _) => (file.stat()?, FileReader::Host(file)),
            OpenData::Virtual => (st, fs.map_file(&local)?),
            _ => return Err(abi::EACCES),
        };
        let source = FileSource::new(source, st);
        Ok((source.read_all()?, source))
    }
    pub(crate) fn cwd(&self, base: Option<&Node>) -> Result<Vec<u8>, Errno> {
        base.map_or_else(|| Ok(b"/".to_vec()), |n| self.node_path(n))
    }
}

fn prepend(todo: &mut VecDeque<Vec<u8>>, path: &[u8]) {
    // `file/` must fail ENOTDIR; an explicit final `.` forces directory lookup.
    if path.ends_with(b"/") { todo.push_front(b".".to_vec()); }
    for part in path.rsplit(|b| *b == b'/').filter(|p| !p.is_empty()) { todo.push_front(part.to_vec()); }
}
