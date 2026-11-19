// Wait on inherited stdin, echo the byte, then exit with a nonzero status.
.global _start
.text
_start:
    sub sp, sp, #16
    mov x0, #0
    mov x1, sp
    mov x2, #1
    mov x8, #63
    svc #0
    cmp x0, #1
    b.ne fail
    mov x1, sp
    mov x2, #1
    mov x8, #64
    svc #0
    cmp x0, #1
    b.ne fail
    mov x0, #7
    b done
fail:
    mov x0, #99
done:
    mov x8, #94
    svc #0
