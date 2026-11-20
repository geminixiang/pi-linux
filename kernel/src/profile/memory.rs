//! Opt-in event log for code arenas (including idle caches) and guest frames.
use std::ffi::c_void;
use std::fs::File;
use std::io::{BufWriter, Write};
use std::sync::{Arc, Mutex};

use crate::xl::Cache;

pub(crate) struct MemoryTrace(Mutex<BufWriter<File>>);

impl MemoryTrace {
    pub(crate) fn start() -> std::io::Result<Option<Arc<Self>>> {
        let Some(path) = std::env::var_os("PL_MEMORY_PROFILE") else { return Ok(None); };
        Ok(Some(Arc::new(Self(Mutex::new(BufWriter::new(File::create(path)?))))))
    }

    pub(crate) fn record(&self, args: std::fmt::Arguments<'_>) {
        let _ = writeln!(self.0.lock().unwrap(), "{args}");
    }

    pub(crate) fn finish(&self, pool_bytes: usize) -> std::io::Result<()> {
        let mut out = self.0.lock().unwrap();
        writeln!(out, "pool\t{pool_bytes}")?;
        out.flush()
    }
}

// CacheOwner keeps the Arc (and hence this pointer) alive through xl_cache_free.
pub(crate) extern "C" fn arena(ctx: *const c_void, cache: *const Cache, bytes: usize, slots: usize, metadata: usize) {
    let trace = unsafe { &*ctx.cast::<MemoryTrace>() };
    trace.record(format_args!("use\t{cache:p}\t{bytes}\t{slots}\t{metadata}"));
}
