use std::fs::File;
use std::io::{self, Read};
use std::ptr::NonNull;

/// A single demand-zero reservation, aligned to the host page size.
pub(crate) struct Mapping {
    pub(crate) base: NonNull<u8>,
    pub(crate) len: usize,
}

impl Mapping {
    pub(crate) fn new(len: usize) -> io::Result<Self> {
        // SAFETY: an anonymous mapping at an address the host chooses replaces nothing.
        let base = unsafe {
            libc::mmap(
                std::ptr::null_mut(), len, libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_PRIVATE | libc::MAP_ANON | libc::MAP_NORESERVE, -1, 0,
            )
        };
        if base == libc::MAP_FAILED {
            return Err(io::Error::last_os_error());
        }
        if let Some(base) = NonNull::new(base.cast()) {
            Ok(Self { base, len })
        } else {
            // SAFETY: the mapping was just made and nothing has its address.
            unsafe { libc::munmap(base, len) };
            Err(io::Error::other("host mmap returned a null address"))
        }
    }
}

impl Drop for Mapping {
    fn drop(&mut self) {
        // SAFETY: the mapping is this value's own. Its one owner, mm::pt::FramePool, is
        // shared by Arc with every page table and OwnedPage that hands out frame addresses,
        // so none of them is left when it drops.
        unsafe { libc::munmap(self.base.as_ptr().cast(), self.len) };
    }
}

pub(crate) fn random_bytes(buf: &mut [u8]) -> io::Result<()> {
    File::open("/dev/urandom")?.read_exact(buf)
}

#[cfg(any(target_os = "android", target_os = "linux"))]
pub(crate) fn mem_total() -> Option<u64> {
    let input = std::fs::read_to_string("/proc/meminfo").ok()?;
    let line = input.lines().find_map(|l| l.strip_prefix("MemTotal:"))?;
    line.split_whitespace().next()?.parse::<u64>().ok()?.checked_mul(1024)
}

#[cfg(target_os = "macos")]
pub(crate) fn mem_total() -> Option<u64> {
    let mut bytes = 0u64;
    let mut n = std::mem::size_of_val(&bytes);
    // SAFETY: sysctl copies at most n bytes to the aligned output buffer.
    let rc = unsafe { libc::sysctlbyname(c"hw.memsize".as_ptr(), (&mut bytes as *mut u64).cast(),
        &mut n, std::ptr::null_mut(), 0) };
    (rc == 0 && n == std::mem::size_of_val(&bytes)).then_some(bytes)
}
