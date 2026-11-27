/* Same freestanding Linux arm64 ELF on pi-linux and the reference VM.
 * IP_MTU_DISCOVER and IP_RECVERR (and the IPv6 pair) on UDP sockets: set,
 * read back, and the socket still carries a datagram. BIND's dig and other
 * libuv UDP users set them and give up ("invalid protocol") when refused. */
typedef unsigned long u64;

static long call(long n, long a, long b, long c, long d, long e, long f) {
    register long x0 __asm__("x0") = a, x1 __asm__("x1") = b, x2 __asm__("x2") = c;
    register long x3 __asm__("x3") = d, x4 __asm__("x4") = e, x5 __asm__("x5") = f, x8 __asm__("x8") = n;
    __asm__ volatile("svc #0" : "+r"(x0) : "r"(x1), "r"(x2), "r"(x3), "r"(x4), "r"(x5), "r"(x8) : "memory");
    return x0;
}
#define SYS(n,a,b,c,d) call(n,(long)(a),(long)(b),(long)(c),(long)(d),0,0)
#define SYS5(n,a,b,c,d,e) call(n,(long)(a),(long)(b),(long)(c),(long)(d),(long)(e),0)
static _Noreturn void finish(int status) { SYS(94,status,0,0,0); __builtin_unreachable(); }
static _Noreturn void failed(unsigned line) {
    char msg[] = "udp options: failed at line 0000\n";
    for (unsigned i = sizeof msg - 3; i >= sizeof msg - 6; i--) {
        msg[i] = (char)('0' + line % 10); line /= 10;
    }
    SYS(64,2,msg,sizeof msg-1,0);
    finish(1);
}
#define CHECK(p) do { if (!(p)) failed(__LINE__); } while (0)

static int get(long fd, int level, int name) { int v = -1; u64 len = 4; CHECK(SYS5(209,fd,level,name,&v,&len) == 0 && len == 4); return v; }
static void set(long fd, int level, int name, int v) { CHECK(SYS5(208,fd,level,name,&v,4) == 0); }

int guest_main(void) {
    long a = SYS(198,2,2,0,0), b = SYS(198,2,2,0,0);                    // AF_INET, SOCK_DGRAM
    CHECK(a >= 0 && b >= 0);
    CHECK(get(a, 0, 11) == 0);                                          // IP_RECVERR off
    set(a, 0, 10, 2); CHECK(get(a, 0, 10) == 2);                        // IP_MTU_DISCOVER = IP_PMTUDISC_DO
    set(a, 0, 10, 0); CHECK(get(a, 0, 10) == 0);                        // IP_PMTUDISC_DONT
    set(a, 0, 11, 1); CHECK(get(a, 0, 11) == 1);
    int bad = 99; CHECK(SYS5(208,a,0,10,&bad,4) == -22);                 // not a PMTUDISC value
    u64 addr[2] = {2 | (0x0100007ful << 32), 0}, len = 16;
    CHECK(SYS(200,b,addr,16,0) == 0 && SYS(204,b,addr,&len,0) == 0);
    CHECK(call(206,a,(long)"ping",4,0,(long)addr,16) == 4);              // sendto
    char buf[8];
    CHECK(SYS5(207,b,buf,sizeof buf,0,0) == 4 && buf[0] == 'p');         // recvfrom

    long c = SYS(198,10,2,0,0);                                          // AF_INET6, SOCK_DGRAM
    CHECK(c >= 0);
    set(c, 41, 23, 2); CHECK(get(c, 41, 23) == 2);                       // IPV6_MTU_DISCOVER
    set(c, 41, 25, 1); CHECK(get(c, 41, 25) == 1);                       // IPV6_RECVERR
    const char ok[] = "udp options: passed\n";
    SYS(64,1,ok,sizeof ok - 1,0);
    return 0;
}
__asm__(".text\n.global _start\n_start:\n bl guest_main\n mov x8,#94\n svc #0\n");
