// One worker runs private W+X guest code while its sibling changes it.
// Unmap after the runner leaves that range, but before it leaves guest code.
.global _start
.text
.macro syscall nr
    mov x8, #\nr
    svc #0
.endm
.macro sync_code addr
    dc cvau, \addr
    dsb ish
    ic ivau, \addr
    dsb ish
    isb
.endm
_start:
    adrp x19, state
    add x19, x19, :lo12:state
    mov x0, #0
    mov x1, #4096
    mov x2, #7
    mov x3, #0x4022 // MAP_PRIVATE | MAP_ANON | MAP_NORESERVE
    mov x4, #-1
    mov x5, #0
    syscall 222
    cmp x0, #0
    b.le fail
    mov x20, x0
    adr x2, one
    ldp x3, x4, [x2]
    ldr w5, [x2, #16]
    stp x3, x4, [x20]
    str w5, [x20, #16]
    sync_code x20
    mov x0, #0
    mov x1, #0x4000
    mov x2, #3
    mov x3, #0x22
    mov x4, #-1
    mov x5, #0
    syscall 222
    cmp x0, #0
    b.le fail
    add x1, x0, #0x4000
    movz x0, #0xf00
    movk x0, #0x0031, lsl #16 // THREAD, PARENT_SETTID, CHILD_CLEARTID
    add x2, x19, #4
    mov x3, #0
    mov x4, x2
    syscall 220
    cbz x0, run
    tbnz x0, #63, fail
wait_first:
    ldar w0, [x19]
    cbz w0, wait_first
    adr x2, two
    ldr w2, [x2]
    str w2, [x20]
    sync_code x20
wait_second:
    ldar w0, [x19]
    cmp w0, #2
    b.ne wait_second
    mov x0, x20
    mov x1, #4096
    syscall 215
    cbnz x0, fail
    mov w0, #3
    stlr w0, [x19]
    add x21, x19, #4
join:
    ldar w2, [x21]
    cbz w2, finish
    mov x0, x21
    mov x1, #0
    mov x3, #0
    syscall 98
    b join
finish:
    mov x0, #0
    syscall 94
run:
    isb
    blr x20
    cmp x0, #1
    b.ne fail
    stlr w0, [x19]
again:
    isb
    blr x20
    cmp x0, #1
    b.eq again
    cmp x0, #2
    b.ne fail
    stlr w0, [x19]
wait_unmap:
    ldar w0, [x19]
    cmp w0, #3
    b.ne wait_unmap
    mov x0, #0
    syscall 93
fail:
    mov x0, #100
    syscall 94
.p2align 3
one:
    b 1f
1:  mov x0, #1
    ret
    mov x0, #2
    ret
two:
    .word 0x14000003 // B from one to the second return path
.bss
.p2align 3
state: .skip 8
