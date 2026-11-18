    .text
    .global _start
    .type _start,%function
_start:
    bl bench
    bl checksum
    mov x0, #0
    mov x8, #94
    svc #0
    brk #0

    .global output
    .type output,%function
output:
    mov x2, x1
    mov x1, x0
    mov x0, #1
    mov x8, #64
    svc #0
    ret

    .section .note.GNU-stack,"",%progbits
