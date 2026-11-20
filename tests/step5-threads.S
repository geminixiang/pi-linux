// Eight workers contend on the same Linux exclusive pair. They run with
// CLONE_SETTLS and one shared mm, then join through clear_child_tid and futex.
.global _start
.text
.macro syscall nr
    mov x8, #\nr
    svc #0
.endm
_start:
    adrp x19, words
    add x19, x19, :lo12:words
    syscall 172 // getpid
    mov x23, x0
    adr x1, handler
    sub sp, sp, #32
    stp x1, xzr, [sp]
    stp xzr, xzr, [sp, #16]
    mov x0, #10 // SIGUSR1
    mov x1, sp
    mov x2, #0
    mov x3, #8
    syscall 134
    cbnz x0, fail
    mov x0, #16 // register expedited private membarrier
    mov x1, #0
    mov x2, #0
    syscall 283
    cbnz x0, fail
    mov x0, #0
    mov x1, #0x10000
    mov x2, #3
    mov x3, #0x22
    mov x4, #-1
    mov x5, #0
    syscall 222
    cmp x0, #0
    b.le fail
    mov x20, x0
    mov x22, #0
clone:
    movz x0, #0x0f00
    movk x0, #0x0039, lsl #16 // THREAD | SETTLS | PARENT_SETTID | CHILD_CLEARTID
    add x3, x22, #1
    add x1, x20, x3, lsl #13
    add x2, x19, #4
    add x2, x2, x22, lsl #2
    mov x4, x2
    syscall 220
    cbz x0, worker
    tbnz x0, #63, fail
    add x22, x22, #1
    cmp x22, #8
    b.ne clone
    mov x0, #8 // drain mm runners at a safe point
    mov x1, #0
    mov x2, #0
    syscall 283
    cbnz x0, fail
    mov x0, x23
    ldr w1, [x19, #4]
    mov x2, #10
    syscall 131 // tgkill worker zero only
    cbnz x0, fail
    mov w1, #1
    add x3, x19, #36
    stlr w1, [x3]
    mov x22, #0
join:
    add x0, x19, #4
    add x0, x0, x22, lsl #2
    ldar w2, [x0]
    cbz w2, next
    mov x1, #0 // FUTEX_WAIT; no private flag, like clear_child_tid
    mov x3, #0
    syscall 98
    cbz x0, join
    cmn x0, #11
    b.ne fail
    b join
next:
    add x22, x22, #1
    cmp x22, #8
    b.ne join
    ldr w0, [x19]
    mov w1, #40000
    cmp w0, w1
    b.ne fail
    mov x0, #0
    syscall 94
worker:
    mrs x0, tpidr_el0
    add x1, x22, #1
    cmp x0, x1
    b.ne fail
    syscall 172
    cmp x0, x23
    b.ne fail
    syscall 178
    cmp x0, x23
    b.eq fail
    add x3, x19, #36
wait_gate:
    ldar w1, [x3]
    cbz w1, wait_gate
    cbnz x22, begin_count
    add x3, x19, #40
wait_signal:
    ldar w1, [x3]
    cbz w1, wait_signal
begin_count:
    mov x21, #5000
add_one:
    ldaxr w1, [x19]
    add w1, w1, #1
    stlxr w2, w1, [x19]
    cbnz w2, add_one
    subs x21, x21, #1
    b.ne add_one
    mov x0, #0
    syscall 93
handler:
    cmp x0, #10
    b.ne fail
    mrs x1, tpidr_el0
    cmp x1, #1
    b.ne fail
    add x3, x19, #40
    stlr w1, [x3]
    ret
fail:
    mov x0, #100
    syscall 94
.bss
.p2align 4
words:
    .skip 44
