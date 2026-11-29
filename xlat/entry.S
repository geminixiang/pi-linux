#include "cpu.h"
#ifdef __APPLE__
#define NAME(s) _##s
#else
#define NAME(s) s
#endif
#ifdef __ANDROID__
    .section xlatrun,"ax",%progbits
#else
    .text
#endif
    .p2align 2
    .global NAME(xl_enter)
    .global NAME(xl_leave)
    .global NAME(xl_guard_resume)
    .global NAME(xl_mmu)
    .global NAME(xl_indirect)
    .global NAME(xl_cas)

NAME(xl_enter):
    stp x19, x20, [sp, #-176]!
    stp x21, x22, [sp, #16]
    stp x23, x24, [sp, #32]
    stp x25, x26, [sp, #48]
    stp x27, x28, [sp, #64]
    stp x29, x30, [sp, #80]
    stp d8, d9, [sp, #96]
    stp d10, d11, [sp, #112]
    stp d12, d13, [sp, #128]
    stp d14, d15, [sp, #144]
    mrs x12, fpcr
    mrs x13, fpsr
    stp x12, x13, [sp, #160]
    cbz x2, 1f
    mov x12, sp
    str x12, [x2]
1:  mov x10, x0
    mov x15, x1
    cbz w3, 2f
    isb
2:
    ldr x11, [x10, #G_SP]
    ldr x12, [x10, #G_NZCV]
    msr nzcv, x12
    ldr w12, [x10, #G_FPCR]
    ldr w13, [x10, #G_FPSR]
    msr fpcr, x12
    msr fpsr, x13
    .macro vector_lanes op
    \op q0, q1, [x10, #G_V]
    \op q2, q3, [x10, #(G_V+32)]
    \op q4, q5, [x10, #(G_V+64)]
    \op q6, q7, [x10, #(G_V+96)]
    \op q8, q9, [x10, #(G_V+128)]
    \op q10, q11, [x10, #(G_V+160)]
    \op q12, q13, [x10, #(G_V+192)]
    \op q14, q15, [x10, #(G_V+224)]
    \op q16, q17, [x10, #(G_V+256)]
    \op q18, q19, [x10, #(G_V+288)]
    \op q20, q21, [x10, #(G_V+320)]
    \op q22, q23, [x10, #(G_V+352)]
    \op q24, q25, [x10, #(G_V+384)]
    \op q26, q27, [x10, #(G_V+416)]
    \op q28, q29, [x10, #(G_V+448)]
    \op q30, q31, [x10, #(G_V+480)]
    .endm
    .macro gp op
    \op x0, x1, [x10]
    \op x2, x3, [x10, #16]
    \op x4, x5, [x10, #32]
    \op x6, x7, [x10, #48]
    \op x8, x9, [x10, #64]
    \op x16, x17, [x10, #128]
    \op x19, x20, [x10, #152]
    \op x21, x22, [x10, #168]
    \op x23, x24, [x10, #184]
    \op x25, x26, [x10, #80]      // guest x10/x11
    \op x29, x30, [x10, #232]
    .endm
    .macro hot op
    \op x27, [x10, #96]           // guest x12
    \op x28, [x10, #120]          // guest x15
    .endm
    vector_lanes ldp
    gp ldp
    hot ldr
    br x15

// x12 = target. Touch only the four JIT scratch registers; preserve NZCV.
// Walks the block table's linear-probe chain like probe() in table.c, until
// the key or an empty slot (a table is never full, and an old table, which
// lives until the arena is stopped, gets no more keys). A missing key or an
// unpublished placeholder falls through to the full dispatcher.
NAME(xl_indirect):
    ldr x14, [x10, #G_CACHE]
    add x14, x14, #XL_CACHE_TABLE
    ldar x14, [x14]
    lsr x15, x12, #2
    movz x13, #((XL_BLOCK_HASH >> 0) & 0xffff)
    movk x13, #((XL_BLOCK_HASH >> 16) & 0xffff), lsl #16
    movk x13, #((XL_BLOCK_HASH >> 32) & 0xffff), lsl #32
    movk x13, #((XL_BLOCK_HASH >> 48) & 0xffff), lsl #48
    mul x13, x13, x15
    ldr w15, [x14, #XL_TABLE_BITS]
    neg w15, w15  // LSRV masks the shift to six bits: 64 - table bits.
    lsr x13, x13, x15
3:  add x15, x14, #XL_TABLE_SLOTS   // x14 = table, x13 = slot index
    add x15, x15, x13, lsl #3
    ldar x15, [x15]
    cbz x15, 1f
    str x13, [x10, #G_SCRATCH]
    ldr x13, [x15, #XL_BLOCK_KEY]
    eor x13, x13, x12
    cbz x13, 4f
    ldr x13, [x10, #G_SCRATCH]
    add x13, x13, #1
    ldr w15, [x14, #XL_TABLE_BITS]
    lsr x15, x13, x15                // nonzero only past the last slot
    cbz x15, 3b
    mov x13, #0
    b 3b
4:  add x14, x15, #XL_BLOCK_POS
    ldar w14, [x14]
    cbz w14, 1f
    sub w14, w14, #1
    ldr x15, [x10, #G_CACHE]
    ldr x15, [x15, #XL_CACHE_EXEC]
    add x14, x15, x14, lsl #2
    eor x13, x12, x12, lsr #IC_BITS
    ubfx x13, x13, #2, #IC_BITS
    add x15, x10, #(G_IC & ~4095)
    add x15, x15, #(G_IC & 4095)
    add x15, x15, x13, lsl #4
    stp x12, x14, [x15]
    // Read the epoch after acquiring the published position. Like xl_enter,
    // synchronize when it changes and never remember an in-progress epoch.
    ldr x13, [x10, #G_CACHE]
    add x13, x13, #XL_CACHE_PUBLICATION
    ldar x13, [x13]
    ldr x15, [x10, #G_SEEN_PUBLICATION]
    eor x15, x15, x13
    cbz x15, 2f
    isb
    tbnz x13, #0, 2f
    str x13, [x10, #G_SEEN_PUBLICATION]
2:  br x14
1:  mov w13, #XL_INDIRECT_EXIT
    b NAME(xl_leave)

// x12 = next guest pc, x13 = exit reason.
NAME(xl_leave):
    str x12, [x10, #G_PC]
    mrs x12, nzcv
    str x12, [x10, #G_NZCV]
    str x11, [x10, #G_SP]
    gp stp
    hot str
    vector_lanes stp
    mrs x14, fpcr
    mrs x15, fpsr
    str w14, [x10, #G_FPCR]
    str w15, [x10, #G_FPSR]
    mov w0, w13
    b 1f
NAME(xl_guard_resume):
    mov w0, #10 // XL_GUARD_FAULT
1:  ldp x14, x15, [sp, #160]
    msr fpcr, x14
    msr fpsr, x15
    ldp d8, d9, [sp, #96]
    ldp d10, d11, [sp, #112]
    ldp d12, d13, [sp, #128]
    ldp d14, d15, [sp, #144]
    ldp x29, x30, [sp, #80]
    ldp x27, x28, [sp, #64]
    ldp x25, x26, [sp, #48]
    ldp x23, x24, [sp, #32]
    ldp x21, x22, [sp, #16]
    ldp x19, x20, [sp], #176
    ret

// x12 = address, w13 = access descriptor, x14 = continuation.
// Save only mapped volatile registers and NZCV across the general-regs-only helper.
NAME(xl_mmu):
    stp x0, x1, [sp, #-144]!
    stp x2, x3, [sp, #16]
    stp x4, x5, [sp, #32]
    stp x6, x7, [sp, #48]
    stp x8, x9, [sp, #64]
    stp x10, x11, [sp, #80]
    stp x12, x14, [sp, #96]
    stp x16, x17, [sp, #112]
    mrs x14, nzcv
    stp x14, x30, [sp, #128]
    mov x0, x10
    mov x1, x12
    mov w2, w13
    ldr x3, [x10, #G_DESIRED]
    bl NAME(xl_mmu_access)
    mov x14, x0
    ldp x15, x30, [sp, #128]
    msr nzcv, x15
    ldp x16, x17, [sp, #112]
    ldp x12, x13, [sp, #96]
    ldp x10, x11, [sp, #80]
    ldp x8, x9, [sp, #64]
    ldp x6, x7, [sp, #48]
    ldp x4, x5, [sp, #32]
    ldp x2, x3, [sp, #16]
    ldp x0, x1, [sp], #144
    cbnz x14, 1f
    ldr x12, [x10, #G_PC]
    mov w13, #1 // XL_FAULT
    b NAME(xl_leave)
1:  br x13

// Baseline Armv8 acquire/release CAS; the host monitor stays entirely in this stub.
NAME(xl_cas):
    .macro cmp_store sz, reg
1:  ldaxr\sz \reg\()4, [x0]
    cmp \reg\()4, \reg\()1
    b.ne 2f
    stlxr\sz w5, \reg\()2, [x0]
    cbnz w5, 1b
    mov w0, #0
    ret
2:  clrex
    mov w0, #1
    ret
    .endm
    cmp w3, #8
    b.eq 4f
    cmp w3, #4
    b.eq 5f
    cmp w3, #2
    b.eq 6f
    cmp_store b, w
4:  cmp_store , x
5:  cmp_store , w
6:  cmp_store h, w
#ifndef __APPLE__
    .section .note.GNU-stack,"",%progbits
#endif
