//! Linux AArch64 ABI (not the ABI of the host libc).
mod syscalls;
pub(crate) use syscalls::*;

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
