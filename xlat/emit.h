#ifndef XL_EMIT_H
#define XL_EMIT_H
#include "cpu.h"
#include "decode.h"

enum { A = 12, T = 13, H = 14, S = 15, C = 10, SP = 11, Z = 31 };
enum { MAX_INSNS = 64, BLOCKS = 16384, LINKS = 32768, MAX_BLOCK_WORDS = 4096 };
typedef uint32_t Pos;
typedef struct {
    uint64_t pc, count;
    Pos code_plus1;
    unsigned pending;
    uint16_t regs[32];
    bool used;
} Block;
typedef struct { Pos site; unsigned next; } Link;
enum { REUSE_PAGES = 64 };
typedef struct { uint64_t va; uint8_t bytes[PAGE_SIZE]; } SavedPage;
struct XlCache {
    SavedPage *snapshot;
    unsigned nsaved;
    uint32_t *code, *exec;
    int error;
    size_t map_bytes, host_page;
    uint64_t generation, nblocks, nbytes, regs[32];
    Pos end;
    unsigned nslots, nlinks;
    bool profile, failed, poll;
    Block blocks[BLOCKS];
    Link links[LINKS];
};
typedef struct {
    uint32_t host_op;
    unsigned bytes, perm, rt, rt2, rn;
    int wb;
    bool pair, vec;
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
    Pos poll_site;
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
bool instruction(Gen *, Decode);
Block *block_slot(XlCache *, uint64_t pc);
#endif
