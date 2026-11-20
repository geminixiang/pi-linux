// Run natively and translated: CNTFRQ must be nonzero and CNTVCT must advance.
.text
.global _start
_start:
    mrs x9, cntfrq_el0
    cbz x9, bad
    isb
    mrs x10, cntvct_el0
    mov w12, #4096
1:  subs w12, w12, #1
    b.ne 1b
    isb
    mrs x11, cntvct_el0
    cmp x11, x10
    b.ls bad
    mov w0, #0
    b exit
bad:
    mov w0, #1
exit:
    mov x8, #93
    svc #0
