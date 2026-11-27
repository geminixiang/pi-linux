/* Same freestanding Linux arm64 ELF on pi-linux and the reference VM.
 * Edge-triggered epoll reports an eventfd again after every write, also when
 * the counter was already nonzero. mio (tokio, so uv) wakes its poller that
 * way and never reads the eventfd; a missed edge leaves the runtime asleep.
 * New data on a socket the guest has already drained is an edge too: tokio
 * clears its readiness after a short read and waits for it (uv's downloads). */
typedef unsigned long u64;
#define EPOLLIN 1u
#define EPOLLET (1u << 31)

static long call(long n, long a, long b, long c, long d, long e) {
    register long x0 __asm__("x0") = a, x1 __asm__("x1") = b, x2 __asm__("x2") = c;
    register long x3 __asm__("x3") = d, x4 __asm__("x4") = e, x8 __asm__("x8") = n;
    __asm__ volatile("svc #0" : "+r"(x0) : "r"(x1), "r"(x2), "r"(x3), "r"(x4), "r"(x8) : "memory");
    return x0;
}
#define SYS(n,a,b,c,d) call(n,(long)(a),(long)(b),(long)(c),(long)(d),0)
static _Noreturn void finish(int status) { SYS(94,status,0,0,0); __builtin_unreachable(); }
static _Noreturn void failed(unsigned line) {
    char msg[] = "epoll edge: failed at line 0000\n";
    for (unsigned i = sizeof msg - 3; i >= sizeof msg - 6; i--) {
        msg[i] = (char)('0' + line % 10); line /= 10;
    }
    SYS(64,2,msg,sizeof msg-1,0);
    finish(1);
}
#define CHECK(p) do { if (!(p)) failed(__LINE__); } while (0)

static long wait_ms(long ep, int ms) {
    u64 ev[2];
    return call(22,ep,(long)ev,1,ms,0); // epoll_pwait, no mask
}
static void bump(long fd) { u64 one = 1; CHECK(SYS(64,fd,&one,8,0) == 8); }

int guest_main(void) {
    long ep = SYS(20,0,0,0,0), ev = SYS(19,0,04000,0,0); // epoll_create1, eventfd2(0, EFD_NONBLOCK)
    CHECK(ep >= 0 && ev >= 0);
    u64 watch[2] = {EPOLLIN | EPOLLET, 7};
    CHECK(SYS(21,ep,1,ev,watch) == 0);   // EPOLL_CTL_ADD
    CHECK(wait_ms(ep, 0) == 0);          // nothing yet
    bump(ev);
    CHECK(wait_ms(ep, 100) == 1);        // the first write is an edge
    CHECK(wait_ms(ep, 0) == 0);          // reported once
    bump(ev);                            // counter already nonzero: still an edge
    CHECK(wait_ms(ep, 100) == 1);
    CHECK(wait_ms(ep, 0) == 0);
    u64 value = 0;
    CHECK(SYS(63,ev,&value,8,0) == 8 && value == 2);
    CHECK(wait_ms(ep, 0) == 0);          // draining is not a readable edge

    // A TCP connection over loopback: drain, more data arrives, an edge again.
    long lsn = SYS(198,2,1,0,0), cli = SYS(198,2,1,0,0);          // socket(AF_INET, SOCK_STREAM)
    CHECK(lsn >= 0 && cli >= 0);
    u64 addr[2] = {2 | (0ul << 16) | (0x0100007ful << 32), 0};      // 127.0.0.1, port 0
    u64 len = 16;
    CHECK(SYS(200,lsn,addr,16,0) == 0 && SYS(201,lsn,1,0,0) == 0); // bind, listen
    CHECK(SYS(204,lsn,addr,&len,0) == 0);                          // getsockname
    CHECK(SYS(203,cli,addr,16,0) == 0);                            // connect
    long srv = SYS(202,lsn,0,0,0);                                  // accept
    CHECK(srv >= 0);
    u64 sock[2] = {EPOLLIN | EPOLLET, 8};
    CHECK(SYS(21,ep,1,srv,sock) == 0);
    char data[100] = {0}, got[200];
    CHECK(SYS(64,cli,data,100,0) == 100);
    CHECK(wait_ms(ep, 1000) == 1);
    CHECK(SYS(63,srv,got,sizeof got,0) == 100);                    // a short read: drained
    CHECK(SYS(64,cli,data,100,0) == 100);
    const u64 pause[2] = {0, 50000000};
    SYS(101,pause,0,0,0);                                           // the data is there before the wait
    CHECK(wait_ms(ep, 1000) == 1);
    CHECK(SYS(63,srv,got,sizeof got,0) == 100);
    const char ok[] = "epoll edge: passed\n";
    SYS(64,1,ok,sizeof ok - 1,0);
    return 0;
}
__asm__(".text\n.global _start\n_start:\n bl guest_main\n mov x8,#94\n svc #0\n");
