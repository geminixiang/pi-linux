#include "cpu.h"

#ifdef __APPLE__
#define NAME(x) _##x
#else
#define NAME(x) x
#endif

    .text
    .p2align 2
    .global NAME(guest_enter)
    .global NAME(guest_leave)
    .global NAME(guest_mmu)

NAME(guest_enter):
    stp x19, x20, [sp, #-96]!
    stp x21, x22, [sp, #16]
    stp x23, x24, [sp, #32]
    stp x25, x26, [sp, #48]
    stp x27, x28, [sp, #64]
    stp x29, x30, [sp, #80]
    mov x19, x0
    mov x15, x1
    ldr x20, [x19, #G_SP]
    ldr x16, [x19, #G_NZCV]
    msr nzcv, x16
    ldp x0, x1, [x19]
    ldp x2, x3, [x19, #16]
    ldp x4, x5, [x19, #32]
    ldp x6, x7, [x19, #48]
    ldp x8, x9, [x19, #64]
    ldp x10, x11, [x19, #80]
    ldp x12, x13, [x19, #96]
    ldr x14, [x19, #112]
    ldp x21, x22, [x19, #168]
    ldp x23, x24, [x19, #184]
    // Host x25-x27 hold guest x15-x17 across the MMU's AAPCS64 call.
    ldp x25, x26, [x19, #120]
    ldr x27, [x19, #136]
    add x28, x19, #G_TLB
    br x15

    // x15 = next guest pc, x16 = reason for the exit.
NAME(guest_leave):
    stp x15, x16, [x19, #G_PC]
    mrs x15, nzcv
    str x15, [x19, #G_NZCV]
    str x20, [x19, #G_SP]
    stp x0, x1, [x19]
    stp x2, x3, [x19, #16]
    stp x4, x5, [x19, #32]
    stp x6, x7, [x19, #48]
    stp x8, x9, [x19, #64]
    stp x10, x11, [x19, #80]
    stp x12, x13, [x19, #96]
    str x14, [x19, #112]
    stp x21, x22, [x19, #168]
    stp x23, x24, [x19, #184]
    stp x25, x26, [x19, #120]
    str x27, [x19, #136]
    ldp x21, x22, [sp, #16]
    ldp x23, x24, [sp, #32]
    ldp x25, x26, [sp, #48]
    ldp x27, x28, [sp, #64]
    ldp x29, x30, [sp, #80]
    ldp x19, x20, [sp], #96
    ret

    // x15 = address, x16 = access descriptor (0 commits a split store).
    // Return host pointer in x17; preserve mapped guest regs and NZCV.
NAME(guest_mmu):
    stp x0, x1, [sp, #-144]!
    stp x2, x3, [sp, #16]
    stp x4, x5, [sp, #32]
    stp x6, x7, [sp, #48]
    stp x8, x9, [sp, #64]
    stp x10, x11, [sp, #80]
    stp x12, x13, [sp, #96]
    stp x14, x30, [sp, #112]
    mrs x17, nzcv
    stp x17, x29, [sp, #128]
    mov x0, x19
    mov x1, x15
    mov x2, x16
    bl NAME(mmu_access)
    mov x17, x0
    ldp x16, x29, [sp, #128]
    msr nzcv, x16
    ldp x14, x30, [sp, #112]
    ldp x12, x13, [sp, #96]
    ldp x10, x11, [sp, #80]
    ldp x8, x9, [sp, #64]
    ldp x6, x7, [sp, #48]
    ldp x4, x5, [sp, #32]
    ldp x2, x3, [sp, #16]
    ldp x0, x1, [sp], #144
    ret

#ifndef __APPLE__
    .section .note.GNU-stack,"",%progbits
#endif
