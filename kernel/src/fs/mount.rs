use super::*;

pub(super) type CoverKey = (usize, u64, u64);
pub(super) struct Mount {
    fs: Box<dyn Fs>,
    parent: Option<(Node, Vec<u8>)>,
}

impl Node {
    pub(super) fn in_mount(mount: usize, local: Node) -> Self {
        if mount == 0 { local } else { Self::Attached(mount, Box::new(local)) }
    }
    pub(super) fn mount(&self) -> usize { if let Self::Attached(i, _) = self { *i } else { 0 } }
    pub(super) fn local(&self) -> &Self { if let Self::Attached(_, n) = self { n } else { self } }
}

impl Vfs {
    pub(super) fn root_fs(fs: impl Fs + 'static) -> Self {
        Self { mounts: vec![Mount { fs: Box::new(fs), parent: None }], covers: BTreeMap::new(), pid: 0, anon_mount: None, proc_mount: None }
    }
    pub(super) fn backend(&self, n: &Node) -> &dyn Fs { &*self.mounts[n.mount()].fs }
    pub(super) fn backend_mut(&mut self, n: &Node) -> &mut dyn Fs { &mut *self.mounts[n.mount()].fs }
    pub(super) fn root_node(&self, mount: usize) -> Node { Node::in_mount(mount, self.mounts[mount].fs.root()) }

    pub(super) fn getattr(&self, node: &Node) -> Result<Stat, Errno> { self.backend(node).getattr(node.local()) }

    pub(super) fn lookup_child(&self, parent: &Node, name: &[u8]) -> Result<Node, Errno> {
        let mount = parent.mount();
        let local = self.backend(parent).lookup(parent.local(), name)?;
        Ok(Node::in_mount(mount, local))
    }
    pub(super) fn lookup_mounted(&self, parent: &Node, name: &[u8]) -> Result<Node, Errno> {
        if name == b".." && parent.mount() != 0 && self.is_root(parent)? {
            return Ok(self.mounts[parent.mount()].parent.as_ref().unwrap().0.clone());
        }
        let child = self.lookup_child(parent, name)?;
        if self.covers.is_empty() { return Ok(child); }
        let st = self.getattr(&child)?;
        Ok(self.covers.get(&(child.mount(), st.dev, st.ino)).map_or_else(|| child, |&idx| self.root_node(idx)))
    }

    pub(super) fn check_not_mounted(&self, n: &Node) -> Result<(), Errno> {
        if self.covers.is_empty() { return Ok(()); }
        let st = self.getattr(n)?;
        if self.covers.contains_key(&(n.mount(), st.dev, st.ino)) { Err(abi::EBUSY) } else { Ok(()) }
    }

    fn is_root(&self, n: &Node) -> Result<bool, Errno> {
        let st = self.getattr(n)?;
        let root = self.getattr(&self.root_node(n.mount()))?;
        Ok((st.dev, st.ino) == (root.dev, root.ino))
    }

    pub(crate) fn attach_system(&mut self, mm: &crate::mm::Mm, bytes: usize) -> Result<(), Errno> {
        for (p, mode) in [(b"/tmp".as_slice(), 0o1777), (b"/run", 0o755), (b"/dev", 0o755), (b"/proc", 0o755)] {
            match self.stat(None, p, true) {
                Err(abi::ENOENT) => self.create(None, p, S_IFDIR | mode, vec![], 0)?,
                Err(e) => return Err(e),
                Ok(st) if st.mode & S_IFMT != S_IFDIR => return Err(abi::ENOTDIR),
                _ => {},
            }
        }
        for (dev, path, mode) in [(2, b"/tmp".as_slice(), 0o1777), (5, b"/run", 0o755)] {
            self.attach(path, tmpfs::TmpFs::new(dev, mm.pool_frames(), mode))?;
        }
        self.attach(b"/dev", dev::DevFs)?;
        let proc = self.mounts.len();
        self.attach(b"/proc", procfs::ProcFs { frames: bytes as u64, processes: BTreeMap::new(), boot: std::time::Instant::now(),
            btime: std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs()), mounts: Vec::new() })?;
        self.proc_mount = Some(proc);
        self.attach(b"/dev/shm", tmpfs::TmpFs::new(6, mm.pool_frames(), 0o1777))?;
        self.anon_mount = Some(self.mounts.len());
        self.mounts.push(Mount { fs: Box::new(tmpfs::TmpFs::new(7, mm.pool_frames(), 0o700)), parent: None });
        Ok(())
    }

    pub(crate) fn proc_table(&mut self) -> Option<&mut BTreeMap<u32, ProcInfo>> {
        self.mounts[self.proc_mount?].fs.proc_table()
    }

    pub(crate) fn attach_host(&mut self, guest: &[u8], host: &Path, no_mode: bool) -> Result<(), Errno> {
        self.attach(guest, HostFs::new_mode(host, no_mode)?)
    }

    pub(super) fn attach(&mut self, path: &[u8], fs: impl Fs + 'static) -> Result<(), Errno> {
        if !path.starts_with(b"/") { return Err(abi::EINVAL); }
        let (parent, name) = self.parent(None, path)?;
        if matches!(name, b"." | b"..") { return Err(abi::EINVAL); }
        let covered = self.lookup_child(&parent, name)?;
        let st = self.getattr(&covered)?;
        if st.mode & S_IFMT != S_IFDIR { return Err(abi::ENOTDIR); }
        let key = (covered.mount(), st.dev, st.ino);
        if self.covers.contains_key(&key) { return Err(abi::EBUSY); }
        self.covers.insert(key, self.mounts.len());
        self.mounts.push(Mount { fs: Box::new(fs), parent: Some((parent, name.to_vec())) });
        self.refresh_mounts();
        Ok(())
    }

    /// "source target type options 0 0" per visible mount, for /proc/mounts.
    fn refresh_mounts(&mut self) {
        let Some(proc) = self.proc_mount else { return; };
        let mut text = Vec::new();
        for (i, m) in self.mounts.iter().enumerate() {
            let target = match &m.parent {
                None if i == 0 => b"/".to_vec(),
                None => continue, // the anonymous memfd mount
                Some((dir, name)) => {
                    let mut path = self.node_path(dir).unwrap_or_else(|_| b"/".to_vec());
                    if !path.ends_with(b"/") { path.push(b'/'); }
                    path.extend_from_slice(name);
                    path
                }
            };
            let ty = m.fs.fs_type();
            let source = if i == 0 { "pilinux" } else { ty };
            text.extend(format!("{source} ").bytes());
            text.extend(target.iter().flat_map(|&b| if matches!(b, b' ' | b'\\' | b'\t' | b'\n') { format!("\\{b:03o}").into_bytes() } else { vec![b] }));
            text.extend(format!(" {ty} {} 0 0\n", if m.fs.writable() { "rw" } else { "ro" }).bytes());
        }
        self.mounts[proc].fs.set_mounts(text);
    }

    pub(super) fn node_path(&self, n: &Node) -> Result<Vec<u8>, Errno> {
        let mut prefix = Vec::new();
        let mut node = n;
        let mut pieces = Vec::new();
        loop {
            let path = self.backend(node).path(node.local())?;
            if path.len() > 1 { pieces.push(path); }
            let Some((parent, name)) = &self.mounts[node.mount()].parent else { break; };
            pieces.push([b"/", name.as_slice()].concat());
            node = parent;
        }
        for part in pieces.into_iter().rev() { prefix.extend(part); }
        if prefix.is_empty() { prefix.push(b'/'); }
        Ok(prefix)
    }

    pub(crate) fn maintain(&mut self, periodic: bool) -> Result<(), Errno> {
        for mount in &mut self.mounts { mount.fs.maintain(periodic)?; }
        Ok(())
    }
    pub(crate) fn close(&mut self, reliable: bool) -> Result<(), Errno> {
        let mut result = Ok(());
        for mount in self.mounts.iter_mut().rev() {
            if let Err(e) = mount.fs.close(reliable) { result = Err(e); }
        }
        result
    }
    pub(crate) fn sync(&mut self) -> Result<(), Errno> {
        for mount in &mut self.mounts { mount.fs.sync()?; }
        Ok(())
    }
}
