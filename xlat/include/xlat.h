#ifndef XLAT_H
#define XLAT_H

#include <stddef.h>
#include <stdint.h>

typedef struct XlCpu {
    uint64_t x[31], sp, pc, nzcv, tpidr;
    uint32_t fpcr, fpsr;
    _Alignas(16) uint8_t v[32][16];
    uint64_t fault_addr;
    uint32_t fault_access, insn;
} XlCpu; /* public prefix; always allocated by xl_cpu_new */
typedef struct XlCache XlCache;

enum XlClass {
    XL_CLASS_UNKNOWN, XL_INTEGER, XL_FP, XL_SIMD, XL_MEM, XL_VECMEM,
    XL_PC_REL, XL_BRANCH, XL_EXCLUSIVE, XL_ORDERED, XL_SYSTEM, XL_BARRIER,
    XL_HINT, XL_SVC, XL_BREAK, XL_ILLEGAL, XL_STRUCT,
    XL_AES, XL_PMULL, XL_SHA1, XL_SHA2, XL_SHA512, XL_CRC32, XL_LSE, XL_NCLASSES
};
enum {
    XL_HWCAP_BASE = 3, XL_HWCAP_AES = 1u << 3, XL_HWCAP_PMULL = 1u << 4,
    XL_HWCAP_SHA1 = 1u << 5, XL_HWCAP_SHA2 = 1u << 6, XL_HWCAP_CRC32 = 1u << 7,
    XL_HWCAP_ATOMICS = 1u << 8, XL_HWCAP_SHA512 = 1u << 21
};
uint64_t xl_host_hwcap(void);
uint64_t xl_guest_hwcap(void);
uint64_t xl_class_hwcap(int cls);
int xl_classify(uint32_t word);

enum XlExit { XL_SYSCALL, XL_FAULT, XL_UNDEF, XL_BRK, XL_POLL,
              XL_CODE_WRITABLE, XL_CACHE_FULL, XL_HOST_ERROR, XL_GUARD_FAULT = 10 };
enum XlAccess { XL_READ = 1, XL_WRITE = 2, XL_EXEC = 4, XL_ALIGN = 8 };
XlCpu *xl_cpu_new(void);
void xl_cpu_free(XlCpu *);
void xl_cpu_set_pool(XlCpu *, const void *base, size_t bytes);
XlCache *xl_cache_new(size_t max_bytes);
XlCache *xl_cache_new_mode(size_t max_bytes, int dual, int *error);
int xl_cpu_error(const XlCpu *);
int xl_guard_init(void);
void xl_cpu_set_guard(XlCpu *, int enabled);
int xl_test_wild(XlCpu *, int *detail);
void xl_cache_flush(XlCache *);
/* Retire the blocks translated from the guest pages that overlap
 * [start, start + len); every other block stays published. Same contract as
 * xl_cache_flush: no CPU bound to the cache is inside xl_run. A nonzero
 * result means the whole cache was flushed instead and says why. */
enum XlInvalidation { XL_RETIRED, XL_FLUSHED_BOUND, XL_FLUSHED_ERROR };
typedef struct { uint64_t pages, blocks, bytes; } XlRetired;
enum XlInvalidation xl_cache_invalidate(XlCache *, uint64_t start, uint64_t len, XlRetired *retired);
void xl_cache_free(XlCache *);
void xl_cpu_bind(XlCpu *, const uint64_t *pt_root, XlCache *);
enum XlExit xl_run(XlCpu *);
/* The next guest instruction this CPU executes is translated alone from its
 * page as it is now, also when that page is writable, and is not published:
 * for a store into the page that holds the storing instruction. */
void xl_cpu_step(XlCpu *);
/* Optional sampling marker around the C translator; 1 entering, 0 leaving. */
enum XlExit xl_run_profile(XlCpu *, void (*phase)(int));
/* Opt-in probe; enable on the fresh arena before generating any blocks. */
typedef struct {
    uint64_t lookups, misses, recheck_hits, direct_exits, indirect_probes, indirect_misses, indirect_full_exits;
    /* Calls of the memory helper: TLB refills, page-crossing accesses, the
       split-store commit, aligned atomics (all exclusive, ordered and LSE
       accesses), STXR among them, and faults. */
    uint64_t mmu_refills, mmu_splits, mmu_split_commits, mmu_atomics, mmu_stxr, mmu_faults;
} XlCounts;
typedef void (*XlPublished)(void *, uint64_t pc, const uint8_t *code, size_t len, uint64_t ns);
void xl_cache_enable_counts(XlCache *);
enum XlExit xl_run_counted(XlCpu *, XlCounts *, XlPublished, void *);
void xl_tlb_flush(XlCpu *);
void xl_tlb_flush_range(XlCpu *, uint64_t start, uint64_t len);
void xl_kick(XlCpu *);
/* {sizeof(XlCpu), alignof(XlCpu), offsets of x,sp,pc,nzcv,tpidr,fpcr,fpsr,v,
    fault_addr,fault_access,insn}, in that order. */
int xl_abi_check(const uint32_t *offsets, size_t n);
/* Save/reuse code only while no CPU is executing this cache. */
int xl_cache_snapshot(XlCpu *);
size_t xl_cache_saved_pages(const XlCache *, uint64_t *out, size_t cap);
int xl_cache_reuse(XlCpu *);
void xl_cache_stats(const XlCache *, uint64_t out[2]);
// Set on a fresh cache. Observers run under the translator lock or during a stopped flush.
size_t xl_cache_observe(XlCache *, void (*)(const void *, const XlCache *, size_t, size_t, size_t), const void *);
/* Only before translation. Disabling is for single-task benchmarks. */
void xl_cache_set_poll(XlCache *, int enable);
void xl_clear_exclusive(XlCpu *);
void xl_cache_set_regprof(XlCache *, int enable);
void xl_regprof(const XlCache *, uint64_t out[32]);

/* Profile only, on a fresh arena and never with regprof: tag every emitted
   host word with what emitted it. With mix, each block also counts its own
   executions, and xl_prof_totals reports executed host words per tag,
   guest instructions per class and spill accesses per register. */
int xl_cache_enable_tags(XlCache *, int mix);
enum { XL_PROF_TOTALS = 4 + 2 * 16 + 16 + 7 };
void xl_prof_totals(uint64_t out[XL_PROF_TOTALS]);
/* Sampling: the host thread of a worker, and where it is now (macOS only). */
typedef struct { uint64_t pc, guest_pc; const char *symbol; unsigned tag, words; uint16_t mix[32]; } XlSample;
unsigned xl_prof_thread_self(void);
int xl_prof_sample(unsigned thread, XlSample *);

#endif
