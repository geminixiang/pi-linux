/* Same freestanding Linux arm64 ELF on pi-linux and the reference VM.
 * sched_yield returns 0 (it was ENOSYS: Go's runtime, ripgrep and other
 * spinning code call it thousands of times and ignored the error). */
static long call(long n) {
    register long x0 __asm__("x0") = 0, x8 __asm__("x8") = n;
    __asm__ volatile("svc #0" : "+r"(x0) : "r"(x8) : "memory");
    return x0;
}
static long write2(long fd, const char *s, long n) {
    register long x0 __asm__("x0") = fd, x1 __asm__("x1") = (long)s, x2 __asm__("x2") = n, x8 __asm__("x8") = 64;
    __asm__ volatile("svc #0" : "+r"(x0) : "r"(x1), "r"(x2), "r"(x8) : "memory");
    return x0;
}
int guest_main(void) {
    for (int i = 0; i < 1000; i++) {
        if (call(124) != 0) { write2(2, "sched_yield: failed\n", 20); return 1; }
    }
    write2(1, "sched_yield: passed\n", 20);
    return 0;
}
__asm__(".text\n.global _start\n_start:\n bl guest_main\n mov x8,#94\n svc #0\n");
