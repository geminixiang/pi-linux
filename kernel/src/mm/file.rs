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
    offset: u64,
}

pub(crate) enum Reader {
    Host(Arc<HostFile>),
    Store { file: File, _inode: Arc<u64> },
    Tmp(Arc<super::TmpObject>),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct FileId(u64, u64, i64, [(i64, i64); 2]);

pub(crate) struct FileSource { reader: Reader, st: abi::Stat }

impl FileSource {
    pub(crate) fn new(reader: Reader, st: abi::Stat) -> Arc<Self> { Arc::new(Self { reader, st }) }

    pub(crate) fn identity(&self) -> FileId {
        let st = self.st;
        FileId(st.dev, st.ino, st.size, [st.times[1], st.times[2]])
    }

    fn page(&self, offset: u64) -> PageKey {
        let st = self.st;
        PageKey { dev: st.dev, ino: st.ino, times: [st.times[1], st.times[2]], size: st.size.max(0) as u64, offset }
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
        let mut data = [0; PAGE as usize];
        let len = (key.size - key.offset).min(PAGE) as usize;
        let mut offset = 0;
        while offset < len {
            let n = self.read_at(&mut data[offset..len], key.offset + offset as u64)?;
            if n == 0 { break; } // object truncated since the mapping was created
            offset += n;
        }
        Ok(data)
    }
}

#[derive(Clone)]
pub(super) struct Backing { pub file: Arc<FileSource>, pub offset: u64 }
impl Backing {
    pub fn page(&self, delta: u64) -> Option<PageKey> { Some(self.file.page(self.offset.checked_add(page_down(delta))?)) }
}
