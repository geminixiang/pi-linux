#ifndef XL_EMIT_H
#define XL_EMIT_H
#include "cpu.h"
#include "decode.h"
#include <pthread.h>

enum { A = 12, T = 13, H = 14, S = 15, C = 10, SP = 11, Z = 31 };
enum { MAX_INSNS = 64, INITIAL_BLOCK_BITS = 15, MAX_BLOCK_WORDS = 4096 };
typedef uint32_t Pos;
typedef struct {
    uint64_t pc;
    _Atomic Pos code_plus1;
    uint64_t count;
    unsigned pending;
    uint16_t regs[32];
} Block;
typedef struct { Pos site; unsigned next; } Link;
typedef struct BlockTable BlockTable;
typedef struct BlockSlab BlockSlab;
enum { REUSE_PAGE_BITS = 10, REUSE_PAGES = 1 << REUSE_PAGE_BITS };
typedef struct { uint64_t va; uint8_t bytes[GUEST_PAGE_SIZE]; } SavedPage;
struct XlCache {
    _Atomic(BlockTable *) table;
    uint32_t *exec;
    _Atomic uint64_t publication;
    SavedPage *snapshot;
    void (*observer)(const void *, const XlCache *, size_t, size_t, size_t);
    const void *observer_ctx;
    unsigned nsaved, snapshot_cap;
    uint32_t *code;
    pthread_mutex_t translator;
    size_t map_bytes;
    uint64_t generation, nblocks, nbytes, regs[32];
    Pos end;
    size_t metadata_bytes;
    unsigned nslots, nlinks, link_cap;
    bool profile, poll, counts;
    BlockSlab *blocks;
    Link *links;
};
typedef struct {
    uint32_t host_op;
    unsigned bytes, perm, rt, rt2, rn;
    int wb;
    unsigned wb_reg;
    bool pair, vec, structure, post_reg;
} Mem;
typedef struct {
    Mem m;
    uint64_t pc;
    Pos split, no_perm, bad_tag, access, done;
} Cold;
typedef struct {
    XlCache *jit;
    Block *block;
    uint64_t pc;
    uint32_t w;
    uint32_t regs;
    Cold cold[MAX_INSNS];
    unsigned ncold;
    Pos poll_site, start;
} Gen;

Pos emit(Gen *, uint32_t w);
void patch(XlCache *, Pos from, Pos to, unsigned lsb, unsigned width);
void imm(Gen *, unsigned rd, uint64_t value);
void ldr(Gen *, unsigned rd, unsigned base, unsigned off);
void str(Gen *, unsigned rd, unsigned base, unsigned off);
void addi(Gen *, unsigned rd, unsigned base, int off);
void addr(Gen *, unsigned rd, unsigned rn, unsigned rm, unsigned lsl);
void ubfx(Gen *, unsigned rd, unsigned rn, unsigned shift, unsigned width);
void eor_lsr(Gen *, unsigned rd, unsigned rn, unsigned rm, unsigned shift);
void ldp_entry(Gen *);
void br(Gen *, unsigned reg);
unsigned dest(unsigned r, unsigned scratch, bool sp);
unsigned gpr_dest(Gen *, unsigned r, unsigned scratch, bool sp);
unsigned read_gpr(Gen *, unsigned r, unsigned scratch, bool sp);
void save_gpr(Gen *, unsigned r, unsigned from);
void leave(Gen *, unsigned reason);
void direct(Gen *, uint64_t target);
void cold_paths(Gen *);
void poll_exit(Gen *, uint64_t pc);
void memory_insn(Gen *);
void atomic_insn(Gen *, enum XlClass);
void lse_insn(Gen *);
bool instruction(Gen *, Decode);
bool xl_table_init(XlCache *);
void xl_table_clear(XlCache *); // no runners
void xl_table_drop(XlCache *); // no runners
bool xl_table_reserve(XlCache *); // translator lock held; reserves one block and two targets
Block *xl_table_next(const XlCache *, unsigned *cursor); // no writers
Block *block_slot(XlCache *, uint64_t pc); // translator lock held, after reserve
Pos xl_lookup(const XlCache *, uint64_t pc); // returns code_plus1, or zero
void xl_sync_code(XlCache *, Pos first, Pos end);
void xl_patch_branch(XlCache *, Pos site, Pos target);

enum XlTestPoint { XL_TABLE_PREPARED, XL_FIRST_WORD, XL_LAST_WORD, XL_SYNCED, XL_PUBLISHED, XL_EPOCH_COMMITTED, XL_PATCHED, XL_LOCK_MISS };
#ifdef XL_TEST_HOOKS
void xl_test_hook(XlCache *, enum XlTestPoint);
#else
#define xl_test_hook(cache, point) ((void)0)
#endif
#endif
