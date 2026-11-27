/* Same freestanding Linux arm64 ELF on pi-linux and the reference VM.
 * The boot time in /proc/stat, /proc/uptime and a process's start time in
 * field 22 of /proc/PID/stat agree with each other and with the clock, as
 * procps's `ps -o lstart` needs (tiny-agent records it for background jobs). */
typedef unsigned long u64;
#define CLKTCK 100

static long call(long n, long a, long b, long c, long d) {
    register long x0 __asm__("x0") = a, x1 __asm__("x1") = b, x2 __asm__("x2") = c;
    register long x3 __asm__("x3") = d, x8 __asm__("x8") = n;
    __asm__ volatile("svc #0" : "+r"(x0) : "r"(x1), "r"(x2), "r"(x3), "r"(x8) : "memory");
    return x0;
}
#define SYS(n,a,b,c,d) call(n,(long)(a),(long)(b),(long)(c),(long)(d))
static _Noreturn void finish(int status) { SYS(94,status,0,0,0); __builtin_unreachable(); }
static _Noreturn void failed(unsigned line) {
    char msg[] = "proc times: failed at line 0000\n";
    for (unsigned i = sizeof msg - 3; i >= sizeof msg - 6; i--) {
        msg[i] = (char)('0' + line % 10); line /= 10;
    }
    SYS(64,2,msg,sizeof msg-1,0);
    finish(1);
}
#define CHECK(p) do { if (!(p)) failed(__LINE__); } while (0)

static char buf[8192];
static long slurp(const char *path) {
    long fd = SYS(56,-100,path,0,0), n = 0, r;
    CHECK(fd >= 0);
    while ((r = SYS(63,fd,buf + n,sizeof buf - 1 - n,0)) > 0) n += r;
    CHECK(r == 0);
    SYS(57,fd,0,0,0);
    buf[n] = 0;
    return n;
}
static u64 number(const char *s) { u64 v = 0; while (*s >= '0' && *s <= '9') v = v * 10 + (u64)(*s++ - '0'); return v; }
static const char *find(const char *s, const char *word) {
    for (; *s; s++) {
        const char *a = s, *b = word;
        while (*b && *a == *b) a++, b++;
        if (!*b) return a;
    }
    return 0;
}
static u64 now(void) { u64 ts[2]; CHECK(SYS(113,0,ts,0,0) == 0); return ts[0]; } // CLOCK_REALTIME seconds
static u64 start_ticks(void) {
    slurp("/proc/self/stat");
    const char *s = buf, *p;
    while ((p = find(s, ")"))) s = p;  // after the last ')': field 3 onwards
    for (int field = 3; field < 22; field++) {
        while (*s == ' ') s++;
        while (*s && *s != ' ') s++;
    }
    while (*s == ' ') s++;
    CHECK(*s >= '0' && *s <= '9');
    return number(s);
}

int guest_main(void) {
    slurp("/proc/stat");
    const char *b = find(buf, "\nbtime ");
    CHECK(b);
    u64 btime = number(b), t = now();
    CHECK(btime > 0 && btime <= t);
    slurp("/proc/uptime");
    u64 up = number(buf);
    CHECK((t - btime) + 2 >= up && up + 2 >= (t - btime)); // boot + uptime is now
    u64 mine = start_ticks();
    CHECK(mine <= (up + 1) * CLKTCK);
    const u64 pause[2] = {0, 200000000};
    CHECK(SYS(101,pause,0,0,0) == 0); // nanosleep 0.2 s
    long pid = SYS(220,17,0,0,0);    // fork
    CHECK(pid >= 0);
    if (!pid) finish(start_ticks() >= mine + CLKTCK / 10 ? 0 : 2);
    int status = -1;
    CHECK(SYS(260,pid,&status,0,0) == pid && status == 0); // a later child starts later
    const char ok[] = "proc times: passed\n";
    SYS(64,1,ok,sizeof ok - 1,0);
    return 0;
}
__asm__(".text\n.global _start\n_start:\n bl guest_main\n mov x8,#94\n svc #0\n");
