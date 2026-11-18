// Raw write on inherited stderr, as used by BusyBox for directory errors.
.global _start
.text
_start:
    mov x0, #2
    adr x1, diagnostic
    mov x2, #diagnostic_end - diagnostic
    mov x8, #64
    svc #0
    cmp x0, #diagnostic_end - diagnostic
    cset w0, eq
    mov x8, #94
    svc #0
diagnostic:
    .ascii "ls: /unreadable: Permission denied\n"
diagnostic_end:
