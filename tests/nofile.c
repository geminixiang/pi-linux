/* Same freestanding Linux arm64 ELF on pi-linux and the reference VM.
 * RLIMIT_NOFILE starts at 1024 open files, and a process may raise it well
 * beyond that, as Linux allows (hard limit 524288 in systemd and Docker).
 * Node raises it at start; Astro's build keeps more than 1024 files open. */
typedef unsigned long u64;
#define NOFILE 7
#define WANT 4096

static long call(long n, long a, long b, long c, long d) {
    register long x0 __asm__("x0") = a, x1 __asm__("x1") = b, x2 __asm__("x2") = c;
    register long x3 __asm__("x3") = d, x8 __asm__("x8") = n;
    __asm__ volatile("svc #0" : "+r"(x0) : "r"(x1), "r"(x2), "r"(x3), "r"(x8) : "memory");
    return x0;
}
#define SYS(n,a,b,c,d) call(n,(long)(a),(long)(b),(long)(c),(long)(d))
static _Noreturn void finish(int status) { SYS(94,status,0,0,0); __builtin_unreachable(); }
static _Noreturn void failed(unsigned line) {
    char msg[] = "nofile: failed at line 0000\n";
    for (unsigned i = sizeof msg - 3; i >= sizeof msg - 6; i--) {
        msg[i] = (char)('0' + line % 10); line /= 10;
    }
    SYS(64,2,msg,sizeof msg-1,0);
    finish(1);
}
#define CHECK(p) do { if (!(p)) failed(__LINE__); } while (0)

__asm__(".text\n.global _start\n_start:\n bl guest_main\n mov x8,#94\n svc #0\n");

int guest_main(void) {
    u64 old[2], next[2];
    CHECK(SYS(261,0,NOFILE,0,old) == 0); // prlimit64
    CHECK(old[0] == 1024 && old[1] >= WANT);
    long fd = SYS(56,-100,"/",040000,0); // O_DIRECTORY (arm64)
    CHECK(fd >= 0);
    long n = fd + 1;
    while (SYS(23,fd,0,0,0) >= 0) n++;
    CHECK(n == 1024); // the soft limit holds
    next[0] = WANT;
    next[1] = old[1];
    CHECK(SYS(261,0,NOFILE,next,0) == 0);
    long last = 0;
    while ((last = SYS(23,fd,0,0,0)) >= 0) n++;
    CHECK(last == -24 && n == WANT); // EMFILE at the raised limit
    const char ok[] = "nofile: passed\n";
    SYS(64,1,ok,sizeof ok - 1,0);
    return 0;
}
