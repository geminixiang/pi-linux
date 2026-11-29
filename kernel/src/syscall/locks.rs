use super::*;
use std::collections::BTreeMap;

type Inode = (u64, u64);
const READ_LOCK: i16 = 0;
const WRITE_LOCK: i16 = 1;
const UNLOCK: i16 = 2;
const END: u64 = 1 << 63;

#[derive(Default)]
pub(super) struct Locks {
    flocks: BTreeMap<usize, (Inode, bool)>,
    records: BTreeMap<Inode, Vec<Record>>,
}

#[derive(Debug, Clone, Copy)]
struct Record { pid: u32, start: u64, end: u64, write: bool }
impl Record {
    fn overlaps(&self, other: &Self) -> bool { self.start < other.end && other.start < self.end }
    fn conflict(&self, other: &Self) -> bool {
        self.pid != other.pid && (self.write || other.write) && self.overlaps(other)
    }
}

impl Locks {
    pub(super) fn close_flock(&mut self, open: usize) { self.flocks.remove(&open); }
    pub(super) fn close_record(&mut self, inode: Inode, pid: u32) {
        if let Some(locks) = self.records.get_mut(&inode) {
            locks.retain(|r| r.pid != pid);
            if locks.is_empty() { self.records.remove(&inode); }
        }
    }

    fn set(&mut self, inode: Inode, record: Record, unlock: bool) {
        let list = self.records.entry(inode).or_default();
        let mut portions = Vec::new();
        list.retain(|r| {
            if r.pid != record.pid || !r.overlaps(&record) { return true; }
            if r.start < record.start { portions.push(Record { end: record.start, ..*r }); }
            if r.end > record.end { portions.push(Record { start: record.end, ..*r }); }
            false
        });
        list.extend(portions);
        if !unlock { list.push(record); }
        list.sort_unstable_by_key(|r| (r.pid, r.start));
        list.dedup_by(|later, prev| {
            if prev.pid != later.pid || prev.write != later.write || prev.end != later.start { return false; }
            prev.end = later.end;
            true
        });
        if list.is_empty() { self.records.remove(&inode); }
    }
}

impl Syscalls {
    pub(super) fn flock(&self, files: &mut Files, fd: u64, flags: u32) -> IoResult {
        const NB: u32 = 4;
        let desc = self.fd(fd)?;
        let Fd::File(f) = files.kind(desc) else { return Err(EBADF.into()); };
        let inode = f.key;
        let write = match flags & !NB {
            1 => false,
            2 => true,
            8 => { files.locks.close_flock(desc.open); return Ok((0, Change::default())); }
            _ => return Err(EINVAL.into()),
        };
        let locks = &mut files.locks.flocks;
        if locks.get(&desc.open) == Some(&(inode, write)) { return Ok((0, Change::default())); }
        let conflict = locks.iter().any(|(open, (ino, held_write))| *open != desc.open && *ino == inode && (*held_write || write));
        if conflict {
            // Linux conversion drops the old lock before waiting for the new one.
            let released = locks.remove(&desc.open).is_some();
            return Err(if flags & NB != 0 { EAGAIN.into() }
                else if released { IoError::BlockUnlocked }
                else { IoError::Block });
        }
        locks.insert(desc.open, (inode, write));
        Ok((0, Change::default()))
    }

    pub(super) fn record_lock(&self, files: &mut Files, mm: &mut Mm, fs: &Vfs, [fd, cmd, addr, ..]: [u64; 6]) -> IoResult {
        let Fd::File(f) = files.kind(self.fd(fd)?) else { return Err(EBADF.into()); };
        let mut buf = [0; 32];
        mm.copy_in(addr, &mut buf)?;
        let ty = i16::from_le_bytes(buf[..2].try_into().unwrap());
        let whence = i16::from_le_bytes(buf[2..4].try_into().unwrap());
        let start = i64::from_le_bytes(buf[8..16].try_into().unwrap());
        let len = i64::from_le_bytes(buf[16..24].try_into().unwrap());
        let base = match whence { 0 => 0, 1 => f.offset as i64, 2 => f.stat(fs)?.size, _ => return Err(EINVAL.into()) };
        let (start, end) = range(base, start, len)?;
        let cmd = cmd as u32;
        if !matches!(ty, READ_LOCK | WRITE_LOCK | UNLOCK) || cmd == F_GETLK && ty == UNLOCK { return Err(EINVAL.into()); }
        if cmd != F_GETLK && (ty == READ_LOCK && f.flags & O_ACCMODE == O_WRONLY || ty == WRITE_LOCK && f.flags & O_ACCMODE == O_RDONLY) {
            return Err(EBADF.into());
        }
        let inode = f.key;
        let request = Record { pid: self.pid, start, end, write: ty == WRITE_LOCK };
        let conflict = files.locks.records.get(&inode).into_iter().flatten().find(|r| request.conflict(r));
        if cmd == F_GETLK {
            if let Some(r) = conflict {
                let ty = if r.write { WRITE_LOCK } else { READ_LOCK };
                buf[0..2].copy_from_slice(&ty.to_le_bytes());
                buf[2..4].copy_from_slice(&0i16.to_le_bytes());
                buf[8..16].copy_from_slice(&r.start.to_le_bytes());
                buf[16..24].copy_from_slice(&(if r.end == END { 0 } else { r.end - r.start }).to_le_bytes());
                buf[24..28].copy_from_slice(&r.pid.to_le_bytes());
            } else { buf[0..2].copy_from_slice(&UNLOCK.to_le_bytes()); }
            return Ok((0, mm.copy_out(addr, &buf)?));
        }
        if ty != UNLOCK && conflict.is_some() { return Err(IoError::would_block(cmd == F_SETLK)); }
        files.locks.set(inode, request, ty == UNLOCK);
        Ok((0, Change::default()))
    }
}

fn range(base: i64, start: i64, len: i64) -> Result<(u64, u64), Errno> {
    let point = i128::from(base) + i128::from(start);
    let bound = point + i128::from(len);
    let (start, end) = match len {
        0 => (point, i128::from(END)),
        ..=-1 => (bound, point),
        _ => (point, bound),
    };
    if start < 0 { return Err(EINVAL); }
    if end > i128::from(END) || start >= end { return Err(EOVERFLOW); }
    Ok((start as u64, end as u64))
}
