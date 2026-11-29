use super::{PAGE, page_down};
use crate::{abi, host::{HostFile, map_error}};
use std::{fs::File, os::unix::fs::FileExt, sync::Arc};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct PageKey {
    dev: u64,
    ino: u64,
    // A new mapping after a content change must not acquire an old frame.
    times: [(i64, i64); 2],
    size: u64,
    revision: u64,
    offset: u64,
}

pub(crate) enum Reader {
    Host(Arc<HostFile>),
    Store { file: File, _inode: Arc<u64> },
    Tmp(Arc<super::TmpObject>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct FileId(u64, u64, i64, [(i64, i64); 2], u64);

pub(crate) struct FileSource { reader: Reader, st: abi::Stat, revision: u64 }

impl FileSource {
    pub(crate) fn new(reader: Reader, st: abi::Stat) -> Arc<Self> {
        let revision = match &reader { Reader::Tmp(f) => f.snapshot_revision(), _ => 0 };
        Arc::new(Self { reader, st, revision })
    }

    pub(super) fn id(&self) -> (u64, u64) { (self.st.dev, self.st.ino) }

    pub(crate) fn identity(&self) -> FileId {
        let st = self.st;
        FileId(st.dev, st.ino, st.size, [st.times[1], st.times[2]], self.revision)
    }

    fn page(&self, offset: u64) -> PageKey {
        let st = self.st;
        PageKey { dev: st.dev, ino: st.ino, times: [st.times[1], st.times[2]], size: st.size.max(0) as u64, revision: self.revision, offset }
    }

    pub(crate) fn read_all(&self) -> Result<Vec<u8>, i32> {
        let size = usize::try_from(self.st.size).ok().filter(|&n| n <= 128 << 20).ok_or(abi::EOVERFLOW)?;
        let mut bytes = Vec::new();
        bytes.try_reserve_exact(size).map_err(|_| abi::ENOMEM)?;
        bytes.resize(size, 0);
        let mut off = 0;
        while off < size {
            let n = self.read_at(&mut bytes[off..], off as u64)?;
            if n == 0 { return Err(abi::EIO); }
            off += n;
        }
        Ok(bytes)
    }

    pub(crate) fn read_at(&self, data: &mut [u8], off: u64) -> Result<usize, i32> {
        match &self.reader {
            Reader::Host(f) => f.read_at(data, off),
            Reader::Store { file, .. } => {
                #[cfg(feature = "xlat")]
                let _phase = crate::profile::scope(crate::profile::STORE);
                file.read_at(data, off).map_err(map_error)
            }
            Reader::Tmp(f) => Ok(f.read_at(data, off)),
        }
    }

    pub(super) fn load(&self, key: PageKey) -> Result<[u8; PAGE as usize], i32> {
        if key.offset >= key.size { return Err(abi::EFAULT); }
        read_page(key.offset, key.size, |buf, at| self.read_at(buf, at))
    }
}

pub(super) fn read_page(off: u64, size: u64, read: impl Fn(&mut [u8], u64) -> Result<usize, i32>)
    -> Result<[u8; PAGE as usize], i32>
{
    let mut data = [0; PAGE as usize];
    let len = (size - off).min(PAGE) as usize;
    let mut done = 0;
    while done < len {
        let n = read(&mut data[done..len], off + done as u64)?;
        if n == 0 { break; } // a short object leaves zeros
        done += n;
    }
    Ok(data)
}

#[derive(Clone)]
pub(super) struct Backing { pub file: Arc<FileSource>, pub offset: u64, pub shared: bool }
impl Backing {
    pub fn page(&self, delta: u64) -> Option<PageKey> { Some(self.file.page(self.offset.checked_add(page_down(delta))?)) }

    pub fn load(&self, key: PageKey) -> Result<[u8; PAGE as usize], i32> {
        if self.shared && key.offset >= key.size { return Err(super::FILE_BUS); }
        self.file.load(key)
    }
}
