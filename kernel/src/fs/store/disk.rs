use super::{Recovery, codec, table::{Edit, Table}};
use crate::{abi::{self, Errno}, host::map_error};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

pub(super) struct Disk {
    pub lock: Option<File>,
    meta: PathBuf,
    pub obj: PathBuf,
    journal: File,
    len: u64,
    seq: u64,
    broken: bool,
    clean: bool,  // a marker may exist even if it does not describe this replay
    sealed: bool, // the current snapshot + journal pair was synced before the marker
}

fn seal(seq: u64, len: u64) -> [u8; 16] {
    let mut bytes = [0; 16];
    bytes[..8].copy_from_slice(&seq.to_le_bytes());
    bytes[8..].copy_from_slice(&len.to_le_bytes());
    bytes
}

pub(super) fn sync_dir(path: &Path) -> io::Result<()> { File::open(path)?.sync_all() }

pub(super) fn options() -> OpenOptions {
    let mut o = File::options();
    o.mode(0o600).custom_flags(libc::O_NOFOLLOW);
    o
}

impl Disk {
    pub fn open(root: &Path, initial: impl FnOnce() -> Table) -> Result<(Self, Table, Recovery, bool), Errno> {
        let _phase = crate::profile::scope(crate::profile::STORE);
        let lock = options().read(true).write(true).create(true).open(root.join("lock")).map_err(map_error)?;
        // SAFETY: flock only borrows this descriptor; the lock lives until Disk is dropped.
        if unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
            return Err(map_error(io::Error::last_os_error()));
        }
        let meta = root.join("meta");
        let obj = root.join("obj");
        fs::create_dir_all(&meta).map_err(map_error)?;
        fs::create_dir_all(&obj).map_err(map_error)?;
        sync_dir(root).map_err(map_error)?;
        let journal = options().read(true).append(true).create(true).open(meta.join("journal")).map_err(map_error)?;
        let marker = match options().read(true).open(meta.join("clean")) {
            Ok(file) => {
                let mut bytes = Vec::new();
                file.take(17).read_to_end(&mut bytes).map_err(map_error)?;
                Some(bytes)
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => None,
            Err(e) => return Err(map_error(e)),
        };
        let mut disk = Self { lock: Some(lock), meta, obj, journal, seq: 0, len: 0, broken: false,
            clean: marker.is_some(), sealed: false };
        let snap = fs::read(disk.meta.join("snapshot"));
        let (watermark, mut table) = match snap {
            Ok(bytes) => codec::read_snapshot(&bytes)?,
            Err(e) if e.kind() == io::ErrorKind::NotFound && disk.journal.metadata().map_err(map_error)?.len() == 0 => {
                let table = initial();
                disk.checkpoint(&table)?;
                (0, table)
            }
            Err(e) => return Err(map_error(e)),
        };
        let mut bytes = Vec::new();
        (&disk.journal).read_to_end(&mut bytes).map_err(map_error)?;
        let mut previous = None;
        disk.seq = watermark;
        let mut offset = 0;
        while offset < bytes.len() {
            let Some((n, seq, edits)) = codec::read_record(&bytes[offset..])? else { break; };
            if seq == 0 || previous.is_some_and(|p: u64| p.checked_add(1) != Some(seq)) { return Err(abi::EIO); }
            previous = Some(seq);
            if seq > watermark {
                if disk.seq.checked_add(1) != Some(seq) { return Err(abi::EIO); }
                table.apply(edits)?;
                disk.seq = seq;
            }
            offset += n;
        }
        let recovery = Recovery { journal_tail: (bytes.len() - offset) as u64, ..Recovery::default() };
        // A surviving prefix already included in the snapshot is no longer needed.
        disk.len = if disk.seq == watermark { 0 } else { offset as u64 };
        // Only a seal of the exact, fully replayed journal can fast-open it.
        // An empty legacy marker is still valid, but only with an empty journal.
        disk.sealed = bytes.len() == offset && bytes.len() as u64 == disk.len && marker.is_some_and(|stamp| {
            (stamp.is_empty() && bytes.is_empty()) || stamp == seal(disk.seq, disk.len)
        });
        // Do not truncate the disk journal until the recovered table has been checked.
        let sealed = disk.sealed;
        Ok((disk, table, recovery, sealed))
    }

    pub fn trim_tail(&self) -> Result<(), Errno> {
        if self.journal.metadata().map_err(map_error)?.len() != self.len {
            self.journal.set_len(self.len).map_err(map_error)?;
        }
        Ok(())
    }

    pub fn at_clean_close(&self) -> bool { self.sealed && !self.broken }
    pub fn at_clean_checkpoint(&self) -> bool { self.at_clean_close() && self.len == 0 }

    pub fn before_object_changes(&mut self) -> Result<(), Errno> {
        self.sealed = false;
        if !self.clean { return Ok(()); }
        match fs::remove_file(self.meta.join("clean")) {
            Ok(()) => {},
            Err(e) if e.kind() == io::ErrorKind::NotFound => {},
            Err(e) => return Err(map_error(e)),
        }
        // A creation or extension can reach disk before its journal record.
        // Make the previous clean stamp durably absent before touching data.
        sync_dir(&self.meta).map_err(map_error)?;
        self.clean = false;
        Ok(())
    }

    pub fn mark_clean(&mut self) -> Result<(), Errno> {
        if self.at_clean_close() { return Ok(()); }
        let tmp = self.meta.join("clean.new");
        let mut stamp = options().write(true).create(true).truncate(true).open(&tmp).map_err(map_error)?;
        if self.len != 0 { stamp.write_all(&seal(self.seq, self.len)).map_err(map_error)?; }
        stamp.sync_all().map_err(map_error)?;
        fs::rename(tmp, self.meta.join("clean")).map_err(map_error)?;
        // A failed sync may still leave the marker visible. Invalidate it
        // before a later data write even if this close reports failure.
        self.clean = true;
        sync_dir(&self.meta).map_err(map_error)?;
        self.sealed = true;
        Ok(())
    }

    pub fn append(&mut self, edits: &[Edit]) -> Result<(), Errno> {
        let _phase = crate::profile::scope(crate::profile::STORE);
        if self.broken { return Err(abi::EIO); }
        let seq = self.seq.checked_add(1).ok_or(abi::EOVERFLOW)?;
        let bytes = codec::record(seq, edits)?;
        self.sealed = false;
        let n = loop {
            match self.journal.write(&bytes) {
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                r => break r.map_err(map_error)?,
            }
        };
        if n != bytes.len() {
            self.broken = self.trim_tail().is_err();
            return Err(abi::EIO);
        }
        self.len += n as u64;
        self.seq = seq;
        Ok(())
    }

    #[cfg(test)]
    pub(super) fn make_journal_read_only(&mut self) {
        self.journal = File::open(self.meta.join("journal")).unwrap();
    }

    pub fn needs_checkpoint(&self) -> bool { self.len >= 8 << 20 }

    /// Space of the host file system under the store, in 4 KiB blocks.
    pub fn host_space(&self) -> Option<[u64; 5]> {
        let path = std::ffi::CString::new(self.obj.as_os_str().as_encoded_bytes()).ok()?;
        // SAFETY: statvfs is integers only, for which zero is valid.
        let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
        // SAFETY: `path` is NUL-terminated; statvfs writes only `st`, of this frame.
        if unsafe { libc::statvfs(path.as_ptr(), &mut st) } != 0 { return None; }
        let unit = st.f_frsize as u64;
        let blocks = |n: u64| n.saturating_mul(unit) / 4096;
        Some([blocks(st.f_blocks as u64), blocks(st.f_bfree as u64), blocks(st.f_bavail as u64), st.f_files as u64, st.f_ffree as u64])
    }

    pub fn sync_journal(&self) -> Result<(), Errno> {
        let _phase = crate::profile::scope(crate::profile::STORE);
        if self.broken { return Err(abi::EIO); }
        // The directory sync also covers the journal entry when first created.
        sync_dir(&self.meta).and_then(|()| self.journal.sync_all()).map_err(map_error)
    }

    // The snapshot watermark allows a crash at any point after rename, before
    // journal truncation. The old snapshot must remain until the new one is durable.
    pub fn checkpoint(&mut self, table: &Table) -> Result<(), Errno> {
        let _phase = crate::profile::scope(crate::profile::STORE);
        self.sync_journal()?;
        self.sealed = false;
        let to = self.meta.join("snapshot");
        let tmp = self.meta.join("snapshot.new");
        let mut out = options().write(true).create(true).truncate(true).open(&tmp).map_err(map_error)?;
        out.write_all(&codec::snapshot(self.seq, table)).map_err(map_error)?;
        out.sync_all().map_err(map_error)?;
        fs::rename(tmp, to).map_err(map_error)?;
        sync_dir(&self.meta).map_err(map_error)?;
        self.journal.set_len(0).map_err(map_error)?;
        self.len = 0;
        self.journal.sync_all().map_err(map_error)
    }
}
