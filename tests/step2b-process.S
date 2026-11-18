// Freestanding Linux AArch64 T2: private memory, pipe EOF, wait and SIGCHLD.
.global _start
.text
.macro call nr
    mov x8, #\nr
    svc #0
.endm
.macro expect value
    cmp x0, #\value
    b.ne fail
.endm

_start:
    mov x28, #1
    adr x1, sig_mask
    mov x0, #0                  // SIG_BLOCK
    mov x2, #0
    mov x3, #8
    call 135
    expect 0
    mov x0, #17                 // SIGCHLD
    adr x1, sig_action
    mov x2, #0
    mov x3, #8
    call 134
    expect 0
    call 172
    mov x21, x0                 // parent PID; inherited register

    mov x28, #2
    adr x23, cell
    mov w0, #0x234
    str w0, [x23]
    adr x0, pipe_fds
    mov x1, #0
    call 59
    expect 0
    adr x9, pipe_fds
    ldp w24, w25, [x9]         // read, write
    mov x0, #17                 // only clone's exit signal
    mov x1, #0
    mov x2, #0
    mov x3, #0
    mov x4, #0
    call 220
    cbz x0, child
    tbnz x0, #63, fail
    mov x20, x0

    mov x28, #3
    mov x0, x25                 // parent must close its copy of writer
    call 57
    expect 0
    mov x0, x24
    mov x1, #11
    mov x2, #0x80000            // O_CLOEXEC
    call 24
    expect 11
    mov x0, x24
    call 57
    expect 0
    mov x24, #11
    mov x0, x24
    adr x1, pipe_buf
    mov x2, #4
    call 63
    expect 4
    adr x9, pipe_buf
    ldr w10, [x9]
    adr x9, message
    ldr w11, [x9]
    cmp w10, w11
    b.ne fail
    mov x0, x24
    adr x1, pipe_buf
    mov x2, #4
    call 63
    expect 0                    // EOF after child exits and closes writer

    mov x28, #4
    mov x0, #-1
    adr x1, wait_status
    mov x2, #0
    mov x3, #0
    call 260
    cmp x0, x20
    b.ne fail
    adr x9, wait_status
    ldr w10, [x9]
    mov w11, #(42 << 8)
    cmp w10, w11
    b.ne fail
    mov x0, #-1
    mov x1, #0
    mov x2, #1                  // WNOHANG
    mov x3, #0
    call 260
    cmn x0, #10                 // ECHILD after reaping
    b.ne fail
    ldr w0, [x23]
    expect 0x234               // child write did not modify parent's page

    mov x28, #5
    adr x9, handled
    ldr w0, [x9]
    expect 0                    // SIGCHLD still masked
    mov x22, #0x234
    fmov d0, x22
    mov x0, #1                  // SIG_UNBLOCK delivers the pending signal
    adr x1, sig_mask
    mov x2, #0
    mov x3, #8
    cmp x22, x22
    call 135
    b.ne fail                   // handler clobbers NZCV
    expect 0
    fmov x9, d0
    cmp x9, #0x234
    b.ne fail
    cmp x22, #0x234
    b.ne fail
    adr x9, handled
    ldr w0, [x9]
    expect 1
    mov x0, #0
    call 94

child:
    call 173
    cmp x0, x21
    b.ne fail
    ldr w0, [x23]
    expect 0x234
    mov w0, #0x5678
    str w0, [x23]
    mov x0, x24
    call 57
    expect 0
    mov x0, x25
    adr x1, message
    mov x2, #4
    call 64
    expect 4
    mov x0, #42
    call 94

handler:
    expect 17
    ldr w0, [x1, #8]           // si_code = CLD_EXITED
    expect 1
    ldr w0, [x1, #16]          // si_pid
    cmp w0, w20
    b.ne fail
    ldr w0, [x1, #24]          // si_status, not the wait status word
    expect 42
    adr x9, handled
    ldr w0, [x9]
    add w0, w0, #1
    str w0, [x9]
    mov x22, #99
    fmov d0, x22
    cmp x22, #1                 // rt_sigreturn must restore live NZCV
    ret

fail:
    mov x0, x28                 // stage number on failure
    call 94

.data
.balign 8
sig_action:
    .xword handler, 4, 0, 0      // SA_SIGINFO; use the platform trampoline
sig_mask:
    .xword (1 << 16)
message:
    .ascii "pong"
.bss
.balign 8
pipe_fds: .skip 8
pipe_buf: .skip 4
wait_status: .skip 4
cell: .skip 4
handled: .skip 4
