// The sibling stays in generated code while read() writes private, CODE and
// COW destinations. The profile gate expects stops only for CODE and COW.
.global _start
.text
.macro sys nr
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
    str wzr, [x19]
    str wzr, [x19, #4] // prefault private output
    mov w0, #7
    str w0, [x19, #8] // COW output, allocated before fork
    add x0, x19, #16
    mov x1, #0
    sys 59
    cbnz x0, fail
    add x0, x19, #24
    sys 59
    cbnz x0, fail

    mov x0, #0
    mov x1, #4096
    mov x2, #7
    mov x3, #0x22
    mov x4, #-1
    mov x5, #0
    sys 222
    cmp x0, #0
    b.le fail
    mov x20, x0
    adr x1, first
    ldr x1, [x1]
    str x1, [x20]
    sync_code x20
    mov x0, #0
    mov x1, #0x4000
    mov x2, #3
    sys 222
    cmp x0, #0
    b.le fail
    add x1, x0, #0x4000
    movz x0, #0xf00
    movk x0, #1, lsl #16 // CLONE_THREAD
    add x2, x19, #12
    mov x3, #0
    mov x4, #0
    sys 220
    tbnz x0, #63, fail
    cbz x0, sibling

wait_started:
    ldar w0, [x19]
    cbz w0, wait_started
    add x21, x19, #4
    adr x22, payload
    bl copy
wait_private:
    ldar w0, [x19]
    cmp w0, #2
    b.ne wait_private
    mov x21, x20
    adr x22, second
    bl copy
    sync_code x20
wait_code:
    ldar w0, [x19]
    cmp w0, #3
    b.ne wait_code

    mov x0, #17 // fork
    mov x1, #0
    sys 220
    tbnz x0, #63, fail
    cbz x0, child
    mov x23, x0
    add x21, x19, #8
    adr x22, payload
    bl copy
wait_cow:
    ldar w0, [x19]
    cmp w0, #4
    b.ne wait_cow
    ldr w0, [x19, #28] // release child to check its old bytes
    mov x1, x22
    mov x2, #4
    sys 64
    cmp x0, #4
    b.ne fail
    mov x0, x23
    add x1, x19, #32
    mov x2, #0
    mov x3, #0
    sys 260
    cmp x0, x23
    b.ne fail
    ldr w0, [x19, #32]
    cbnz w0, fail
    mov x0, #0
    sys 94

copy:
    ldr w0, [x19, #20]
    mov x1, x22
    mov x2, #4
    sys 64
    cmp x0, #4
    b.ne fail
    ldr w0, [x19, #16]
    mov x1, x21
    mov x2, #4
    sys 63
    cmp x0, #4
    b.ne fail
    ret

sibling:
    blr x20
    cmp x0, #1
    b.ne fail
    stlr w0, [x19]
    add x9, x19, #4
1:  ldar w0, [x9]
    cmp w0, #42
    b.ne 1b
    mov w0, #2
    stlr w0, [x19]
2:  isb
    blr x20
    cmp x0, #2
    b.ne 2b
    mov w0, #3
    stlr w0, [x19]
    add x9, x19, #8
3:  ldar w0, [x9]
    cmp w0, #42
    b.ne 3b
    mov w0, #4
    stlr w0, [x19]
4:  b 4b // keep the sibling live through wait4

child:
    ldr w0, [x19, #24]
    add x1, x19, #36
    mov x2, #4
    sys 63
    cmp x0, #4
    b.ne fail
    ldr w0, [x19, #8]
    cmp w0, #7
    b.ne fail
    mov x0, #0
    sys 94
fail:
    mov x0, #100
    sys 94
.p2align 3
first: mov x0, #1
    ret
second: mov x0, #2
payload: .word 42
.bss
.p2align 3
state: .skip 40
