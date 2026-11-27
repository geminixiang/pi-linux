/* Same freestanding Linux arm64 ELF on pi-linux and the reference VM.
 * An ioctl a file does not know fails ENOTTY, and FICLONE / FICLONERANGE on a
 * file system without reflinks fail EOPNOTSUPP. Python 3.14's Path.copy tries
 * FICLONE first and falls back only on the errors Linux gives; EINVAL made
 * every Path.copy of a file fail. Files in /tmp. */
typedef unsigned long u64;

static long call(long n, long a, long b, long c, long d, long e) {
    register long x0 __asm__("x0") = a, x1 __asm__("x1") = b, x2 __asm__("x2") = c;
    register long x3 __asm__("x3") = d, x4 __asm__("x4") = e, x8 __asm__("x8") = n;
    __asm__ volatile("svc #0" : "+r"(x0) : "r"(x1), "r"(x2), "r"(x3), "r"(x4), "r"(x8) : "memory");
    return x0;
}
#define SYS(n,a,b,c,d) call(n,(long)(a),(long)(b),(long)(c),(long)(d),0)
static _Noreturn void finish(int status) { SYS(94,status,0,0,0); __builtin_unreachable(); }
static _Noreturn void failed(unsigned line) {
    char msg[] = "ioctl unknown: failed at line 0000\n";
    for (unsigned i = sizeof msg - 3; i >= sizeof msg - 6; i--) {
        msg[i] = (char)('0' + line % 10); line /= 10;
    }
    SYS(64,2,msg,sizeof msg-1,0);
    finish(1);
}
#define CHECK(p) do { if (!(p)) failed(__LINE__); } while (0)

int guest_main(void) {
    long a = SYS(56,-100,"/tmp/ioctl-a",0x242,0644), b = SYS(56,-100,"/tmp/ioctl-b",0x242,0644); // O_RDWR|O_CREAT|O_TRUNC
    CHECK(a >= 0 && b >= 0 && SYS(64,a,"data",4,0) == 4);
    CHECK(SYS(29,b,0x40049409,a,0) == -95);                             // FICLONE: EOPNOTSUPP
    u64 range[4] = {(u64)a, 0, 4, 0};
    CHECK(SYS(29,b,0x4020940d,range,0) == -95);                          // FICLONERANGE
    CHECK(SYS(29,a,0x12345678,0,0) == -25);                              // unknown: ENOTTY
    CHECK(SYS(29,a,0x5413,0,0) == -25);                                  // TIOCGWINSZ on a file
    int pipefd[2]; CHECK(SYS(59,pipefd,0,0,0) == 0);
    CHECK(SYS(29,pipefd[0],0x12345678,0,0) == -25);
    const char ok[] = "ioctl unknown: passed\n";
    SYS(64,1,ok,sizeof ok - 1,0);
    return 0;
}
__asm__(".text\n.global _start\n_start:\n bl guest_main\n mov x8,#94\n svc #0\n");
