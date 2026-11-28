/* Same freestanding Linux arm64 ELF on pi-linux and the reference VM.
 * AF_UNIX sockets by name: stream, datagram and seqpacket; path, abstract and
 * autobound names; listen, accept, accept4 and connect; getsockname and
 * getpeername; SO_PEERCRED and SO_ACCEPTCONN; poll and epoll on a listener;
 * a name that stays after its listener closes; unlinking a live listener.
 * Argument 1: a writable directory (default /tmp). Argument 2, optional: a
 * directory on a read-only file system, where bind must fail with EROFS; with
 * argument 1 "-", only that check runs. */
typedef unsigned long u64;
typedef unsigned int u32;
#define AF_UNIX 1
#define STREAM 1
#define DGRAM 2
#define SEQPACKET 5
#define NONBLOCK 04000
#define CLOEXEC 02000000
#define EAGAIN 11
#define ENOENT 2
#define EADDRINUSE 98
#define ECONNREFUSED 111
#define EINVAL 22
#define EROFS 30
#define EISCONN 106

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
    char msg[] = "unix-socket: failed at line 0000, value -0000\n";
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

struct addr { unsigned short family; char path[108]; };
static int length(const char *s) { int n = 0; while (s[n]) n++; return n; }
static void copy(char *d, const char *s, int n) { for (int i = 0; i < n; i++) d[i] = s[i]; }
static int same(const char *a, const char *b, int n) { for (int i = 0; i < n; i++) if (a[i] != b[i]) return 0; return 1; }

// A path name: family, the path, its NUL.
static int path_addr(struct addr *a, const char *dir, const char *name) {
    int d = length(dir), n = length(name);
    a->family = AF_UNIX;
    copy(a->path, dir, d);
    a->path[d] = '/';
    copy(a->path + d + 1, name, n + 1);
    return 2 + d + 1 + n + 1;
}
// An abstract name: a leading NUL, no terminator.
static int abstract_addr(struct addr *a, const char *name) {
    int n = length(name);
    a->family = AF_UNIX;
    a->path[0] = 0;
    copy(a->path + 1, name, n);
    return 2 + 1 + n;
}

static long sock(int type) { long fd = SYS(198,AF_UNIX,type,0,0); CHECK(fd >= 0); return fd; }
static void put(long fd, const char *s, int n) { EXPECT(SYS(64,fd,s,n,0), n); }
static void get(long fd, const char *s, int n) {
    char buf[64];
    int got = 0;
    while (got < n) { long r = SYS(63,fd,buf + got,n - got,0); CHECK(r > 0); got += (int)r; }
    CHECK(same(buf, s, n));
}
static void reap(long pid) { int status = -1; EXPECT(SYS(260,pid,&status,0,0), pid); CHECK(status == 0); }
static long fork_(void) { long pid = SYS(220,17,0,0,0); CHECK(pid >= 0); return pid; }
static void nap(void) { const u64 t[2] = {0, 50000000}; SYS(101,t,0,0,0); }

static void stream_by_path(const char *dir) {
    struct addr a, got;
    int len = path_addr(&a, dir, "pl-unix.sock");
    SYS(35,-100,a.path,0,0); // unlinkat a leftover
    long server = sock(STREAM);
    EXPECT(SYS(200,server,&a,len,0), 0);
    long again = sock(STREAM);
    EXPECT(SYS(200,again,&a,len,0), -EADDRINUSE);
    EXPECT(SYS(200,server,&a,len,0), -EADDRINUSE); // the path exists: checked first
    struct addr other_name;
    EXPECT(SYS(200,server,&other_name,abstract_addr(&other_name, "pl-other"),0), -EINVAL); // already bound
    u64 st[16];
    EXPECT(SYS6(79,-100,a.path,st,0,0,0), 0);
    CHECK((((u32 *)st)[4] & 0170000) == 0140000); // st_mode: a socket
    u32 alen = sizeof got;
    EXPECT(SYS(204,server,&got,&alen,0), 0);
    CHECK(alen == (u32)len && same(got.path, a.path, len - 2));
    int one = 0;
    u32 olen = 4;
    EXPECT(SYS6(209,server,1,30,&one,&olen,0), 0); // SO_ACCEPTCONN
    CHECK(one == 0);
    EXPECT(SYS(201,server,4,0,0), 0);
    olen = 4;
    EXPECT(SYS6(209,server,1,30,&one,&olen,0), 0);
    CHECK(one == 1);
    long parent = SYS(172,0,0,0,0);
    long pid = fork_();
    if (!pid) {
        long c = sock(STREAM);
        EXPECT(SYS(203,c,&a,len,0), 0);
        EXPECT(SYS(203,c,&a,len,0), -EISCONN);
        alen = sizeof got;
        EXPECT(SYS(205,c,&got,&alen,0), 0); // getpeername: the server's path
        CHECK(alen == (u32)len && same(got.path, a.path, len - 2));
        alen = sizeof got;
        EXPECT(SYS(204,c,&got,&alen,0), 0); // getsockname: unnamed
        CHECK(alen == 2);
        int cred[3];
        olen = sizeof cred;
        EXPECT(SYS6(209,c,1,17,cred,&olen,0), 0); // SO_PEERCRED: the listener's process
        CHECK(olen == 12 && cred[0] == parent && cred[1] == 0 && cred[2] == 0);
        put(c, "ping", 4);
        get(c, "pong", 4);
        EXPECT(SYS(210,c,1,0,0), 0); // SHUT_WR
        get(c, "bye", 3);
        char x;
        EXPECT(SYS(63,c,&x,1,0), 0);
        finish(0);
    }
    alen = sizeof got;
    got.family = 99;
    long conn = SYS(242,server,&got,&alen,CLOEXEC);
    CHECK(conn >= 0);
    CHECK(alen == 2 && got.family == AF_UNIX); // the client is unnamed
    EXPECT(SYS(25,conn,1,0,0), 1); // F_GETFD: FD_CLOEXEC
    int cred[3];
    olen = sizeof cred;
    EXPECT(SYS6(209,conn,1,17,cred,&olen,0), 0);
    CHECK(cred[0] == pid && cred[1] == 0);
    alen = sizeof got;
    EXPECT(SYS(204,conn,&got,&alen,0), 0); // an accepted socket has the listener's name
    CHECK(alen == (u32)len && same(got.path, a.path, len - 2));
    get(conn, "ping", 4);
    put(conn, "pong", 4);
    char x;
    EXPECT(SYS(63,conn,&x,1,0), 0); // the client shut down its sending side
    put(conn, "bye", 3);
    SYS(57,conn,0,0,0);
    reap(pid);

    // Unlinking a live listener keeps it; a new connect by path finds nothing.
    EXPECT(SYS(35,-100,a.path,0,0), 0);
    long c = sock(STREAM);
    EXPECT(SYS(203,c,&a,len,0), -ENOENT);
    SYS(57,c,0,0,0);
    // A name left behind by a closed listener refuses.
    EXPECT(SYS(200,again,&a,len,0), 0);
    EXPECT(SYS(201,again,1,0,0), 0);
    SYS(57,again,0,0,0);
    c = sock(STREAM);
    EXPECT(SYS(203,c,&a,len,0), -ECONNREFUSED);
    SYS(57,c,0,0,0);
    // A regular file is not a socket.
    struct addr f;
    int flen = path_addr(&f, dir, "pl-unix.file");
    long file = SYS(56,-100,f.path,0101,0600);
    CHECK(file >= 0);
    SYS(57,file,0,0,0);
    c = sock(STREAM);
    EXPECT(SYS(203,c,&f,flen,0), -ECONNREFUSED);
    SYS(57,c,0,0,0);
    SYS(35,-100,f.path,0,0);
    SYS(35,-100,a.path,0,0);
    SYS(57,server,0,0,0);
}

static void abstract_and_autobind(void) {
    struct addr a, got;
    int len = abstract_addr(&a, "pl-unix-abstract");
    long server = sock(STREAM | NONBLOCK);
    EXPECT(SYS(200,server,&a,len,0), 0);
    long other = sock(STREAM);
    EXPECT(SYS(200,other,&a,len,0), -EADDRINUSE);
    EXPECT(SYS(201,server,8,0,0), 0);
    u32 alen = sizeof got;
    EXPECT(SYS(204,server,&got,&alen,0), 0);
    CHECK(alen == (u32)len && got.path[0] == 0 && same(got.path, a.path, len - 2));
    EXPECT(SYS(202,server,0,0,0), -EAGAIN); // nonblocking, nothing pending

    // poll and epoll see a pending connection on the listener.
    struct { int fd; short events, revents; } p = {(int)server, 1, 0};
    const u64 zero[2] = {0, 0};
    EXPECT(SYS6(73,&p,1,zero,0,8,0), 0);
    long ep = SYS(20,0,0,0,0);
    CHECK(ep >= 0);
    u64 ev[2] = {1, 77}; // EPOLLIN, data
    EXPECT(SYS(21,ep,1,server,ev), 0);
    u64 out[2] = {0, 0};
    EXPECT(SYS6(22,ep,out,1,0,0,8), 0);
    long c = sock(STREAM);
    EXPECT(SYS(203,c,&a,len,0), 0); // queued: connect returns at once
    EXPECT(SYS6(73,&p,1,zero,0,8,0), 1);
    CHECK(p.revents == 1);
    EXPECT(SYS6(22,ep,out,1,0,0,8), 1);
    CHECK(out[0] == 1 && out[1] == 77);
    // Autobind: bind with no name gives an abstract name of five hex digits.
    struct addr none = {AF_UNIX, {0}};
    long auto_ = sock(DGRAM);
    EXPECT(SYS(200,auto_,&none,2,0), 0);
    alen = sizeof got;
    EXPECT(SYS(204,auto_,&got,&alen,0), 0);
    CHECK(alen == 8 && got.path[0] == 0);
    for (int i = 1; i < 6; i++) CHECK((got.path[i] >= '0' && got.path[i] <= '9') || (got.path[i] >= 'a' && got.path[i] <= 'f'));
    long conn = SYS(202,server,0,0,0);
    CHECK(conn >= 0);
    put(c, "abs", 3);
    get(conn, "abs", 3);
    SYS(57,conn,0,0,0);
    SYS(57,c,0,0,0);
    SYS(57,ep,0,0,0);
    EXPECT(SYS(210,server,2,0,0), 0); // shutdown of a listener: accepted
    long lone = sock(STREAM);
    EXPECT(SYS(210,lone,2,0,0), 0); // and of an unconnected socket
    SYS(57,lone,0,0,0);
    SYS(57,server,0,0,0);
    SYS(57,auto_,0,0,0);
    // The abstract name is free again once its socket is closed.
    EXPECT(SYS(200,other,&a,len,0), 0);
    SYS(57,other,0,0,0);
}

static void datagram(const char *dir) {
    struct addr a, b, from;
    int alen_ = path_addr(&a, dir, "pl-unix-dgram-a"), blen = path_addr(&b, dir, "pl-unix-dgram-b");
    SYS(35,-100,a.path,0,0);
    SYS(35,-100,b.path,0,0);
    long x = sock(DGRAM), y = sock(DGRAM);
    EXPECT(SYS(200,x,&a,alen_,0), 0);
    EXPECT(SYS(200,y,&b,blen,0), 0);
    EXPECT(SYS6(206,x,"one",3,0,&b,blen), 3); // sendto by path
    EXPECT(SYS6(206,x,"three",5,0,&b,blen), 5);
    char buf[16];
    u32 flen = sizeof from;
    EXPECT(SYS6(207,y,buf,16,0,&from,&flen), 3); // boundaries kept, sender named
    CHECK(same(buf, "one", 3) && flen == (u32)alen_ && same(from.path, a.path, alen_ - 2));
    EXPECT(SYS6(207,y,buf,2,0,0,0), 2); // a short read drops the rest of the datagram
    CHECK(same(buf, "th", 2));
    EXPECT(SYS6(207,y,buf,16,64,0,0), -EAGAIN); // MSG_DONTWAIT, empty
    // Connected datagram sockets need no address; an unnamed sender stays unnamed.
    long z = sock(DGRAM);
    EXPECT(SYS(203,z,&b,blen,0), 0);
    EXPECT(SYS(64,z,"via-connect",11,0), 11);
    flen = sizeof from;
    EXPECT(SYS6(207,y,buf,16,0,&from,&flen), 11);
    CHECK(flen == 0 && same(buf, "via-connect", 11)); // recvfrom: no name at all
    u32 plen = sizeof from;
    EXPECT(SYS(205,z,&from,&plen,0), 0);
    CHECK(plen == (u32)blen);
    // Sending to a name whose socket is gone is refused.
    SYS(57,y,0,0,0);
    EXPECT(SYS6(206,x,"lost",4,0,&b,blen), -ECONNREFUSED);
    SYS(57,x,0,0,0);
    SYS(57,z,0,0,0);
    SYS(35,-100,a.path,0,0);
    SYS(35,-100,b.path,0,0);
}

static void seqpacket(void) {
    struct addr a;
    int len = abstract_addr(&a, "pl-unix-seqpacket");
    long server = sock(SEQPACKET);
    EXPECT(SYS(200,server,&a,len,0), 0);
    EXPECT(SYS(201,server,1,0,0), 0);
    long pid = fork_();
    if (!pid) {
        long c = sock(SEQPACKET);
        EXPECT(SYS(203,c,&a,len,0), 0);
        put(c, "first", 5);
        put(c, "second", 6);
        finish(0);
    }
    long conn = SYS(202,server,0,0,0);
    CHECK(conn >= 0);
    char buf[16];
    EXPECT(SYS(63,conn,buf,16,0), 5);
    CHECK(same(buf, "first", 5));
    EXPECT(SYS(63,conn,buf,16,0), 6);
    CHECK(same(buf, "second", 6));
    reap(pid);
    EXPECT(SYS(63,conn,buf,16,0), 0); // the peer closed
    int type = 0;
    u32 olen = 4;
    EXPECT(SYS6(209,conn,1,3,&type,&olen,0), 0); // SO_TYPE
    CHECK(type == SEQPACKET);
    SYS(57,conn,0,0,0);
    SYS(57,server,0,0,0);
}

// A blocking accept waits for a client that connects later.
static void blocking_accept(void) {
    struct addr a;
    int len = abstract_addr(&a, "pl-unix-blocking");
    long server = sock(STREAM);
    EXPECT(SYS(200,server,&a,len,0), 0);
    EXPECT(SYS(201,server,1,0,0), 0);
    long pid = fork_();
    if (!pid) {
        nap();
        long c = sock(STREAM);
        EXPECT(SYS(203,c,&a,len,0), 0);
        get(c, "late", 4);
        finish(0);
    }
    long conn = SYS(202,server,0,0,0);
    CHECK(conn >= 0);
    put(conn, "late", 4);
    reap(pid);
    SYS(57,conn,0,0,0);
    SYS(57,server,0,0,0);
}

static void read_only(const char *dir) {
    struct addr a;
    int len = path_addr(&a, dir, "pl-unix.sock");
    long s = sock(STREAM);
    EXPECT(SYS(200,s,&a,len,0), -EROFS);
    SYS(57,s,0,0,0);
}

int guest_main(int argc, char **argv) {
    const char *dir = argc > 1 ? argv[1] : "/tmp";
    if (argc > 2 && dir[0] == '-') {
        read_only(argv[2]);
        const char ok[] = "unix-socket: EROFS on a read-only file system\n";
        SYS(64,1,ok,sizeof ok - 1,0);
        return 0;
    }
    EXPECT(SYS(198,AF_UNIX,4,0,0), -94); // SOCK_RDM: ESOCKTNOSUPPORT
    long raw = SYS(198,AF_UNIX,3,0,0); // SOCK_RAW is taken as SOCK_DGRAM
    CHECK(raw >= 0);
    int type = 0;
    u32 olen = 4;
    EXPECT(SYS6(209,raw,1,3,&type,&olen,0), 0);
    CHECK(type == DGRAM);
    SYS(57,raw,0,0,0);
    EXPECT(SYS(198,AF_UNIX,STREAM,2,0), -93); // a protocol: EPROTONOSUPPORT
    stream_by_path(dir);
    abstract_and_autobind();
    datagram(dir);
    seqpacket();
    blocking_accept();
    if (argc > 2) read_only(argv[2]);
    const char ok[] = "unix-socket: passed\n";
    SYS(64,1,ok,sizeof ok - 1,0);
    return 0;
}
__asm__(".text\n.global _start\n_start:\n ldr x0,[sp]\n add x1,sp,#8\n bl guest_main\n mov x8,#94\n svc #0\n");
