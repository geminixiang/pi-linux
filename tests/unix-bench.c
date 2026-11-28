/* Freestanding Linux arm64 microbenchmark, the same ELF natively and under
 * pi-linux: AF_UNIX stream round trip and throughput, datagram rate,
 * connect+accept rate, SCM_RIGHTS pass rate, and the socketpair and pipe round trips that the
 * existing paths give. Prints "name value unit" lines; times are in-guest
 * CLOCK_MONOTONIC. Arguments: a scale (default 1), and "pairs" to run only
 * the socketpair and pipe round trips (for builds without named sockets). */
typedef unsigned long u64;
#define AF_UNIX 1
static long call(long n, long a, long b, long c, long d, long e, long f) {
    register long x0 __asm__("x0") = a, x1 __asm__("x1") = b, x2 __asm__("x2") = c;
    register long x3 __asm__("x3") = d, x4 __asm__("x4") = e, x5 __asm__("x5") = f, x8 __asm__("x8") = n;
    __asm__ volatile("svc #0" : "+r"(x0) : "r"(x1), "r"(x2), "r"(x3), "r"(x4), "r"(x5), "r"(x8) : "memory");
    return x0;
}
#define SYS(n,a,b,c,d) call(n,(long)(a),(long)(b),(long)(c),(long)(d),0,0)
#define SYS6(n,a,b,c,d,e,f) call(n,(long)(a),(long)(b),(long)(c),(long)(d),(long)(e),(long)(f))
static _Noreturn void finish(int s) { SYS(93,s,0,0,0); __builtin_unreachable(); }
static _Noreturn void failed(unsigned line) {
    char msg[] = "unix-bench: failed at line 0000\n";
    for (unsigned i = 30; i >= 27; i--) { msg[i] = (char)('0' + line % 10); line /= 10; }
    SYS(64,2,msg,sizeof msg-1,0);
    SYS(94,1,0,0,0);
    __builtin_unreachable();
}
#define CHECK(p) do { if (!(p)) failed(__LINE__); } while (0)

static u64 now(void) { u64 t[2]; SYS(113,1,t,0,0); return t[0] * 1000000000ul + t[1]; }
static void print(const char *name, u64 milli, const char *unit) { // value in thousandths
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
struct addr { unsigned short family; char path[108]; };
static int abstract_addr(struct addr *a, const char *name) {
    int n = 0;
    a->family = AF_UNIX;
    a->path[0] = 0;
    while (name[n]) { a->path[1 + n] = name[n]; n++; }
    return 3 + n;
}
static long fork_(void) { long pid = SYS(220,17,0,0,0); CHECK(pid >= 0); return pid; }
static void reap(long pid) { int s = -1; CHECK(SYS(260,pid,&s,0,0) == pid && s == 0); }
static void full_read(long fd, char *buf, long n) {
    while (n) { long r = SYS(63,fd,buf,n,0); CHECK(r > 0); buf += r; n -= r; }
}

// Round trips of one byte between two processes over fds (a: parent's, b: child's).
static u64 ping_pong(long pa, long pb, long ca, long cb, long rounds) {
    long pid = fork_();
    char c = 'x';
    if (!pid) {
        for (long i = 0; i < rounds; i++) { full_read(cb, &c, 1); CHECK(SYS(64,ca,&c,1,0) == 1); }
        finish(0);
    }
    u64 start = now();
    for (long i = 0; i < rounds; i++) { CHECK(SYS(64,pa,&c,1,0) == 1); full_read(pb, &c, 1); }
    u64 ns = now() - start;
    reap(pid);
    return ns;
}

static long listener(const char *name, int type, struct addr *a, int *len) {
    *len = abstract_addr(a, name);
    long s = SYS(198,AF_UNIX,type,0,0);
    CHECK(s >= 0 && SYS(200,s,a,*len,0) == 0);
    if (type != 2) CHECK(SYS(201,s,64,0,0) == 0);
    return s;
}

static long connected(const char *name, long *server) {
    struct addr a;
    int len;
    long l = listener(name, 1, &a, &len);
    long c = SYS(198,AF_UNIX,1,0,0);
    CHECK(c >= 0 && SYS(203,c,&a,len,0) == 0);
    *server = SYS(202,l,0,0,0);
    CHECK(*server >= 0);
    SYS(57,l,0,0,0);
    return c;
}

static char chunk[65536];

int guest_main(int argc, char **argv) {
    long scale = 1;
    if (argc > 1) { scale = 0; for (const char *p = argv[1]; *p; p++) scale = scale * 10 + (*p - '0'); }
    long rounds = 20000 * scale;
    int pairs_only = argc > 2 && argv[2][0] == 'p';
    long server, client;
    u64 ns;
    if (!pairs_only) {
        client = connected("bench-rtt", &server);
        ns = ping_pong(client, client, server, server, rounds);
        print("unix_stream_rtt", ns / rounds, "us");
        SYS(57,client,0,0,0); SYS(57,server,0,0,0);
    }

    int sv[2];
    CHECK(SYS(199,AF_UNIX,1,0,sv) == 0);
    ns = ping_pong(sv[0], sv[0], sv[1], sv[1], rounds);
    print("socketpair_rtt", ns / rounds, "us");
    SYS(57,sv[0],0,0,0); SYS(57,sv[1],0,0,0);

    int p1[2], p2[2];
    CHECK(SYS(59,p1,0,0,0) == 0 && SYS(59,p2,0,0,0) == 0);
    ns = ping_pong(p1[1], p2[0], p2[1], p1[0], rounds);
    print("pipe_rtt", ns / rounds, "us");
    for (int i = 0; i < 2; i++) { SYS(57,p1[i],0,0,0); SYS(57,p2[i],0,0,0); }

    // Socketpair throughput, the copy path named sockets share.
    CHECK(SYS(199,AF_UNIX,1,0,sv) == 0);
    long bytes = 64l * 1024 * 1024 * scale;
    long writer = fork_();
    if (!writer) {
        for (long sent = 0; sent < bytes;) { long w = SYS(64,sv[1],chunk,sizeof chunk,0); CHECK(w > 0); sent += w; }
        finish(0);
    }
    u64 begin = now();
    for (long got = 0; got < bytes;) { long r = SYS(63,sv[0],chunk,sizeof chunk,0); CHECK(r > 0); got += r; }
    ns = now() - begin;
    reap(writer);
    print("socketpair_mbps", (u64)bytes * 1000 / 1048576 * 1000000000ul / ns, "MiB/s");
    SYS(57,sv[0],0,0,0); SYS(57,sv[1],0,0,0);
    if (pairs_only) return 0;

    // Throughput: 64 KiB writes, 64 MiB per scale step.
    client = connected("bench-tput", &server);
    long total = 64l * 1024 * 1024 * scale;
    long pid = fork_();
    if (!pid) {
        for (long sent = 0; sent < total;) { long w = SYS(64,client,chunk,sizeof chunk,0); CHECK(w > 0); sent += w; }
        finish(0);
    }
    u64 start = now();
    for (long got = 0; got < total;) { long r = SYS(63,server,chunk,sizeof chunk,0); CHECK(r > 0); got += r; }
    ns = now() - start;
    reap(pid);
    print("unix_stream_mbps", (u64)total * 1000 / 1048576 * 1000000000ul / ns, "MiB/s");
    SYS(57,client,0,0,0); SYS(57,server,0,0,0);

    // Datagrams: 64-byte messages to a bound socket.
    struct addr a;
    int len;
    long rx = listener("bench-dgram", 2, &a, &len);
    long messages = 50000 * scale;
    pid = fork_();
    if (!pid) {
        long tx = SYS(198,AF_UNIX,2,0,0);
        for (long i = 0; i < messages; i++) CHECK(SYS6(206,tx,chunk,64,0,&a,len) == 64);
        finish(0);
    }
    start = now();
    for (long i = 0; i < messages; i++) CHECK(SYS6(207,rx,chunk,64,0,0,0) == 64);
    ns = now() - start;
    reap(pid);
    print("unix_dgram_msgs_per_s", (u64)messages * 1000000000ul / ns * 1000, "msg/s");
    SYS(57,rx,0,0,0);

    // Connections: connect and close in the child, accept and close here.
    long l = listener("bench-accept", 1, &a, &len);
    long conns = 5000 * scale;
    pid = fork_();
    if (!pid) {
        for (long i = 0; i < conns; i++) {
            long c = SYS(198,AF_UNIX,1,0,0);
            CHECK(c >= 0 && SYS(203,c,&a,len,0) == 0);
            SYS(57,c,0,0,0);
        }
        finish(0);
    }
    start = now();
    for (long i = 0; i < conns; i++) { long c = SYS(202,l,0,0,0); CHECK(c >= 0); SYS(57,c,0,0,0); }
    ns = now() - start;
    reap(pid);
    print("unix_accept_per_s", (u64)conns * 1000000000ul / ns * 1000, "conn/s");
    SYS(57,l,0,0,0);

    // SCM_RIGHTS: one byte and one descriptor per message; the child receives and closes it.
    int rp[2];
    CHECK(SYS(199,AF_UNIX,1,0,sv) == 0 && SYS(59,rp,0,0,0) == 0);
    long passes = 20000 * scale;
    pid = fork_();
    if (!pid) {
        struct { u64 len; int level, type; int fd; int pad; } c;
        char byte;
        struct { void *base; u64 len; } iov = {&byte, 1};
        struct { void *name; unsigned namelen; void *iov; u64 iovlen; void *control; u64 controllen; int flags; } m;
        for (long i = 0; i < passes; i++) {
            m.name = 0; m.namelen = 0; m.iov = &iov; m.iovlen = 1; m.control = &c; m.controllen = sizeof c; m.flags = 0;
            CHECK(SYS(212,sv[1],&m,0,0) == 1 && c.type == 1);
            SYS(57,c.fd,0,0,0);
        }
        CHECK(SYS(64,sv[1],"d",1,0) == 1);
        finish(0);
    }
    struct { u64 len; int level, type; int fd; int pad; } c = {20, 1, 1, rp[0], 0};
    char byte = 'r';
    struct { void *base; u64 len; } iov = {&byte, 1};
    struct { void *name; unsigned namelen; void *iov; u64 iovlen; void *control; u64 controllen; int flags; } m = {0, 0, &iov, 1, &c, 24, 0};
    start = now();
    for (long i = 0; i < passes; i++) CHECK(SYS(211,sv[0],&m,0,0) == 1);
    full_read(sv[0], &byte, 1); // the child took them all
    ns = now() - start;
    reap(pid);
    print("scm_rights_per_s", (u64)passes * 1000000000ul / ns * 1000, "fd/s");
    SYS(57,sv[0],0,0,0); SYS(57,sv[1],0,0,0); SYS(57,rp[0],0,0,0); SYS(57,rp[1],0,0,0);
    return 0;
}
__asm__(".text\n.global _start\n_start:\n ldr x0,[sp]\n add x1,sp,#8\n bl guest_main\n mov x8,#94\n svc #0\n");
