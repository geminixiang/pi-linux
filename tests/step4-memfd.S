// Verify anonymous file IO and execute a close-on-exec memfd through ProcFs.
.global _start
.text
_start:
    adr x0, name
    mov x1, #1
    mov x8, #279
    svc #0
    cmp x0, #3
    b.ne fail
    adr x1, script
    mov x2, #script_end-script
    mov x8, #64
    svc #0
    cmp x0, x2
    b.ne fail

    mov x0, #-100
    adr x1, fdpath
    mov x2, #0
    mov x8, #56
    svc #0
    cmp x0, #4
    b.ne fail
    sub sp, sp, #16
    mov x1, sp
    mov x2, #2
    mov x8, #63
    svc #0
    cmp x0, #2
    b.ne fail
    ldrh w4, [sp]
    mov w5, #0x2123
    cmp w4, w5
    b.ne fail
    mov x0, #4
    mov x8, #57
    svc #0
    cbnz x0, fail

    mov x0, #-100
    adr x1, exe
    mov x2, sp
    mov x3, #16
    mov x8, #78
    svc #0
    cmp x0, #9
    b.lt fail
    ldrb w0, [sp]
    cmp w0, #47
    b.ne fail

    adr x0, fdpath
    stp x0, xzr, [sp]
    mov x1, sp
    mov x2, #0
    mov x8, #221
    svc #0
fail:
    mov x0, #1
    mov x8, #94
    svc #0
.section .rodata
name: .asciz "fixture"
fdpath: .asciz "/proc/self/fd/3"
exe: .asciz "/proc/self/exe"
script: .ascii "#!/bin/probe\n"
script_end:
