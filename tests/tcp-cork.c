/* Same freestanding Linux arm64 ELF on pi-linux and the reference VM.
 * TCP_CORK: set and read back, and data written while corked reaches the peer
 * promptly once the cork is cleared, also on a connection that already carried
 * a corked request (apk's libfetch does this per package; macOS's TCP_NOPUSH
 * held such a request back about 5 s). Loopback, three rounds. */
typedef unsigned long u64;
typedef long i64;

static long call(long n, long a, long b, long c, long d, long e) {
    register long x0 __asm__("x0") = a, x1 __asm__("x1") = b, x2 __asm__("x2") = c;
    register long x3 __asm__("x3") = d, x4 __asm__("x4") = e, x8 __asm__("x8") = n;
    __asm__ volatile("svc #0" : "+r"(x0) : "r"(x1), "r"(x2), "r"(x3), "r"(x4), "r"(x8) : "memory");
    return x0;
}
#define SYS(n,a,b,c,d) call(n,(long)(a),(long)(b),(long)(c),(long)(d),0)
#define SYS5(n,a,b,c,d,e) call(n,(long)(a),(long)(b),(long)(c),(long)(d),(long)(e))
static _Noreturn void finish(int status) { SYS(94,status,0,0,0); __builtin_unreachable(); }
static _Noreturn void failed(unsigned line) {
    char msg[] = "tcp cork: failed at line 0000\n";
    for (unsigned i = sizeof msg - 3; i >= sizeof msg - 6; i--) {
        msg[i] = (char)('0' + line % 10); line /= 10;
    }
    SYS(64,2,msg,sizeof msg-1,0);
    finish(1);
}
#define CHECK(p) do { if (!(p)) failed(__LINE__); } while (0)

static u64 now_ms(void) { u64 ts[2]; CHECK(SYS(113,1,ts,0,0) == 0); return ts[0] * 1000 + ts[1] / 1000000; }
static int opt(long fd, int name) { int v = -1; u64 len = 4; CHECK(SYS5(209,fd,6,name,&v,&len) == 0 && len == 4); return v; }

int guest_main(void) {
    long lsn = SYS(198,2,1,0,0), cli = SYS(198,2,1,0,0);
    CHECK(lsn >= 0 && cli >= 0);
    u64 addr[2] = {2 | (0x0100007ful << 32), 0}, len = 16;
    CHECK(SYS(200,lsn,addr,16,0) == 0 && SYS(201,lsn,1,0,0) == 0);
    CHECK(SYS(204,lsn,addr,&len,0) == 0 && SYS(203,cli,addr,16,0) == 0);
    long srv = SYS(202,lsn,0,0,0);
    CHECK(srv >= 0);
    int one = 1, zero = 0;
    CHECK(opt(cli, 3) == 0);
    char buf[256];
    for (int round = 0; round < 3; round++) {
        CHECK(SYS5(208,cli,6,3,&one,4) == 0 && opt(cli, 3) == 1);             // TCP_CORK on
        for (int i = 0; i < 4; i++) CHECK(SYS(64,cli,"part-of-request,",16,0) == 16);
        CHECK(SYS5(208,cli,6,3,&zero,4) == 0 && opt(cli, 3) == 0);            // off: send now
        u64 t0 = now_ms();
        long got = 0;
        while (got < 64) { long n = SYS(63,srv,buf,sizeof buf,0); CHECK(n > 0); got += n; }
        CHECK(got == 64 && now_ms() - t0 < 1000);
        CHECK(SYS(64,srv,"reply",5,0) == 5 && SYS(63,cli,buf,sizeof buf,0) == 5);
    }
    const char ok[] = "tcp cork: passed\n";
    SYS(64,1,ok,sizeof ok - 1,0);
    return 0;
}
__asm__(".text\n.global _start\n_start:\n bl guest_main\n mov x8,#94\n svc #0\n");
