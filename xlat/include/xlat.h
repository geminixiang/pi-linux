#ifndef XLAT_H
#define XLAT_H

#include <stddef.h>
#include <stdint.h>

typedef struct XlCpu XlCpu;
typedef struct XlCache XlCache;

enum XlClass {
    XL_CLASS_UNKNOWN, XL_INTEGER, XL_FP, XL_SIMD, XL_MEM, XL_VECMEM,
    XL_PC_REL, XL_BRANCH, XL_EXCLUSIVE, XL_ORDERED, XL_SYSTEM, XL_BARRIER,
    XL_HINT, XL_SVC, XL_BREAK, XL_ILLEGAL
};
int xl_classify(uint32_t word);

enum XlExit { XL_SYSCALL, XL_FAULT, XL_UNDEF, XL_BRK, XL_POLL,
              XL_CODE_WRITABLE, XL_CACHE_FULL, XL_HOST_ERROR };
enum XlAccess { XL_READ = 1, XL_WRITE = 2, XL_EXEC = 4 };
XlCache *xl_cache_new(size_t max_bytes);
void xl_cache_flush(XlCache *);
void xl_cache_free(XlCache *);
void xl_cpu_bind(XlCpu *, const uint64_t *pt_root, XlCache *);
enum XlExit xl_run(XlCpu *);
void xl_tlb_flush(XlCpu *);
void xl_tlb_flush_range(XlCpu *, uint64_t start, uint64_t len);
void xl_kick(XlCpu *);
int xl_abi_check(const uint32_t *offsets, size_t n);
void xl_cache_stats(const XlCache *, uint64_t out[2]);
void xl_regprof(const XlCache *, uint64_t out[32]);

#endif
