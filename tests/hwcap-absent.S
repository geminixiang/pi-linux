// No argument: print AT_HWCAP from the initial auxv as 16 hex digits.
// One argument: run an instruction of a class the guest is not told about.
// The guest must die of SIGILL; the host process must survive.
//   s  SHA3 (EOR3)      m  SM4 (SM4E)      v  SVE (CNTD)
.text
.global _start
_start:
    ldr x9, [sp]                // argc
    cmp x9, #2
    b.hs absent
    add x10, sp, #16
    add x10, x10, x9, lsl #3    // past argv and its NULL
1:  ldr x11, [x10], #8          // skip envp
    cbnz x11, 1b
2:  ldp x11, x12, [x10], #16
    cbz x11, bad
    cmp x11, #16                // AT_HWCAP
    b.ne 2b
    adr x13, digits
    adr x14, line
    mov w15, #60
3:  lsr x16, x12, x15
    and x16, x16, #15
    ldrb w16, [x13, x16]
    strb w16, [x14], #1
    subs w15, w15, #4
    b.pl 3b
    mov x0, #1
    adr x1, line
    mov x2, #17
    mov x8, #64
    svc #0
    mov w0, #0
    b exit
absent:
    ldr x10, [sp, #16]
    ldrb w10, [x10]
    cmp w10, #'s'
    b.eq sha3
    cmp w10, #'m'
    b.eq sm4
    cmp w10, #'v'
    b.eq sve
bad:
    mov w0, #2
    b exit
sha3:
    .inst 0xce020c20            // eor3 v0.16b, v1.16b, v2.16b, v3.16b
    b survived
sm4:
    .inst 0xcec08420            // sm4e v0.4s, v1.4s
    b survived
sve:
    .inst 0x04e0e3e0            // cntd x0
survived:
    mov w0, #1
exit:
    mov x8, #93
    svc #0
.section .rodata
digits: .ascii "0123456789abcdef"
.data
line: .ascii "0000000000000000\n"
