// The fork starts from a translated RX view of a writable guest page.
// A child modification must neither execute stale code nor change the parent.
.global _start
.text
_start:
    mov x0, #0
    mov x1, #4096
    mov x2, #7
    mov x3, #0x22
    mov x4, #-1
    mov x5, #0
    mov x8, #222
    svc #0
    cmp x0, #0
    b.le fail
    mov x20, x0
    adr x1, first
    ldr x2, [x1]
    str x2, [x20]
    blr x20
    cmp w0, #1
    b.ne fail

    mov x0, #17
    mov x1, #0
    mov x8, #220
    svc #0
    cmp x0, #0
    b.lt fail
    b.eq child

    sub sp, sp, #16
    mov x1, sp
    mov x2, #0
    mov x3, #0
    mov x8, #260
    svc #0
    cmp x0, #0
    b.lt fail
    ldr w0, [sp]
    cmp w0, #512
    b.ne fail
    blr x20
    cmp w0, #1
    b.ne fail
    mov x0, #0
    b done
child:
    adr x1, second
    ldr w2, [x1]
    str w2, [x20]
    blr x20
    cmp w0, #2
    b.ne fail
    b done
fail:
    mov x0, #100
done:
    mov x8, #94
    svc #0
.p2align 3
first:
    mov w0, #1
    ret
second:
    mov w0, #2
