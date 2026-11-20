// A nonleader exec replaces the process and inherits its PID as its new TID.
.global _start
.text
.macro syscall nr
    mov x8, #\nr
    svc #0
.endm
_start:
    ldr x19, [sp, #8]
    ldr x21, [sp]
    cmp x21, #1
    b.ne replaced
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
    movk x0, #1, lsl #16
    mov x2, #0
    mov x3, #0
    mov x4, #0
    syscall 220
    tbnz x0, #63, fail
    cbz x0, replace
wait_for_exec:
    b wait_for_exec
replace:
    sub sp, sp, #32
    adr x2, arg
    stp x19, x2, [sp]
    stp xzr, xzr, [sp, #16]
    mov x0, x19
    mov x1, sp
    mov x2, #0
    syscall 221
    b fail
replaced:
    syscall 172
    mov x20, x0
    syscall 178
    cmp x0, x20
    b.ne fail
    mov x0, #0
    syscall 94
fail:
    mov x0, #100
    syscall 94
arg: .asciz "replaced"
