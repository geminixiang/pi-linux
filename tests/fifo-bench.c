/* Freestanding Linux arm64 microbenchmark, the same ELF natively and under
 * pi-linux: anonymous pipe round trip and throughput (the path FIFOs share),
 * named FIFO throughput, and FIFO open+close pairs per second. Prints
 * "name value unit". Arguments: a directory for the FIFO (default /tmp), and
 * "pipes" to run only the anonymous pipe part (for builds without FIFOs). */
typedef unsigned long u64;
static long call(long n, long a, long b, long c, long d, long e, long f) {
    register long x0 __asm__("x0") = a, x1 __asm__("x1") = b, x2 __asm__("x2") = c;
    register long x3 __asm__("x3") = d, x4 __asm__("x4") = e, x5 __asm__("x5") = f, x8 __asm__("x8") = n;
    __asm__ volatile("svc #0" : "+r"(x0) : "r"(x1), "r"(x2), "r"(x3), "r"(x4), "r"(x5), "r"(x8) : "memory");
    return x0;
}
#define SYS(n,a,b,c,d) call(n,(long)(a),(long)(b),(long)(c),(long)(d),0,0)
static _Noreturn void finish(int s) { SYS(93,s,0,0,0); __builtin_unreachable(); }
static _Noreturn void failed(unsigned line) {
    char msg[] = "fifo-bench: failed at line 0000\n";
    for (unsigned i = 30; i >= 27; i--) { msg[i] = (char)('0' + line % 10); line /= 10; }
    SYS(64,2,msg,sizeof msg-1,0);
    SYS(94,1,0,0,0);
    __builtin_unreachable();
}
#define CHECK(p) do { if (!(p)) failed(__LINE__); } while (0)
static u64 now(void) { u64 t[2]; SYS(113,1,t,0,0); return t[0] * 1000000000ul + t[1]; }
static void print(const char *name, u64 milli, const char *unit) {
    char buf[96];
    int n = 0;
    while (*name) buf[n++] = *name++;
    buf[n++] = ' ';
    char digits[24];
    int d = 0;
    u64 whole = milli / 1000;
    do { digits[d++] = (char)('0' + whole % 10); whole /= 10; } while (whole);
    while (d) buf[n++] = digits[--d];
    buf[n++] = '.';
    buf[n++] = (char)('0' + milli / 100 % 10);
    buf[n++] = (char)('0' + milli / 10 % 10);
    buf[n++] = (char)('0' + milli % 10);
    buf[n++] = ' ';
    while (*unit) buf[n++] = *unit++;
    buf[n++] = '\n';
    SYS(64,1,buf,n,0);
}
static long fork_(void) { long pid = SYS(220,17,0,0,0); CHECK(pid >= 0); return pid; }
static void reap(long pid) { int s = -1; CHECK(SYS(260,pid,&s,0,0) == pid && s == 0); }
static void full_read(long fd, char *buf, long n) { while (n) { long r = SYS(63,fd,buf,n,0); CHECK(r > 0); buf += r; n -= r; } }
static char chunk[65536];

// Bytes from a child writing `total` into wfd, read here from rfd.
static u64 stream(long rfd, long wfd, long total) {
    long pid = fork_();
    if (!pid) {
        SYS(57,rfd,0,0,0);
        for (long sent = 0; sent < total;) { long w = SYS(64,wfd,chunk,sizeof chunk,0); CHECK(w > 0); sent += w; }
        finish(0);
    }
    SYS(57,wfd,0,0,0);
    u64 start = now();
    for (long got = 0; got < total;) { long r = SYS(63,rfd,chunk,sizeof chunk,0); CHECK(r > 0); got += r; }
    u64 ns = now() - start;
    reap(pid);
    SYS(57,rfd,0,0,0);
    return ns;
}

int guest_main(int argc, char **argv) {
    const char *dir = argc > 1 ? argv[1] : "/tmp";
    int pipes_only = argc > 2 && argv[2][0] == 'p';
    long rounds = 20000, total = 128l << 20;
    int p1[2], p2[2];
    CHECK(SYS(59,p1,0,0,0) == 0 && SYS(59,p2,0,0,0) == 0);
    long pid = fork_();
    char c = 'x';
    if (!pid) {
        for (long i = 0; i < rounds; i++) { full_read(p1[0], &c, 1); CHECK(SYS(64,p2[1],&c,1,0) == 1); }
        finish(0);
    }
    u64 start = now();
    for (long i = 0; i < rounds; i++) { CHECK(SYS(64,p1[1],&c,1,0) == 1); full_read(p2[0], &c, 1); }
    u64 ns = now() - start;
    reap(pid);
    print("pipe_rtt", ns / rounds, "us");
    for (int i = 0; i < 2; i++) { SYS(57,p1[i],0,0,0); SYS(57,p2[i],0,0,0); }
    CHECK(SYS(59,p1,0,0,0) == 0);
    print("pipe_mbps", (u64)total * 1000 / 1048576 * 1000000000ul / stream(p1[0], p1[1], total), "MiB/s");
    if (pipes_only) return 0;

    char path[256];
    int n = 0;
    while (dir[n]) { path[n] = dir[n]; n++; }
    const char name[] = "/pl-fifo-bench";
    for (int i = 0; i < (int)sizeof name; i++) path[n + i] = name[i];
    SYS(35,-100,path,0,0);
    CHECK(SYS(33,-100,path,0010600,0) == 0); // mkfifo
    long r = SYS(56,-100,path,04000,0), w = SYS(56,-100,path,1,0); // nonblocking reader, then a writer
    CHECK(r >= 0 && w >= 0);
    CHECK(SYS(25,r,4,0,0) == 0); // F_SETFL: blocking reads
    print("fifo_mbps", (u64)total * 1000 / 1048576 * 1000000000ul / stream(r, w, total), "MiB/s");
    long opens = 20000;
    start = now();
    for (long i = 0; i < opens; i++) {
        long a = SYS(56,-100,path,04000,0), b = SYS(56,-100,path,1 | 04000,0);
        CHECK(a >= 0 && b >= 0);
        SYS(57,b,0,0,0); SYS(57,a,0,0,0);
    }
    ns = now() - start;
    print("fifo_open_pairs_per_s", (u64)opens * 1000000000ul / ns * 1000, "pair/s");
    SYS(35,-100,path,0,0);
    return 0;
}
__asm__(".text\n.global _start\n_start:\n ldr x0,[sp]\n add x1,sp,#8\n bl guest_main\n mov x8,#94\n svc #0\n");
