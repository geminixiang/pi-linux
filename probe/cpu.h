#ifndef PROBE_CPU_H
#define PROBE_CPU_H

// Shared with entry.S. All register slots are 64-bit.
#define G_SP 248
#define G_NZCV 256
#define G_LEAVE 264
#define G_MMU 272
#define G_HITS 280
#define G_MISSES 288
#define G_PC 296
#define G_REASON 304
#define G_TLB 320
#define TLB_BITS 8
#define IC_BITS 6
#define G_IC (G_TLB + (16 << TLB_BITS))

#ifndef __ASSEMBLER__
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#define PAGE_BITS 12
#define PAGE_SIZE (1u << PAGE_BITS)
enum { READ = 1, WRITE = 2, EXEC = 4 };
enum { DISPATCH, INDIRECT, SYSCALL };

typedef struct { uint64_t tag; uintptr_t addend; } TlbEntry;
typedef struct { uint64_t pc; const void *code; } IcEntry;

// Sparse page table: adjacent 4 KiB pages with equal permissions and a
// constant host addend share one descriptor.
typedef struct {
    uint64_t start, end;
    uintptr_t addend;
    unsigned perms;
} PageRun;

typedef struct {
    uint64_t x[31], sp, nzcv;
    void (*leave)(void), (*mmu)(void);
    uint64_t hits, misses, pc, reason, pad;
    TlbEntry tlb[1 << TLB_BITS];
    IcEntry ic[1 << IC_BITS];
    PageRun runs[32];
    size_t nruns, recent;
    unsigned stage;
    bool stats;
    unsigned char split[16];
    unsigned char *split_lo, *split_hi;
    size_t split_size, split_first;
} Cpu;

#define CHECK(field, offset) _Static_assert(offsetof(Cpu, field) == offset, #field)
CHECK(sp, G_SP); CHECK(nzcv, G_NZCV); CHECK(leave, G_LEAVE); CHECK(mmu, G_MMU);
CHECK(hits, G_HITS); CHECK(misses, G_MISSES); CHECK(pc, G_PC); CHECK(reason, G_REASON);
CHECK(tlb, G_TLB); CHECK(ic, G_IC);
_Static_assert(sizeof(TlbEntry) == 16 && sizeof(IcEntry) == 16, "cache stride");
#undef CHECK

_Noreturn void fail(const char *fmt, ...) __attribute__((format(printf, 1, 2)));
void guest_enter(Cpu *, const void *code);
void guest_leave(void);
void guest_mmu(void);
void *mmu_access(Cpu *, uint64_t address, uint64_t operation);
const void *guest_page(Cpu *, uint64_t address, unsigned perms);
void load_elf(Cpu *, const char *path);

typedef struct Jit Jit;
Jit *jit_create(void);
const void *jit_block(Jit *, Cpu *, uint64_t pc);
size_t jit_count(const Jit *);
#endif
#endif
