use super::table::{Attr, Edit, Table, Time};
use crate::abi::{self, Errno};

pub(super) const JOURNAL_MAGIC: &[u8; 4] = b"PLJ1";
pub(super) const SNAP_MAGIC: &[u8; 4] = b"PLS1";
const MAX_RECORD: usize = 64 << 10;

fn crc(bytes: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &byte in bytes {
        crc ^= u32::from(byte);
        for _ in 0..8 { crc = (crc >> 1) ^ (0xedb88320 & 0u32.wrapping_sub(crc & 1)); }
    }
    !crc
}

#[derive(Default)]
struct Encode(Vec<u8>);
impl Encode {
    fn u32(&mut self, n: u32) { self.0.extend(n.to_le_bytes()); }
    fn u64(&mut self, n: u64) { self.0.extend(n.to_le_bytes()); }
    fn bytes(&mut self, s: &[u8]) { self.u32(s.len() as u32); self.0.extend(s); }
    fn attr(&mut self, a: &Attr) {
        for n in [a.mode, a.uid, a.gid, a.links] { self.u32(n); }
        for n in [a.size, a.rdev, a.parent] { self.u64(n); }
        for (sec, ns) in a.times { self.u64(sec as u64); self.u64(ns as u64); }
        self.bytes(&a.target);
    }
    fn put(&mut self, ino: u64, a: &Attr) {
        self.0.push(1);
        self.u64(ino);
        self.attr(a);
    }
    fn entry(&mut self, dir: u64, name: &[u8], ino: u64) {
        self.0.push(2);
        self.u64(dir);
        self.u64(ino);
        self.bytes(name);
    }
}

struct Decode<'a>(&'a [u8]);
impl Decode<'_> {
    fn take(&mut self, n: usize) -> Option<&[u8]> {
        let (a, left) = self.0.split_at_checked(n)?;
        self.0 = left;
        Some(a)
    }
    fn u32(&mut self) -> Option<u32> { Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?)) }
    fn u64(&mut self) -> Option<u64> { Some(u64::from_le_bytes(self.take(8)?.try_into().ok()?)) }
    fn bytes(&mut self) -> Option<Vec<u8>> { let n = self.u32()? as usize; Some(self.take(n)?.to_vec()) }
    fn attr(&mut self) -> Option<Attr> {
        let (mode, uid, gid, links) = (self.u32()?, self.u32()?, self.u32()?, self.u32()?);
        let (size, rdev, parent) = (self.u64()?, self.u64()?, self.u64()?);
        let mut times: [Time; 3] = [(0, 0); 3];
        for t in &mut times { *t = (self.u64()? as i64, self.u64()? as i64); }
        Some(Attr { mode, uid, gid, links, size, rdev, parent, times, target: self.bytes()? })
    }
    fn edit(&mut self) -> Option<Edit> {
        match self.take(1)?[0] {
            1 => Some(Edit::Put(self.u64()?, self.attr()?)),
            2 => {
                let (dir, ino) = (self.u64()?, self.u64()?);
                Some(Edit::Entry { dir, name: self.bytes()?, ino })
            }
            _ => None,
        }
    }
    fn edits(&mut self) -> Result<Vec<Edit>, Errno> {
        let mut edits = Vec::new();
        while !self.0.is_empty() { edits.push(self.edit().ok_or(abi::EIO)?); }
        Ok(edits)
    }
}

pub(super) fn record(seq: u64, edits: &[Edit]) -> Result<Vec<u8>, Errno> {
    let mut e = Encode(JOURNAL_MAGIC.to_vec());
    e.u32(0);
    e.u64(seq);
    for edit in edits {
        match edit {
            Edit::Put(ino, attr) => e.put(*ino, attr),
            Edit::Entry { dir, name, ino } => e.entry(*dir, name, *ino),
        }
    }
    let len = e.0.len() + 4;
    if len > MAX_RECORD { return Err(abi::E2BIG); }
    e.0[4..8].copy_from_slice(&(len as u32).to_le_bytes());
    e.u32(crc(&e.0));
    Ok(e.0)
}

// None denotes a torn tail, including a partial length or CRC.
pub(super) fn read_record(bytes: &[u8]) -> Result<Option<(usize, u64, Vec<Edit>)>, Errno> {
    let mut d = Decode(bytes);
    if d.take(4) != Some(JOURNAL_MAGIC.as_slice()) { return Ok(None); }
    let Some(len) = d.u32().map(|n| n as usize).filter(|n| (20..=MAX_RECORD).contains(n)) else { return Ok(None); };
    let Some(frame) = bytes.get(..len) else { return Ok(None); };
    let (body, sum) = frame.split_at(len - 4);
    if crc(body).to_le_bytes() != sum { return Ok(None); }
    let mut d = Decode(&body[8..]);
    let seq = d.u64().ok_or(abi::EIO)?;
    Ok(Some((len, seq, d.edits()?)))
}

pub(super) fn snapshot(seq: u64, table: &Table) -> Vec<u8> {
    let mut e = Encode(SNAP_MAGIC.to_vec());
    e.u64(seq);
    e.u64(table.next);
    for (&ino, node) in &table.nodes { e.put(ino, &node.attr); }
    for (&dir, node) in &table.nodes {
        for (name, &ino) in &node.names { e.entry(dir, name, ino); }
    }
    e.u32(crc(&e.0));
    e.0
}

pub(super) fn read_snapshot(bytes: &[u8]) -> Result<(u64, Table), Errno> {
    let (body, sum) = bytes.split_at_checked(bytes.len().saturating_sub(4)).ok_or(abi::EIO)?;
    if crc(body).to_le_bytes() != sum { return Err(abi::EIO); }
    let mut d = Decode(body);
    if d.take(4) != Some(SNAP_MAGIC.as_slice()) { return Err(abi::EIO); }
    let seq = d.u64().ok_or(abi::EIO)?;
    let next = d.u64().ok_or(abi::EIO)?;
    let mut table = Table::empty();
    table.apply(d.edits()?)?;
    if next < table.next { return Err(abi::EIO); }
    table.next = next;
    Ok((seq, table))
}
