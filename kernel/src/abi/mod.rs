//! Linux AArch64 ABI (not the ABI of the host libc).
pub(crate) const EPERM: i32 = 1;
pub(crate) const ENOENT: i32 = 2;
pub(crate) const EINTR: i32 = 4;
pub(crate) const EIO: i32 = 5;
pub(crate) const ENXIO: i32 = 6;
pub(crate) const E2BIG: i32 = 7;
pub(crate) const ENOEXEC: i32 = 8;
pub(crate) const EBADF: i32 = 9;
pub(crate) const ECHILD: i32 = 10;
pub(crate) const EAGAIN: i32 = 11;
pub(crate) const ENOMEM: i32 = 12;
pub(crate) const EACCES: i32 = 13;
pub(crate) const EFAULT: i32 = 14;
pub(crate) const EBUSY: i32 = 16;
pub(crate) const EEXIST: i32 = 17;
pub(crate) const EXDEV: i32 = 18;
pub(crate) const ENOTDIR: i32 = 20;
pub(crate) const EISDIR: i32 = 21;
pub(crate) const EINVAL: i32 = 22;
pub(crate) const EDOM: i32 = 33;
pub(crate) const ENFILE: i32 = 23;
pub(crate) const EMFILE: i32 = 24;
pub(crate) const EFBIG: i32 = 27;
pub(crate) const ENOTTY: i32 = 25;
pub(crate) const ENOSPC: i32 = 28;
pub(crate) const ESPIPE: i32 = 29;
pub(crate) const EROFS: i32 = 30;
pub(crate) const EMLINK: i32 = 31;
pub(crate) const EPIPE: i32 = 32;
pub(crate) const ERANGE: i32 = 34;
pub(crate) const ENAMETOOLONG: i32 = 36;
pub(crate) const ENOSYS: i32 = 38;
pub(crate) const ENOTEMPTY: i32 = 39;
pub(crate) const ELOOP: i32 = 40;
pub(crate) const EOVERFLOW: i32 = 75;

pub(crate) const ENOTSOCK: i32 = 88;
pub(crate) const EDESTADDRREQ: i32 = 89;
pub(crate) const EMSGSIZE: i32 = 90;
pub(crate) const EPROTOTYPE: i32 = 91;
pub(crate) const ENOPROTOOPT: i32 = 92;
pub(crate) const EPROTONOSUPPORT: i32 = 93;
pub(crate) const ESOCKTNOSUPPORT: i32 = 94;
pub(crate) const EAFNOSUPPORT: i32 = 97;
pub(crate) const EADDRINUSE: i32 = 98;
pub(crate) const EADDRNOTAVAIL: i32 = 99;
pub(crate) const ENETDOWN: i32 = 100;
pub(crate) const ENETUNREACH: i32 = 101;
pub(crate) const ENETRESET: i32 = 102;
pub(crate) const ECONNABORTED: i32 = 103;
pub(crate) const ECONNRESET: i32 = 104;
pub(crate) const ENOBUFS: i32 = 105;
pub(crate) const EISCONN: i32 = 106;
pub(crate) const ENOTCONN: i32 = 107;
pub(crate) const ECONNREFUSED: i32 = 111;
pub(crate) const EHOSTUNREACH: i32 = 113;
pub(crate) const EALREADY: i32 = 114;
pub(crate) const EINPROGRESS: i32 = 115;
#[cfg(feature = "xlat")]
pub(crate) const ESRCH: i32 = 3;
#[cfg(feature = "xlat")]
pub(crate) const ETIMEDOUT: i32 = 110;
pub(crate) const ENOTSUP: i32 = 95;

pub(crate) const GETCWD: u64 = 17;
pub(crate) const DUP: u64 = 23;
pub(crate) const DUP3: u64 = 24;
pub(crate) const FCNTL: u64 = 25;
pub(crate) const IOCTL: u64 = 29;
pub(crate) const FLOCK: u64 = 32;
pub(crate) const MKNODAT: u64 = 33;
pub(crate) const MKDIRAT: u64 = 34;
pub(crate) const UNLINKAT: u64 = 35;
pub(crate) const SYMLINKAT: u64 = 36;
pub(crate) const LINKAT: u64 = 37;
pub(crate) const RENAMEAT: u64 = 38;
pub(crate) const STATFS: u64 = 43;
pub(crate) const FSTATFS: u64 = 44;
pub(crate) const TRUNCATE: u64 = 45;
pub(crate) const FTRUNCATE: u64 = 46;
pub(crate) const FALLOCATE: u64 = 47;
pub(crate) const FACCESSAT: u64 = 48;
pub(crate) const CHDIR: u64 = 49;
pub(crate) const FCHDIR: u64 = 50;
pub(crate) const FCHMOD: u64 = 52;
pub(crate) const FCHMODAT: u64 = 53;
pub(crate) const FCHMODAT2: u64 = 452;
pub(crate) const FCHOWNAT: u64 = 54;
pub(crate) const FCHOWN: u64 = 55;
pub(crate) const OPENAT: u64 = 56;
pub(crate) const CLOSE: u64 = 57;
pub(crate) const PIPE2: u64 = 59;
pub(crate) const GETDENTS64: u64 = 61;
pub(crate) const LSEEK: u64 = 62;
pub(crate) const SYS_READ: u64 = 63;
pub(crate) const SYS_WRITE: u64 = 64;
pub(crate) const READV: u64 = 65;
pub(crate) const WRITEV: u64 = 66;
pub(crate) const PREAD64: u64 = 67;
pub(crate) const PWRITE64: u64 = 68;
pub(crate) const SENDFILE: u64 = 71;
pub(crate) const SPLICE: u64 = 76;
pub(crate) const COPY_FILE_RANGE: u64 = 285;
pub(crate) const SETXATTR: u64 = 5;
pub(crate) const FREMOVEXATTR: u64 = 16;
pub(crate) const PSELECT6: u64 = 72;
pub(crate) const PPOLL: u64 = 73;
pub(crate) const READLINKAT: u64 = 78;
pub(crate) const NEWFSTATAT: u64 = 79;
pub(crate) const MSYNC: u64 = 227;
pub(crate) const STATX: u64 = 291;
pub(crate) const FSTAT: u64 = 80;
pub(crate) const SYNC: u64 = 81;
pub(crate) const FSYNC: u64 = 82;
pub(crate) const FDATASYNC: u64 = 83;
pub(crate) const UTIMENSAT: u64 = 88;
pub(crate) const EXIT: u64 = 93;
pub(crate) const EXIT_GROUP: u64 = 94;
pub(crate) const SET_TID_ADDRESS: u64 = 96;
pub(crate) const FUTEX: u64 = 98;
pub(crate) const GETTID: u64 = 178;
pub(crate) const PRCTL: u64 = 167;
pub(crate) const SCHED_SETAFFINITY: u64 = 122;
pub(crate) const SCHED_GETSCHEDULER: u64 = 120;
pub(crate) const SCHED_GETPARAM: u64 = 121;
pub(crate) const SCHED_GETAFFINITY: u64 = 123;
pub(crate) const MEMBARRIER: u64 = 283;
pub(crate) const EVENTFD2: u64 = 19;
pub(crate) const EPOLL_CREATE1: u64 = 20;
pub(crate) const EPOLL_CTL: u64 = 21;
pub(crate) const EPOLL_PWAIT: u64 = 22;
pub(crate) const EPOLL_PWAIT2: u64 = 441;
pub(crate) const TIMERFD_CREATE: u64 = 85;
pub(crate) const TIMERFD_SETTIME: u64 = 86;
pub(crate) const TIMERFD_GETTIME: u64 = 87;
pub(crate) const GETITIMER: u64 = 102;
pub(crate) const SETITIMER: u64 = 103;
pub(crate) const GETRLIMIT: u64 = 163;
pub(crate) const SETRLIMIT: u64 = 164;
pub(crate) const PRLIMIT64: u64 = 261;
pub(crate) const NANOSLEEP: u64 = 101;
pub(crate) const CLOCK_GETTIME: u64 = 113;
pub(crate) const CLOCK_GETRES: u64 = 114;
pub(crate) const CLOCK_NANOSLEEP: u64 = 115;
pub(crate) const KILL: u64 = 129;
pub(crate) const TKILL: u64 = 130;
pub(crate) const TGKILL: u64 = 131;
pub(crate) const SIGALTSTACK: u64 = 132;
pub(crate) const RT_SIGSUSPEND: u64 = 133;
pub(crate) const RT_SIGTIMEDWAIT: u64 = 137;
pub(crate) const RT_SIGACTION: u64 = 134;
pub(crate) const RT_SIGPROCMASK: u64 = 135;
pub(crate) const RT_SIGRETURN: u64 = 139;
pub(crate) const SETPRIORITY: u64 = 140;
pub(crate) const GETPRIORITY: u64 = 141;
pub(crate) const SETREGID: u64 = 143;
pub(crate) const SETGID: u64 = 144;
pub(crate) const SETREUID: u64 = 145;
pub(crate) const SETUID: u64 = 146;
pub(crate) const SETRESUID: u64 = 147;
pub(crate) const GETRESUID: u64 = 148;
pub(crate) const SETRESGID: u64 = 149;
pub(crate) const GETRESGID: u64 = 150;
pub(crate) const SETPGID: u64 = 154;
pub(crate) const GETPGID: u64 = 155;
pub(crate) const GETSID: u64 = 156;
pub(crate) const SETSID: u64 = 157;
pub(crate) const GETGROUPS: u64 = 158;
pub(crate) const SETGROUPS: u64 = 159;
pub(crate) const UNAME: u64 = 160;
pub(crate) const SYSINFO: u64 = 179;
pub(crate) const UMASK: u64 = 166;
pub(crate) const GETTIMEOFDAY: u64 = 169;
pub(crate) const TIMES: u64 = 153;
pub(crate) const GETRUSAGE: u64 = 165;
pub(crate) const PIDFD_OPEN: u64 = 434;
pub(crate) const CLOCK_SETTIME: u64 = 112;
pub(crate) const GETPID: u64 = 172;
pub(crate) const GETPPID: u64 = 173;
pub(crate) const GETUID: u64 = 174;
pub(crate) const GETEUID: u64 = 175;
pub(crate) const GETGID: u64 = 176;
pub(crate) const GETEGID: u64 = 177;
pub(crate) const SOCKET: u64 = 198;
pub(crate) const SOCKETPAIR: u64 = 199;
pub(crate) const BIND: u64 = 200;
pub(crate) const LISTEN: u64 = 201;
pub(crate) const ACCEPT: u64 = 202;
pub(crate) const CONNECT: u64 = 203;
pub(crate) const GETSOCKNAME: u64 = 204;
pub(crate) const GETPEERNAME: u64 = 205;
pub(crate) const SENDTO: u64 = 206;
pub(crate) const SENDMSG: u64 = 211;
pub(crate) const RECVFROM: u64 = 207;
pub(crate) const SETSOCKOPT: u64 = 208;
pub(crate) const GETSOCKOPT: u64 = 209;
pub(crate) const SHUTDOWN: u64 = 210;
pub(crate) const RECVMSG: u64 = 212;
pub(crate) const ACCEPT4: u64 = 242;
pub(crate) const BRK: u64 = 214;
pub(crate) const MUNMAP: u64 = 215;
pub(crate) const MREMAP: u64 = 216;
pub(crate) const CLONE: u64 = 220;
pub(crate) const EXECVE: u64 = 221;
pub(crate) const MMAP: u64 = 222;
pub(crate) const MPROTECT: u64 = 226;
pub(crate) const MADVISE: u64 = 233;
pub(crate) const WAIT4: u64 = 260;
pub(crate) const WAITID: u64 = 95;
pub(crate) const RENAMEAT2: u64 = 276;
pub(crate) const GETRANDOM: u64 = 278;
pub(crate) const SCHED_YIELD: u64 = 124;
pub(crate) const MEMFD_CREATE: u64 = 279;
pub(crate) const FACCESSAT2: u64 = 439;

pub(crate) const AT_FDCWD: i32 = -100;
pub(crate) const AT_SYMLINK_NOFOLLOW: u32 = 0x100;
pub(crate) const AT_REMOVEDIR: u32 = 0x200;
pub(crate) const AT_SYMLINK_FOLLOW: u32 = 0x400;
pub(crate) const AT_EMPTY_PATH: u32 = 0x1000;
/// No automounts here, so it changes nothing; musl's statx fallback passes it.
pub(crate) const AT_NO_AUTOMOUNT: u32 = 0x800;
/// AT_STATX_FORCE_SYNC and AT_STATX_DONT_SYNC: every stat here is local and current.
pub(crate) const AT_STATX_SYNC_TYPE: u32 = 0x6000;
pub(crate) const O_RDONLY: u32 = 0;
pub(crate) const O_WRONLY: u32 = 1;
pub(crate) const O_RDWR: u32 = 2;
pub(crate) const O_ACCMODE: u32 = 3;
pub(crate) const O_CREAT: u32 = 0o100;
pub(crate) const O_EXCL: u32 = 0o200;
pub(crate) const O_NOCTTY: u32 = 0o400;
pub(crate) const O_TRUNC: u32 = 0o1000;
pub(crate) const O_APPEND: u32 = 0o2000;
pub(crate) const O_DIRECTORY: u32 = 0o40000;
pub(crate) const O_NOFOLLOW: u32 = 0o100000;
pub(crate) const O_LARGEFILE: u32 = 0o400000;
pub(crate) const O_CLOEXEC: u32 = 0o2000000;
pub(crate) const O_NONBLOCK: u32 = 0o4000;
pub(crate) const O_PATH: u32 = 0o10000000;
pub(crate) const FD_CLOEXEC: u32 = 1;
pub(crate) const F_GETFD: u32 = 1;
pub(crate) const F_SETFD: u32 = 2;
pub(crate) const F_GETFL: u32 = 3;
pub(crate) const F_SETFL: u32 = 4;
pub(crate) const F_GETLK: u32 = 5;
pub(crate) const F_SETLK: u32 = 6;
pub(crate) const F_SETLKW: u32 = 7;
pub(crate) const F_DUPFD_CLOEXEC: u32 = 1030;
pub(crate) const F_SETPIPE_SZ: u32 = 1031;
pub(crate) const F_GETPIPE_SZ: u32 = 1032;
pub(crate) const TIOCGWINSZ: u32 = 0x5413;
pub(crate) const FIONBIO: u32 = 0x5421;
pub(crate) const FIONCLEX: u32 = 0x5450;
pub(crate) const FIOCLEX: u32 = 0x5451;
pub(crate) const MAP_SHARED: u32 = 0x01;
pub(crate) const MAP_PRIVATE: u32 = 0x02;
pub(crate) const MAP_FIXED: u32 = 0x10;
pub(crate) const MAP_ANONYMOUS: u32 = 0x20;
pub(crate) const MAP_NORESERVE: u32 = 0x4000;
pub(crate) const PATH_MAX: usize = 4096;

#[derive(Clone, Copy, Default)]
pub(crate) struct Stat {
    pub dev: u64,
    pub ino: u64,
    pub mode: u32,
    pub nlink: u32,
    pub uid: u32,
    pub gid: u32,
    pub rdev: u64,
    pub size: i64,
    pub blksize: i32,
    pub blocks: i64,
    pub times: [(i64, i64); 3],
}

impl Stat {
    pub(crate) fn encode(self) -> [u8; 128] {
        let mut out = [0; 128];
        macro_rules! put {
            ($off:expr, $x:expr) => {{
                let b = $x.to_le_bytes();
                out[$off..$off + b.len()].copy_from_slice(&b);
            }};
        }
        put!(0, self.dev);
        put!(8, self.ino);
        put!(16, self.mode);
        put!(20, self.nlink);
        put!(24, self.uid);
        put!(28, self.gid);
        put!(32, self.rdev);
        put!(48, self.size);
        put!(56, self.blksize);
        put!(64, self.blocks);
        for (i, (sec, ns)) in self.times.into_iter().enumerate() {
            let off = 72 + 16 * i;
            put!(off, sec);
            put!(off + 8, ns);
        }
        out
    }

    /// struct statx with the basic fields (STATX_BASIC_STATS); no birth time
    /// or attributes are known, so their mask bits stay clear.
    pub(crate) fn encode_statx(self) -> [u8; 256] {
        let mut out = [0; 256];
        macro_rules! put {
            ($off:expr, $x:expr) => {{
                let b = $x.to_le_bytes();
                out[$off..$off + b.len()].copy_from_slice(&b);
            }};
        }
        put!(0, 0x7ffu32);
        put!(4, self.blksize as u32);
        put!(16, self.nlink);
        put!(20, self.uid);
        put!(24, self.gid);
        put!(28, self.mode as u16);
        put!(32, self.ino);
        put!(40, self.size as u64);
        put!(48, self.blocks as u64);
        // atime, mtime and ctime; btime at 80 stays zero.
        for ((sec, ns), off) in self.times.into_iter().zip([64, 112, 96]) {
            put!(off, sec);
            put!(off + 8, ns as u32);
        }
        let split = |dev: u64| (((dev >> 8) & 0xfff) as u32 | ((dev >> 32) as u32 & !0xfff), (dev & 0xff) as u32 | ((dev >> 12) as u32 & !0xff));
        let (major, minor) = split(self.rdev);
        put!(128, major);
        put!(132, minor);
        let (major, minor) = split(self.dev);
        put!(136, major);
        put!(140, minor);
        out
    }
}

pub(crate) fn push_dirent(out: &mut Vec<u8>, ino: u64, next: u64, kind: u8, name: &[u8]) {
    let start = out.len();
    let len = dirent_len(name);
    out.extend_from_slice(&ino.to_le_bytes());
    out.extend_from_slice(&next.to_le_bytes());
    out.extend_from_slice(&(len as u16).to_le_bytes());
    out.push(kind);
    out.extend_from_slice(name);
    out.resize(start + len, 0);
}

pub(crate) fn dirent_len(name: &[u8]) -> usize {
    (20 + name.len()).next_multiple_of(8)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn linux_aarch64_offsets_and_alignment() {
        let stat = Stat { mode: 0o100644, size: 42, times: [(1, 2), (3, 4), (5, 6)], ..Stat::default() }.encode();
        assert_eq!(stat[16..20], 0o100644u32.to_le_bytes());
        assert_eq!(stat[48..56], 42i64.to_le_bytes());
        assert_eq!(stat[96..104], 4i64.to_le_bytes());
        assert_eq!(stat[24..32], [0; 8]);
        let mut buf = Vec::new();
        push_dirent(&mut buf, 1, 2, 4, b"foo");
        push_dirent(&mut buf, 2, 3, 8, b"foobar");
        assert_eq!(buf.len(), 56);
        assert_eq!(&buf[16..24], b"\x18\0\x04foo\0\0");
        assert_eq!(&buf[40..49], b" \0\x08foobar");
    }
}
