#include "emit.h"

Pos emit(Gen *g, uint32_t w) {
    Pos p = g->jit->end++;
    g->jit->code[p] = w;
    if (g->jit->tags) g->jit->tags[p] = g->tag;
    if (p == g->start) xl_test_hook(g->jit, XL_FIRST_WORD);
    return p;
}
void patch(XlCache *j, Pos from, Pos to, unsigned lsb, unsigned width) {
    uint32_t mask = (1u << width) - 1;
    j->code[from] = (j->code[from] & ~(mask << lsb)) | (((to - from) & mask) << lsb);
}
void imm(Gen *g, unsigned rd, uint64_t value) {
    unsigned i = 0;
    while (i < 3 && !(uint16_t)(value >> (16 * i))) i++;
    emit(g, 0xd2800000 | i << 21 | (uint32_t)(uint16_t)(value >> (16 * i)) << 5 | rd);
    for (i++; i < 4; i++) {
        unsigned n = (uint16_t)(value >> (16 * i));
        if (n) emit(g, 0xf2800000 | i << 21 | n << 5 | rd);
    }
}
void ldr(Gen *g, unsigned rd, unsigned base, unsigned off) {
    emit(g, 0xf9400000 | (off / 8) << 10 | base << 5 | rd);
}
void str(Gen *g, unsigned rd, unsigned base, unsigned off) {
    emit(g, 0xf9000000 | (off / 8) << 10 | base << 5 | rd);
}
void addi(Gen *g, unsigned rd, unsigned base, int off) {
    if (!off && rd == base) return;
    unsigned n = off < 0 ? -off : off, shift = n >= 4096;
    emit(g, (off < 0 ? 0xd1000000 : 0x91000000) | shift << 22 |
            (n >> (12 * shift)) << 10 | base << 5 | rd);
}
void addr(Gen *g, unsigned rd, unsigned rn, unsigned rm, unsigned lsl) {
    emit(g, 0x8b000000 | rm << 16 | lsl << 10 | rn << 5 | rd);
}
void ubfx(Gen *g, unsigned rd, unsigned rn, unsigned shift, unsigned width) {
    emit(g, 0xd3400000 | shift << 16 | (shift + width - 1) << 10 | rn << 5 | rd);
}
void eor_lsr(Gen *g, unsigned rd, unsigned rn, unsigned rm, unsigned shift) {
    emit(g, 0xca400000 | rm << 16 | shift << 10 | rn << 5 | rd);
}
void ldp_entry(Gen *g) { emit(g, 0xa9400000 | H << 10 | H << 5 | T); }
void and_page(Gen *g, unsigned rd, unsigned rn) { emit(g, 0x9274cc00 | rn << 5 | rd); } // AND #~4095
void br(Gen *g, unsigned reg) { emit(g, 0xd61f0000 | reg << 5); }

// Keep the hot loop operands in callee-saved registers, including across
// the TLB helper. The matching loads and stores are in entry.S.
static bool spilled(unsigned r) { return r == 13 || r == 14 || r == 18 || (r >= 25 && r <= 28); }
unsigned dest(unsigned r, unsigned scratch, bool sp) {
    if (r == Z && sp) return SP;
    if (r >= 10 && r <= 12) return r + 15;
    if (r == 15) return 28;
    return spilled(r) ? scratch : r;
}
unsigned gpr_dest(Gen *g, unsigned r, unsigned scratch, bool sp) {
    if (r != Z || sp) g->regs |= UINT32_C(1) << r;
    return dest(r, scratch, sp);
}
unsigned read_gpr(Gen *g, unsigned r, unsigned scratch, bool sp) {
    if (spilled(r)) {
        unsigned old = set_tag(g, TAG_SPILL);
        xl_prof_spill(g, r);
        ldr(g, scratch, C, 8 * r);
        g->tag = old;
    }
    return gpr_dest(g, r, scratch, sp);
}
void save_gpr(Gen *g, unsigned r, unsigned from) {
    if (spilled(r)) {
        unsigned old = set_tag(g, TAG_SPILL);
        xl_prof_spill(g, r);
        str(g, from, C, 8 * r);
        g->tag = old;
    }
}

static void remap(Gen *g, unsigned fields) {
    static const unsigned offsets[] = {5, 16, 10};
    static const unsigned scratch[] = {T, H, S};
    uint32_t w = g->w;
    unsigned rd = w & 31, out = rd;
    if (fields & RD) {
        out = fields & READ_RD ? read_gpr(g, rd, A, false) : gpr_dest(g, rd, A, fields & SP_RD);
        w = (w & ~31u) | out;
    }
    for (unsigned i = 0; i < 3; i++) {
        if (!(fields & (1u << i))) continue;
        unsigned n = offsets[i];
        unsigned r = read_gpr(g, bits(w, n, 5), scratch[i], !i && (fields & SP_RN));
        w = (w & ~(31u << n)) | r << n;
    }
    emit(g, w);
    if (fields & RD) save_gpr(g, rd, out);
}

void leave(Gen *g, unsigned reason) {
    imm(g, T, reason);
    ldr(g, H, C, G_LEAVE);
    br(g, H);
}
static Pos target_pos(const Gen *g, const Block *b) {
    // Edges in this unpublished block can already use its own start.
    return b == g->block ? g->start + 1 : atomic_load_explicit(&b->code_plus1, memory_order_relaxed);
}
void direct(Gen *g, uint64_t target) {
    XlCache *j = g->jit;
    unsigned old = set_tag(g, TAG_STUB);
    if (g->step) { // a plain stub: nothing may ever link or patch this code
        imm(g, A, target);
        leave(g, XL_DISPATCH);
        g->tag = old;
        return;
    }
    Block *b = block_slot(j, target);
    Pos pos = target_pos(g, b);
    set_tag(g, TAG_BRANCH);
    Pos site = emit(g, 0x14000000);
    set_tag(g, TAG_STUB);
    if (pos) {
        patch(j, site, pos - 1, 0, 26);
        g->tag = old;
        return;
    }
    patch(j, site, site + 1, 0, 26);
    j->links[j->nlinks++] = (Link){site, b->pending};
    b->pending = j->nlinks;
    // The site is a word of this block: retiring the block cancels the link.
    g->block->out[g->nout++] = j->nlinks;
    imm(g, A, target);
    leave(g, XL_DISPATCH);
    g->tag = old;
}
static void poll(Gen *g) {
    if (!g->jit->poll) return;
    unsigned old = set_tag(g, TAG_POLL);
    emit(g, 0x39400000 | G_POLL << 10 | C << 5 | T); // LDRB w13, [x10, #poll]
    g->poll_site = 1 + emit(g, 0x35000000 | T);      // CBNZ w13, cold exit
    g->tag = old;
}
void poll_exit(Gen *g, uint64_t pc) {
    if (!g->poll_site) return;
    set_tag(g, TAG_STUB);
    patch(g->jit, g->poll_site - 1, g->jit->end, 5, 19);
    imm(g, A, pc);
    leave(g, XL_POLL);
}

static void indirect(Gen *g, unsigned rn, bool link) {
    poll(g);
    set_tag(g, TAG_INDIRECT);
    addi(g, A, read_gpr(g, rn, A, false), 0);
    if (link) {
        set_tag(g, TAG_LINK);
        imm(g, gpr_dest(g, 30, T, false), g->pc + 4);
    }
    if (g->jit->counts) {
        set_tag(g, TAG_PROFILE);
        ldr(g, T, C, G_IC_PROBES);
        addi(g, T, T, 1);
        str(g, T, C, G_IC_PROBES);
    }
    set_tag(g, TAG_INDIRECT);
    eor_lsr(g, T, A, A, IC_BITS); // xl_ic_index
    ubfx(g, T, T, 2, IC_BITS);
    addi(g, H, C, G_IC & ~4095);
    addi(g, H, H, G_IC & 4095);
    addr(g, H, H, T, 4);
    ldp_entry(g);
    eor_lsr(g, T, T, A, 0);
    Pos miss = emit(g, 0xb5000000 | T);
    Pos empty = emit(g, 0xb4000000 | H);
    br(g, H);
    patch(g->jit, miss, g->jit->end, 5, 19);
    patch(g->jit, empty, g->jit->end, 5, 19);
    if (g->jit->counts) {
        set_tag(g, TAG_PROFILE);
        ldr(g, T, C, G_IC_MISSES);
        addi(g, T, T, 1);
        str(g, T, C, G_IC_MISSES);
    }
    set_tag(g, TAG_STUB);
    ldr(g, H, C, G_INDIRECT);
    br(g, H);
}
static void branch(Gen *g) {
    uint32_t w = g->w;
    uint64_t pc = g->pc;
    if ((w & 0x7c000000) == 0x14000000) {
        int32_t delta = sext(bits(w, 0, 26), 26);
        if (delta <= 0) poll(g);
        set_tag(g, TAG_LINK);
        if (w >> 31) imm(g, gpr_dest(g, 30, A, false), pc + 4);
        direct(g, pc + (int64_t)delta * 4);
        return;
    }
    if ((w & 0xfe000000) == 0xd6000000) {
        indirect(g, bits(w, 5, 5), (w & 0xfffffc1f) == 0xd63f0000);
        return;
    }
    unsigned width = (w & 0x7e000000) == 0x36000000 ? 14 : 19;
    int32_t delta = sext(bits(w, 5, width), width);
    if (delta <= 0) poll(g);
    set_tag(g, TAG_BRANCH);
    uint32_t bw = w;
    if (w >> 24 != 0x54) bw = (w & ~31u) | read_gpr(g, w & 31, T, false);
    uint64_t target = pc + (int64_t)delta * 4;
    Pos pos = g->step ? 0 : target_pos(g, block_slot(g->jit, target));
    Pos taken = emit(g, bw);
    // Backward hot edges (including self-loops) usually already have code.
    // Link the condition itself if its signed immediate reaches that block.
    int32_t distance = (int32_t)pos - 1 - (int32_t)taken;
    int32_t reach = 1 << (width - 1);
    if (pos && distance >= -reach && distance < reach) {
        patch(g->jit, taken, pos - 1, 5, width);
        direct(g, pc + 4);
    } else {
        direct(g, pc + 4);
        patch(g->jit, taken, g->jit->end, 5, width);
        direct(g, target);
    }
}

static void system_reg(Gen *g) {
    uint32_t w = g->w, op = w & ~31u;
    unsigned r = w & 31;
    bool read = (w & (1u << 21)) != 0;
    set_tag(g, TAG_CONST);
    unsigned host = read ? gpr_dest(g, r, A, false) : read_gpr(g, r, A, false);
    switch (op) {
    case 0xd53bd040: ldr(g, host, C, G_TPIDR); break;
    case 0xd51bd040: str(g, host, C, G_TPIDR); break;
    case 0xd53b00e0: imm(g, host, 16); break; // DCZID_EL0.DZP
    // Darwin traps CTR_EL0; expose conservative 16-byte maintenance strides.
    // Cache maintenance is a guest no-op and writes are tracked by the MMU.
    case 0xd53b0020: imm(g, host, 0x80020002); break;
    default: emit(g, op | host); break;
    }
    if (read) save_gpr(g, r, host);
}

bool instruction(Gen *g, Decode d) {
    uint32_t w = g->w;
    uint64_t pc = g->pc;
    if (d.cls >= XL_AES && !(xl_host_hwcap() & xl_class_hwcap(d.cls))) d.cls = XL_ILLEGAL;
    g->tag = TAG_GUEST;
    switch (d.cls) {
    case XL_AES: case XL_PMULL: case XL_SHA1: case XL_SHA2: case XL_SHA512:
        emit(g, w); break;
    case XL_CRC32: case XL_INTEGER: case XL_FP: case XL_SIMD: remap(g, d.fields); break;
    case XL_MEM: case XL_VECMEM: case XL_STRUCT: memory_insn(g); break;
    case XL_LSE: g->tag = TAG_ATOMIC; lse_insn(g); break;
    case XL_EXCLUSIVE: case XL_ORDERED: g->tag = TAG_ATOMIC; atomic_insn(g, d.cls); break;
    case XL_BRANCH: branch(g); return true;
    case XL_PC_REL: {
        int delta = sext((bits(w, 5, 19) << 2) | bits(w, 29, 2), 21);
        g->tag = TAG_CONST;
        unsigned r = w & 31, out = gpr_dest(g, r, A, false);
        uint64_t value = w >> 31 ? (pc & GUEST_PAGE_MASK) + (int64_t)delta * GUEST_PAGE_SIZE : pc + delta;
        imm(g, out, value);
        save_gpr(g, r, out);
        break;
    }
    case XL_SYSTEM: system_reg(g); break;
    case XL_BARRIER: emit(g, w); break;
    case XL_HINT:
        g->tag = TAG_ATOMIC;
        if ((w & 0xfffff0ff) == 0xd503305f) str(g, Z, C, G_MON_SIZE); // CLREX
        break;
    case XL_SVC: case XL_BREAK: case XL_ILLEGAL: case XL_CLASS_UNKNOWN: case XL_NCLASSES:
        g->tag = TAG_STUB;
        imm(g, T, w);
        emit(g, 0xb9000000 | ((G_FAULT + 12) / 4) << 10 | C << 5 | T);
        imm(g, A, d.cls == XL_SVC ? pc + 4 : pc);
        leave(g, d.cls == XL_SVC ? XL_SYSCALL : d.cls == XL_BREAK ? XL_BRK : XL_UNDEF);
        return true;
    }
    return false;
}
