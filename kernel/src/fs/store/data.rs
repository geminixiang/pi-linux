use super::{Attr, Edit, FILE, Recovery, StoreFs, disk::{options, sync_dir}, now};
use crate::{abi, host::map_error};
use std::fs::{self, File};
use std::io;
use std::os::unix::fs::FileExt;
use std::path::PathBuf;
use std::sync::Arc;

#[cfg(target_os = "android")]
fn reserve(f: &File, off: u64, end: u64, _: u64) -> io::Result<()> {
    use std::os::fd::AsRawFd;
    let err = unsafe { libc::posix_fallocate(f.as_raw_fd(), off as i64, (end - off) as i64) };
    if err == 0 { Ok(()) } else { Err(io::Error::from_raw_os_error(err)) }
}

#[cfg(not(target_os = "android"))]
fn reserve(f: &File, mut off: u64, end: u64, old: u64) -> io::Result<()> {
    // Darwin's F_PREALLOCATE starts at physical EOF, not an arbitrary logical
    // range. Materialize the requested range without changing existing bytes.
    let mut buf = [0; 64 * 1024];
    while off < end {
        let len = (end - off).min(buf.len() as u64) as usize;
        let keep = old.saturating_sub(off).min(len as u64) as usize;
        f.read_exact_at(&mut buf[..keep], off)?;
        buf[keep..len].fill(0);
        f.write_all_at(&buf[..len], off)?;
        off += len as u64;
    }
    Ok(())
}

/// Read-only handles of recently read objects, so that a read is one `pread`
/// rather than an open, a `pread` and a close. Bounded: the host's descriptors
/// are shared with everything else. An object leaves when it is removed.
#[derive(Default)]
pub(super) struct Readers(Vec<(u64, Arc<File>)>);
pub(super) const READERS: usize = 64;

impl Readers {
    fn get(&mut self, ino: u64, open: impl FnOnce() -> io::Result<File>) -> io::Result<Arc<File>> {
        if let Some(file) = self.cached(ino) { return Ok(file); }
        let file = Arc::new(open()?);
        self.keep(ino, file.clone());
        Ok(file)
    }
    fn cached(&mut self, ino: u64) -> Option<Arc<File>> {
        let i = self.0.iter().position(|(i, _)| *i == ino)?;
        let entry = self.0.remove(i);
        let file = entry.1.clone();
        self.0.insert(0, entry);
        Some(file)
    }
    pub(super) fn keep(&mut self, ino: u64, file: Arc<File>) {
        if self.0.iter().any(|(i, _)| *i == ino) { return; }
        self.0.truncate(READERS - 1);
        self.0.insert(0, (ino, file));
    }
    fn forget(&mut self, ino: u64) { self.0.retain(|(i, _)| *i != ino); }
    pub(super) fn clear(&mut self) { self.0.clear(); }
    #[cfg(test)]
    pub(super) fn inodes(&self) -> Vec<u64> { self.0.iter().map(|(i, _)| *i).collect() }
}

impl StoreFs {
    pub(super) fn bucket(&self, ino: u64) -> PathBuf { self.disk.obj.join(format!("{:02x}", ino & 255)) }
    pub(super) fn object_path(&self, ino: u64) -> PathBuf { self.bucket(ino).join(format!("{ino:016x}")) }

    pub(super) fn create_object(&self, ino: u64) -> io::Result<File> {
        #[cfg(feature = "xlat")]
        let _phase = crate::profile::scope(crate::profile::STORE);
        fs::create_dir_all(self.bucket(ino))?;
        options().read(true).write(true).create_new(true).open(self.object_path(ino))
    }

    pub(super) fn rm_object(&self, ino: u64) -> io::Result<()> {
        self.readers.borrow_mut().forget(ino);
        fs::remove_file(self.object_path(ino))
    }

    /// A cached handle of a regular file's object, or the path to open.
    pub(super) fn unlocked_reader(&self, ino: u64) -> crate::fs::Reader {
        match self.readers.borrow_mut().cached(ino) {
            Some(file) => crate::fs::Reader::Open(file),
            None => crate::fs::Reader::Path(self.object_path(ino)),
        }
    }

    /// A shared read-only handle of a regular file's object.
    pub(super) fn reader(&self, ino: u64) -> io::Result<Arc<File>> {
        self.readers.borrow_mut().get(ino, || self.object(ino, false))
    }

    pub(super) fn object(&self, ino: u64, write: bool) -> io::Result<File> {
        options().read(true).write(write).open(self.object_path(ino))
    }

    pub(super) fn regular(&self, ino: u64) -> Result<&Attr, i32> {
        let a = self.table.attr(ino)?;
        match a.kind() {
            FILE => Ok(a),
            super::DIR => Err(abi::EISDIR),
            _ => Err(abi::EINVAL),
        }
    }

    pub(crate) fn read_at(&self, ino: u64, out: &mut [u8], off: u64) -> Result<usize, i32> {
        #[cfg(feature = "xlat")]
        let _phase = crate::profile::scope(crate::profile::STORE);
        let size = self.regular(ino)?.size;
        let n = size.saturating_sub(off).min(out.len() as u64) as usize;
        if n == 0 { return Ok(0); }
        self.reader(ino).and_then(|f| f.read_at(&mut out[..n], off)).map_err(map_error)
    }

    pub(crate) fn write_at(&mut self, ino: u64, data: &[u8], off: u64) -> Result<usize, i32> {
        #[cfg(feature = "xlat")]
        let _phase = crate::profile::scope(crate::profile::STORE);
        self.writable()?;
        let mut a = self.regular(ino)?.clone();
        if data.is_empty() { return Ok(0); }
        if off.checked_add(data.len() as u64).is_none_or(|end| end > i64::MAX as u64) { return Err(abi::EOVERFLOW); }
        self.disk.before_object_changes()?;
        let f = self.object(ino, true).map_err(map_error)?;
        let n = f.write_at(data, off).map_err(map_error)?;
        if n == 0 { return Ok(0); }
        self.dirty.insert(ino);
        let old = a.size;
        a.size = old.max(off + n as u64);
        let size = a.size;
        let result = self.update_after_write(ino, a, &f, old);
        if let Some(file) = self.live.get_mut().get(&ino).and_then(std::sync::Weak::upgrade) {
            // Even a failed record leaves the overwrite below the old EOF on disk.
            file.publish(off, &data[..n], if result.is_ok() { size } else { old });
        }
        result.map(|()| n)
    }

    pub(crate) fn truncate(&mut self, ino: u64, len: u64) -> Result<(), i32> {
        #[cfg(feature = "xlat")]
        let _phase = crate::profile::scope(crate::profile::STORE);
        self.writable()?;
        if len > i64::MAX as u64 { return Err(abi::EOVERFLOW); }
        let mut a = self.regular(ino)?.clone();
        let old = a.size;
        a.size = len;
        self.disk.before_object_changes()?;
        let f = self.object(ino, true).map_err(map_error)?;
        if len < old {
            a.times[1..].fill(now());
            self.commit(vec![Edit::Put(ino, a)])?;
            let cut = f.set_len(len);
            self.resize_live(ino, len); // the smaller size is already committed
            if let Err(e) = cut { self.failed = true; return Err(map_error(e)); }
            self.dirty.insert(ino);
            Ok(())
        } else {
            f.set_len(len).map_err(map_error)?;
            self.dirty.insert(ino);
            self.update_after_write(ino, a, &f, old)?;
            self.resize_live(ino, len);
            Ok(())
        }
    }

    pub(super) fn allocate(&mut self, ino: u64, off: u64, end: u64) -> Result<(), i32> {
        #[cfg(feature = "xlat")]
        let _phase = crate::profile::scope(crate::profile::STORE);
        self.writable()?;
        let mut a = self.regular(ino)?.clone();
        let old = a.size;
        a.size = old.max(end);
        let size = a.size;
        self.disk.before_object_changes()?;
        let f = self.object(ino, true).map_err(map_error)?;
        self.dirty.insert(ino);
        if let Err(e) = reserve(&f, off, end, old) {
            if size > old && f.set_len(old).is_err() { self.failed = true; }
            return Err(map_error(e));
        }
        self.update_after_write(ino, a, &f, old)?;
        self.resize_live(ino, size);
        Ok(())
    }

    fn resize_live(&mut self, ino: u64, size: u64) {
        if let Some(file) = self.live.get_mut().get(&ino).and_then(std::sync::Weak::upgrade) {
            file.resize(size);
        }
    }

    fn update_after_write(&mut self, ino: u64, mut a: Attr, f: &File, old: u64) -> Result<(), i32> {
        a.times[1..].fill(now());
        let extended = a.size > old;
        if let Err(e) = self.commit(vec![Edit::Put(ino, a)]) {
            // Never let a later sparse write expose bytes of an aborted extension.
            if extended && f.set_len(old).is_err() { self.failed = true; }
            return Err(e);
        }
        Ok(())
    }

    pub(crate) fn sync(&mut self) -> Result<(), i32> {
        self.sync_ordered()?;
        self.reap_orphans()?;
        Ok(())
    }

    fn sync_ordered(&mut self) -> Result<(), i32> {
        #[cfg(feature = "xlat")]
        let _phase = crate::profile::scope(crate::profile::STORE);
        self.writable()?;
        let mut buckets = [false; 256];
        for &ino in &self.dirty {
            self.object(ino, true).and_then(|f| f.sync_all()).map_err(map_error)?;
            buckets[(ino & 255) as usize] = true;
        }
        for (shard, dirty) in buckets.into_iter().enumerate() {
            if dirty { sync_dir(&self.bucket(shard as u64)).map_err(map_error)?; }
        }
        if !self.dirty.is_empty() { sync_dir(&self.disk.obj).map_err(map_error)?; }
        self.disk.sync_journal()?;
        self.dirty.clear();
        Ok(())
    }

    pub(super) fn recover_objects(&mut self, report: &mut Recovery) -> Result<(), i32> {
        #[cfg(feature = "xlat")]
        let _phase = crate::profile::scope(crate::profile::STORE);
        for (&ino, node) in &self.table.nodes {
            if node.attr.kind() != FILE || node.attr.links == 0 { continue; }
            self.dirty.insert(ino);
            let oid = self.object(ino, true);
            let f = match oid {
                Ok(f) => f,
                Err(e) if e.kind() == io::ErrorKind::NotFound => {
                    report.missing.push(ino);
                    self.create_object(ino).map_err(map_error)?
                }
                Err(e) => return Err(map_error(e)),
            };
            let actual = f.metadata().map_err(map_error)?.len();
            let size = node.attr.size;
            if actual < size { report.torn.push(ino); }
            if actual != size { f.set_len(size).map_err(map_error)?; }
        }
        let garbage = self.unreferenced_objects()?;
        if !self.table.orphans().is_empty() || !garbage.is_empty() {
            // Make recovered metadata durable before deleting anything that
            // might still be named in the old snapshot.
            self.sync_ordered()?;
            report.garbage += self.reap_orphans()?;
            let mut changed = std::collections::BTreeSet::new();
            for file in &garbage {
                fs::remove_file(file).map_err(map_error)?;
                if let Some(bucket) = file.parent() { changed.insert(bucket); }
                report.garbage += 1;
            }
            for bucket in changed { sync_dir(bucket).map_err(map_error)?; }
        }
        Ok(())
    }
}
