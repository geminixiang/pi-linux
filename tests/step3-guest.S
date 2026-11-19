/* Freestanding aarch64 guest: touch MiB of pages, then run that many
 * million loop iterations. Both inputs are decimal and passed as argv. */
    .text
    .global _start
    .type _start,%function
_start:
    ldr x0, [sp]
    cmp x0, #3
    b.ne bad_args
    ldr x0, [sp, #16]
    bl decimal
    mov x19, x0
    ldr x0, [sp, #24]
    bl decimal
    mov x20, x0
    cbz x19, spin

    // mmap(NULL, mib << 20, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANON, -1, 0)
    mov x0, #0
    lsl x1, x19, #20
    mov x2, #3
    mov x3, #0x22
    mov x4, #-1
    mov x5, #0
    mov x8, #222
    svc #0
    tbnz x0, #63, mmap_failed
    add x1, x0, x19, lsl #20
    mov w2, #0x57
1:  strb w2, [x0]
    add x0, x0, #4096
    cmp x0, x1
    b.ne 1b
spin:
    movz x0, #0x4240
    movk x0, #0xf, lsl #16
    mul x0, x20, x0
    cbz x0, 3f
2:  subs x0, x0, #1
    b.ne 2b
3:  mov x0, #1
    adr x1, done
    mov x2, #5
    mov x8, #64
    svc #0
    mov x0, #0
    b finish
mmap_failed:
    mov x0, #3
    b finish
bad_args:
    mov x0, #2
finish:
    mov x8, #94
    svc #0
    brk #0

// Reject non-decimal input or values above 10,000,000 before multiplying.
decimal:
    ldrb w1, [x0]
    cbz w1, bad_args
    mov x2, #0
    mov x3, #10
    movz x4, #0x9680
    movk x4, #0x98, lsl #16
4:  ldrb w1, [x0], #1
    cbz w1, 5f
    sub w1, w1, #'0'
    cmp w1, #9
    b.hi bad_args
    madd x2, x2, x3, x1
    cmp x2, x4
    b.hi bad_args
    b 4b
5:  mov x0, x2
    ret

    .section .rodata
 done: .ascii "done\n"
    .section .note.GNU-stack,"",%progbits
