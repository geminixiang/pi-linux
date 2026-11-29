//! Host clocks used by both the syscall fallback and the guest vvar writer.
use std::time::Duration;
use crate::abi::{Errno, EINVAL};

// Darwin has no coarse clock IDs. Quantize timestamps there; the vvar
// publisher updates at this cadence and the syscall uses the same resolution.
#[cfg(target_os = "macos")]
pub(crate) const COARSE_NS: u64 = 10_000_000;

pub(crate) fn read(clock: u64, resolution: bool) -> Result<Duration, Errno> {
    let id = match clock {
        0 => libc::CLOCK_REALTIME,
        #[cfg(target_os = "macos")]
        1 | 6 => libc::CLOCK_UPTIME_RAW, // Linux monotonic excludes sleep
        #[cfg(not(target_os = "macos"))]
        1 => libc::CLOCK_MONOTONIC,
        4 => libc::CLOCK_MONOTONIC,
        2 => libc::CLOCK_PROCESS_CPUTIME_ID,
        3 => libc::CLOCK_THREAD_CPUTIME_ID,
        #[cfg(target_os = "macos")]
        5 => libc::CLOCK_REALTIME,
        #[cfg(target_os = "macos")]
        7 => libc::CLOCK_MONOTONIC, // Darwin monotonic includes sleep
        #[cfg(not(target_os = "macos"))]
        5 => libc::CLOCK_REALTIME_COARSE,
        #[cfg(not(target_os = "macos"))]
        6 => libc::CLOCK_MONOTONIC_COARSE,
        #[cfg(not(target_os = "macos"))]
        7 => libc::CLOCK_BOOTTIME,
        _ => return Err(EINVAL),
    };
    let call = if resolution { libc::clock_getres } else { libc::clock_gettime };
    let mut ts = std::mem::MaybeUninit::<libc::timespec>::uninit();
    // SAFETY: the pointer is to a timespec of this frame, which both calls only write.
    if unsafe { call(id, ts.as_mut_ptr()) } != 0 { return Err(EINVAL); }
    // SAFETY: the call returned 0, so it filled in the timespec.
    let ts = unsafe { ts.assume_init() };
    if ts.tv_sec < 0 || !(0..1_000_000_000).contains(&ts.tv_nsec) { return Err(EINVAL); }
    #[cfg(target_os = "macos")]
    if matches!(clock, 5 | 6) {
        if resolution { return Ok(Duration::from_nanos(COARSE_NS)); }
        return Ok(Duration::new(ts.tv_sec as u64, (ts.tv_nsec as u64 / COARSE_NS * COARSE_NS) as u32));
    }
    Ok(Duration::new(ts.tv_sec as u64, ts.tv_nsec as u32))
}
