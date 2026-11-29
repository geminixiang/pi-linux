use super::*;

impl Vfs {
    pub(super) fn parent<'a>(&self, base: Option<&Node>, path: &'a [u8]) -> Result<(Node, &'a [u8]), Errno> {
        if path.is_empty() { return Err(abi::ENOENT); }
        if path.len() >= abi::PATH_MAX { return Err(abi::ENAMETOOLONG); }
        let end = path.iter().rposition(|&b| b != b'/').ok_or(abi::EINVAL)? + 1;
        let cut = path[..end].iter().rposition(|&b| b == b'/').map_or(0, |p| p + 1);
        let dir = self.resolve(base, if cut == 0 { b"." } else { &path[..cut] }, true)?;
        Ok((dir, &path[cut..end]))
    }

    /// Return the resolved file name, not the spelling used to invoke it.
    pub(crate) fn executable_path(&self, base: Option<&Node>, path: &[u8]) -> Result<Vec<u8>, Errno> {
        let (mut dir, mut name) = self.parent(base, path)?;
        let mut name_bytes = Vec::new();
        for _ in 0..=40 {
            let n = self.lookup_mounted(&dir, name)?;
            if self.getattr(&n)?.mode & S_IFMT != S_IFLNK {
                let mut full = self.node_path(&dir)?;
                if full.len() > 1 { full.push(b'/'); }
                full.extend(name);
                return Ok(full);
            }
            let target = self.link_target(&n)?;
            let (next, leaf) = self.parent(Some(&dir), &target)?;
            name_bytes.clear();
            name_bytes.extend(leaf);
            dir = next;
            name = &name_bytes;
        }
        Err(abi::ELOOP)
    }

    pub(crate) fn create(&mut self, base: Option<&Node>, path: &[u8], mode: u32, target: Vec<u8>, rdev: u64) -> Result<(), Errno> {
        let dir = mode & S_IFMT == S_IFDIR;
        if !dir && path.ends_with(b"/") { return Err(abi::ENOENT); }
        if dir && path.rsplit(|&c| c == b'/').find(|n| !n.is_empty()).is_none_or(|n| matches!(n, b"." | b"..")) {
            self.resolve(base, path, true)?;
            return Err(abi::EEXIST);
        }
        let (p, name) = self.parent(base, path)?;
        self.backend_mut(&p).create(p.local(), name, mode, target, rdev)?;
        Ok(())
    }

    pub(crate) fn remove(&mut self, base: Option<&Node>, path: &[u8], is_dir: Option<bool>) -> Result<(), Errno> {
        let (p, name) = self.parent(base, path)?;
        let rmdir = match is_dir {
            Some(d) => d,
            None => self.getattr(&self.lookup_child(&p, name)?)?.mode & S_IFMT == S_IFDIR,
        };
        if !rmdir && path.ends_with(b"/") { return Err(abi::ENOTDIR); }
        if let Ok(n) = self.lookup_child(&p, name) { self.check_not_mounted(&n)?; }
        self.backend_mut(&p).unlink(p.local(), name, rmdir)
    }

    pub(crate) fn rename(&mut self, from: Option<&Node>, src: &[u8], to: Option<&Node>, dst: &[u8]) -> Result<(), Errno> {
        let (f, srcname) = self.parent(from, src)?;
        let (t, dstname) = self.parent(to, dst)?;
        if f.mount() != t.mount() { return Err(abi::EXDEV); }
        if let Ok(n) = self.lookup_child(&f, srcname) {
            self.check_not_mounted(&n)?;
            if (src.ends_with(b"/") || dst.ends_with(b"/")) && self.getattr(&n)?.mode & S_IFMT != S_IFDIR {
                return Err(abi::ENOTDIR);
            }
        }
        if let Ok(n) = self.lookup_child(&t, dstname) { self.check_not_mounted(&n)?; }
        self.backend_mut(&f).rename(f.local(), srcname, t.local(), dstname)
    }

    pub(crate) fn link(&mut self, from: Option<&Node>, src: &[u8], to: Option<&Node>, dst: &[u8], follow: bool) -> Result<(), Errno> {
        if dst.ends_with(b"/") { return Err(abi::ENOENT); }
        let n = self.resolve(from, src, follow)?;
        let (dir, name) = self.parent(to, dst)?;
        if n.mount() != dir.mount() { return Err(abi::EXDEV); }
        self.backend_mut(&n).link(n.local(), dir.local(), name)
    }

    pub(crate) fn setattr(&mut self, base: Option<&Node>, path: &[u8], follow: bool, attrs: SetAttr) -> Result<(), Errno> {
        let n = self.resolve(base, path, follow)?;
        self.backend_mut(&n).setattr(n.local(), attrs)
    }
}
