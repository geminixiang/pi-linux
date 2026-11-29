//! Host paths are trusted only at mount creation. All lookup takes place
//! relative to open directories and only the VFS walker follows symlinks.
use super::{Fs, Node, OpenData, S_IFDIR, S_IFMT, S_IFREG};
use crate::{abi::{self, Errno, Stat}, host::{self, HostFile}};
use std::{ffi::CString, path::Path, sync::Arc};

pub(super) struct HostFs { root: HostNode, no_mode: bool }

#[derive(Clone)]
pub(crate) struct HostNode {
    dirs: Vec<Arc<HostFile>>,
    parents: Vec<CString>,
    name: CString,
    directory: bool,
}

impl HostNode {
    fn at(dirs: Vec<Arc<HostFile>>, parents: Vec<CString>) -> Self {
        Self { dirs, parents, name: c".".into(), directory: true }
    }
    fn parent(&self) -> &HostFile { self.dirs.last().unwrap() }
    fn descend(&self) -> Result<Vec<Arc<HostFile>>, Errno> {
        if !self.directory { return Err(abi::ENOTDIR); }
        let mut dirs = self.dirs.clone();
        if self.name.as_c_str() != c"." {
            dirs.push(Arc::new(host::search_at(self.parent(), &self.name)?));
        }
        Ok(dirs)
    }
}

impl HostFs {
    pub fn new_mode(path: &Path, no_mode: bool) -> Result<Self, Errno> {
        Ok(Self { root: HostNode::at(vec![Arc::new(host::open_root(path)?)], Vec::new()), no_mode })
    }
}

pub(super) fn project(mut stat: Stat, no_mode: bool) -> Stat {
    if no_mode { stat.mode = (stat.mode & S_IFMT) | if stat.mode & S_IFMT == S_IFDIR { 0o755 } else { 0o644 }; }
    stat
}

fn host(n: &Node) -> Result<&HostNode, Errno> { if let Node::Host(n) = n { Ok(n) } else { Err(abi::EIO) } }

impl Fs for HostFs {
    fn fs_type(&self) -> &'static str { "hostfs" }
    fn root(&self) -> Node { Node::Host(self.root.clone()) }

    fn lookup(&self, dir: &Node, name: &[u8]) -> Result<Node, Errno> {
        let n = host(dir)?;
        if !n.directory { return Err(abi::ENOTDIR); }
        let mut parents = n.parents.clone();
        if name == b".." {
            let mut dirs = n.dirs.clone();
            if n.name.as_c_str() == c"." && dirs.len() > 1 { dirs.pop(); parents.pop(); }
            return Ok(Node::Host(HostNode::at(dirs, parents)));
        }
        if name == b"." { return Ok(dir.clone()); }
        let dirs = n.descend()?;
        if n.name.as_c_str() != c"." { parents.push(n.name.clone()); }
        let name = CString::new(name).map_err(|_| abi::EINVAL)?;
        let st = host::stat_at(dirs.last().unwrap(), &name)?;
        Ok(Node::Host(HostNode { dirs, parents, name, directory: st.mode & S_IFMT == S_IFDIR }))
    }

    fn getattr(&self, node: &Node) -> Result<Stat, Errno> {
        let n = host(node)?;
        let st = if n.name.as_c_str() == c"." { n.parent().stat() } else { host::stat_at(n.parent(), &n.name) }?;
        Ok(project(st, self.no_mode))
    }

    fn readlink(&self, node: &Node) -> Result<Vec<u8>, Errno> {
        let n = host(node)?;
        host::read_link_at(n.parent(), &n.name)
    }

    fn open(&self, node: Node, ty: u32) -> Result<(Node, OpenData), Errno> {
        if !matches!(ty, S_IFREG | S_IFDIR) { return Err(abi::EACCES); }
        let n = host(&node)?;
        let dir = ty == S_IFDIR;
        let file = Arc::new(host::open_at(n.parent(), &n.name, dir)?);
        if file.stat()?.mode & S_IFMT != ty { return Err(abi::EAGAIN); }
        if !dir { return Ok((node, OpenData::Host(file, self.no_mode))); }
        let mut dirs = n.dirs.clone();
        let mut parents = n.parents.clone();
        if n.name.as_c_str() != c"." { dirs.push(file.clone()); parents.push(n.name.clone()); }
        Ok((Node::Host(HostNode::at(dirs, parents)), OpenData::Host(file, self.no_mode)))
    }

    fn path(&self, n: &Node) -> Result<Vec<u8>, Errno> {
        let n = host(n)?;
        if !n.directory { return Err(abi::ENOTDIR); }
        let mut out = vec![b'/'];
        for name in n.parents.iter().chain((n.name.as_c_str() != c".").then_some(&n.name)) {
            if out.len() > 1 { out.push(b'/'); }
            out.extend(name.as_bytes());
        }
        Ok(out)
    }
}
