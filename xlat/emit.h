#ifndef XL_EMIT_H
#define XL_EMIT_H
#include "cpu.h"
#include "decode.h"
#include <pthread.h>

enum { A = 12, T = 13, H = 14, S = 15, C = 10, SP = 11, Z = 31 };
enum { MAX_INSNS = 64, INITIAL_BLOCK_BITS = 15, MAX_BLOCK_WORDS = 4096 };
typedef uint32_t Pos;
typedef struct Block Block;
// Profile only: what emitted each host word (prof.c). COLD, STUB and PROFILE
// words are off the path a block takes when every check hits.
enum XlTag { TAG_GUEST, TAG_SPILL, TAG_MEM_ADDR, TAG_MEM_SPLIT, TAG_MEM_TLB, TAG_MEM_ACCESS,
             TAG_MEM_WB, TAG_BRANCH, TAG_LINK, TAG_POLL, TAG_INDIRECT, TAG_CONST, TAG_ATOMIC,
             TAG_COLD, TAG_STUB, TAG_PROFILE, XL_NTAGS };
enum { XL_NBUCKETS = 16, XL_NSPILLED = 7 };
struct Block {
    uint64_t pc;
    _Atomic Pos code_plus1;
    unsigned pending;  // links to patch when this pc is published
    Block *page_next;  // published blocks translated from the same guest page
    unsigned out[2];   // this block's own links that may still wait on a target
    unsigned forward;  // first words of retired code for this pc
    Pos words;         // host words of the published code
    uint64_t count;
    uint16_t regs[32];
};
// A link whose site was retired with its block: publication must not patch it.
#define XL_DEAD_SITE UINT32_MAX
typedef struct { Pos site; unsigned next; } Link;
typedef struct { uint64_t key; Block *first; } PageSlot; // key is the page address | 1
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
    PageSlot *pages;
    unsigned page_bits, npages;
    uint64_t retired; // bytes of retired host code not reused since the last flush
    // Profile only (prof.c): a tag per host word, published block starts,
    // and executed-block counters. Block.regs then holds the static mix.
    uint8_t *tags;
    struct XlStart { Pos start; Block *block; } *starts;
    unsigned nstarts, starts_cap;
    bool mix;
    XlCache *prof_next;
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
    Pos bad_tag, done;
} Cold;
typedef struct {
    XlCache *jit;
    Block *block;
    uint64_t pc;
    uint32_t w;
    uint32_t regs;
    Cold cold[MAX_INSNS];
    unsigned ncold, nout;
    Pos poll_site, start;
    bool step; // one unpublished instruction: no block, no links
    uint8_t tag;
    uint16_t spill[XL_NSPILLED];
} Gen;

// prof.c, all no-ops unless the arena has tags.
unsigned set_tag(Gen *, unsigned tag); // returns the previous tag; a cold path stays COLD
void xl_prof_spill(Gen *, unsigned r);
void xl_prof_counter(Gen *);
void xl_prof_block(Gen *, const uint32_t *words, unsigned n);
void xl_prof_publish(XlCache *, Block *, Pos start);
void xl_prof_retire(XlCache *, Block *); // adds its executions to the totals
void xl_prof_flush(XlCache *);
void xl_prof_free(XlCache *);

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
void and_page(Gen *, unsigned rd, unsigned rn);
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
bool xl_links_reserve(XlCache *, unsigned n); // translator lock held
bool xl_pages_reserve(XlCache *); // translator lock held; room for one more guest page
void xl_pages_add(XlCache *, Block *); // translator lock held, after reserve
void xl_pages_clear(XlCache *); // no runners
void xl_pages_drop(XlCache *); // no runners
void xl_cache_usage(const XlCache *); // reports to the observer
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
