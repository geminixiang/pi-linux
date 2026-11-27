/* Stands in for BusyBox in the embed install test: `busybox tar -xzf ARCHIVE`
 * succeeds when the archive starts with 'o' and fails with a message otherwise,
 * so the install path is tested without the Alpine archive. */
static long call(long n, long a, long b, long c, long d) {
    register long x0 __asm__("x0") = a, x1 __asm__("x1") = b, x2 __asm__("x2") = c;
    register long x3 __asm__("x3") = d, x8 __asm__("x8") = n;
    __asm__ volatile("svc #0" : "+r"(x0) : "r"(x1), "r"(x2), "r"(x3), "r"(x8) : "memory");
    return x0;
}
#define SYS(n,a,b,c,d) call(n,(long)(a),(long)(b),(long)(c),(long)(d))

int guest_main(int argc, char **argv) {
    char first = 0;
    long fd = argc == 4 ? SYS(56, -100, argv[3], 0, 0) : -1; // openat(AT_FDCWD, archive, O_RDONLY)
    if (fd >= 0 && SYS(63, fd, &first, 1, 0) == 1 && first == 'o') return 0;
    static const char msg[] = "fake tar: bad archive\n";
    SYS(64, 2, msg, sizeof msg - 1, 0);
    return 1;
}
__asm__(".text\n.global _start\n_start:\n ldr x0,[sp]\n add x1,sp,#8\n bl guest_main\n mov x8,#94\n svc #0\n");
