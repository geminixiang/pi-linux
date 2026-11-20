// Native reference: a non-PRIVATE futex on private anonymous memory must
// stay wakeable after fork + COW. An argument instead checks MAP_SHARED
// anonymous backing through an executable alias in the other process.
.global _start
.text
.macro syscall nr
    mov x8, #\nr
    svc #0
.endm
_start:
    ldr x21, [sp]
    cmp x21, #1
    cset x22, ne
    mov x0, #0
    mov x1, #4096
    mov x2, #3
    cmp x21, #1
    mov x3, #0x22 // MAP_PRIVATE | MAP_ANONYMOUS
    mov x4, #0x21 // MAP_SHARED | MAP_ANONYMOUS
    csel x3, x3, x4, eq
    mov x4, #-1
    mov x5, #0
    syscall 222
    cmp x0, #0
    mov x19, #10 // mmap failed
    b.le fail
    mov x20, x0
    cmp x21, #1
    b.ne shared_code

    // A guest thread waits at +0; CMP_REQUEUE confirms it actually parked
    // and moves it to +4 before the fork. Both operations omit PRIVATE.
    mov x0, #0x0f00 // CLONE_VM | CLONE_FS | CLONE_FILES | CLONE_SIGHAND
    orr x0, x0, #0x10000 // CLONE_THREAD
    add x1, x20, #4096
    mov x2, #0
    mov x3, #0
    mov x4, #0
    syscall 220
    cbz x0, waiter
    mov x19, #11
    tbnz x0, #63, fail
requeue:
    mov x0, x20
    mov x1, #4 // FUTEX_CMP_REQUEUE
    mov x2, #0
    mov x3, #1
    add x4, x20, #4
    mov x5, #0
    syscall 98
    cbz x0, requeue
    cmp x0, #1
    mov x19, #12
    b.ne fail

    // The child parks on a pipe until after the parent COWs the futex page.
    sub sp, sp, #16
    mov x0, sp
    mov x1, #0
    syscall 59 // pipe2
    mov x19, #13
    cbnz x0, fail
    mov x0, #17
    mov x1, #0
    syscall 220
    cbz x0, hold_frame
    mov x19, #14
    tbnz x0, #63, fail
    mov x21, x0
    mov w6, #1
    str w6, [x20, #8] // COW, without changing the futex word
    add x0, x20, #4
    mov x1, #1 // FUTEX_WAKE
    mov x2, #1
    syscall 98
    mov x19, #15
    cmp x0, #1
    b.ne fail
    ldr w0, [sp, #4]
    add x1, x20, #8
    mov x2, #1
    syscall 64
    mov x0, x21
    b reap
hold_frame:
    ldr w0, [sp]
    add x1, x20, #16
    mov x2, #1
    syscall 63
    sub x0, x0, #1
    b exit
waiter:
    mov x0, x20
    mov x1, #0 // FUTEX_WAIT
    mov x2, #0
    mov x3, #0
    syscall 98
    cbz x0, thread_exit
    mov x19, #16
    b fail
thread_exit:
    syscall 93

shared_code:
    adr x6, code1
    ldr x6, [x6]
    str x6, [x20]
    dc cvau, x20
    dsb ish
    sub sp, sp, #16
    mov x0, sp
    mov x1, #0
    syscall 59
    mov x19, #21
    cbnz x0, fail
    mov x0, #17
    mov x1, #0
    syscall 220
    cbz x0, edit_code
    mov x19, #17
    tbnz x0, #63, fail
    mov x21, x0
    mov x0, x20
    mov x1, #4096
    mov x2, #5 // RX only in the parent; the child retains RW
    syscall 226
    mov x19, #18
    cbnz x0, fail
    ic ivau, x20
    dsb ish
    isb
    blr x20
    mov x19, #22
    cmp x0, #1
    b.ne fail
    ldr w0, [sp, #4]
    mov x1, sp
    add x1, x1, #8
    mov x2, #1
    syscall 64
    mov x19, #23
    cmp x0, #1
    b.ne fail
    mov x0, x21
reap:
    sub sp, sp, #16
    mov x1, sp
    mov x2, #0
    mov x3, #0
    syscall 260
    mov x19, #19
    tbnz x0, #63, fail
    ldr w0, [sp]
    cbnz w0, fail
    cbz x22, done
    ic ivau, x20
    dsb ish
    isb
    blr x20
    mov x19, #20
    cmp x0, #2
    b.ne fail
    b done
edit_code:
    ldr w0, [sp]
    add x1, sp, #8
    mov x2, #1
    syscall 63
    mov x19, #24
    cmp x0, #1
    b.ne fail
    adr x6, code2
    ldr w6, [x6]
    str w6, [x20]
    dc cvau, x20
    dsb ish
    mov x0, #0
    b exit
fail:
    mov x0, x19
    b exit
done:
    mov x0, #0
exit:
    syscall 94
.p2align 3
code1:
    mov x0, #1
    ret
code2:
    mov x0, #2
