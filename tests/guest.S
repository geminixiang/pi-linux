    .text
    .global _start
_start:
#if defined(BAD_WRITE)
    adr x0, ro
    ldrb w1, [x0]   // fill a read-only TLB entry, then attempt to write
    strb w1, [x0]
#elif defined(BAD_EXEC)
    adr x0, ro
    br x0
#elif defined(BAD_SPLIT)
    adr x0, hi_end
    str xzr, [x0, #-4] // second half is in a separate read-only mapping
#elif defined(BAD_INSN)
    .inst 0xd53b4200    // MRS x0, NZCV (not part of the guest subset)
#elif defined(TLB_COLLISION)
    adrp x0, lo
    adrp x1, far
    mov w2, #13
    mov w3, #29
    strb w2, [x0]
    strb w3, [x1]
    ldrb w4, [x0]
    ldrb w5, [x1]
    cmp w2, w4
    b.ne bad
    cmp w3, w5
    b.ne bad
#else
    mov x16, sp
    tst x16, #15
    b.ne bad
    ldp x16, x18, [sp]
    cmp x16, #1
    b.ne bad
    ldrb w18, [x18]
    cbz w18, bad
    ldp x19, x20, [sp, #16]
    ldp x28, x29, [sp, #32]
    orr x19, x19, x20
    orr x28, x28, x29
    orr x19, x19, x28
    cbnz x19, bad

    adr x15, hi
    sub x15, x15, #7
    ldr x18, literal
    ldr x19, literal2
    cmp x18, x18
    stp x18, x19, [x15], #16
    b.ne bad // flags survive the split store including its commit
    ldp x28, x29, [x15, #-16]!
    eor x20, x28, x18
    cbnz x20, bad
    eor x20, x29, x19
    cbnz x20, bad
    mov w17, #-1
    add x20, x15, #8
    ldr x29, [x20, w17, sxtw #3]
    cmp x29, x18
    b.ne bad
    mov w16, #3
    ldrb w18, [x15, w16, uxtw]
    cmp w18, #0x44
    b.ne bad
    tbz x28, #63, bad
    tbnz x28, #0, bad
    adrp x30, subroutine
    add x30, x30, :lo12:subroutine
    blr x30
    cbnz x0, bad
    adr x18, message
    br x18
subroutine:
    mov x0, #0
    ret
literal:
    .quad 0x8877665544332210
literal2:
    .quad 0xfedcba9876543210
message:
    // Keep distinct values in each remapped and displaced guest register
    // across a split-store helper and a syscall/dispatcher round trip.
    mov x15, #15
    mov x16, #16
    mov x17, #17
    mov x25, #25
    mov x26, #26
    mov x27, #27
    adr x1, hi
    sub x1, x1, #4
    adr x29, text
    ldr x28, [x29]
    str x28, [x1]
    mov x0, #1
    mov x2, #8
    mov x8, #64
    svc #0
    cmp x0, #8
    b.ne bad
    cmp x15, #15
    b.ne bad
    cmp x16, #16
    b.ne bad
    cmp x17, #17
    b.ne bad
    cmp x25, #25
    b.ne bad
    cmp x26, #26
    b.ne bad
    cmp x27, #27
    b.ne bad
#endif
    mov x0, #0
    b exit
bad:
    mov x0, #23
exit:
    mov x8, #94
    svc #0
text:
    .ascii "edge-ok\n"

    .section .lo,"aw",%nobits
lo: .skip 4096
    .section .hi,"aw",%nobits
hi: .skip 4096
hi_end:
    .section .ro,"a",%progbits
ro: .word 0xd65f03c0
#ifdef TLB_COLLISION
    .section .far,"aw",%nobits
far: .skip 4096
#endif
    .section .note.GNU-stack,"",%progbits
