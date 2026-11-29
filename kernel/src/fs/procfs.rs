use super::*;
use crate::abi::{EINVAL, ENOENT, ENOTDIR};

// Boot is the instance's start, as for sysinfo: btime is its wall-clock time,
// uptime and each process's start time (in clock ticks, AT_CLKTCK = 100) count from it.
pub(super) struct ProcFs {
    pub frames: u64, pub processes: BTreeMap<u32, ProcInfo>, pub boot: std::time::Instant, pub btime: u64,
    /// /proc/mounts and /proc/PID/mounts, rebuilt by the Vfs when a mount is attached.
    pub mounts: Vec<u8>,
}

#[derive(Clone)]
pub(crate) struct ProcInfo {
    pub ppid: u32,
    pub pgid: u32,
    pub sid: u32,
    pub comm: Vec<u8>,
    pub exe: Vec<u8>,
    pub cmdline: Arc<[u8]>,
    pub auxv: Arc<[u8]>,
    pub zombie: bool,
    pub threads: usize,
    pub uid: [u32; 3],
    pub gid: [u32; 3],
    pub groups: Arc<[u32]>,
    pub sig_ignore: u64,
    pub sig_catch: u64,
    pub started: std::time::Instant,
}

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
const STAT: u64 = 10;
const UPTIME: u64 = 11;
const MOUNTS: u64 = 12;
const PROCESS: u64 = 1 << 32;
pub(super) fn is_self(st: Stat) -> bool { st.dev == DEV && st.ino == SELF }
pub(super) fn fd_owner((dev, ino): (u64, u64)) -> Option<u32> {
    if dev != DEV { return None; }
    split(ino).and_then(|(pid, part)| (part == 3).then_some(pid))
}
const BASE: &[(u64, &[u8], u32)] = &[
    (ROOT, b"", S_IFDIR), (SELF, b"self", S_IFLNK), (CPU, b"cpuinfo", S_IFREG),
    (MEM, b"meminfo", S_IFREG), (SYS, b"sys", S_IFDIR), (KERNEL, b"kernel", S_IFDIR),
    (PID_MAX, b"pid_max", S_IFREG), (RELEASE, b"osrelease", S_IFREG), (TYPE, b"ostype", S_IFREG),
    (STAT, b"stat", S_IFREG), (UPTIME, b"uptime", S_IFREG), (MOUNTS, b"mounts", S_IFREG),
];
const PID_NAMES: &[(&[u8], u32)] = &[
    (b"", S_IFDIR), (b"stat", S_IFREG), (b"maps", S_IFREG), (b"fd", S_IFDIR),
    (b"comm", S_IFREG), (b"cmdline", S_IFREG), (b"exe", S_IFLNK), (b"status", S_IFREG),
    (b"auxv", S_IFREG), (b"mounts", S_IFREG),
];

fn ino(n: &Node) -> Result<u64, Errno> { if let Node::Inode(i) = n { Ok(*i) } else { Err(EINVAL) } }
const PID_STRIDE: u64 = 16;
fn split(n: u64) -> Option<(u32, usize)> { (n >= PROCESS).then(|| (((n - PROCESS) / PID_STRIDE) as u32, (n % PID_STRIDE) as usize)) }
fn pid_ino(pid: u32) -> u64 { PROCESS + u64::from(pid) * PID_STRIDE }
fn parent(n: u64) -> u64 {
    match n { KERNEL => SYS, PID_MAX | RELEASE | TYPE => KERNEL, _ => split(n).filter(|&(_, part)| part != 0).map_or(ROOT, |(pid, _)| pid_ino(pid)) }
}

impl ProcInfo {
    fn status(&self, pid: u32) -> Vec<u8> {
        let [u, e, s] = self.uid;
        let [g, eg, sg] = self.gid;
        let state = if self.zombie { "Z (zombie)" } else { "R (running)" };
        let mut out = b"Name:\t".to_vec();
        for &b in &self.comm { match b { b'\n' => out.extend(b"\\n"), b'\\' => out.extend(b"\\\\"), b => out.push(b) } }
        out.extend(format!("\nState:\t{state}\nTgid:\t{pid}\nPid:\t{pid}\nPPid:\t{}\nUid:\t{u}\t{e}\t{s}\t{e}\nGid:\t{g}\t{eg}\t{sg}\t{eg}\nGroups:\t", self.ppid).bytes());
        for n in self.groups.iter() { out.extend(format!("{n} ").bytes()); }
        out.extend(format!("\nThreads:\t{}\nSigIgn:\t{:016x}\nSigCgt:\t{:016x}\n", self.threads, self.sig_ignore, self.sig_catch).bytes());
        out
    }
}

impl ProcFs {
    fn entry(&self, n: u64) -> Option<u32> {
        if let Some((pid, part)) = split(n) {
            self.processes.get(&pid)?;
            return PID_NAMES.get(part).map(|&(_, ty)| ty);
        }
        BASE.iter().find_map(|&(id, _, ty)| (id == n).then_some(ty))
    }
    fn contents(&self, i: u64) -> Result<Vec<u8>, Errno> {
        let bytes = match i {
            CPU => b"processor\t: 0\nFeatures\t: fp asimd\nCPU architecture: 8\n".to_vec(),
            MEM => format!("MemTotal: {:>10} kB\n", self.frames / 1024).into_bytes(),
            PID_MAX => b"2147483647\n".to_vec(),
            RELEASE => b"6.6.0-pilinux\n".to_vec(),
            TYPE => b"Linux\n".to_vec(),
            STAT => {
                let up = self.boot.elapsed().as_millis() as u64 / 10;
                format!("cpu  0 0 0 {up} 0 0 0 0 0 0\ncpu0 0 0 0 {up} 0 0 0 0 0 0\nintr 0\nctxt 0\nbtime {}\nprocesses {}\nprocs_running 1\nprocs_blocked 0\nsoftirq 0 0 0 0 0 0 0 0 0 0 0\n",
                    self.btime, self.processes.len()).into_bytes()
            }
            MOUNTS => self.mounts.clone(),
            UPTIME => {
                let up = self.boot.elapsed().as_millis() as u64 / 10;
                format!("{}.{:02} {}.{:02}\n", up / 100, up % 100, up / 100, up % 100).into_bytes()
            }
            _ => {
                let (pid, part) = split(i).ok_or(ENOENT)?;
                let p = self.processes.get(&pid).ok_or(ENOENT)?;
                match part {
                    1 => {
                        let mut stat = format!("{pid} (").into_bytes();
                        stat.extend(&p.comm);
                        let state = if p.zombie { 'Z' } else { 'R' };
                        // Field 20 is num_threads (including a zombie leader), 22 starttime in ticks after boot.
                        let start = p.started.saturating_duration_since(self.boot).as_millis() as u64 / 10;
                        stat.extend(format!(") {state} {} {} {} 0 -1 0 0 0 0 0 0 0 0 0 20 0 {} 0 {start} 0 0 0 0 0 0 0 0 0 0 0 0 0 0 17 0 0 0 0 0 0 0 0 0 0 0 0 0\n",
                            p.ppid, p.pgid, p.sid, p.threads).bytes());
                        stat
                    }
                    2 => vec![], // maps is a placeholder until the VMA view is exposed
                    4 => [p.comm.as_slice(), b"\n"].concat(),
                    5 => if p.zombie { vec![] } else { p.cmdline.to_vec() },
                    7 => p.status(pid),
                    8 => if p.zombie { vec![] } else { p.auxv.to_vec() },
                    9 => self.mounts.clone(),
                    _ => return Err(ENOENT),
                }
            }
        };
        Ok(bytes)
    }
}

impl Fs for ProcFs {
    fn root(&self) -> Node { Node::Inode(ROOT) }
    fn proc_table(&mut self) -> Option<&mut BTreeMap<u32, ProcInfo>> { Some(&mut self.processes) }
    fn statfs(&self) -> (u64, u64) { (0x9fa0, 0) }
    fn fs_type(&self) -> &'static str { "proc" }
    fn set_mounts(&mut self, text: Vec<u8>) { self.mounts = text; }
    fn lookup(&self, n: &Node, name: &[u8]) -> Result<Node, Errno> {
        let i = ino(n)?;
        if self.entry(i) != Some(S_IFDIR) { return Err(ENOTDIR); }
        if name == b"." { return Ok(n.clone()); }
        if name == b".." { return Ok(Node::Inode(parent(i))); }
        if split(i).is_some_and(|(_, part)| part == 0) {
            return PID_NAMES.iter().position(|&(s, _)| s == name).map(|p| Node::Inode(i + p as u64)).ok_or(ENOENT);
        }
        if let Some(&(id, ..)) = BASE.iter().find(|&&(id, s, _)| id != ROOT && s == name && parent(id) == i) {
            return Ok(Node::Inode(id));
        }
        if i == ROOT {
            if let Some(id) = std::str::from_utf8(name).ok().and_then(|s| s.parse::<u32>().ok()).filter(|id| self.processes.contains_key(id)) {
                return Ok(Node::Inode(pid_ino(id)));
            }
        }
        Err(ENOENT)
    }
    fn getattr(&self, n: &Node) -> Result<Stat, Errno> {
        let i = ino(n)?;
        let ty = self.entry(i).ok_or(ENOENT)?;
        let (mode, nlink) = match ty { S_IFDIR => (ty | 0o555, 2), S_IFLNK => (ty | 0o777, 1), _ => (ty | 0o444, 1) };
        Ok(Stat { ino: i, dev: DEV, mode, nlink, blksize: 4096, ..Stat::default() })
    }
    fn path(&self, n: &Node) -> Result<Vec<u8>, Errno> {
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
    fn readlink(&self, n: &Node) -> Result<Vec<u8>, Errno> {
        let i = ino(n)?;
        if i == SELF { return Ok(b"1".to_vec()); }
        let (pid, part) = split(i).ok_or(EINVAL)?;
        if part != 6 { return Err(EINVAL); }
        self.processes.get(&pid).filter(|p| !p.zombie).map(|p| p.exe.clone()).ok_or(ENOENT)
    }
    fn open(&self, n: Node, _: u32) -> Result<(Node, OpenData), Errno> { Ok((n, OpenData::Virtual)) }
    fn read_at(&self, n: &Node, out: &mut [u8], off: u64) -> Result<usize, Errno> {
        let bytes = self.contents(ino(n)?)?;
        let at = off.min(bytes.len() as u64) as usize;
        let len = out.len().min(bytes.len() - at);
        out[..len].copy_from_slice(&bytes[at..at+len]);
        Ok(len)
    }
    fn list(&self, n: &Node) -> Result<Vec<HostDirent>, Errno> {
        let i = ino(n)?;
        let mut entries = vec![HostDirent { ino: i, kind: 4, name: b".".to_vec() }, HostDirent { ino: parent(i), kind: 4, name: b"..".to_vec() }];
        if split(i).is_some_and(|(_, part)| part == 0) {
            entries.extend(PID_NAMES.iter().enumerate().skip(1).map(|(ix, &(s, ty))| HostDirent { ino: i + ix as u64, kind: (ty >> 12) as u8, name: s.to_vec() }));
        } else {
            entries.extend(BASE.iter().filter(|&&(id, ..)| id != ROOT && parent(id) == i).map(|&(ino, s, ty)| HostDirent { ino, kind: (ty >> 12) as u8, name: s.to_vec() }));
        }
        if i == ROOT {
            entries.extend(self.processes.keys().map(|&pid| HostDirent { ino: pid_ino(pid), kind: 4, name: pid.to_string().into_bytes() }));
        }
        Ok(entries)
    }
}
