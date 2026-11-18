#include "cpu.h"

#include <inttypes.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>

// A64 encodings from the Arm Architecture Reference Manual. Scratch x15,
// x16, x17, x29; x19 = Cpu, x20 = guest SP, x28 = TLB; x30 is helper LR.
enum { A = 15, T = 16, H = 17, C = 19, SP = 20, TLB = 28, S = 29, Z = 31 };
enum { CODE_SIZE = 4 << 20, BLOCKS = 16384, LINKS = 32768, MAX_INSNS = 64 };
typedef uint32_t Pos; // word index in the code arena

typedef struct { uint64_t pc; Pos code_plus1; unsigned pending; bool used; } Block;
typedef struct { Pos site; unsigned next; } Link;
struct Jit {
    uint32_t *code;
    Pos end;
    size_t nblocks;
    unsigned nlinks;
    Block blocks[BLOCKS];
    Link links[LINKS];
};

typedef struct {
    uint32_t host_op;
    unsigned bytes, perm, rt, rt2, rn;
    int wb;
    bool pair;
} Mem;
typedef struct {
    Mem m;
    Pos split, no_perm, bad_tag, access, done;
} Cold;
typedef struct {
    Jit *jit;
    const Cpu *cpu;
    uint64_t pc;
    uint32_t w;
    Cold cold[MAX_INSNS];
    unsigned ncold;
} Gen;

static Pos emit(Gen *g, uint32_t w) {
    Pos p = g->jit->end++;
    if (p >= CODE_SIZE / sizeof w) fail("code cache full");
    g->jit->code[p] = w;
    return p;
}

static void patch(Jit *j, Pos from, Pos to, unsigned lsb, unsigned bits) {
    int delta = (int)to - (int)from;
    int lim = 1 << (bits - 1);
    if (delta < -lim || delta >= lim) fail("JIT branch out of range");
    uint32_t mask = (1u << bits) - 1;
    j->code[from] = (j->code[from] & ~(mask << lsb)) | (((uint32_t)delta & mask) << lsb);
}

static void flush(Jit *j, Pos start, Pos end) {
    __builtin___clear_cache((char *)(j->code + start), (char *)(j->code + end));
}

static unsigned bits(uint32_t w, unsigned start, unsigned n) {
    return (w >> start) & ((1u << n) - 1);
}
static int sext(unsigned x, unsigned n) {
    unsigned sign = 1u << (n - 1);
    return (int)(x ^ sign) - (int)sign;
}
static _Noreturn void unsupported(const Gen *g) {
    fail("unsupported instruction at pc 0x%" PRIx64 ": 0x%08" PRIx32, g->pc, g->w);
}

static void imm(Gen *g, unsigned rd, uint64_t value) {
    unsigned i = 0;
    while (i < 3 && !(uint16_t)(value >> (16 * i))) i++;
    emit(g, 0xd2800000 | i << 21 | (uint32_t)(uint16_t)(value >> (16 * i)) << 5 | rd);
    for (i++; i < 4; i++) {
        unsigned n = (uint16_t)(value >> (16 * i));
        if (n) emit(g, 0xf2800000 | i << 21 | n << 5 | rd);
    }
}
static void ldr(Gen *g, unsigned rd, unsigned base, unsigned off) {
    emit(g, 0xf9400000 | (off / 8) << 10 | base << 5 | rd);
}
static void str(Gen *g, unsigned rd, unsigned base, unsigned off) {
    emit(g, 0xf9000000 | (off / 8) << 10 | base << 5 | rd);
}
static void addi(Gen *g, unsigned rd, unsigned base, int off) {
    if (!off && rd == base) return;
    unsigned n = off < 0 ? -off : off, shift = n >= 4096;
    if (shift && (n & 4095 || n >= (1u << 24))) fail("JIT add immediate out of range");
    emit(g, (off < 0 ? 0xd1000000 : 0x91000000) | shift << 22 |
            (n >> (12 * shift)) << 10 | base << 5 | rd);
}
static void addr(Gen *g, unsigned rd, unsigned rn, unsigned rm, unsigned lsl) {
    emit(g, 0x8b000000 | rm << 16 | lsl << 10 | rn << 5 | rd);
}
static void ubfx(Gen *g, unsigned rd, unsigned rn, unsigned shift, unsigned width) {
    emit(g, 0xd3400000 | shift << 16 | (shift + width - 1) << 10 | rn << 5 | rd);
}
static void eor_lsr(Gen *g, unsigned rd, unsigned rn, unsigned rm, unsigned shift) {
    emit(g, 0xca400000 | rm << 16 | shift << 10 | rn << 5 | rd);
}
static void ldp_entry(Gen *g) { emit(g, 0xa9400000 | H << 10 | H << 5 | T); }
static void br(Gen *g, unsigned reg) { emit(g, 0xd61f0000 | reg << 5); }

// Keep the hot caller-saved guest x15-x17 in callee-saved hosts, which are
// unused by the six benchmark ELFs. entry.S loads/saves the same mapping.
static bool spilled(unsigned r) { return (r >= 18 && r <= 20) || (r >= 25 && r <= 30); }
static unsigned dest(unsigned r, unsigned scratch, bool sp) {
    if (r == Z && sp) return SP;
    if (r >= 15 && r <= 17) return r + 10;
    return spilled(r) ? scratch : r;
}
static unsigned read_gpr(Gen *g, unsigned r, unsigned scratch, bool sp) {
    if (spilled(r)) ldr(g, scratch, C, 8 * r);
    return dest(r, scratch, sp);
}
static void save_gpr(Gen *g, unsigned r, unsigned from) {
    if (spilled(r)) str(g, from, C, 8 * r);
}

// Operand fields for integer instructions that can run with the guest NZCV.
// Rd is the only destination; MOVK/BFM also read it. Register 31 is ZR unless
// the specific encoding names SP instead.
enum { RN = 1, RM = 2, RA = 4, READ_RD = 8, SP_RD = 16, SP_RN = 32 };
static void integer(Gen *g, unsigned fields) {
    static const unsigned offsets[] = {5, 16, 10};
    static const unsigned scratch[] = {T, H, S};
    uint32_t w = g->w;
    unsigned rd = w & 31;
    unsigned out = fields & READ_RD ? read_gpr(g, rd, A, false) : dest(rd, A, fields & SP_RD);
    for (unsigned i = 0; i < 3; i++) {
        if (!(fields & (1u << i))) continue;
        unsigned n = offsets[i];
        unsigned r = read_gpr(g, bits(w, n, 5), scratch[i], !i && (fields & SP_RN));
        w = (w & ~(31u << n)) | r << n;
    }
    emit(g, (w & ~31u) | out);
    save_gpr(g, rd, out);
}

static bool decode_integer(Gen *g) {
    uint32_t w = g->w;
    unsigned sf = w >> 31, opc = bits(w, 29, 2), n = bits(w, 22, 1);
    unsigned imms = bits(w, 10, 6), immr = bits(w, 16, 6);
    unsigned setflags = opc & 1;
    switch (w & 0x1f800000) {
    case 0x11000000: // ADD/SUB immediate
        integer(g, RN | SP_RN | (setflags ? 0 : SP_RD)); return true;
    case 0x12000000: { // logical immediate
        unsigned len_bits = (n << 6) | (63 ^ imms);
        if (len_bits < 2 || (!sf && n)) return false;
        unsigned levels = (1u << (31 - __builtin_clz(len_bits))) - 1;
        if ((imms & levels) == levels) return false;
        integer(g, RN | (opc == 3 ? 0 : SP_RD)); return true;
    }
    case 0x12800000: // move wide
        if (opc == 1 || (!sf && bits(w, 21, 2) > 1)) return false;
        integer(g, opc == 3 ? READ_RD : 0); return true;
    case 0x13000000: // bitfield
        if (opc == 3 || n != sf || (!sf && ((imms | immr) & 32))) return false;
        integer(g, RN | (opc == 1 ? READ_RD : 0)); return true;
    case 0x13800000: // extract
        if ((w & 0x60200000) || n != sf || (!sf && imms >= 32)) return false;
        integer(g, RN | RM); return true;
    }
    if ((w & 0x1fe00000) == 0x0b200000) { // ADD/SUB extended
        if (bits(w, 10, 3) > 4) return false;
        integer(g, RN | RM | SP_RN | (setflags ? 0 : SP_RD)); return true;
    }
    if ((w & 0x1f200000) == 0x0b000000) { // ADD/SUB shifted
        if (bits(w, 22, 2) == 3 || (!sf && imms >= 32)) return false;
        integer(g, RN | RM); return true;
    }
    if ((w & 0x1f000000) == 0x0a000000) { // logical shifted
        if (!sf && imms >= 32) return false;
        integer(g, RN | RM); return true;
    }
    if ((w & 0x7fe00000) == 0x1b000000) { // MADD/MSUB
        integer(g, RN | RM | RA); return true;
    }
    if ((w & 0x3fe00800) == 0x1a800000 || // CSEL, CSINC, CSINV, CSNEG
        (w & 0x7fe0f800) == 0x1ac00800 || // UDIV, SDIV
        (w & 0x7fe0f000) == 0x1ac02000) { // variable shifts/rotate
        integer(g, RN | RM); return true;
    }
    if (w == 0xd503201f) { emit(g, w); return true; } // NOP only, not system hints
    return false;
}

static void mmu(Gen *g, unsigned op) {
    imm(g, T, op);
    ldr(g, S, C, G_MMU);
    emit(g, 0xd63f0000 | S << 5); // BLR
}

static void host_mem(Gen *g, const Mem *m) {
    bool load = m->perm == READ;
    unsigned r = load ? dest(m->rt, T, false) : read_gpr(g, m->rt, T, false);
    unsigned r2 = 0;
    if (m->pair) r2 = load ? dest(m->rt2, S, false) : read_gpr(g, m->rt2, S, false);
    emit(g, m->host_op | r2 << 10 | H << 5 | r);
    if (load) {
        save_gpr(g, m->rt, r);
        if (m->pair) save_gpr(g, m->rt2, r2);
    }
    if (m->wb) {
        unsigned base = read_gpr(g, m->rn, A, true);
        addi(g, base, base, m->wb);
        save_gpr(g, m->rn, base);
    }
}

static void memory(Gen *g, Mem m) {
    // Use +1 for optional patch sites so code word 0 can be a branch.
    Cold c = {.m = m};
    if (m.bytes > 1) {
        ubfx(g, T, A, 0, PAGE_BITS);
        addi(g, T, T, m.bytes - 1);
        c.split = emit(g, 0x37000000 | PAGE_BITS << 19 | T) + 1; // TBNZ
    }
    if (g->cpu->stage >= 3) {
        // Same folded VPN as resolve(); the tag still uses the full VPN.
        eor_lsr(g, T, A, A, TLB_BITS);
        ubfx(g, T, T, PAGE_BITS, TLB_BITS);
        addr(g, H, TLB, T, 4);
        ldp_entry(g); // tag/permissions in x16, host addend in x17
        c.no_perm = emit(g, 0x36000000 | (m.perm == WRITE) << 19 | T) + 1;
        eor_lsr(g, T, T, A, 0);
        ubfx(g, T, T, PAGE_BITS, 64 - PAGE_BITS);
        c.bad_tag = emit(g, 0xb5000000 | T) + 1;
        addr(g, H, A, H, 0);
        if (g->cpu->stats) {
            ldr(g, T, C, G_HITS);
            addi(g, T, T, 1);
            str(g, T, C, G_HITS);
        }
    } else {
        mmu(g, m.perm << 8 | m.bytes);
    }
    c.access = g->jit->end;
    host_mem(g, &m);
    c.done = g->jit->end;
    if (c.split || c.bad_tag) g->cold[g->ncold++] = c;
}

static void cold_paths(Gen *g) {
    Jit *j = g->jit;
    for (unsigned i = 0; i < g->ncold; i++) {
        const Cold *c = &g->cold[i];
        unsigned op = c->m.perm << 8 | c->m.bytes;
        if (c->split && c->m.perm == WRITE) {
            patch(j, c->split - 1, j->end, 5, 14);
            mmu(g, op);
            host_mem(g, &c->m);
            mmu(g, 0); // Commit only after the complete store into the bounce buffer.
            patch(j, emit(g, 0x14000000), c->done, 0, 26);
        } else if (c->split) {
            patch(j, c->split - 1, j->end, 5, 14);
        }
        if (c->bad_tag) {
            patch(j, c->no_perm - 1, j->end, 5, 14);
            patch(j, c->bad_tag - 1, j->end, 5, 19);
        }
        if (c->bad_tag || (c->split && c->m.perm == READ)) {
            mmu(g, op);
            patch(j, emit(g, 0x14000000), c->access, 0, 26);
        }
    }
}

static bool decode_memory(Gen *g) {
    uint32_t w = g->w;
    Mem m = {.rt = w & 31, .rn = bits(w, 5, 5)};
    unsigned opc = bits(w, 22, 2), scale = w >> 30;
    int offset = 0;
    bool reg_offset = false;
    if ((w & 0x3e000000) == 0x28000000) { // pair, including signed LDPSW
        unsigned mode = bits(w, 23, 2);
        m.pair = true;
        m.rt2 = bits(w, 10, 5);
        m.perm = (opc & 1) ? READ : WRITE;
        if (scale == 3 || (scale == 1 && (m.perm == WRITE || !mode)) ||
            (m.perm == READ && m.rt == m.rt2)) return false;
        scale = scale == 2 ? 3 : 2;
        m.bytes = 2u << scale;
        offset = sext(bits(w, 15, 7), 7) * (1 << scale);
        if (mode & 1) m.wb = offset;
        if (mode == 1) offset = 0;
        m.host_op = 0x29000000 | (w & 0xc0400000);
    } else if ((w & 0x3f000000) == 0x18000000) { // LDR literal
        if (scale == 3) return false;
        m.perm = READ;
        m.bytes = scale == 1 ? 8 : 4;
        m.host_op = scale == 2 ? 0xb9800000 : scale == 1 ? 0xf9400000 : 0xb9400000;
        imm(g, A, g->pc + sext(bits(w, 5, 19), 19) * 4);
        memory(g, m);
        return true;
    } else if ((w & 0x3e000000) == 0x38000000) { // single integer
        if ((scale == 3 && opc >= 2) || (scale == 2 && opc == 3)) return false;
        m.perm = opc ? READ : WRITE;
        m.bytes = 1u << scale;
        m.host_op = 0x39000000 | (w & 0xc0c00000);
        if (w & (1u << 24)) {
            offset = bits(w, 10, 12) << scale;
        } else {
            unsigned mode = bits(w, 10, 2);
            if (w & (1 << 21)) {
                if (mode != 2 || !(bits(w, 13, 3) & 2)) return false;
                reg_offset = true;
            } else {
                if (mode == 2) return false; // unprivileged access not needed
                offset = sext(bits(w, 12, 9), 9);
                if (mode & 1) m.wb = offset;
                if (mode == 1) offset = 0;
            }
        }
    } else return false;

    if (m.wb && m.rn != Z && (m.rn == m.rt || (m.pair && m.rn == m.rt2))) return false;
    unsigned base = read_gpr(g, m.rn, T, true);
    if (reg_offset) {
        unsigned index = read_gpr(g, bits(w, 16, 5), S, false);
        unsigned extend = bits(w, 13, 3), shift = (w & (1 << 12)) ? scale : 0;
        emit(g, 0x8b200000 | index << 16 | extend << 13 | shift << 10 | base << 5 | A);
    } else if (offset > 4095) {
        imm(g, S, offset);
        addr(g, A, base, S, 0);
    } else addi(g, A, base, offset);
    memory(g, m);
    return true;
}

static Block *block_slot(Jit *j, uint64_t pc) {
    uint64_t key = pc >> 2;
    key ^= key >> 16;
    key *= UINT64_C(0x9e3779b97f4a7c15);
    unsigned slot = key >> (64 - 14);
    for (unsigned i = 0; i < BLOCKS; i++) {
        Block *b = &j->blocks[(slot + i) & (BLOCKS - 1)];
        if (!b->used) { b->used = true; b->pc = pc; }
        if (b->pc == pc) return b;
    }
    fail("block table full");
}

static void leave(Gen *g, unsigned reason) {
    imm(g, T, reason);
    ldr(g, H, C, G_LEAVE);
    br(g, H);
}
static void direct(Gen *g, uint64_t target) {
    Jit *j = g->jit;
    if (g->cpu->stage >= 2) {
        Block *b = block_slot(j, target);
        Pos site = emit(g, 0x14000000); // becomes a single host B once translated
        if (b->code_plus1) {
            patch(j, site, b->code_plus1 - 1, 0, 26);
            return;
        }
        if (j->nlinks == LINKS) fail("link table full");
        // Initially B +4: fall through to the dispatcher stub below.
        patch(j, site, site + 1, 0, 26);
        j->links[j->nlinks++] = (Link){site, b->pending};
        b->pending = j->nlinks;
    }
    imm(g, A, target);
    leave(g, DISPATCH);
}

static void indirect(Gen *g, unsigned rn, bool link) {
    // Copy the target before BLR changes guest LR (including BLR x30).
    addi(g, A, read_gpr(g, rn, A, false), 0);
    if (link) { imm(g, T, g->pc + 4); save_gpr(g, 30, T); }
    if (g->cpu->stage >= 4) {
        ubfx(g, T, A, 2, IC_BITS);
        addi(g, H, TLB, 16 << TLB_BITS);
        addr(g, H, H, T, 4);
        ldp_entry(g);
        eor_lsr(g, T, T, A, 0);
        Pos miss = emit(g, 0xb5000000 | T);
        br(g, H);
        patch(g->jit, miss, g->jit->end, 5, 19);
    }
    leave(g, INDIRECT);
}

static bool instruction(Gen *g) {
    uint32_t w = g->w;
    uint64_t pc = g->pc;
    if ((w & 0x7c000000) == 0x14000000) { // B, BL
        if (w >> 31) { imm(g, A, pc + 4); save_gpr(g, 30, A); }
        direct(g, pc + (int64_t)sext(bits(w, 0, 26), 26) * 4);
        return true;
    }
    unsigned cond_width = 0;
    if ((w & 0xff000010) == 0x54000000) cond_width = 19;
    if ((w & 0x7e000000) == 0x34000000) cond_width = 19;
    if ((w & 0x7e000000) == 0x36000000) cond_width = 14;
    if (cond_width) {
        uint32_t branch = w;
        if (w >> 24 != 0x54) branch = (w & ~31u) | read_gpr(g, w & 31, T, false);
        Pos taken = emit(g, branch);
        direct(g, pc + 4);
        patch(g->jit, taken, g->jit->end, 5, cond_width);
        direct(g, pc + sext(bits(w, 5, cond_width), cond_width) * 4);
        return true;
    }
    uint32_t op = w & 0xfffffc1f;
    if (op == 0xd61f0000 || op == 0xd63f0000 || op == 0xd65f0000) {
        unsigned rn = bits(w, 5, 5);
        if (rn == Z) unsupported(g);
        indirect(g, rn, op == 0xd63f0000);
        return true;
    }
    if (w == 0xd4000001) { // SVC #0
        imm(g, A, pc + 4);
        leave(g, SYSCALL);
        return true;
    }
    if ((w & 0x1f000000) == 0x10000000) { // ADR / ADRP
        int delta = sext((bits(w, 5, 19) << 2) | bits(w, 29, 2), 21);
        unsigned r = w & 31, out = dest(r, A, false);
        uint64_t value = w >> 31 ? (pc & ~(uint64_t)(PAGE_SIZE - 1)) + (int64_t)delta * PAGE_SIZE : pc + delta;
        imm(g, out, value);
        save_gpr(g, r, out);
    } else if (!decode_memory(g) && !decode_integer(g)) unsupported(g);
    return false;
}

Jit *jit_create(void) {
    Jit *j = calloc(1, sizeof *j);
    if (!j) fail("cannot allocate JIT metadata");
    j->code = mmap(NULL, CODE_SIZE, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);
    if (j->code == MAP_FAILED) fail("cannot allocate JIT code");
    return j;
}

const void *jit_block(Jit *j, Cpu *cpu, uint64_t pc) {
    if (pc & 3) fail("unaligned guest pc 0x%" PRIx64, pc);
    Block *b = block_slot(j, pc);
    if (b->code_plus1) return j->code + b->code_plus1 - 1;
    if (mprotect(j->code, CODE_SIZE, PROT_READ | PROT_WRITE)) fail("code mprotect RW failed");
    Pos first = j->end;
    b->code_plus1 = first + 1; // self loops can chain on their first execution
    Gen g = {.jit = j, .cpu = cpu, .pc = pc};
    bool ended = false;
    for (unsigned i = 0; i < MAX_INSNS && !ended; i++, g.pc += 4) {
        memcpy(&g.w, guest_page(cpu, g.pc, EXEC), sizeof g.w);
        ended = instruction(&g);
    }
    if (!ended) direct(&g, g.pc);
    cold_paths(&g);
    for (unsigned n = b->pending; n; n = j->links[n - 1].next) {
        Pos site = j->links[n - 1].site;
        patch(j, site, first, 0, 26);
        flush(j, site, site + 1);
    }
    b->pending = 0;
    flush(j, first, j->end);
    if (mprotect(j->code, CODE_SIZE, PROT_READ | PROT_EXEC)) fail("code mprotect RX failed");
    j->nblocks++;
    return j->code + first;
}

size_t jit_count(const Jit *j) { return j->nblocks; }
