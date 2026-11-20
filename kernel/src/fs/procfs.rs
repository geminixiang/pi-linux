use super::*;
use crate::abi::{EINVAL, ENOENT, ENOTDIR};

pub(super) struct ProcFs { pub frames: u64 }
const DEV: u64 = 4;
const ROOT: u64 = 1;
const SELF: u64 = 2;
const CPU: u64 = 3;
const MEM: u64 = 4;
const SYS: u64 = 5;
const KERNEL: u64 = 6;
const PID_MAX: u64 = 7;
const RELEASE: u64 = 8;
const TYPE: u64 = 9;
const PROCESS: u64 = 1 << 32;
pub(super) fn is_self(st: Stat) -> bool { st.dev == DEV && st.ino == SELF }
const BASE: &[(u64, &[u8], u32)] = &[
    (ROOT, b"", S_IFDIR), (SELF, b"self", S_IFLNK), (CPU, b"cpuinfo", S_IFREG),
    (MEM, b"meminfo", S_IFREG), (SYS, b"sys", S_IFDIR), (KERNEL, b"kernel", S_IFDIR),
    (PID_MAX, b"pid_max", S_IFREG), (RELEASE, b"osrelease", S_IFREG), (TYPE, b"ostype", S_IFREG),
];
const PID_NAMES: &[(&[u8], u32)] = &[(b"", S_IFDIR), (b"stat", S_IFREG), (b"maps", S_IFREG), (b"fd", S_IFDIR)];

fn ino(n: &Node) -> Result<u64, i32> { if let Node::Inode(i) = n { Ok(*i) } else { Err(EINVAL) } }
fn split(n: u64) -> Option<(u64, usize)> { (n >= PROCESS).then(|| ((n - PROCESS) >> 3, (n & 7) as usize)) }
fn parent(n: u64) -> u64 {
    match n { KERNEL => SYS, PID_MAX | RELEASE | TYPE => KERNEL, _ => split(n).filter(|&(_, part)| part != 0).map_or(ROOT, |_| n & !7) }
}
fn entry(n: u64) -> Option<(u32, &'static [u8])> {
    if let Some((_, part)) = split(n) { return PID_NAMES.get(part).map(|&(name, ty)| (ty, name)); }
    BASE.iter().find_map(|&(id, name, ty)| (id == n).then_some((ty, name)))
}

impl ProcFs {
    fn contents(&self, i: u64) -> Result<Vec<u8>, i32> {
        let bytes = match i {
            CPU => b"processor\t: 0\nFeatures\t: fp asimd\nCPU architecture: 8\n".to_vec(),
            MEM => format!("MemTotal: {:>10} kB\n", self.frames / 1024).into_bytes(),
            PID_MAX => b"2147483647\n".to_vec(),
            RELEASE => b"6.6.0-pilinux\n".to_vec(),
            TYPE => b"Linux\n".to_vec(),
            _ => match split(i) {
                Some((pid, 1)) => format!("{pid} (guest) R 0 {pid} {pid} 0 -1 0 0 0 0 0 0 0 0 0 20 0 1 0 0 0 0\n").into_bytes(),
                Some((_, 2)) => vec![],
                _ => return Err(ENOENT),
            },
        };
        Ok(bytes)
    }
}

impl Fs for ProcFs {
    fn root(&self) -> Node { Node::Inode(ROOT) }
    fn statfs(&self) -> (u64, u64) { (0x9fa0, 0) }
    fn lookup(&self, n: &Node, name: &[u8]) -> Result<Node, i32> {
        let i = ino(n)?;
        if entry(i).is_none_or(|(ty, _)| ty != S_IFDIR) { return Err(ENOTDIR); }
        if name == b"." { return Ok(n.clone()); }
        if name == b".." { return Ok(Node::Inode(parent(i))); }
        if let Some((pid, 0)) = split(i) {
            return PID_NAMES.iter().position(|&(s, _)| s == name).map(|p| Node::Inode(PROCESS + (pid << 3) + p as u64)).ok_or(ENOENT);
        }
        if let Some(&(id, ..)) = BASE.iter().find(|&&(id, s, _)| id != ROOT && s == name && parent(id) == i) {
            return Ok(Node::Inode(id));
        }
        if i == ROOT {
            if let Some(id) = std::str::from_utf8(name).ok().and_then(|s| s.parse::<u32>().ok()).filter(|&id| id > 0 && id <= i32::MAX as u32) {
                return Ok(Node::Inode(PROCESS + (u64::from(id) << 3)));
            }
        }
        Err(ENOENT)
    }
    fn getattr(&self, n: &Node) -> Result<Stat, i32> {
        let i = ino(n)?;
        let (ty, _) = entry(i).ok_or(ENOENT)?;
        let (mode, nlink) = match ty { S_IFDIR => (ty | 0o555, 2), S_IFLNK => (ty | 0o777, 1), _ => (ty | 0o444, 1) };
        Ok(Stat { ino: i, dev: DEV, mode, nlink, blksize: 4096, ..Stat::default() })
    }
    fn path(&self, n: &Node) -> Result<Vec<u8>, i32> {
        let i = ino(n)?;
        match i {
            ROOT => Ok(b"/".to_vec()), SYS => Ok(b"/sys".to_vec()), KERNEL => Ok(b"/sys/kernel".to_vec()),
            _ => match split(i) {
                Some((pid, 0)) => Ok(format!("/{pid}").into_bytes()),
                Some((pid, 3)) => Ok(format!("/{pid}/fd").into_bytes()),
                _ => Err(ENOTDIR),
            },
        }
    }
    fn readlink(&self, n: &Node) -> Result<Vec<u8>, i32> {
        if ino(n)? == SELF { Ok(b"1".to_vec()) } else { Err(EINVAL) }
    }
    fn open(&self, n: Node, _: u32) -> Result<(Node, OpenData), i32> { Ok((n, OpenData::Virtual)) }
    fn read_at(&self, n: &Node, out: &mut [u8], off: u64) -> Result<usize, i32> {
        let bytes = self.contents(ino(n)?)?;
        let at = off.min(bytes.len() as u64) as usize;
        let len = out.len().min(bytes.len() - at);
        out[..len].copy_from_slice(&bytes[at..at+len]);
        Ok(len)
    }
    fn list(&self, n: &Node) -> Result<Vec<HostDirent>, i32> {
        let i = ino(n)?;
        let mut entries = vec![HostDirent { ino: i, kind: 4, name: b".".to_vec() }, HostDirent { ino: parent(i), kind: 4, name: b"..".to_vec() }];
        if let Some((_, 0)) = split(i) {
            entries.extend(PID_NAMES.iter().enumerate().skip(1).map(|(ix, &(s, ty))| HostDirent { ino: i + ix as u64, kind: (ty >> 12) as u8, name: s.to_vec() }));
        } else {
            entries.extend(BASE.iter().filter(|&&(id, ..)| id != ROOT && parent(id) == i).map(|&(ino, s, ty)| HostDirent { ino, kind: (ty >> 12) as u8, name: s.to_vec() }));
        }
        Ok(entries)
    }
}
