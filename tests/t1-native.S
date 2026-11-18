/* Copied to a W^X page by the T1 test. The middle word is replaced with
   the instruction under test; every other instruction is position-independent.
   x30 anchors the saved host stack across changes to guest SP. The C driver
   excludes x18 and x30 from the native operands. */
#ifdef __APPLE__
#define C(x) _##x
#else
#define C(x) x
#endif
.text
.p2align 2
.globl C(t1_native_begin), C(t1_native_word), C(t1_native_end)
C(t1_native_begin):
    sub sp, sp, #272
    stp x19, x20, [sp, #0]
    stp x21, x22, [sp, #16]
    stp x23, x24, [sp, #32]
    stp x25, x26, [sp, #48]
    stp x27, x28, [sp, #64]
    stp x29, x30, [sp, #80]
    stp q8, q9, [sp, #96]
    stp q10, q11, [sp, #128]
    stp q12, q13, [sp, #160]
    stp q14, q15, [sp, #192]
    mrs x1, fpcr
    mrs x2, fpsr
    stp x1, x2, [sp, #224]
    str x0, [sp, #240]
    mov x30, sp

    ldr x1, [x0, #264]
    msr nzcv, x1
    ldr w1, [x0, #280]
    ldr w2, [x0, #284]
    msr fpcr, x1
    msr fpsr, x2
    ldp q0, q1, [x0, #288]
    ldp q2, q3, [x0, #320]
    ldp q4, q5, [x0, #352]
    ldp q6, q7, [x0, #384]
    ldp q8, q9, [x0, #416]
    ldp q10, q11, [x0, #448]
    ldp q12, q13, [x0, #480]
    ldp q14, q15, [x0, #512]
    ldp q16, q17, [x0, #544]
    ldp q18, q19, [x0, #576]
    ldp q20, q21, [x0, #608]
    ldp q22, q23, [x0, #640]
    ldp q24, q25, [x0, #672]
    ldp q26, q27, [x0, #704]
    ldp q28, q29, [x0, #736]
    ldp q30, q31, [x0, #768]
    ldr x1, [x0, #248]
    mov sp, x1
    ldp x2, x3, [x0, #16]
    ldp x4, x5, [x0, #32]
    ldp x6, x7, [x0, #48]
    ldp x8, x9, [x0, #64]
    ldp x10, x11, [x0, #80]
    ldp x12, x13, [x0, #96]
    ldp x14, x15, [x0, #112]
    ldp x16, x17, [x0, #128]
    ldr x19, [x0, #152]
    ldp x20, x21, [x0, #160]
    ldp x22, x23, [x0, #176]
    ldp x24, x25, [x0, #192]
    ldp x26, x27, [x0, #208]
    ldp x28, x29, [x0, #224]
    ldp x0, x1, [x0, #0]
C(t1_native_word):
    nop

    stp x0, x1, [x30, #256]
    ldr x0, [x30, #240]
    stp x2, x3, [x0, #16]
    stp x4, x5, [x0, #32]
    stp x6, x7, [x0, #48]
    stp x8, x9, [x0, #64]
    stp x10, x11, [x0, #80]
    stp x12, x13, [x0, #96]
    stp x14, x15, [x0, #112]
    stp x16, x17, [x0, #128]
    str x19, [x0, #152]
    stp x20, x21, [x0, #160]
    stp x22, x23, [x0, #176]
    stp x24, x25, [x0, #192]
    stp x26, x27, [x0, #208]
    stp x28, x29, [x0, #224]
    ldp x1, x2, [x30, #256]
    stp x1, x2, [x0, #0]
    mov x1, sp
    mrs x2, nzcv
    str x1, [x0, #248]
    str x2, [x0, #264]
    mrs x1, fpcr
    mrs x2, fpsr
    str w1, [x0, #280]
    str w2, [x0, #284]
    stp q0, q1, [x0, #288]
    stp q2, q3, [x0, #320]
    stp q4, q5, [x0, #352]
    stp q6, q7, [x0, #384]
    stp q8, q9, [x0, #416]
    stp q10, q11, [x0, #448]
    stp q12, q13, [x0, #480]
    stp q14, q15, [x0, #512]
    stp q16, q17, [x0, #544]
    stp q18, q19, [x0, #576]
    stp q20, q21, [x0, #608]
    stp q22, q23, [x0, #640]
    stp q24, q25, [x0, #672]
    stp q26, q27, [x0, #704]
    stp q28, q29, [x0, #736]
    stp q30, q31, [x0, #768]

    mov sp, x30
    ldp x1, x2, [sp, #224]
    msr fpcr, x1
    msr fpsr, x2
    ldp q8, q9, [sp, #96]
    ldp q10, q11, [sp, #128]
    ldp q12, q13, [sp, #160]
    ldp q14, q15, [sp, #192]
    ldp x19, x20, [sp, #0]
    ldp x21, x22, [sp, #16]
    ldp x23, x24, [sp, #32]
    ldp x25, x26, [sp, #48]
    ldp x27, x28, [sp, #64]
    ldp x29, x30, [sp, #80]
    add sp, sp, #272
    ret
C(t1_native_end):
#ifndef __APPLE__
.section .note.GNU-stack,"",%progbits
#endif
