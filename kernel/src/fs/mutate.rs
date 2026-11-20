use super::*;

impl Vfs {
    fn parent<'a>(&self, base: Option<&Node>, path: &'a [u8]) -> Result<(Node, &'a [u8]), i32> {
        if path.is_empty() { return Err(abi::ENOENT); }
        if path.len() >= abi::PATH_MAX { return Err(abi::ENAMETOOLONG); }
        let end = path.iter().rposition(|&b| b != b'/').ok_or(abi::EINVAL)? + 1;
        let cut = path[..end].iter().rposition(|&b| b == b'/').map_or(0, |p| p + 1);
        let dir = self.resolve(base, if cut == 0 { b"." } else { &path[..cut] }, true)?;
        Ok((dir, &path[cut..end]))
    }

    pub(crate) fn create(&mut self, base: Option<&Node>, path: &[u8], mode: u32, target: Vec<u8>, rdev: u64) -> Result<(), i32> {
        let dir = mode & S_IFMT == S_IFDIR;
        if !dir && path.ends_with(b"/") { return Err(abi::ENOENT); }
        if dir && path.rsplit(|&c| c == b'/').find(|n| !n.is_empty()).is_none_or(|n| matches!(n, b"." | b"..")) {
            self.resolve(base, path, true)?;
            return Err(abi::EEXIST);
        }
        let (p, name) = self.parent(base, path)?;
        self.backend.create(&p, name, mode, target, rdev)?;
        Ok(())
    }

    pub(crate) fn remove(&mut self, base: Option<&Node>, path: &[u8], is_dir: Option<bool>) -> Result<(), i32> {
        let (p, name) = self.parent(base, path)?;
        let rmdir = match is_dir {
            Some(d) => d,
            None => self.backend.getattr(&self.backend.lookup(&p, name)?)?.mode & S_IFMT == S_IFDIR,
        };
        if !rmdir && path.ends_with(b"/") { return Err(abi::ENOTDIR); }
        self.backend.unlink(&p, name, rmdir)
    }

    pub(crate) fn rename(&mut self, from: Option<&Node>, src: &[u8], to: Option<&Node>, dst: &[u8]) -> Result<(), i32> {
        let (f, srcname) = self.parent(from, src)?;
        let (t, dstname) = self.parent(to, dst)?;
        if src.ends_with(b"/") || dst.ends_with(b"/") {
            let ty = self.backend.getattr(&self.backend.lookup(&f, srcname)?)?.mode & S_IFMT;
            if ty != S_IFDIR { return Err(abi::ENOTDIR); }
        }
        self.backend.rename(&f, srcname, &t, dstname)
    }

    pub(crate) fn link(&mut self, from: Option<&Node>, src: &[u8], to: Option<&Node>, dst: &[u8], follow: bool) -> Result<(), i32> {
        if dst.ends_with(b"/") { return Err(abi::ENOENT); }
        let n = self.resolve(from, src, follow)?;
        let (dir, name) = self.parent(to, dst)?;
        self.backend.link(&n, &dir, name)
    }

    pub(crate) fn setattr(&mut self, base: Option<&Node>, path: &[u8], follow: bool, attrs: SetAttr) -> Result<(), i32> {
        let n = self.resolve(base, path, follow)?;
        self.backend.setattr(&n, attrs)
    }
}
