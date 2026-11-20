// A separate process group may be signaled and waited for by its group ID.
.global _start
.text
_start:
    mov x0, #0
    mov x8, #155 // getpgid
    svc #0
    mov x21, x0
    mov x0, #0
    mov x8, #156 // getsid
    svc #0
    cmp x0, x21
    b.ne fail

    sub sp, sp, #16
    mov w2, #123
    str w2, [sp]
    mov x0, #0
    mov x1, sp
    mov x8, #121 // sched_getparam(0, &param)
    svc #0
    cbnz x0, fail
    ldr w2, [sp]
    cbnz w2, fail
    mov x0, #0
    mov x8, #120 // sched_getscheduler(0)
    svc #0
    cbnz x0, fail
    add sp, sp, #16

    mov x0, #17
    mov x1, #0
    mov x8, #220 // clone(SIGCHLD)
    svc #0
    cmp x0, #0
    b.lt fail
    b.eq child
    mov x20, x0

    mov x1, #0
    mov x8, #154 // setpgid(child, child)
    svc #0
    cbnz x0, fail
    mov x0, x20
    mov x8, #155
    svc #0
    cmp x0, x20
    b.ne fail

    sub sp, sp, #16
    mov x0, #0
    mov x1, sp
    mov x2, #1
    mov x3, #0
    mov x8, #260 // wait4(0, WNOHANG) cannot see the child
    svc #0
    cmn x0, #10
    b.ne fail

    neg x0, x20
    mov x1, #9
    mov x8, #129 // kill(-child, SIGKILL)
    svc #0
    cbnz x0, fail
    neg x0, x20
    mov x1, sp
    mov x2, #0
    mov x3, #0
    mov x8, #260
    svc #0
    cmp x0, x20
    b.ne fail
    ldr w0, [sp]
    cmp w0, #9
    b.ne fail
    mov x0, #0
    b done
child:
    b child
fail:
    mov x0, #1
done:
    mov x8, #94
    svc #0
