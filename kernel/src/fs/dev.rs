use super::*;
use crate::abi::{EACCES, EINVAL, ENOENT, ENOSPC, ENOTDIR, ENXIO};

pub(super) struct DevFs;
pub(super) fn fills_reads(dev: u64, rdev: u64) -> bool { dev == DEV && matches!(rdev, 0x105 | 0x107) }
pub(super) const DEV: u64 = 3;
const CHR: u32 = 0o020000;
const ROOT: u64 = 1;
const NULL: u64 = 2;
const ZERO: u64 = 3;
const FULL: u64 = 4;
const RANDOM: u64 = 5;
const URANDOM: u64 = 6;
const TTY: u64 = 7;
const SHM: u64 = 8;
const FD: u64 = 9;
const ENTRIES: &[(&[u8], u64, u32, u64)] = &[
    (b"null", NULL, CHR | 0o666, 0x103), (b"zero", ZERO, CHR | 0o666, 0x105),
    (b"full", FULL, CHR | 0o666, 0x107), (b"random", RANDOM, CHR | 0o666, 0x108),
    (b"urandom", URANDOM, CHR | 0o666, 0x109), (b"tty", TTY, CHR | 0o666, 0x500),
    (b"shm", SHM, S_IFDIR | 0o1777, 0), (b"fd", FD, S_IFLNK | 0o777, 0),
    (b"stdin", 10, S_IFLNK | 0o777, 0), (b"stdout", 11, S_IFLNK | 0o777, 0),
    (b"stderr", 12, S_IFLNK | 0o777, 0),
];

fn ino(n: &Node) -> Result<u64, i32> { if let Node::Inode(i) = n { Ok(*i) } else { Err(EINVAL) } }
fn target(i: u64) -> Result<Vec<u8>, i32> {
    Ok(match i { FD => b"/proc/self/fd".as_slice(), 10 => b"/proc/self/fd/0", 11 => b"/proc/self/fd/1",
        12 => b"/proc/self/fd/2", _ => return Err(EINVAL) }.to_vec())
}

impl Fs for DevFs {
    fn root(&self) -> Node { Node::Inode(ROOT) }
    fn lookup(&self, n: &Node, name: &[u8]) -> Result<Node, i32> {
        let i = ino(n)?;
        if !matches!(i, ROOT | SHM) { return Err(ENOTDIR); }
        match name {
            b"." => Ok(n.clone()),
            b".." => Ok(self.root()),
            _ if i == ROOT => ENTRIES.iter().find_map(|&(s, i, _, _)| (s == name).then_some(Node::Inode(i))).ok_or(ENOENT),
            _ => Err(ENOENT),
        }
    }
    fn getattr(&self, n: &Node) -> Result<Stat, i32> {
        let ino = ino(n)?;
        let (mode, rdev, nlink) = if ino == ROOT { (S_IFDIR | 0o755, 0, 3) }
            else {
                let &(_, _, mode, rdev) = ENTRIES.iter().find(|e| e.1 == ino).ok_or(ENOENT)?;
                (mode, rdev, if ino == SHM { 2 } else { 1 })
            };
        let size = if mode & S_IFMT == S_IFLNK { target(ino)?.len() as i64 } else { 0 };
        Ok(Stat { dev: DEV, ino, mode, rdev, nlink, size, blksize: 4096, ..Stat::default() })
    }
    fn path(&self, n: &Node) -> Result<Vec<u8>, i32> {
        match ino(n)? { ROOT => Ok(b"/".to_vec()), SHM => Ok(b"/shm".to_vec()), _ => Err(ENOTDIR) }
    }
    fn readlink(&self, n: &Node) -> Result<Vec<u8>, i32> { target(ino(n)?) }
    fn open(&self, n: Node, ty: u32) -> Result<(Node, OpenData), i32> {
        if ino(&n)? == TTY { return Err(ENXIO); }
        if !matches!(ty, S_IFDIR | CHR) { return Err(EACCES); }
        Ok((n, OpenData::Virtual))
    }
    fn writable(&self) -> bool { true }
    fn list(&self, n: &Node) -> Result<Vec<HostDirent>, i32> {
        let i = ino(n)?;
        if !matches!(i, ROOT | SHM) { return Err(ENOTDIR); }
        let mut entries = vec![HostDirent { ino: i, kind: 4, name: b".".to_vec() }, HostDirent { ino: ROOT, kind: 4, name: b"..".to_vec() }];
        if i == ROOT { entries.extend(ENTRIES.iter().map(|&(name, ino, mode, _)| HostDirent { ino, kind: (mode >> 12) as u8, name: name.to_vec() })); }
        Ok(entries)
    }
    fn read_at(&self, n: &Node, out: &mut [u8], _: u64) -> Result<usize, i32> {
        match ino(n)? {
            NULL => return Ok(0),
            ZERO | FULL => out.fill(0),
            RANDOM | URANDOM => crate::host::pool::random_bytes(out).map_err(crate::host::map_error)?,
            _ => return Err(ENXIO),
        };
        Ok(out.len())
    }
    fn write_at(&mut self, n: &Node, data: &[u8], _: u64) -> Result<usize, i32> {
        match ino(n)? { NULL | ZERO | RANDOM | URANDOM => Ok(data.len()), FULL if data.is_empty() => Ok(0), FULL => Err(ENOSPC), _ => Err(ENXIO) }
    }
}
