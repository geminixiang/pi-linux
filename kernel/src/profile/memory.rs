//! Opt-in event log for code arenas (including idle caches) and guest frames.
use std::ffi::c_void;
use std::fs::File;
use std::io::{BufWriter, Write};
use std::sync::{Arc, Mutex};

use crate::{mm::LiveStats, xl::Cache};

pub(crate) struct MemoryTrace {
    out: Mutex<BufWriter<File>>,
    events: bool,
}

impl MemoryTrace {
    pub(crate) fn start() -> std::io::Result<Option<Arc<Self>>> {
        let Some(path) = std::env::var_os("PL_MEMORY_PROFILE") else { return Ok(None); };
        let events = std::env::var_os("PL_MEMORY_PROFILE_SUMMARY").is_none();
        Ok(Some(Arc::new(Self { out: Mutex::new(BufWriter::new(File::create(path)?)), events })))
    }

    pub(crate) fn records_events(&self) -> bool { self.events }

    pub(crate) fn record(&self, args: std::fmt::Arguments<'_>) {
        if self.events { let _ = writeln!(self.out.lock().unwrap(), "{args}"); }
    }

    pub(crate) fn finish(&self, pool_bytes: usize, live: LiveStats) -> std::io::Result<()> {
        let mut out = self.out.lock().unwrap();
        writeln!(out, "live_mapped_peak\t{}", live.mapped_peak)?;
        writeln!(out, "live_store_mapped_peak\t{}", live.store_mapped_peak)?;
        writeln!(out, "live_tmp_mapped_peak\t{}", live.tmp_mapped_peak)?;
        writeln!(out, "live_store_cached_peak\t{}", live.store_cached_peak)?;
        writeln!(out, "live_store_fills\t{}", live.store_fills)?;
        writeln!(out, "live_tmp_hole_fills\t{}", live.tmp_hole_fills)?;
        writeln!(out, "live_store_bytes_published\t{}", live.store_bytes_published)?;
        writeln!(out, "pool\t{pool_bytes}")?;
        out.flush()
    }
}

// CacheOwner keeps the Arc (and hence this pointer) alive through xl_cache_free.
pub(crate) extern "C" fn arena(ctx: *const c_void, cache: *const Cache, bytes: usize, slots: usize, metadata: usize) {
    // SAFETY: `ctx` is the MemoryTrace that CacheOwner::watch registered, alive as said above.
    let trace = unsafe { &*ctx.cast::<MemoryTrace>() };
    trace.record(format_args!("use\t{cache:p}\t{bytes}\t{slots}\t{metadata}"));
}
