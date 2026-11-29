#include "emit.h"

// The access itself: through the host address in H, or, when INDEXED, through
// the guest address in A plus the addend in H (register-offset form; single
// registers only, pairs and structures have no such form).
static void transfer(Gen *g, Mem m, bool indexed) {
    if (m.structure) { emit(g, m.host_op | H << 5); return; }
    unsigned rt = m.rt, rt2 = m.rt2;
    if (!m.vec) {
        if (m.perm == XL_READ) {
            rt = gpr_dest(g, rt, T, false);
            if (m.pair) rt2 = gpr_dest(g, rt2, S, false);
        } else {
            rt = read_gpr(g, rt, T, false);
            if (m.pair) rt2 = read_gpr(g, rt2, S, false);
        }
    }
    uint32_t op = indexed ? (m.host_op & 0xc4c00000) | 0x38206800 | H << 16 | A << 5 : m.host_op | H << 5;
    emit(g, op | rt | (m.pair ? rt2 << 10 : 0));
    if (!m.vec && m.perm == XL_READ) {
        save_gpr(g, m.rt, rt);
        if (m.pair) save_gpr(g, m.rt2, rt2);
    }
}

static void writeback(Gen *g, Mem m) {
    if (!m.wb && !m.post_reg) return;
    set_tag(g, TAG_MEM_WB);
    unsigned r = read_gpr(g, m.rn, T, true);
    if (m.post_reg) addr(g, r, r, read_gpr(g, m.wb_reg, S, false), 0);
    else addi(g, r, r, m.wb);
    save_gpr(g, m.rn, r);
}
static void helper(Gen *g, unsigned op, bool entry) {
    if (entry) {
        imm(g, T, g->pc);
        str(g, T, C, G_PC);
    }
    imm(g, T, op);
    emit(g, 0x10000000 | (12u << 3) | H);  // ADR x14, after ldr/br
    ldr(g, S, C, G_MMU);
    br(g, S);
}

void memory_insn(Gen *g) {
    uint32_t w = g->w;
    unsigned op = bits(w, 22, 2), scale = w >> 30;
    Mem m = {.rt = w & 31, .rn = bits(w, 5, 5), .vec = bits(w, 26, 1)};
    set_tag(g, TAG_MEM_ADDR);
    if ((w & 0xbe000000) == 0x0c000000) {
        m.structure = true;
        m.bytes = xl_struct_bytes(w);
        m.perm = op & 1 ? XL_READ : XL_WRITE;
        if (bits(w,23,1)) {
            m.wb_reg = bits(w,16,5);
            m.post_reg = m.wb_reg != 31;
            if (!m.post_reg) m.wb = (int)m.bytes;
        }
        m.host_op = w & ~((1u << 23) | (31u << 16) | (31u << 5));
        addi(g, A, read_gpr(g, m.rn, T, true), 0);
    } else if ((w & 0x3b000000) == 0x18000000) {
        imm(g, A, g->pc + (int64_t)sext(bits(w, 5, 19), 19) * 4);
        unsigned sz = m.vec ? 2 + scale : scale == 1 ? 3 : 2;
        m.bytes = 1u << sz;
        m.perm = XL_READ;
        m.host_op = m.vec ? (scale == 2 ? 0x3dc00000 : 0x3d400000 | sz << 30)
                          : scale == 2 ? 0xb9800000 : 0x39400000 | sz << 30;
    } else {
        unsigned base = read_gpr(g, m.rn, T, true);
        int off = 0;
        if ((w & 0x3a000000) == 0x28000000) {
            m.pair = true;
            m.rt2 = bits(w, 10, 5);
            m.bytes = 2u << (m.vec ? 2 + scale : scale == 2 ? 3 : 2);
            m.perm = op & 1 ? XL_READ : XL_WRITE;
            m.host_op = (w & 0xc4400000) | 0x29000000;
            unsigned mode = bits(w, 23, 2);
            off = sext(bits(w, 15, 7), 7) * (int)(m.bytes / 2);
            if (mode & 1) m.wb = off;
            if (mode == 1) off = 0;
        } else {
            m.bytes = 1u << (m.vec && op >= 2 ? 4 : scale);
            m.perm = (m.vec ? op & 1 : op != 0) ? XL_READ : XL_WRITE;
            m.host_op = (w & 0xc4c00000) | 0x39000000;
            if (w & (1u << 24)) off = (int)(bits(w, 10, 12) * m.bytes);
            else if (w & (1u << 21)) {
                unsigned rm = read_gpr(g, bits(w, 16, 5), S, false);
                unsigned amount = bits(w, 12, 1) ? (unsigned)__builtin_ctz(m.bytes) : 0;
                emit(g, 0x8b200000 | rm << 16 | bits(w, 13, 3) << 13 | amount << 10 | base << 5 | A);
                base = A;
            } else {
                off = sext(bits(w, 12, 9), 9);
                unsigned mode = bits(w, 10, 2);
                if (mode & 1) m.wb = off;
                if (mode == 1) off = 0;
            }
        }
        if (off > 4095) {
            imm(g, S, (unsigned)off);
            addr(g, A, base, S, 0);
        } else addi(g, A, base, off);
    }
    Cold *c = &g->cold[g->ncold++];
    *c = (Cold){.m = m, .pc = g->pc};
    // One compare decides the page, the permission and page crossing: the
    // half of the first byte's slot for this access kind must hold the page of
    // the last byte. A crossing access misses because the refill never puts a
    // page in its lower neighbour's slot (mmu.c), and takes the cold path.
    set_tag(g, TAG_MEM_TLB);
    eor_lsr(g, T, A, A, TLB_BITS);
    ubfx(g, T, T, GUEST_PAGE_BITS, TLB_BITS);
    addi(g, H, C, G_TLB + (m.perm == XL_WRITE ? TLB_WRITE : 0));
    addr(g, H, H, T, 5);
    ldp_entry(g);
    set_tag(g, TAG_MEM_SPLIT); // independent of the load above
    if (m.bytes > 1) addi(g, S, A, (int)m.bytes - 1);
    and_page(g, S, m.bytes > 1 ? S : A);
    set_tag(g, TAG_MEM_TLB);
    eor_lsr(g, T, T, S, 0);
    c->bad_tag = emit(g, 0xb5000000 | T);
    set_tag(g, TAG_MEM_ACCESS);
    bool indexed = !m.pair && !m.structure;
    if (!indexed) addr(g, H, A, H, 0);
    transfer(g, m, indexed);
    c->done = g->jit->end;
    writeback(g, m);
}

void cold_paths(Gen *g) {
    for (unsigned i = 0; i < g->ncold; i++) {
        Cold c = g->cold[i];
        g->tag = TAG_COLD;
        Pos start = g->jit->end;
        patch(g->jit, c.bad_tag, start, 5, 19);
        g->pc = c.pc;
        helper(g, c.m.bytes | c.m.perm << 8, true);
        transfer(g, c.m, false);
        if (c.m.perm == XL_WRITE && c.m.bytes > 1) { // commit a store the helper split
            addi(g, T, A, (int)c.m.bytes - 1);
            eor_lsr(g, T, T, A, 0);
            emit(g, 0xd3400000 | 12 << 16 | 63 << 10 | T << 5 | T);
            patch(g->jit, emit(g, 0xb4000000 | T), c.done, 5, 19);
            helper(g, 0, false);
        }
        patch(g->jit, emit(g, 0x14000000), c.done, 0, 26);
    }
}

static void move_gpr(Gen *g, unsigned to, unsigned from) {
    if (to != from && to != Z) emit(g, 0xaa0003e0 | from << 16 | to); // MOV, including ZR
}

static void casp(Gen *g, unsigned rs, unsigned rt) {
    // A/T and H/S are two consecutive even-numbered pairs. x16 is a
    // guest-mapped register, so borrow it only around this inline operation.
    const unsigned base = 16;
    str(g, base, C, G_DESIRED);
    move_gpr(g, base, H);
    const unsigned guest[] = {rs, rs + 1, rt, rt + 1};
    const unsigned host[] = {A, T, H, S};
    for (unsigned i = 0; i < 4; ++i) {
        if (guest[i] == base) {
            g->regs |= UINT32_C(1) << base;
            ldr(g, host[i], C, G_DESIRED);
        } else move_gpr(g, host[i], read_gpr(g, guest[i], host[i], false));
    }
    emit(g, (g->w & ~0x001f03ffu) | A << 16 | base << 5 | H);
    ldr(g, base, C, G_DESIRED);
    for (unsigned i = 0; i < 2; ++i) {
        unsigned out = gpr_dest(g, guest[i], host[i], false);
        move_gpr(g, out, host[i]);
        save_gpr(g, guest[i], out);
    }
}

void lse_insn(Gen *g) {
    uint32_t w = g->w;
    unsigned rn = bits(w, 5, 5), rs = bits(w, 16, 5), rt = w & 31;
    bool exchange = (w & 0x30000000u) == 0;
    bool pair = exchange && !bits(w, 23, 1);
    unsigned bytes = pair ? 8u << bits(w, 30, 1) : 1u << (w >> 30);
    addi(g, A, read_gpr(g, rn, T, true), 0);
    helper(g, bytes | XL_WRITE << 8 | MM_ALIGNED, true);
    if (pair) { casp(g, rs, rt); return; }
    unsigned src = read_gpr(g, rs, T, false);
    unsigned dst = exchange ? read_gpr(g, rt, S, false) : gpr_dest(g, rt, S, false);
    emit(g, (w & ~0x001f03ffu) | src << 16 | H << 5 | dst);
    if (exchange) save_gpr(g, rs, src); else save_gpr(g, rt, dst);
}

void atomic_insn(Gen *g, enum XlClass cls) {
    uint32_t w = g->w;
    unsigned rt = w & 31, rn = bits(w, 5, 5), bytes = 1u << (w >> 30);
    bool load = bits(w, 22, 1);
    addi(g, A, read_gpr(g, rn, T, true), 0);
    unsigned op = bytes | (load ? XL_READ : XL_WRITE) << 8 | MM_ALIGNED;
    if (!load && cls == XL_EXCLUSIVE) {
        unsigned r = read_gpr(g, rt, S, false);
        if (r != S) emit(g, 0xaa0003e0 | r << 16 | S); // MOV (including ZR)
        if (bytes < 8) ubfx(g, S, S, 0, bytes * 8);
        str(g, S, C, G_DESIRED);
        helper(g, op | MM_STXR, true);
        unsigned status = bits(w, 16, 5), out = gpr_dest(g, status, T, false);
        if (out != Z) addi(g, out, H, -1);
        save_gpr(g, status, out);
        return;
    }
    helper(g, op, true);
    if (load) {
        unsigned out = gpr_dest(g, rt, T, false);
        // Record the loaded value even when the architectural destination is ZR.
        unsigned r = out == Z && cls == XL_EXCLUSIVE ? T : out;
        emit(g, (w & 0xc0000000) | 0x08dffc00 | H << 5 | r);
        if (cls == XL_EXCLUSIVE) {
            str(g, A, C, G_MON_ADDR);
            str(g, r, C, G_MON_VALUE);
            imm(g, S, bytes);
            str(g, S, C, G_MON_SIZE);
        }
        save_gpr(g, rt, out);
    } else {
        unsigned r = read_gpr(g, rt, T, false);
        emit(g, (w & 0xc0000000) | 0x089ffc00 | H << 5 | r);
    }
}
