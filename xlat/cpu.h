#ifndef XL_CPU_H
#define XL_CPU_H

/* Assembly offsets, checked against C below. */
#define G_SP 248
#define G_PC 256
#define G_NZCV 264
#define G_TPIDR 272
#define G_FPCR 280
#define G_FPSR 284
#define G_V 288
#define G_FAULT 800
#define G_POLL 816
// The fields generated code names come first, within reach of one LDR or ADD
// immediate; then the TLB and the indirect cache, the large tables.
#define G_LEAVE 824
#define G_MMU (G_LEAVE + 8)
#define G_MON_ADDR (G_MMU + 8)
#define G_MON_VALUE (G_MON_ADDR + 8)
#define G_MON_SIZE (G_MON_VALUE + 8)
#define G_DESIRED (G_MON_SIZE + 8)
#define G_IC_PROBES (G_DESIRED + 8)
#define G_IC_MISSES (G_IC_PROBES + 8)
#define G_CACHE (G_IC_MISSES + 16)
#define G_INDIRECT (G_CACHE + 8)
#define G_SEEN_PUBLICATION (G_INDIRECT + 16)
#define G_SCRATCH (G_SEEN_PUBLICATION + 8)
#define G_TLB 960
#define XL_TLB_BITS 11
#define TLB_ENTRY 32 // a read half and a write half, each a tag and an addend
#define TLB_WRITE 16
#define G_IC (G_TLB + (TLB_ENTRY << XL_TLB_BITS))
#define IC_BITS 9

/* The read-only table probe of the indirect exit (entry.S). */
#define XL_CACHE_TABLE 0
#define XL_CACHE_EXEC 8
#define XL_CACHE_PUBLICATION 16
#define XL_TABLE_BITS 8
#define XL_TABLE_SLOTS 16
#define XL_BLOCK_KEY 0
#define XL_BLOCK_POS 8
#define XL_BLOCK_HASH 0x9e3779b97f4a7c15
#define XL_INDIRECT_EXIT 9

#ifndef __ASSEMBLER__
#include "include/xlat.h"
#include <stdatomic.h>
#include <stdbool.h>

enum { GUEST_PAGE_BITS = 12, GUEST_PAGE_SIZE = 4096, TLB_BITS = XL_TLB_BITS,
       XL_DISPATCH = 8, XL_INDIRECT = XL_INDIRECT_EXIT };
#define GUEST_PAGE_MASK (~UINT64_C(4095))
#define VA_LIMIT (UINT64_C(1) << 39)
// One TLB slot. The inline check in mem.c loads the half of its access kind
// and compares the tag with the page of the access's last byte: the tag is the
// page when the page allows that access, else XL_TLB_INVALID, whose low bits
// no page has. The addend turns a guest address in the page into a host one.
typedef struct { uint64_t tag, addend; } TlbHalf;
typedef struct { TlbHalf read, write; } TlbEntry;
#define XL_TLB_INVALID UINT64_MAX
_Static_assert(sizeof(TlbEntry) == TLB_ENTRY && offsetof(TlbEntry, write) == TLB_WRITE, "emitted TLB layout");
// The TLB slot of a guest address: its page number folded with the next
// TLB_BITS page bits. The emitted check in mem.c computes the same.
static inline unsigned xl_tlb_index(uint64_t va) {
    return ((va ^ (va >> TLB_BITS)) >> GUEST_PAGE_BITS) & ((1u << TLB_BITS) - 1);
}
typedef struct { uint64_t tag; const void *code; } IcEntry;
_Static_assert(sizeof(IcEntry) == 16, "emitted indirect entry stride");

// Fold the next group of instruction-address bits so hot code at a fixed
// spacing (e.g. a PLT target and a return) need not share one entry.
static inline unsigned xl_ic_index(uint64_t pc) {
    return ((pc ^ (pc >> IC_BITS)) >> 2) & ((1u << IC_BITS) - 1);
}
typedef struct {
    XlCpu guest;
    _Atomic uint8_t poll;
    void (*leave)(void), (*mmu)(void);
    uint64_t mon_addr, mon_value, mon_size, desired, ic_probes, ic_misses;
    const uint64_t *root;
    XlCache *cache;
    void (*indirect)(void);
    uint64_t generation, seen_publication, scratch; // scratch: xl_indirect's spill
    _Alignas(64) TlbEntry tlb[1 << TLB_BITS];
    IcEntry ic[1 << IC_BITS];
    uintptr_t pool;
    size_t pool_bytes;
    uint8_t *split_lo, *split_hi;
    unsigned split_first, split_bytes;
    bool guard, step, counting;
    int error;
    uint64_t mmu_counts[6]; // only in counted runs: the XlCounts mmu_* fields
    _Alignas(16) uint8_t bounce[64];
} Cpu;

#define OFFSET(type, member, off) _Static_assert(offsetof(type, member) == off, #member)
OFFSET(XlCpu, sp, G_SP);
OFFSET(XlCpu, pc, G_PC);
OFFSET(XlCpu, nzcv, G_NZCV);
OFFSET(XlCpu, tpidr, G_TPIDR);
OFFSET(XlCpu, fpcr, G_FPCR);
OFFSET(XlCpu, fpsr, G_FPSR);
OFFSET(XlCpu, v, G_V);
OFFSET(XlCpu, fault_addr, G_FAULT);
OFFSET(Cpu, tlb, G_TLB);
OFFSET(Cpu, ic, G_IC);
OFFSET(Cpu, leave, G_LEAVE);
OFFSET(Cpu, mmu, G_MMU);
OFFSET(Cpu, mon_addr, G_MON_ADDR);
OFFSET(Cpu, mon_value, G_MON_VALUE);
OFFSET(Cpu, mon_size, G_MON_SIZE);
OFFSET(Cpu, desired, G_DESIRED);
OFFSET(Cpu, ic_probes, G_IC_PROBES);
OFFSET(Cpu, ic_misses, G_IC_MISSES);
OFFSET(Cpu, cache, G_CACHE);
OFFSET(Cpu, indirect, G_INDIRECT);
OFFSET(Cpu, seen_publication, G_SEEN_PUBLICATION);
OFFSET(Cpu, scratch, G_SCRATCH);
OFFSET(Cpu, poll, G_POLL);
#undef OFFSET

uint8_t *xl_code_page(Cpu *, uint64_t va, enum XlExit *reason);
uint8_t *xl_step_page(Cpu *, uint64_t va);
/* Slow path descriptor: length in bits 0..7, access in 8..10, flags below. */
enum { MM_ALIGNED = 1 << 11, MM_STXR = 1 << 12 };
enum { MMU_REFILL, MMU_SPLIT, MMU_SPLIT_COMMIT, MMU_ATOMIC, MMU_STXR, MMU_FAULT, XL_MMU_COUNTS };
uint64_t xl_mmu_access(Cpu *, uint64_t va, uint32_t op, uint64_t desired);
unsigned xl_enter(Cpu *, const void *code, volatile uintptr_t *frame, bool synchronize);
int xl_guard_enter(Cpu *, const void *code, const void *arena, size_t len, int *detail, bool synchronize);
void xl_leave(void), xl_mmu(void), xl_indirect(void);
uint64_t xl_cas(uint8_t *host, uint64_t expected, uint64_t desired, unsigned bytes);
#endif
#endif
