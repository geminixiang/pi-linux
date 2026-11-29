use super::*;
use crate::abi::*;
use crate::host::DirStream;

pub(super) enum OpenData { Host(Arc<HostFile>, bool), Virtual, Path, Fifo }

pub(crate) enum SharedFile { Snapshot(Arc<FileSource>), Live { file: Arc<LiveFile>, may_write: bool } }

fn path_flags(flags: u32) -> u32 {
    if flags & O_PATH != 0 { flags & (O_PATH | O_CLOEXEC | O_DIRECTORY | O_NOFOLLOW) } else { flags }
}
enum Source { Host(DirStream), Virtual(std::vec::IntoIter<HostDirent>) }
struct Cursor { pending: VecDeque<HostDirent>, cookie: u64, source: Source }

pub(crate) struct OpenNode {
    node: Node,
    pub dir: Option<DirPath>,
    data: OpenData,
    _pin: Option<Arc<crate::mm::TmpObject>>,
    pub(crate) name: Vec<u8>,
    cursor: Option<Cursor>,
    pub offset: u64,
    pub flags: u32,
    pub(crate) key: (u64, u64),
}

impl Vfs {
    pub(crate) fn open(&mut self, base: Option<&DirPath>, path: &[u8], flags: u32, mode: u32) -> Result<OpenNode, Errno> {
        let flags = path_flags(flags);
        let write = flags & O_ACCMODE != O_RDONLY || flags & (O_CREAT | O_TRUNC) != 0;
        let known = O_ACCMODE | O_CREAT | O_EXCL | O_TRUNC | O_APPEND | O_NOCTTY | O_DIRECTORY
            | O_NOFOLLOW | O_LARGEFILE | O_CLOEXEC | O_NONBLOCK | O_PATH;
        if flags & !known != 0 || flags & O_ACCMODE == O_ACCMODE || flags & (O_CREAT | O_DIRECTORY) == (O_CREAT | O_DIRECTORY) {
            return Err(EINVAL);
        }
        let create = flags & O_CREAT != 0;
        let exclusive = create && flags & O_EXCL != 0;
        let n = match self.walk(base, path, flags & O_NOFOLLOW == 0 && !exclusive, create)? {
            Walk::Found(_) if exclusive => return Err(EEXIST),
            Walk::Found(n) => n,
            Walk::Missing(p, name) => {
                let i = p.mount();
                let created = self.backend_mut(&p).create(p.local(), &name, S_IFREG | (mode & 0o7777), vec![], 0)?;
                Node::in_mount(i, created)
            }
        };
        if write && !self.backend(&n).writable() { return Err(EROFS); }
        let st = self.getattr(&n)?;
        let ty = st.mode & S_IFMT;
        if ty == S_IFLNK && flags & O_PATH == 0 { return Err(ELOOP); }
        if ty != S_IFDIR && flags & O_DIRECTORY != 0 { return Err(ENOTDIR); }
        if ty == S_IFDIR && write { return Err(EISDIR); }
        if flags & O_TRUNC != 0 && ty == S_IFREG { self.backend_mut(&n).truncate(n.local(), 0)?; }
        let name = if base.is_none() || path.starts_with(b"/") {
            if path.starts_with(b"/") { path.to_vec() } else { [b"/", path].concat() }
        } else {
            let mut cwd = self.cwd(base)?;
            if cwd.len() > 1 { cwd.push(b'/'); }
            cwd.extend(path);
            cwd
        };
        self.open_node(n, ty, flags, name)
    }

    pub(crate) fn anonymous(&mut self, name: &[u8]) -> Result<OpenNode, Errno> {
        if name.len() > 249 { return Err(EINVAL); }
        let mount = self.anon_mount.ok_or(ENOSYS)?;
        let root = self.root_node(mount);
        let node = self.backend_mut(&root).anonymous()?;
        self.open_node(Node::in_mount(mount, node), S_IFREG, 2, [b"/memfd:", name, b" (deleted)"].concat())
    }

    fn open_node(&self, n: Node, ty: u32, flags: u32, name: Vec<u8>) -> Result<OpenNode, Errno> {
        let st = self.getattr(&n)?;
        let (local, data) = if flags & O_PATH != 0 { (n.local().clone(), OpenData::Path) }
            else if ty == 0o010000 {
                // A named FIFO: the syscall layer gives it a pipe (Syscalls::open_fifo).
                (n.local().clone(), OpenData::Fifo)
            } else { self.backend(&n).open(n.local().clone(), ty)? };
        let node = Node::in_mount(n.mount(), local);
        let dir = (ty == S_IFDIR).then(|| node.clone());
        let st = match &data { OpenData::Host(f, _) => f.stat()?, _ => st };
        let key = (st.dev, st.ino);
        let pin = self.backend(&node).pin(node.local());
        Ok(OpenNode { node, dir, data, _pin: pin, name, cursor: None, offset: 0, flags, key })
    }

    pub(crate) fn list(&mut self, base: Option<&DirPath>, path: &[u8]) -> Result<Vec<HostDirent>, Errno> {
        let n = self.open(base, path, O_DIRECTORY, 0)?;
        match n.source(self)? {
            Source::Host(mut d) => {
                let mut entries = Vec::new();
                while let Some(e) = d.next()? { entries.push(e); }
                Ok(entries)
            }
            Source::Virtual(iter) => Ok(iter.collect()),
        }
    }
}

impl OpenNode {
    pub(crate) fn reopen(&self, fs: &mut Vfs, flags: u32) -> Result<Self, Errno> {
        let flags = path_flags(flags);
        let st = self.stat(fs)?;
        if flags & O_DIRECTORY != 0 && self.dir.is_none() { return Err(ENOTDIR); }
        if flags & O_CREAT != 0 && flags & O_EXCL != 0 { return Err(EEXIST); }
        let write = flags & O_ACCMODE != O_RDONLY || flags & O_TRUNC != 0;
        if write && !fs.backend(&self.node).writable() { return Err(EROFS); }
        if self.dir.is_some() && write { return Err(EISDIR); }
        if flags & O_TRUNC != 0 { fs.backend_mut(&self.node).truncate(self.node.local(), 0)?; }
        if matches!(self.data, OpenData::Path) || flags & O_PATH != 0 {
            return fs.open_node(self.node.clone(), st.mode & S_IFMT, flags, self.name.clone());
        }
        let data = match &self.data {
            OpenData::Host(f, m) => OpenData::Host(f.clone(), *m),
            OpenData::Virtual => OpenData::Virtual, OpenData::Fifo => OpenData::Fifo,
            OpenData::Path => unreachable!(),
        };
        Ok(Self { node: self.node.clone(), dir: self.dir.clone(), data, _pin: self._pin.clone(),
            name: self.name.clone(), cursor: None, offset: 0, flags, key: (st.dev, st.ino) })
    }

    fn mappable_stat(&self, fs: &Vfs) -> Result<Stat, Errno> {
        if self.flags & O_PATH != 0 { return Err(EBADF); }
        if self.flags & O_ACCMODE == O_WRONLY { return Err(EACCES); }
        let st = self.stat(fs)?;
        if st.mode & S_IFMT != S_IFREG { return Err(ENOTSUP); }
        Ok(st)
    }

    pub(crate) fn map_shared_file(&self, fs: &Vfs, pool: PoolFrames, prot: u8) -> Result<SharedFile, Errno> {
        let st = self.mappable_stat(fs)?;
        if prot & crate::mm::EXEC != 0 { return Err(EINVAL); }
        let backend = fs.backend(&self.node);
        let rw = self.flags & O_ACCMODE == O_RDWR;
        let may_write = rw && backend.writable_shared_maps();
        if prot & crate::mm::WRITE != 0 && !may_write { return Err(if rw { EINVAL } else { EACCES }); }
        match &self.data {
            OpenData::Host(file, _) => Ok(SharedFile::Snapshot(FileSource::new(FileReader::Host(file.clone()), st))),
            OpenData::Virtual => backend.map_live(self.node.local(), pool).map(|file| SharedFile::Live { file, may_write }),
            _ => Err(EBADF),
        }
    }

    pub(crate) fn map_file(&self, fs: &Vfs) -> Result<Arc<FileSource>, Errno> {
        let st = self.mappable_stat(fs)?;
        let reader = match &self.data { OpenData::Host(f, _) => FileReader::Host(f.clone()), OpenData::Virtual => fs.backend(&self.node).map_file(self.node.local())?, _ => return Err(EBADF) };
        Ok(FileSource::new(reader, st))
    }

    pub(crate) fn statfs(&self, fs: &Vfs) -> [u8; 120] { fs.statfs_node(&self.node) }

    pub(crate) fn stat(&self, fs: &Vfs) -> Result<Stat, Errno> {
        match &self.data {
            OpenData::Host(f, nomode) => f.stat().map(|st| hostfs::project(st, *nomode)),
            _ => fs.getattr(&self.node),
        }
    }

    pub(crate) fn read_at(&self, fs: &Vfs, out: &mut [u8], off: u64) -> Result<usize, Errno> {
        if self.flags & O_ACCMODE == O_WRONLY { return Err(EBADF); }
        if self.dir.is_some() { return Err(EISDIR); }
        match &self.data {
            OpenData::Host(f, _) => f.read_at(out, off),
            OpenData::Virtual => fs.backend(&self.node).read_at(self.node.local(), out, off),
            OpenData::Path => Err(EBADF),
            OpenData::Fifo => Ok(0),
        }
    }
    /// For a read of up to `want` bytes at `off` that can run without the
    /// instance lock: the host file and how many bytes the file has there now.
    pub(crate) fn keep_reader(&self, fs: &Vfs, file: Arc<std::fs::File>) { fs.backend(&self.node).keep_reader(self.node.local(), file); }
    pub(crate) fn read_plan(&self, fs: &Vfs, off: u64, want: usize) -> Option<(Reader, usize)> {
        if self.flags & O_ACCMODE == O_WRONLY || self.flags & O_PATH != 0 || self.dir.is_some() { return None; }
        if !matches!(self.data, OpenData::Virtual) { return None; }
        let size = u64::try_from(fs.getattr(&self.node).ok()?.size).ok()?;
        let len = size.saturating_sub(off).min(want as u64) as usize;
        if len == 0 { return None; }
        Some((fs.backend(&self.node).reader(self.node.local())?, len))
    }
    pub(crate) fn write_at(&self, fs: &mut Vfs, data: &[u8], off: u64) -> Result<(usize, u64), Errno> {
        if matches!(&self.data, OpenData::Host(..)) { return Err(EROFS); }
        if self.flags & O_PATH != 0 || self.flags & O_ACCMODE == O_RDONLY { return Err(EBADF); }
        let start = if self.flags & O_APPEND != 0 { self.stat(fs)?.size as u64 } else { off };
        fs.backend_mut(&self.node).write_at(self.node.local(), data, start).map(|n| (n, start))
    }
    pub(crate) fn truncate(&self, fs: &mut Vfs, len: u64) -> Result<(), Errno> {
        if self.flags & O_PATH != 0 { return Err(EBADF); }
        if self.flags & O_ACCMODE == O_RDONLY { return Err(EINVAL); }
        fs.backend_mut(&self.node).truncate(self.node.local(), len)
    }
    pub(crate) fn allocate(&self, fs: &mut Vfs, off: u64, end: u64) -> Result<(), Errno> {
        if self.flags & O_PATH != 0 || self.flags & O_ACCMODE == O_RDONLY { return Err(EBADF); }
        fs.backend_mut(&self.node).allocate(self.node.local(), off, end)
    }
    pub(crate) fn setattr(&self, fs: &mut Vfs, attrs: SetAttr) -> Result<(), Errno> { fs.backend_mut(&self.node).setattr(self.node.local(), attrs) }

    pub(crate) fn rewind_dir(&mut self) { self.cursor = None; }
    pub(crate) fn is_fifo(&self) -> bool { matches!(self.data, OpenData::Fifo) }

    fn source(&self, fs: &Vfs) -> Result<Source, Errno> {
        if self.flags & O_PATH != 0 { return Err(EBADF); }
        if self.dir.is_none() { return Err(ENOTDIR); }
        match &self.data {
            OpenData::Host(f, _) => Ok(Source::Host(DirStream::new(&crate::host::open_at(f, c".", true)?)?)),
            OpenData::Virtual => Ok(Source::Virtual(fs.backend(&self.node).list(self.node.local())?.into_iter())),
            _ => Err(ENOTDIR),
        }
    }

    pub(crate) fn proc_fd_owner(&self) -> Option<u32> {
        if self.dir.is_some() && matches!(self.node.local(), Node::Inode(_)) { super::procfs::fd_owner(self.key) } else { None }
    }
    pub(crate) fn needs_dir_source(&self) -> bool { self.cursor.is_none() }

    pub(crate) fn stage(&mut self, fs: &Vfs, limit: usize, extra: Vec<HostDirent>) -> Result<(Vec<u8>, usize), Errno> {
        if self.cursor.is_none() {
            let mut source = self.source(fs)?;
            if let Source::Virtual(it) = &mut source {
                if !extra.is_empty() { *it = it.by_ref().chain(extra).collect::<Vec<_>>().into_iter(); }
            }
            self.cursor = Some(Cursor { pending: VecDeque::new(), cookie: 0, source });
        }
        let iter = self.cursor.as_mut().unwrap();
        let mut out = Vec::new();
        let mut used = 0;
        loop {
            if used == iter.pending.len() {
                let next = match &mut iter.source { Source::Host(d) => d.next(), Source::Virtual(it) => Ok(it.next()) };
                match next {
                    Ok(Some(e)) => iter.pending.push_back(e),
                    Ok(None) => break,
                    Err(_) if used != 0 => break,
                    Err(e) => return Err(e),
                }
            }
            let e = &iter.pending[used];
            if out.len() + dirent_len(&e.name) > limit {
                if used == 0 { return Err(EINVAL); }
                break;
            }
            used += 1;
            push_dirent(&mut out, e.ino, iter.cookie + used as u64, e.kind, &e.name);
        }
        Ok((out, used))
    }

    pub(crate) fn commit(&mut self, used: usize) {
        let iter = self.cursor.as_mut().unwrap();
        iter.pending.drain(..used);
        iter.cookie += used as u64;
    }
}
