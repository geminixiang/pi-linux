/* Same freestanding Linux arm64 ELF on pi-linux and the reference VM.
 * SO_DOMAIN, SO_PROTOCOL and SO_REUSEPORT. Python's socket(fileno=fd) asks
 * for the domain and protocol (asyncio, socket.fromfd, test_socket's detach),
 * and servers set SO_REUSEPORT; both were ENOPROTOOPT. */
typedef unsigned long u64;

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
    char msg[] = "socket info: failed at line 0000\n";
    for (unsigned i = sizeof msg - 3; i >= sizeof msg - 6; i--) {
        msg[i] = (char)('0' + line % 10); line /= 10;
    }
    SYS(64,2,msg,sizeof msg-1,0);
    finish(1);
}
#define CHECK(p) do { if (!(p)) failed(__LINE__); } while (0)

static int get(long fd, int name) { int v = -1; u64 len = 4; CHECK(SYS5(209,fd,1,name,&v,&len) == 0 && len == 4); return v; }

int guest_main(void) {
    long t = SYS(198,2,1,0,0), u = SYS(198,10,2,0,0), x = SYS(198,2,1,6,0);  // TCP, UDP6, TCP with proto 6
    int sv[2]; CHECK(t >= 0 && u >= 0 && x >= 0 && SYS(199,1,2,0,sv) == 0);     // AF_UNIX SOCK_DGRAM pair
    CHECK(get(t, 39) == 2 && get(t, 38) == 6 && get(t, 3) == 1);              // SO_DOMAIN, SO_PROTOCOL, SO_TYPE
    CHECK(get(u, 39) == 10 && get(u, 38) == 17 && get(u, 3) == 2);
    CHECK(get(x, 38) == 6);
    CHECK(get(sv[0], 39) == 1 && get(sv[0], 38) == 0 && get(sv[0], 3) == 2);
    int one = 1, ro = 1;
    CHECK(SYS5(208,t,1,39,&ro,4) == -92);                                     // read-only: ENOPROTOOPT
    CHECK(get(t, 15) == 0);                                                    // SO_REUSEPORT
    CHECK(SYS5(208,t,1,15,&one,4) == 0 && get(t, 15) == 1);
    u64 addr[2] = {2 | (0x0100007ful << 32), 0}, len = 16;
    long a = SYS(198,2,1,0,0), b = SYS(198,2,1,0,0);
    CHECK(SYS5(208,a,1,15,&one,4) == 0 && SYS5(208,b,1,15,&one,4) == 0);
    CHECK(SYS(200,a,addr,16,0) == 0 && SYS(204,a,addr,&len,0) == 0 && SYS(200,b,addr,16,0) == 0);  // same port twice
    const char ok[] = "socket info: passed\n";
    SYS(64,1,ok,sizeof ok - 1,0);
    return 0;
}
__asm__(".text\n.global _start\n_start:\n bl guest_main\n mov x8,#94\n svc #0\n");
