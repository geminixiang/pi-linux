/* Same freestanding Linux arm64 ELF on pi-linux and the reference VM.
 * Passing descriptors over AF_UNIX sockets (SCM_RIGHTS): a pipe end that
 * keeps working on the other side; several descriptors in one message; a
 * control buffer too small for all of them (MSG_CTRUNC, the rest closed);
 * none at all; MSG_CMSG_CLOEXEC; a plain read that drops them; MSG_PEEK; a
 * stream read that does not run past a message that carries descriptors;
 * descriptors between processes by path, over datagrams and seqpacket; and
 * the errors for a bad descriptor and for too many. */
typedef unsigned long u64;
typedef unsigned int u32;
#define AF_UNIX 1
#define STREAM 1
#define DGRAM 2
#define SEQPACKET 5
#define SOL_SOCKET 1
#define SCM_RIGHTS 1
#define MSG_PEEK 2
#define MSG_CTRUNC 8
#define MSG_DONTWAIT 0x40
#define MSG_CMSG_CLOEXEC 0x40000000
#define EBADF 9
#define EINVAL 22
#define EAGAIN 11

static long call(long n, long a, long b, long c, long d, long e, long f) {
    register long x0 __asm__("x0") = a, x1 __asm__("x1") = b, x2 __asm__("x2") = c;
    register long x3 __asm__("x3") = d, x4 __asm__("x4") = e, x5 __asm__("x5") = f, x8 __asm__("x8") = n;
    __asm__ volatile("svc #0" : "+r"(x0) : "r"(x1), "r"(x2), "r"(x3), "r"(x4), "r"(x5), "r"(x8) : "memory");
    return x0;
}
#define SYS(n,a,b,c,d) call(n,(long)(a),(long)(b),(long)(c),(long)(d),0,0)
#define SYS6(n,a,b,c,d,e,f) call(n,(long)(a),(long)(b),(long)(c),(long)(d),(long)(e),(long)(f))
static _Noreturn void finish(int status) { SYS(93,status,0,0,0); __builtin_unreachable(); }
static _Noreturn void failed(unsigned line, long value) {
    char msg[] = "unix-rights: failed at line 0000, value -0000\n";
    for (unsigned i = 31; i >= 28; i--) { msg[i] = (char)('0' + line % 10); line /= 10; }
    unsigned long v = value < 0 ? -value : value;
    msg[40] = value < 0 ? '-' : '+';
    for (unsigned i = 44; i >= 41; i--) { msg[i] = (char)('0' + v % 10); v /= 10; }
    SYS(64,2,msg,sizeof msg-1,0);
    SYS(94,1,0,0,0);
    __builtin_unreachable();
}
#define CHECK(p) do { if (!(p)) failed(__LINE__, 0); } while (0)
#define EXPECT(call, want) do { long r_ = (call); if (r_ != (want)) failed(__LINE__, r_); } while (0)

struct iovec { void *base; u64 len; };
struct msghdr { void *name; u32 namelen; struct iovec *iov; u64 iovlen; void *control; u64 controllen; int flags; };
struct cmsg { u64 len; int level, type; int fds[256]; };
#define CMSG_LEN(n) (16 + 4 * (n))
#define CMSG_SPACE(n) ((CMSG_LEN(n) + 7) & ~7ul)

// Sends bytes with descriptors (none if count is 0).
static long send_fds(long sock, const char *data, int len, const int *fds, int count) {
    struct cmsg c;
    struct iovec iov = {(void *)(u64)data, (u64)len}; // sendmsg only reads it
    struct msghdr m = {0, 0, &iov, 1, 0, 0, 0};
    if (count) {
        c.len = CMSG_LEN(count); c.level = SOL_SOCKET; c.type = SCM_RIGHTS;
        for (int i = 0; i < count; i++) c.fds[i] = fds[i];
        m.control = &c; m.controllen = CMSG_SPACE(count);
    }
    return SYS(211,sock,&m,0,0);
}

// Receives into buf with a control buffer of `space` bytes; the received
// descriptors go to fds, their count to *count, msg_flags to *flags and the
// returned msg_controllen to *controllen.
static long recv_fds(long sock, char *buf, int len, int space, int flags, int *fds, int *count, int *mflags, u64 *controllen) {
    struct cmsg c;
    struct iovec iov = {buf, (u64)len};
    struct msghdr m = {0, 0, &iov, 1, space ? &c : 0, (u64)space, 0};
    for (int i = 0; i < 4; i++) c.fds[i] = -1;
    c.len = 0;
    long r = SYS(212,sock,&m,flags,0);
    *count = 0;
    if (r >= 0 && m.controllen >= 16) {
        CHECK(c.level == SOL_SOCKET && c.type == SCM_RIGHTS && c.len >= 16);
        *count = (int)((c.len - 16) / 4);
        for (int i = 0; i < *count; i++) fds[i] = c.fds[i];
    }
    *mflags = m.flags;
    *controllen = m.controllen;
    return r;
}

static void pair(int type, int sv[2]) { EXPECT(SYS(199,AF_UNIX,type,0,sv), 0); }
static void make_pipe(int p[2]) { EXPECT(SYS(59,p,0,0,0), 0); }
static void close_(long fd) { EXPECT(SYS(57,fd,0,0,0), 0); }
static int same(const char *a, const char *b, int n) { for (int i = 0; i < n; i++) if (a[i] != b[i]) return 0; return 1; }
static int is_open(long fd) { return SYS(25,fd,1,0,0) >= 0; } // F_GETFD
static void nap(void) { const u64 t[2] = {0, 30000000}; SYS(101,t,0,0,0); }

static void simple(void) {
    int sv[2], p[2], fds[4], n, flags;
    u64 clen;
    char buf[16];
    pair(STREAM, sv);
    make_pipe(p);
    EXPECT(send_fds(sv[0], "x", 1, &p[0], 1), 1);
    close_(p[0]); // in flight, the read end stays alive
    EXPECT(recv_fds(sv[1], buf, 16, CMSG_SPACE(1), 0, fds, &n, &flags, &clen), 1);
    CHECK(n == 1 && flags == 0 && clen == CMSG_SPACE(1) && buf[0] == 'x');
    EXPECT(SYS(25,fds[0],1,0,0), 0); // no FD_CLOEXEC without MSG_CMSG_CLOEXEC
    EXPECT(SYS(64,p[1],"pipe",4,0), 4);
    EXPECT(SYS(63,fds[0],buf,16,0), 4);
    CHECK(same(buf, "pipe", 4));
    close_(fds[0]); close_(p[1]); close_(sv[0]); close_(sv[1]);
}

// Several descriptors; a control buffer for only one: the rest are closed.
static void several_and_truncated(void) {
    int sv[2], a[2], b[2], c[2], fds[4], n, flags;
    u64 clen;
    char buf[16];
    pair(STREAM, sv);
    make_pipe(a); make_pipe(b); make_pipe(c);
    int three[3] = {a[1], b[1], c[1]};
    EXPECT(send_fds(sv[0], "3", 1, three, 3), 1);
    EXPECT(recv_fds(sv[1], buf, 16, CMSG_SPACE(3), MSG_CMSG_CLOEXEC, fds, &n, &flags, &clen), 1);
    CHECK(n == 3 && flags == MSG_CMSG_CLOEXEC && clen == CMSG_SPACE(3)); // the flag is echoed in msg_flags
    for (int i = 0; i < 3; i++) EXPECT(SYS(25,fds[i],1,0,0), 1); // FD_CLOEXEC
    for (int i = 0; i < 3; i++) close_(fds[i]);

    // CMSG_SPACE(1) has room for two (its padding holds another int): two
    // arrive, MSG_CTRUNC, the third is closed (EOF on its pipe).
    EXPECT(send_fds(sv[0], "3", 1, three, 3), 1);
    close_(a[1]); close_(b[1]); close_(c[1]);
    EXPECT(recv_fds(sv[1], buf, 16, CMSG_SPACE(1), 0, fds, &n, &flags, &clen), 1);
    CHECK(n == 2 && flags == MSG_CTRUNC && clen == CMSG_SPACE(1));
    EXPECT(SYS(64,fds[0],"ok",2,0), 2); // a's write end, then b's
    EXPECT(SYS(63,a[0],buf,16,0), 2);
    EXPECT(SYS(64,fds[1],"ok",2,0), 2);
    EXPECT(SYS(63,b[0],buf,16,0), 2);
    EXPECT(SYS(63,c[0],buf,16,0), 0); // c's write end was closed
    close_(fds[0]); close_(fds[1]); close_(a[0]); close_(b[0]); close_(c[0]);

    // A control buffer smaller than one header: nothing installed, MSG_CTRUNC.
    make_pipe(a);
    EXPECT(send_fds(sv[0], "z", 1, &a[1], 1), 1);
    close_(a[1]);
    EXPECT(recv_fds(sv[1], buf, 16, 8, 0, fds, &n, &flags, &clen), 1);
    CHECK(n == 0 && flags == MSG_CTRUNC && clen == 0);
    EXPECT(SYS(63,a[0],buf,16,0), 0);
    // No control buffer at all, and a plain read: dropped and closed too.
    EXPECT(send_fds(sv[0], "y", 1, &a[0], 1), 1);
    EXPECT(SYS(63,sv[1],buf,16,0), 1);
    close_(a[0]);
    close_(sv[0]); close_(sv[1]);
}

// A stream read may run into a message that carries descriptors, takes them,
// and stops at that message's end (Linux, black-box: never past it).
static void read_into(long sock, int cap, int flags_in, const char *want, int len, int nfds) {
    int fds[4], n, flags;
    u64 clen;
    char buf[16];
    EXPECT(recv_fds(sock, buf, cap, CMSG_SPACE(1), flags_in, fds, &n, &flags, &clen), len);
    CHECK(same(buf, want, len) && n == nfds);
    for (int i = 0; i < n; i++) close_(fds[i]);
}

static void boundaries(void) {
    int sv[2], p[2];
    pair(STREAM, sv);
    make_pipe(p);
    EXPECT(send_fds(sv[0], "abc", 3, 0, 0), 3);
    EXPECT(send_fds(sv[0], "def", 3, &p[0], 1), 3);
    EXPECT(send_fds(sv[0], "ghi", 3, 0, 0), 3);
    read_into(sv[1], 16, 0, "abcdef", 6, 1);
    read_into(sv[1], 16, 0, "ghi", 3, 0);
    EXPECT(send_fds(sv[0], "jkl", 3, &p[0], 1), 3);
    EXPECT(send_fds(sv[0], "mno", 3, &p[0], 1), 3);
    EXPECT(send_fds(sv[0], "pqr", 3, 0, 0), 3);
    read_into(sv[1], 16, 0, "jkl", 3, 1);
    read_into(sv[1], 16, 0, "mno", 3, 1);
    read_into(sv[1], 16, 0, "pqr", 3, 0);
    // A short read of the message takes its descriptors; the rest comes without.
    EXPECT(send_fds(sv[0], "stu", 3, &p[0], 1), 3);
    read_into(sv[1], 1, 0, "s", 1, 1);
    read_into(sv[1], 16, 0, "tu", 2, 0);
    EXPECT(send_fds(sv[0], "vw", 2, 0, 0), 2);
    EXPECT(send_fds(sv[0], "xy", 2, &p[0], 1), 2);
    read_into(sv[1], 3, 0, "vwx", 3, 1);
    read_into(sv[1], 3, 0, "y", 1, 0);
    // MSG_PEEK shows the descriptors (as new ones) and leaves them for the read.
    EXPECT(send_fds(sv[0], "ab", 2, &p[0], 1), 2);
    read_into(sv[1], 16, MSG_PEEK, "ab", 2, 1);
    read_into(sv[1], 16, 0, "ab", 2, 1);
    close_(p[0]); close_(p[1]); close_(sv[0]); close_(sv[1]);
}

struct addr { unsigned short family; char path[108]; };

// A child opens a file and passes it over a named socket; the parent reads it.
static void between_processes(const char *dir) {
    struct addr a = {AF_UNIX, {0}};
    int d = 0;
    while (dir[d]) { a.path[d] = dir[d]; d++; }
    const char name[] = "/pl-rights.sock";
    for (int i = 0; i < (int)sizeof name; i++) a.path[d + i] = name[i];
    int len = 2 + d + (int)sizeof name;
    SYS(35,-100,a.path,0,0);
    long l = SYS(198,AF_UNIX,STREAM,0,0);
    CHECK(l >= 0);
    EXPECT(SYS(200,l,&a,len,0), 0);
    EXPECT(SYS(201,l,1,0,0), 0);
    long pid = SYS(220,17,0,0,0);
    CHECK(pid >= 0);
    if (!pid) {
        long c = SYS(198,AF_UNIX,STREAM,0,0);
        EXPECT(SYS(203,c,&a,len,0), 0);
        char path[128];
        for (int i = 0; i < d; i++) path[i] = dir[i];
        const char f[] = "/pl-rights.txt";
        for (int i = 0; i < (int)sizeof f; i++) path[d + i] = f[i];
        long fd = SYS(56,-100,path,02|0100|01000,0600); // O_RDWR|O_CREAT|O_TRUNC
        CHECK(fd >= 0);
        EXPECT(SYS(64,fd,"from the child",14,0), 14);
        int one = (int)fd;
        EXPECT(send_fds(c, "f", 1, &one, 1), 1);
        SYS(35,-100,path,0,0); // the open file outlives its name
        finish(0);
    }
    long conn = SYS(202,l,0,0,0);
    CHECK(conn >= 0);
    int fds[4], n, flags;
    u64 clen;
    char buf[32];
    EXPECT(recv_fds(conn, buf, 32, CMSG_SPACE(1), 0, fds, &n, &flags, &clen), 1);
    CHECK(n == 1);
    int status = -1;
    EXPECT(SYS(260,pid,&status,0,0), pid);
    CHECK(status == 0);
    EXPECT(SYS6(67,fds[0],buf,32,0,0,0), 14); // pread at 0
    CHECK(same(buf, "from the child", 14));
    close_(fds[0]); close_(conn); close_(l);
    SYS(35,-100,a.path,0,0);
}

static void datagrams_and_packets(void) {
    int types[2] = {DGRAM, SEQPACKET};
    for (int t = 0; t < 2; t++) {
        int sv[2], p[2], fds[4], n, flags;
        u64 clen;
        char buf[16];
        pair(types[t], sv);
        make_pipe(p);
        EXPECT(send_fds(sv[0], "one", 3, &p[1], 1), 3);
        EXPECT(send_fds(sv[0], "two", 3, 0, 0), 3);
        EXPECT(recv_fds(sv[1], buf, 16, CMSG_SPACE(1), 0, fds, &n, &flags, &clen), 3);
        CHECK(n == 1 && same(buf, "one", 3));
        EXPECT(SYS(64,fds[0],"!",1,0), 1);
        EXPECT(SYS(63,p[0],buf,16,0), 1);
        EXPECT(recv_fds(sv[1], buf, 16, CMSG_SPACE(1), 0, fds + 1, &n, &flags, &clen), 3);
        CHECK(n == 0);
        close_(fds[0]); close_(p[0]); close_(p[1]); close_(sv[0]); close_(sv[1]);
    }
}

static void errors(void) {
    int sv[2];
    pair(STREAM, sv);
    int bad = 999;
    EXPECT(send_fds(sv[0], "b", 1, &bad, 1), -EBADF);
    int many[254];
    for (int i = 0; i < 254; i++) many[i] = sv[0];
    EXPECT(send_fds(sv[0], "m", 1, many, 254), -EINVAL); // more than SCM_MAX_FD (253)
    EXPECT(send_fds(sv[0], "m", 1, many, 253), 1);
    char buf[4];
    int fds[4], n, flags;
    u64 clen;
    EXPECT(recv_fds(sv[1], buf, 4, CMSG_SPACE(1), 0, fds, &n, &flags, &clen), 1);
    CHECK(n == 2 && flags == MSG_CTRUNC);
    close_(fds[0]); close_(fds[1]);
    // A socket passed over itself, then received: still the same socket.
    EXPECT(send_fds(sv[0], "s", 1, &sv[1], 1), 1);
    EXPECT(recv_fds(sv[1], buf, 4, CMSG_SPACE(1), 0, fds, &n, &flags, &clen), 1);
    CHECK(n == 1);
    EXPECT(SYS(64,sv[0],"q",1,0), 1);
    EXPECT(SYS(63,fds[0],buf,4,0), 1);
    CHECK(buf[0] == 'q');
    close_(fds[0]); close_(sv[0]); close_(sv[1]);
    nap();
}

int guest_main(int argc, char **argv) {
    simple();
    several_and_truncated();
    boundaries();
    between_processes(argc > 1 ? argv[1] : "/tmp");
    datagrams_and_packets();
    errors();
    CHECK(!is_open(999));
    const char ok[] = "unix-rights: passed\n";
    SYS(64,1,ok,sizeof ok - 1,0);
    return 0;
}
__asm__(".text\n.global _start\n_start:\n ldr x0,[sp]\n add x1,sp,#8\n bl guest_main\n mov x8,#94\n svc #0\n");
