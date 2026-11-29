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
        writeln!(out, "# mmu\tpid\trefills\tsplits\tsplit_commits\tatomics\tstxr\tfaults")?;
        Ok(Some(Self(Mutex::new(Output { writer: out, error: None }))))
    }

    pub(crate) fn finish(&self) -> io::Result<()> {
        let mut out = self.0.lock().unwrap();
        if tags(true) == Some(true) { mix(&mut out); }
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
    if ctx.is_null() { return; }
    // xl_run_counted calls back synchronously after publication, with the
    // caller still holding its lease and the guest bytes still protected.
    // SAFETY: as just said: `bytes` is `len` bytes of guest code that cannot change during the call.
    let data = unsafe { std::slice::from_raw_parts(bytes, len) };
    let mut hasher = DefaultHasher::new();
    data.hash(&mut hasher);
    // SAFETY: `ctx` is the Worker's `blocks`, passed by `run`, which holds &mut self through the
    // call that makes this callback, on the same thread.
    unsafe { &mut *ctx.cast::<Vec<Block>>() }.push(Block { pc, hash: hasher.finish(), ns });
}

impl Worker<'_> {
    pub(crate) unsafe fn run(&mut self, cpu: *mut xl::Cpu) -> i32 {
        // PL_XLAT_PROFILE_BLOCKS=0 keeps a long build's trace small: counts only.
        let ctx = if blocks() { std::ptr::from_mut(&mut self.blocks).cast() } else { std::ptr::null_mut() };
        // SAFETY: the caller's contract (a CPU it may run); `counts` and `ctx` are this
        // Worker's, borrowed mutably for the call.
        unsafe { xl::xl_run_counted(cpu, &mut self.counts, published, ctx) }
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
        let xl::Counts { lookups, misses, recheck_hits, direct_exits, indirect_probes, indirect_misses, indirect_full_exits,
            mmu_refills, mmu_splits, mmu_split_commits, mmu_atomics, mmu_stxr, mmu_faults } = self.counts;
        let mut out = self.trace.0.lock().unwrap();
        out.record(format_args!("counts\t{}\t{lookups}\t{misses}\t{recheck_hits}\t{direct_exits}\t{indirect_probes}\t{indirect_misses}\t{indirect_full_exits}", self.pid));
        out.record(format_args!("mmu\t{}\t{mmu_refills}\t{mmu_splits}\t{mmu_split_commits}\t{mmu_atomics}\t{mmu_stxr}\t{mmu_faults}", self.pid));
    }
}

pub(crate) const TAGS: [&str; 16] = ["guest", "spill", "mem_addr", "mem_split", "mem_tlb", "mem_access", "mem_wb",
    "branch", "link", "poll", "indirect", "const", "atomic", "cold", "stub", "profile"];
const BUCKETS: [&str; 16] = ["alu", "fp", "simd", "load", "store", "pair", "sp_mem", "vec_mem", "pc_rel", "b",
    "b_cond", "b_reg", "atomic", "system", "exit", "other"];
const SPILLED: [u32; 7] = [13, 14, 18, 25, 26, 27, 28];

/// Which arenas get a tag per host word: `Some(true)` also counts executed
/// blocks (`PL_XLAT_MIX` in a counted run), `Some(false)` only tags them for
/// the wall sampler (`PL_WALL_PCS` with `PL_WALL_PROFILE`).
pub(crate) fn tags(counted: bool) -> Option<bool> {
    static MODE: std::sync::OnceLock<(bool, bool)> = std::sync::OnceLock::new();
    let (mix, pcs) = *MODE.get_or_init(|| (std::env::var_os("PL_XLAT_MIX").is_some(),
        std::env::var_os("PL_WALL_PCS").is_some() && std::env::var_os("PL_WALL_PROFILE").is_some()));
    if counted && mix { Some(true) } else if pcs { Some(false) } else { None }
}

fn blocks() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("PL_XLAT_PROFILE_BLOCKS").is_none_or(|v| v != "0"))
}

fn mix(out: &mut Output) {
    let mut t = [0u64; xl::PROF_TOTALS];
    // SAFETY: C writes XL_PROF_TOTALS words, which xl::PROF_TOTALS mirrors.
    unsafe { xl::xl_prof_totals(t.as_mut_ptr()); }
    out.record(format_args!("mix\tblocks_executed\t{}\tblocks_published\t{}", t[0], t[1]));
    for (i, name) in TAGS.iter().enumerate() {
        out.record(format_args!("mix_tag\t{name}\t{}\t{}", t[2 + i], t[18 + i]));
    }
    for (i, name) in BUCKETS.iter().enumerate() { out.record(format_args!("mix_guest\t{name}\t{}", t[34 + i])); }
    for (i, r) in SPILLED.iter().enumerate() { out.record(format_args!("mix_spill\tx{r}\t{}", t[50 + i])); }
    // Accesses whose base an earlier access of the same block used, unchanged since: any base, SP.
    out.record(format_args!("mix_share\tany\t{}\tsp\t{}", t[57], t[58]));
}
