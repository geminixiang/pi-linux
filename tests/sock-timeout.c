/* Same freestanding Linux arm64 ELF on pi-linux and the reference VM.
 * SO_RCVTIMEO and SO_SNDTIMEO: set and read back, and a blocking receive
 * fails EAGAIN once the timeout has passed (Rust's set_read_timeout, ureq). */
typedef unsigned long u64;
typedef long i64;
#define EAGAIN 11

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
    char msg[] = "socket timeout: failed at line 0000\n";
    for (unsigned i = sizeof msg - 3; i >= sizeof msg - 6; i--) {
        msg[i] = (char)('0' + line % 10); line /= 10;
    }
    SYS(64,2,msg,sizeof msg-1,0);
    finish(1);
}
#define CHECK(p) do { if (!(p)) failed(__LINE__); } while (0)

static u64 now_ms(void) { u64 ts[2]; CHECK(SYS(113,1,ts,0,0) == 0); return ts[0] * 1000 + ts[1] / 1000000; }

int guest_main(void) {
    long lsn = SYS(198,2,1,0,0), cli = SYS(198,2,1,0,0);          // socket(AF_INET, SOCK_STREAM)
    CHECK(lsn >= 0 && cli >= 0);
    u64 addr[2] = {2 | (0x0100007ful << 32), 0}, len = 16;          // 127.0.0.1, any port
    CHECK(SYS(200,lsn,addr,16,0) == 0 && SYS(201,lsn,1,0,0) == 0);
    CHECK(SYS(204,lsn,addr,&len,0) == 0 && SYS(203,cli,addr,16,0) == 0);
    long srv = SYS(202,lsn,0,0,0);
    CHECK(srv >= 0);

    i64 tv[2] = {0, 200000}, got[2] = {-1, -1};                    // 200 ms
    CHECK(SYS5(208,srv,1,20,tv,16) == 0);                          // SO_RCVTIMEO
    u64 glen = 16;
    CHECK(SYS5(209,srv,1,20,got,&glen) == 0 && glen == 16 && got[0] == 0 && got[1] == 200000);
    i64 snd[2] = {3, 0};
    CHECK(SYS5(208,cli,1,21,snd,16) == 0);                         // SO_SNDTIMEO
    CHECK(SYS5(209,cli,1,21,got,&glen) == 0 && got[0] == 3 && got[1] == 0);
    CHECK(SYS5(208,srv,1,20,tv,8) == -22);                         // too short: EINVAL

    char buf[16];
    u64 t0 = now_ms();
    CHECK(SYS5(207,srv,buf,sizeof buf,0,0) == -EAGAIN);             // recvfrom times out
    u64 waited = now_ms() - t0;
    CHECK(waited >= 150 && waited < 2000);
    t0 = now_ms();
    CHECK(SYS(63,srv,buf,sizeof buf,0) == -EAGAIN);                // read too
    waited = now_ms() - t0;
    CHECK(waited >= 150 && waited < 2000);
    CHECK(SYS(64,cli,"hi",2,0) == 2);
    CHECK(SYS(63,srv,buf,sizeof buf,0) == 2);                      // data before the timeout
    i64 off[2] = {0, 0};
    CHECK(SYS5(208,srv,1,20,off,16) == 0);
    CHECK(SYS5(209,srv,1,20,got,&glen) == 0 && got[0] == 0 && got[1] == 0);
    const char ok[] = "socket timeout: passed\n";
    SYS(64,1,ok,sizeof ok - 1,0);
    return 0;
}
__asm__(".text\n.global _start\n_start:\n bl guest_main\n mov x8,#94\n svc #0\n");
