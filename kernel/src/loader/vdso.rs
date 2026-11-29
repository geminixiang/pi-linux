//! Instance-wide vvar clock calibration. Guest code never writes this frame.
use crate::abi::Errno;
use crate::{host::clock, mm::{LiveFile, Mm, OwnedPage}};
use std::sync::{Arc, atomic::{AtomicU64, Ordering::{Relaxed, Release}, fence}};
use std::time::Duration;

pub(super) const ELF: &[u8] = include_bytes!("../../../build/linux-vdso.so.1");
pub(crate) const REFRESH: Duration = Duration::from_millis(10);
const IDS: [u64; 5] = [0, 1, 7, 5, 6];

pub(crate) struct Vdso {
    pub(crate) mapping: Arc<LiveFile>,
    frame: OwnedPage,
    hz: u64,
    seq: u64,
    anchor: u64,
    mono_boot: [u64; 2],
}

fn counter() -> u64 {
    let ticks: u64;
    // SAFETY: reads the virtual counter into a register and touches no memory or flags. EL0
    // may read it on the hosts the vDSO is used on (build/counter-android checks a new one).
    unsafe { std::arch::asm!("isb", "mrs {0}, cntvct_el0", out(reg) ticks, options(nostack, preserves_flags)); }
    ticks
}

fn nanos(time: Duration) -> Option<u64> { time.as_nanos().try_into().ok() }

impl Vdso {
    pub(crate) fn new(mm: &Mm) -> Result<Option<Self>, Errno> {
        // A host must pass the native counter probe (tests/counter-native.c)
        // before it is added here. macOS: Apple M4. Android: the S24, both app
        // processes, each core they may use (docs/results.md); other Linux: not yet.
        let tested = cfg!(any(target_os = "macos", target_os = "android"));
        if !tested || std::env::var_os("PL_DISABLE_VDSO").is_some() { return Ok(None); }
        let hz: u64;
        // SAFETY: as in `counter`, for the counter's frequency.
        unsafe { std::arch::asm!("mrs {0}, cntfrq_el0", out(reg) hz, options(nostack, preserves_flags)); }
        if !(1_000_000..=8_000_000_000).contains(&hz) { return Err(crate::abi::ENOTSUP); }
        let (mapping, frame) = mm.new_vvar()?;
        let mut this = Self { mapping, frame, hz, seq: 0, anchor: 0, mono_boot: [0; 2] };
        for (i, id) in IDS.into_iter().enumerate() {
            this.word(8 + i).store(clock::read(id, true).ok().and_then(nanos).unwrap_or(0), Relaxed);
        }
        this.refresh();
        Ok(Some(this))
    }

    pub(crate) fn frame(&self) -> &OwnedPage { &self.frame }

    fn word(&self, i: usize) -> &AtomicU64 {
        // The frame is aligned, zeroed, and held by the writer and the
        // read-only mappings. All shared words are naturally aligned atomics.
        let words = self.frame.vvar_address() as *const AtomicU64;
        // SAFETY: as just said; `i` is below the page's 512 words at every call site, and
        // self.frame keeps the page while the reference (tied to &self) lives.
        unsafe { &*words.add(i) }
    }

    pub(crate) fn refresh(&mut self) {
        let before = counter();
        let sample = IDS.map(|id| clock::read(id, false).ok().and_then(nanos));
        let elapsed = counter().wrapping_sub(before);
        // Reject a sample interrupted by a host stall or VM scheduling.
        if elapsed > self.hz / 10_000 { return; }
        let [Some(real), Some(mono), Some(boot), Some(real_coarse), Some(mono_coarse)] = sample else { return; };
        let anchor = before.wrapping_add(elapsed / 2);
        let delta = anchor.wrapping_sub(self.anchor);
        let mut mono_boot = [mono, boot];
        if self.seq != 0 && delta <= self.hz / 8 {
            // Back-to-back samples jitter by a few microseconds. Do not let
            // a fresh calibration step either non-wall clock backward.
            let ns = delta * 1_000_000_000 / self.hz;
            for (v, previous) in mono_boot.iter_mut().zip(self.mono_boot) { *v = (*v).max(previous + ns); }
        }
        self.anchor = anchor;
        self.mono_boot = mono_boot;
        let values = [anchor, self.hz, real, mono_boot[0], mono_boot[1], real_coarse, mono_coarse];
        self.word(0).store(self.seq.wrapping_add(1), Relaxed);
        fence(Release); // the odd marker must become visible before the fields
        for (i, value) in values.into_iter().enumerate() { self.word(i + 1).store(value, Relaxed); }
        self.seq = self.seq.wrapping_add(2);
        self.word(0).store(self.seq, Release);
    }
}
