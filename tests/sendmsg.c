/* Same freestanding Linux arm64 ELF on pi-linux and the reference VM.
 * sendmsg without control data: UDP with a destination and two iovecs (how
 * libuv sends every datagram: Node's dgram, BIND's dig), TCP and a socketpair
 * with gathered iovecs, MSG_DONTWAIT on a full socketpair, and the errors. */
typedef unsigned long u64;

static long call(long n, long a, long b, long c, long d, long e, long f) {
    register long x0 __asm__("x0") = a, x1 __asm__("x1") = b, x2 __asm__("x2") = c;
    register long x3 __asm__("x3") = d, x4 __asm__("x4") = e, x5 __asm__("x5") = f, x8 __asm__("x8") = n;
    __asm__ volatile("svc #0" : "+r"(x0) : "r"(x1), "r"(x2), "r"(x3), "r"(x4), "r"(x5), "r"(x8) : "memory");
    return x0;
}
#define SYS(n,a,b,c,d) call(n,(long)(a),(long)(b),(long)(c),(long)(d),0,0)
static _Noreturn void finish(int status) { SYS(94,status,0,0,0); __builtin_unreachable(); }
static _Noreturn void failed(unsigned line) {
    char msg[] = "sendmsg: failed at line 0000\n";
    for (unsigned i = sizeof msg - 3; i >= sizeof msg - 6; i--) {
        msg[i] = (char)('0' + line % 10); line /= 10;
    }
    SYS(64,2,msg,sizeof msg-1,0);
    finish(1);
}
#define CHECK(p) do { if (!(p)) failed(__LINE__); } while (0)

struct iov { const void *base; u64 len; };
struct msghdr { void *name; unsigned namelen, pad; struct iov *iov; u64 iovlen; void *control; u64 controllen; int flags, pad2; };
static int same(const char *a, const char *b, int n) { for (int i = 0; i < n; i++) if (a[i] != b[i]) return 0; return 1; }

int guest_main(void) {
    char buf[64];
    struct iov two[2] = {{"hello ", 6}, {"world", 5}};

    long a = SYS(198,2,2,0,0), b = SYS(198,2,2,0,0);                     // UDP
    u64 addr[2] = {2 | (0x0100007ful << 32), 0}, len = 16;
    CHECK(SYS(200,b,addr,16,0) == 0 && SYS(204,b,addr,&len,0) == 0);
    struct msghdr m = {addr, 16, 0, two, 2, 0, 0, 0, 0};
    CHECK(SYS(211,a,&m,0,0) == 11);
    CHECK(call(207,b,(long)buf,sizeof buf,0,0,0) == 11 && same(buf, "hello world", 11));
    struct msghdr none = {0, 0, 0, two, 2, 0, 0, 0, 0};
    CHECK(SYS(211,a,&none,0,0) == -89);                                  // EDESTADDRREQ
    CHECK(SYS(211,a,0,0,0) == -14);                                      // EFAULT

    long l = SYS(198,2,1,0,0), c = SYS(198,2,1,0,0);                     // TCP
    u64 any[2] = {2 | (0x0100007ful << 32), 0};
    CHECK(SYS(200,l,any,16,0) == 0 && SYS(201,l,1,0,0) == 0 && SYS(204,l,any,&len,0) == 0 && SYS(203,c,any,16,0) == 0);
    long s = SYS(202,l,0,0,0);
    CHECK(s >= 0 && SYS(211,c,&none,0x4000,0) == 11);                    // MSG_NOSIGNAL
    long got = 0; while (got < 11) { long n = call(63,s,(long)buf+got,sizeof buf-got,0,0,0); CHECK(n > 0); got += n; }
    CHECK(same(buf, "hello world", 11));

    int sv[2]; CHECK(SYS(199,1,1,0,sv) == 0);                            // socketpair(AF_UNIX, SOCK_STREAM)
    CHECK(SYS(211,sv[0],&none,0,0) == 11 && call(63,sv[1],(long)buf,sizeof buf,0,0,0) == 11 && same(buf, "hello world", 11));
    struct iov big = {buf, sizeof buf}; struct msghdr fill = {0, 0, 0, &big, 1, 0, 0, 0, 0};
    long n; while ((n = SYS(211,sv[0],&fill,0x40,0)) > 0) {}             // MSG_DONTWAIT until full
    CHECK(n == -11);                                                     // EAGAIN
    const char ok[] = "sendmsg: passed\n";
    SYS(64,1,ok,sizeof ok - 1,0);
    return 0;
}
__asm__(".text\n.global _start\n_start:\n bl guest_main\n mov x8,#94\n svc #0\n");
