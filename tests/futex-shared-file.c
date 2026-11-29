/* Same freestanding Linux arm64 ELF on pi-linux and the reference VM.
 * A futex word in a MAP_SHARED file mapping pairs waiters and wakers of
 * different processes, as POSIX named semaphores (sem_open: a file in
 * /dev/shm mapped by each process) rely on: a child maps the file itself
 * and waits; the parent wakes through its own mapping. Also with the mapping
 * inherited through fork, and through read-only mappings of a file on a
 * read-only file system. Arguments: a writable directory (or "-" to run only
 * the read-only case), and optionally a readable file for the read-only case. */
typedef unsigned long u64;
#define FUTEX_WAIT 0
#define FUTEX_WAKE 1
#define ETIMEDOUT 110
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
    char msg[] = "futex-shared-file: failed at line 0000, value -0000\n";
    for (unsigned i = 37; i >= 34; i--) { msg[i] = (char)('0' + line % 10); line /= 10; }
    unsigned long v = value < 0 ? -value : value;
    msg[46] = value < 0 ? '-' : '+';
    for (unsigned i = 50; i >= 47; i--) { msg[i] = (char)('0' + v % 10); v /= 10; }
    SYS(64,2,msg,sizeof msg-1,0);
    SYS(94,1,0,0,0);
    __builtin_unreachable();
}
#define CHECK(p) do { if (!(p)) failed(__LINE__, 0); } while (0)
#define EXPECT(call, want) do { long r_ = (call); if (r_ != (want)) failed(__LINE__, r_); } while (0)

static char path[256];
static void join(const char *dir, const char *name) {
    int n = 0;
    while (dir[n]) { path[n] = dir[n]; n++; }
    int i = 0;
    for (; name[i]; i++) path[n + i] = name[i];
    path[n + i] = 0;
}
static volatile int *map(const char *file, int writable) {
    long fd = SYS(56,-100,file,writable ? 2 : 0,0);
    CHECK(fd >= 0);
    long p = SYS6(222,0,4096,writable ? 3 : 1,1,fd,0); // MAP_SHARED
    CHECK((unsigned long)p < (unsigned long)-4096l);
    SYS(57,fd,0,0,0);
    return (volatile int *)p;
}
static void nap(long ms) { const u64 t[2] = {0, (u64)ms * 1000000}; SYS(101,t,0,0,0); }

/* The child waits on word (expecting `value`) in its own or an inherited
 * mapping; the parent wakes through `waker` until one waiter is woken. */
static void pair(const char *what, const char *file, int writable, int inherit, int value) {
    volatile int *inherited = inherit ? map(file, writable) : 0;
    long pid = SYS(220,17,0,0,0);
    CHECK(pid >= 0);
    if (!pid) {
        volatile int *w = inherit ? inherited : map(file, writable);
        const u64 timeout[2] = {5, 0};
        long r = SYS6(98,w,FUTEX_WAIT,value,timeout,0,0);
        finish(r == 0 ? 0 : r == -ETIMEDOUT ? 2 : 3);
    }
    volatile int *waker = inherit ? inherited : map(file, writable);
    long woken = 0;
    for (int i = 0; i < 100 && woken == 0; i++) {
        nap(20);
        woken = SYS6(98,waker,FUTEX_WAKE,1,0,0,0);
    }
    int status = -1;
    EXPECT(SYS(260,pid,&status,0,0), pid);
    if (woken != 1 || status != 0) {
        int n = 0; while (what[n]) n++;
        SYS(64,2,what,n,0); SYS(64,2,"\n",1,0);
    }
    EXPECT(woken, 1);
    EXPECT(status, 0);
}

int guest_main(int argc, char **argv) {
    const char *dir = argc > 1 ? argv[1] : "/dev/shm";
    if (dir[0] == '-') goto read_only;
    join(dir, "/pl-futex-shared");
    long fd = SYS(56,-100,path,02|0100|01000,0600); // O_RDWR|O_CREAT|O_TRUNC, as sem_open
    CHECK(fd >= 0);
    EXPECT(SYS(46,fd,4096,0,0), 0); // ftruncate
    SYS(57,fd,0,0,0);
    pair("own writable mappings", path, 1, 0, 0);
    pair("inherited writable mapping", path, 1, 1, 0);
    SYS(35,-100,path,0,0);
read_only:
    if (argc > 2) {
        long ro = SYS(56,-100,argv[2],0,0);
        CHECK(ro >= 0);
        int word = 0;
        EXPECT(SYS6(67,ro,&word,4,0,0,0), 4); // the value the read-only word holds
        SYS(57,ro,0,0,0);
        pair("own read-only mappings of a read-only file", argv[2], 0, 0, word);
    }
    const char ok[] = "futex-shared-file: passed\n";
    SYS(64,1,ok,sizeof ok - 1,0);
    return 0;
}
__asm__(".text\n.global _start\n_start:\n ldr x0,[sp]\n add x1,sp,#8\n bl guest_main\n mov x8,#94\n svc #0\n");
