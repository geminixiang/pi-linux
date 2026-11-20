//! Counted translator runs are separate from wall sampling: counting every
//! indirect probe changes the emitted code, and collecting bytes costs time.
use crate::{mm::Mm, xl};
use std::ffi::c_void;
use std::fs::File;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::{self, BufWriter, Write};
use std::sync::Mutex;

struct Output { writer: BufWriter<File>, error: Option<io::Error> }

impl Output {
    fn record(&mut self, row: std::fmt::Arguments<'_>) {
        if self.error.is_none() { self.error = writeln!(self.writer, "{row}").err(); }
    }
}

pub(crate) struct Trace(Mutex<Output>);

impl Trace {
    pub(crate) fn start() -> io::Result<Option<Self>> {
        let Some(path) = std::env::var_os("PL_XLAT_PROFILE") else { return Ok(None); };
        let mut out = BufWriter::new(File::create(path)?);
        writeln!(out, "# block\tpid\tfile_id\toffset_or_va\tguest_hash\tns")?;
        writeln!(out, "# counts\tpid\tlookups\tmisses\trecheck_hits\tdirect_exits\tindirect_probes\tindirect_misses\tindirect_full_exits")?;
        Ok(Some(Self(Mutex::new(Output { writer: out, error: None }))))
    }

    pub(crate) fn finish(&self) -> io::Result<()> {
        let mut out = self.0.lock().unwrap();
        out.error.take().map_or_else(|| out.writer.flush(), Err)
    }

    pub(crate) fn worker(&self, pid: u32) -> Worker<'_> {
        Worker { trace: self, pid, counts: xl::Counts::default(), blocks: Vec::new() }
    }
}

struct Block { pc: u64, hash: u64, ns: u64 }

pub(crate) struct Worker<'a> {
    trace: &'a Trace,
    pid: u32,
    counts: xl::Counts,
    blocks: Vec<Block>,
}

extern "C" fn published(ctx: *mut c_void, pc: u64, bytes: *const u8, len: usize, ns: u64) {
    // xl_run_counted calls back synchronously after publication, with the
    // caller still holding its lease and the guest bytes still protected.
    let data = unsafe { std::slice::from_raw_parts(bytes, len) };
    let mut hasher = DefaultHasher::new();
    data.hash(&mut hasher);
    unsafe { &mut *ctx.cast::<Vec<Block>>() }.push(Block { pc, hash: hasher.finish(), ns });
}

impl Worker<'_> {
    pub(crate) unsafe fn run(&mut self, cpu: *mut xl::Cpu) -> i32 {
        unsafe { xl::xl_run_counted(cpu, &mut self.counts, published, std::ptr::from_mut(&mut self.blocks).cast()) }
    }

    pub(crate) fn attribute(&mut self, mm: &Mm) {
        if self.blocks.is_empty() { return; }
        let mut out = self.trace.0.lock().unwrap();
        let pid = self.pid;
        // Under the kernel lock, before dropping the run lease: the VMA that
        // supplied the bytes can't have been replaced while xl_run was inside.
        for Block { pc, hash, ns } in self.blocks.drain(..) {
            if let Some((file, offset)) = mm.code_file_location(pc) {
                out.record(format_args!("block\t{pid}\t{file:?}\t{offset:x}\t{hash:016x}\t{ns}"));
            } else {
                out.record(format_args!("block\t{pid}\t-\t{pc:x}\t{hash:016x}\t{ns}"));
            }
        }
    }
}

impl Drop for Worker<'_> {
    fn drop(&mut self) {
        let xl::Counts { lookups, misses, recheck_hits, direct_exits, indirect_probes, indirect_misses, indirect_full_exits } = self.counts;
        self.trace.0.lock().unwrap().record(format_args!("counts\t{}\t{lookups}\t{misses}\t{recheck_hits}\t{direct_exits}\t{indirect_probes}\t{indirect_misses}\t{indirect_full_exits}", self.pid));
    }
}
