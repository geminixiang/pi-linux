//! Step 2a read-only HostFs. Guest paths are byte strings and never handed
//! to the host as paths: only the walker follows links or processes `..`.
use crate::abi::{self, Stat};
use crate::host::{self, DirStream, HostFile};
use std::collections::VecDeque;
use std::ffi::CString;
use std::path::Path;
use std::sync::Arc;

// Mutation entry points are used by the writable VFS once it is wired in.
#[allow(dead_code)]
pub(crate) mod store;

const S_IFMT: u32 = 0o170000;
const S_IFDIR: u32 = 0o040000;
const S_IFLNK: u32 = 0o120000;
const S_IFREG: u32 = 0o100000;

pub(crate) struct HostFs {
    root: DirPath,
}

#[derive(Clone)]
pub(crate) struct DirPath(Vec<Arc<HostFile>>);

impl DirPath {
    fn file(&self) -> &HostFile {
        self.0.last().expect("root remains in directory stack")
    }
}

struct Node {
    parent: DirPath,
    name: CString,
    stat: Stat,
}

pub(crate) struct OpenNode {
    pub file: Arc<HostFile>,
    pub dir: Option<DirPath>,
    pub dirents: Option<Dirents>,
    pub offset: u64,
}

impl HostFs {
    pub(crate) fn open_root(path: &Path) -> Result<Self, i32> {
        Ok(Self { root: DirPath(vec![Arc::new(host::open_root(path)?)]) })
    }

    fn resolve(&self, base: Option<&DirPath>, path: &[u8], follow: bool) -> Result<Node, i32> {
        if path.is_empty() {
            return Err(abi::ENOENT);
        }
        if path.len() >= abi::PATH_MAX {
            return Err(abi::ENAMETOOLONG);
        }
        let mut dirs = if path[0] == b'/' { &self.root } else { base.unwrap_or(&self.root) }.clone();
        let mut todo = VecDeque::new();
        prepend(&mut todo, path);
        let mut links = 0;
        while let Some(component) = todo.pop_front() {
            match component.as_slice() {
                b"." => continue,
                b".." => {
                    if dirs.0.len() > 1 { dirs.0.pop(); }
                    continue;
                }
                _ => {}
            }
            let name = CString::new(component).map_err(|_| abi::EINVAL)?;
            let stat = host::stat_at(dirs.file(), &name)?;
            if stat.mode & S_IFMT == S_IFLNK && (follow || !todo.is_empty()) {
                links += 1;
                if links > 40 {
                    return Err(abi::ELOOP);
                }
                let target = host::read_link_at(dirs.file(), &name)?;
                if target.is_empty() { return Err(abi::ENOENT); }
                if target[0] == b'/' { dirs = self.root.clone(); }
                prepend(&mut todo, &target);
            } else if todo.is_empty() {
                return Ok(Node { parent: dirs, name, stat });
            } else if stat.mode & S_IFMT == S_IFDIR {
                let fd = host::search_at(dirs.file(), &name)?;
                dirs.0.push(Arc::new(fd));
            } else {
                return Err(abi::ENOTDIR);
            }
        }
        let stat = dirs.file().stat()?;
        Ok(Node { parent: dirs, name: c".".to_owned(), stat })
    }

    pub(crate) fn stat(&self, base: Option<&DirPath>, path: &[u8], follow: bool) -> Result<Stat, i32> {
        Ok(self.resolve(base, path, follow)?.stat)
    }

    pub(crate) fn open(&self, base: Option<&DirPath>, path: &[u8], flags: u32) -> Result<OpenNode, i32> {
        let node = self.resolve(base, path, flags & abi::O_NOFOLLOW == 0)?;
        let kind = node.stat.mode & S_IFMT;
        if kind == S_IFLNK { return Err(abi::ELOOP); }
        if flags & abi::O_DIRECTORY != 0 && kind != S_IFDIR { return Err(abi::ENOTDIR); }
        // Opening host device nodes is not supported by the read-only mount.
        if kind != S_IFDIR && kind != S_IFREG { return Err(abi::EACCES); }
        let file = Arc::new(host::open_at(node.parent.file(), &node.name, kind == S_IFDIR)?);
        let actual = file.stat()?.mode & S_IFMT;
        if actual != kind { return Err(abi::EAGAIN); }
        if kind == S_IFDIR {
            let mut dir = node.parent;
            if node.name.as_c_str() != c"." {
                dir.0.push(file.clone());
            }
            Ok(OpenNode { file, dir: Some(dir), dirents: None, offset: 0 })
        } else {
            Ok(OpenNode { file, dir: None, dirents: None, offset: 0 })
        }
    }

    pub(crate) fn read_elf(&self, path: &[u8]) -> Result<Vec<u8>, i32> {
        let open = self.open(None, path, 0)?;
        if open.dir.is_some() { return Err(abi::EISDIR); }
        open.file.read_all(128 * 1024 * 1024)
    }
}

fn prepend(todo: &mut VecDeque<Vec<u8>>, path: &[u8]) {
    // `file/` must fail ENOTDIR; an explicit final `.` forces directory lookup.
    if path.ends_with(b"/") { todo.push_front(b".".to_vec()); }
    for part in path.rsplit(|b| *b == b'/').filter(|p| !p.is_empty()) {
        todo.push_front(part.to_vec());
    }
}

pub(crate) struct Dirents {
    stream: DirStream,
    pending: VecDeque<host::HostDirent>,
    cookie: u64,
}

impl OpenNode {
    pub(crate) fn dirents(&mut self) -> Result<&mut Dirents, i32> {
        if self.dir.is_none() { return Err(abi::ENOTDIR); }
        if self.dirents.is_none() {
            self.dirents = Some(Dirents { stream: DirStream::new(&self.file)?, pending: VecDeque::new(), cookie: 0 });
        }
        Ok(self.dirents.as_mut().expect("initialized stream"))
    }
}

impl Dirents {
    pub(crate) fn stage(&mut self, limit: usize) -> Result<(Vec<u8>, usize), i32> {
        let mut out = Vec::new();
        let mut used = 0;
        loop {
            if used == self.pending.len() {
                match self.stream.next() {
                    Ok(Some(e)) => self.pending.push_back(e),
                    Ok(None) => break,
                    Err(_) if used != 0 => break,
                    Err(e) => return Err(e),
                }
            }
            let entry = &self.pending[used];
            if out.len() + abi::dirent_len(&entry.name) > limit {
                if used == 0 { return Err(abi::EINVAL); }
                break;
            }
            used += 1;
            abi::push_dirent(&mut out, entry.ino, self.cookie + used as u64, entry.kind, &entry.name);
        }
        Ok((out, used))
    }

    pub(crate) fn commit(&mut self, used: usize) {
        self.pending.drain(..used);
        self.cookie += used as u64;
    }
}
