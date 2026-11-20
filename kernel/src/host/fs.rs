use super::{errno, map_error};
use crate::abi::{self, Stat};
use std::ffi::{CStr, CString};
use std::fs::File;
use std::io::Read;
use std::os::fd::{AsRawFd, FromRawFd, IntoRawFd};
use std::os::unix::{ffi::OsStrExt, fs::FileExt};
use std::path::Path;
use std::ptr::NonNull;

pub(crate) struct HostFile(File);

pub(crate) fn open_root(path: &Path) -> Result<HostFile, i32> {
    let path = CString::new(path.as_os_str().as_bytes()).map_err(|_| abi::EINVAL)?;
    // The mount source is trusted CLI input, not a guest path.
    let fd = unsafe { libc::open(path.as_ptr(), libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC) };
    owned(fd)
}

pub(crate) fn open_at(parent: &HostFile, name: &CStr, dir: bool) -> Result<HostFile, i32> {
    let mut flags = libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK;
    if dir {
        flags |= libc::O_DIRECTORY;
    }
    // All guest components are opened under their already opened parent, without following links.
    let fd = unsafe { libc::openat(parent.0.as_raw_fd(), name.as_ptr(), flags) };
    owned(fd)
}

pub(crate) fn search_at(parent: &HostFile, name: &CStr) -> Result<HostFile, i32> {
    // A directory may be searchable without being listable (Android /data).
    #[cfg(any(target_os = "android", target_os = "linux"))]
    const ACCESS: i32 = libc::O_PATH;
    #[cfg(target_os = "macos")]
    const ACCESS: i32 = libc::O_SEARCH;
    let flags = ACCESS | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC;
    owned(unsafe { libc::openat(parent.0.as_raw_fd(), name.as_ptr(), flags) })
}

fn owned(fd: i32) -> Result<HostFile, i32> {
    if fd < 0 {
        Err(errno())
    } else {
        // SAFETY: successful open/dup hands off unique descriptor ownership.
        Ok(HostFile(unsafe { File::from_raw_fd(fd) }))
    }
}

pub(crate) fn read_link_at(parent: &HostFile, name: &CStr) -> Result<Vec<u8>, i32> {
    let mut buf = vec![0; abi::PATH_MAX];
    let n = unsafe {
        libc::readlinkat(parent.0.as_raw_fd(), name.as_ptr(), buf.as_mut_ptr().cast(), buf.len())
    };
    if n < 0 {
        return Err(errno());
    }
    if n as usize == buf.len() {
        return Err(abi::ENAMETOOLONG);
    }
    buf.truncate(n as usize);
    Ok(buf)
}

pub(crate) fn stat_at(parent: &HostFile, name: &CStr) -> Result<Stat, i32> {
    let mut st = std::mem::MaybeUninit::uninit();
    let ret = unsafe {
        libc::fstatat(parent.0.as_raw_fd(), name.as_ptr(), st.as_mut_ptr(), libc::AT_SYMLINK_NOFOLLOW)
    };
    if ret < 0 {
        Err(errno())
    } else {
        Ok(translate_stat(unsafe { st.assume_init() }))
    }
}

pub(super) fn fstat(fd: i32) -> Result<Stat, i32> {
    let mut st = std::mem::MaybeUninit::uninit();
    if unsafe { libc::fstat(fd, st.as_mut_ptr()) } < 0 {
        Err(errno())
    } else {
        Ok(translate_stat(unsafe { st.assume_init() }))
    }
}

impl HostFile {
    pub(crate) fn stat(&self) -> Result<Stat, i32> { fstat(self.0.as_raw_fd()) }

    pub(crate) fn read_at(&self, out: &mut [u8], offset: u64) -> Result<usize, i32> {
        self.0.read_at(out, offset).map_err(map_error)
    }

    pub(crate) fn read_all(&self, limit: u64) -> Result<Vec<u8>, i32> {
        let mut out = Vec::new();
        (&self.0).take(limit + 1).read_to_end(&mut out).map_err(map_error)?;
        if out.len() as u64 > limit { Err(abi::EOVERFLOW) } else { Ok(out) }
    }
}

// libc types differ between Darwin and Android (e.g. dev_t and mode_t).
#[allow(clippy::unnecessary_cast)]
fn translate_stat(st: libc::stat) -> Stat {
    Stat {
        dev: linux_dev(st.st_dev),
        ino: st.st_ino as u64,
        mode: st.st_mode as u32,
        nlink: st.st_nlink as u32,
        // HostFs projects owner/group rather than exposing host credentials.
        uid: 0,
        gid: 0,
        rdev: linux_dev(st.st_rdev),
        size: st.st_size,
        blksize: st.st_blksize as i32,
        blocks: st.st_blocks,
        times: [(st.st_atime, st.st_atime_nsec), (st.st_mtime, st.st_mtime_nsec), (st.st_ctime, st.st_ctime_nsec)],
    }
}

#[cfg(target_os = "macos")]
fn linux_dev(dev: libc::dev_t) -> u64 {
    let raw = dev as u32 as u64;
    let major = raw >> 24;
    let minor = raw & 0xff_ffff;
    (major << 8) | (minor & 0xff) | ((minor & !0xff) << 12)
}

#[cfg(not(target_os = "macos"))]
fn linux_dev(dev: libc::dev_t) -> u64 { dev as u64 }

pub(crate) struct DirStream(NonNull<libc::DIR>);

// SAFETY: the stream uniquely owns this DIR*. Iteration requires &mut self
// and the short-lived libc dirent pointer never leaves next().
unsafe impl Send for DirStream {}

pub(crate) struct HostDirent {
    pub ino: u64,
    pub kind: u8,
    pub name: Vec<u8>,
}

impl DirStream {
    pub(crate) fn new(file: &HostFile) -> Result<Self, i32> {
        let fd = unsafe { libc::fcntl(file.0.as_raw_fd(), libc::F_DUPFD_CLOEXEC, 0) };
        let dup = owned(fd)?;
        // fdopendir transfers fd ownership on success only.
        let dir = NonNull::new(unsafe { libc::fdopendir(fd) }).ok_or_else(errno)?;
        let _ = dup.0.into_raw_fd();
        Ok(Self(dir))
    }

    pub(crate) fn next(&mut self) -> Result<Option<HostDirent>, i32> {
        // readdir returns NULL for both end of stream and error.
        let entry = unsafe {
            let errno = errno_addr();
            *errno = 0;
            let p = libc::readdir(self.0.as_ptr());
            if p.is_null() {
                return if *errno == 0 { Ok(None) } else { Err(super::errno()) };
            }
            &*p
        };
        Ok(Some(HostDirent {
            ino: entry.d_ino,
            kind: entry.d_type,
            name: unsafe { CStr::from_ptr(entry.d_name.as_ptr()) }.to_bytes().to_vec(),
        }))
    }
}

impl Drop for DirStream {
    fn drop(&mut self) {
        // SAFETY: this DIR* is unique and owns its directory fd.
        unsafe { libc::closedir(self.0.as_ptr()) };
    }
}

#[cfg(target_os = "macos")]
unsafe fn errno_addr() -> *mut libc::c_int { unsafe { libc::__error() } }
#[cfg(target_os = "android")]
unsafe fn errno_addr() -> *mut libc::c_int { unsafe { libc::__errno() } }
#[cfg(target_os = "linux")]
unsafe fn errno_addr() -> *mut libc::c_int { unsafe { libc::__errno_location() } }
