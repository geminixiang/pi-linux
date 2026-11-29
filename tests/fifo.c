/* Same freestanding Linux arm64 ELF on pi-linux and the reference VM.
 * Named FIFOs (mkfifo/mknod S_IFIFO): the open rendezvous (a blocking reader
 * waits for a writer and the other way round, a nonblocking reader opens at
 * once, a nonblocking writer without a reader gets ENXIO, O_RDWR opens
 * alone), one pipe per FIFO inode shared by every open, EOF after the last
 * writer, EPIPE after the last reader, poll and epoll (POLLHUP only once a
 * writer has come and gone), fstat, unlink while open, data dropped when the
 * last open closes, and GNU make's jobserver pattern. Argument: a writable
 * directory (default /tmp). */
typedef unsigned long u64;
typedef unsigned int u32;
#define O_RDONLY 0
#define O_WRONLY 1
#define O_RDWR 2
#define O_NONBLOCK 04000
#define S_IFIFO 0010000
#define ENXIO 6
#define EAGAIN 11
#define EPIPE 32
#define ENOENT 2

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
    char msg[] = "fifo: failed at line 0000, value -0000\n";
    for (unsigned i = 24; i >= 21; i--) { msg[i] = (char)('0' + line % 10); line /= 10; }
    unsigned long v = value < 0 ? -value : value;
    msg[33] = value < 0 ? '-' : '+';
    for (unsigned i = 37; i >= 34; i--) { msg[i] = (char)('0' + v % 10); v /= 10; }
    SYS(64,2,msg,sizeof msg-1,0);
    SYS(94,1,0,0,0);
    __builtin_unreachable();
}
#define CHECK(p) do { if (!(p)) failed(__LINE__, 0); } while (0)
#define EXPECT(call, want) do { long r_ = (call); if (r_ != (want)) failed(__LINE__, r_); } while (0)

static char path[256];
static void on_alarm(int sig) { (void)sig; }
extern void restorer(void);
__asm__(".text\nrestorer:\n mov x8,#139\n svc #0\n");
static long open_(int flags) { return SYS(56,-100,path,flags,0); }
static void put(long fd, const char *s, int n) { EXPECT(SYS(64,fd,s,n,0), n); }
static int same(const char *a, const char *b, int n) { for (int i = 0; i < n; i++) if (a[i] != b[i]) return 0; return 1; }
static void get(long fd, const char *s, int n) {
    char buf[64];
    int got = 0;
    while (got < n) { long r = SYS(63,fd,buf + got,n - got,0); CHECK(r > 0); got += (int)r; }
    CHECK(same(buf, s, n));
}
static void nap(long ms) { const u64 t[2] = {0, (u64)ms * 1000000}; SYS(101,t,0,0,0); }
static short revents(long fd, short events) {
    struct { int fd; short events, revents; } p = {(int)fd, events, 0};
    const u64 zero[2] = {0, 0};
    CHECK(SYS6(73,&p,1,zero,0,8,0) >= 0);
    return p.revents;
}
static void mkfifo(void) { EXPECT(SYS(33,-100,path,S_IFIFO | 0600,0), 0); } // mknodat
static void reap(long pid) { int s = -1; EXPECT(SYS(260,pid,&s,0,0), pid); EXPECT(s, 0); }
static u64 ino_of_path(void) { u64 st[16]; EXPECT(SYS6(79,-100,path,st,0,0,0), 0); CHECK((((u32 *)st)[4] & 0170000) == S_IFIFO); return st[1]; }

int guest_main(int argc, char **argv) {
    const char *dir = argc > 1 ? argv[1] : "/tmp";
    int n = 0;
    while (dir[n]) { path[n] = dir[n]; n++; }
    const char name[] = "/pl-fifo";
    for (int i = 0; i < (int)sizeof name; i++) path[n + i] = name[i];
    SYS(35,-100,path,0,0);
    mkfifo();
    u64 ino = ino_of_path();

    // A nonblocking reader opens at once; with no writer yet, read is EOF and poll is quiet.
    long r = open_(O_RDONLY | O_NONBLOCK);
    CHECK(r >= 0);
    char buf[64];
    EXPECT(SYS(63,r,buf,64,0), 0);
    EXPECT(revents(r, 1), 0);
    u64 st[16];
    EXPECT(SYS(80,r,st,0,0), 0); // fstat: the FIFO's own inode
    CHECK((((u32 *)st)[4] & 0170000) == S_IFIFO && st[1] == ino);
    long w = open_(O_WRONLY | O_NONBLOCK); // a reader exists: allowed
    CHECK(w >= 0);
    put(w, "abc", 3);
    EXPECT(revents(r, 1), 1);
    get(r, "abc", 3);
    long ep = SYS(20,0,0,0,0);
    u64 ev[2] = {1, 5}, out[2];
    EXPECT(SYS(21,ep,1,r,ev), 0);
    put(w, "e", 1);
    EXPECT(SYS6(22,ep,out,1,0,0,8), 1);
    CHECK(out[1] == 5);
    get(r, "e", 1);
    SYS(57,ep,0,0,0);
    SYS(57,w,0,0,0);
    EXPECT(revents(r, 1) & 16, 16); // a writer came and went: POLLHUP
    EXPECT(SYS(63,r,buf,64,0), 0);
    SYS(57,r,0,0,0);
    EXPECT(open_(O_WRONLY | O_NONBLOCK), -ENXIO); // no reader

    // A blocking open interrupted by a handled signal fails with EINTR and stops
    // counting as a reader: a nonblocking writer still finds none.
    const u64 action[4] = {(u64)on_alarm, 0x04000000, (u64)restorer, 0}; // SA_RESTORER, no SA_RESTART
    EXPECT(SYS(134,14,action,0,8), 0); // SIGALRM
    const u64 timer[4] = {0, 0, 0, 200000}; // ITIMER_REAL, 0.2 s
    EXPECT(SYS(103,0,timer,0,0), 0);
    EXPECT(open_(O_RDONLY), -4); // EINTR
    EXPECT(open_(O_WRONLY | O_NONBLOCK), -ENXIO);

    // A blocking writer waits for a reader, and a blocking reader for a writer.
    long pid = SYS(220,17,0,0,0);
    CHECK(pid >= 0);
    if (!pid) {
        long cw = open_(O_WRONLY);
        CHECK(cw >= 0);
        put(cw, "hello", 5);
        finish(0);
    }
    nap(100);
    r = open_(O_RDONLY);
    CHECK(r >= 0);
    get(r, "hello", 5);
    reap(pid);
    EXPECT(SYS(63,r,buf,64,0), 0); // the only writer is gone
    SYS(57,r,0,0,0);
    pid = SYS(220,17,0,0,0);
    CHECK(pid >= 0);
    if (!pid) {
        long cr = open_(O_RDONLY);
        CHECK(cr >= 0);
        get(cr, "world", 5);
        finish(0);
    }
    nap(100);
    w = open_(O_WRONLY);
    CHECK(w >= 0);
    put(w, "world", 5);
    reap(pid);

    // The reader is gone: EPIPE (SIGPIPE ignored).
    const u64 ignore[4] = {1, 0, 0, 0};
    EXPECT(SYS(134,13,ignore,0,8), 0);
    EXPECT(SYS(64,w,"x",1,0), -EPIPE);
    SYS(57,w,0,0,0);

    // O_RDWR opens alone; two writers: EOF only after both close.
    long rw = open_(O_RDWR);
    CHECK(rw >= 0);
    EXPECT(SYS(25,rw,3,0,0) & 3, O_RDWR); // F_GETFL
    put(rw, "self", 4);
    get(rw, "self", 4);
    r = open_(O_RDONLY | O_NONBLOCK);
    long w2 = open_(O_WRONLY);
    CHECK(r >= 0 && w2 >= 0);
    put(w2, "2", 1);
    get(r, "2", 1);
    SYS(57,rw,0,0,0);
    EXPECT(SYS(63,r,buf,64,0), -EAGAIN); // w2 still open
    SYS(57,w2,0,0,0);
    EXPECT(SYS(63,r,buf,64,0), 0);
    SYS(57,r,0,0,0);

    // Unread data is dropped when the last open closes.
    rw = open_(O_RDWR);
    put(rw, "lost", 4);
    SYS(57,rw,0,0,0);
    rw = open_(O_RDWR | O_NONBLOCK);
    EXPECT(SYS(63,rw,buf,64,0), -EAGAIN);

    // Unlink while open: the open FIFO keeps working; a new FIFO by that name is another one.
    put(rw, "kept", 4);
    EXPECT(SYS(35,-100,path,0,0), 0);
    EXPECT(SYS6(79,-100,path,st,0,0,0), -ENOENT);
    mkfifo();
    long other = open_(O_RDWR | O_NONBLOCK);
    CHECK(other >= 0);
    EXPECT(SYS(63,other,buf,64,0), -EAGAIN);
    get(rw, "kept", 4);
    SYS(57,other,0,0,0);
    SYS(57,rw,0,0,0);

    // GNU make's jobserver: the parent opens a nonblocking reader and a writer,
    // puts tokens in; a child opens both ends itself, takes a token and returns it.
    long jr = open_(O_RDONLY | O_NONBLOCK), jw = open_(O_WRONLY);
    CHECK(jr >= 0 && jw >= 0);
    put(jw, "+++", 3);
    pid = SYS(220,17,0,0,0);
    CHECK(pid >= 0);
    if (!pid) {
        long cr = open_(O_RDONLY), cw = open_(O_WRONLY);
        CHECK(cr >= 0 && cw >= 0);
        char t;
        EXPECT(SYS(63,cr,&t,1,0), 1);
        CHECK(t == '+');
        put(cw, "+", 1);
        finish(0);
    }
    reap(pid);
    EXPECT(SYS(63,jr,buf,64,0), 3);
    SYS(57,jr,0,0,0);
    SYS(57,jw,0,0,0);
    SYS(35,-100,path,0,0);
    const char ok[] = "fifo: passed\n";
    SYS(64,1,ok,sizeof ok - 1,0);
    return 0;
}
__asm__(".text\n.global _start\n_start:\n ldr x0,[sp]\n add x1,sp,#8\n bl guest_main\n mov x8,#94\n svc #0\n");
