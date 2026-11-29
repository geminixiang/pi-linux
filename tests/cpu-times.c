/* Same freestanding Linux arm64 ELF on pi-linux and the reference VM.
 * Per-process CPU time: times, getrusage (self, thread, children) and
 * CLOCK_PROCESS_CPUTIME_ID count this process's own work, count a child only
 * once it has been waited for (and wait4 reports its usage), and do not count
 * another process's work; and
 * pidfd_open: a descriptor that becomes readable when the process exits
 * (poll and epoll), close-on-exec, ESRCH and EINVAL as on Linux. Also the CPU
 * clocks of one thread or process (pthread_getcpuclockid, clock_getcpuclockid)
 * and clock_settime, which a process without CAP_SYS_TIME may not use. */
typedef unsigned long u64;
typedef long i64;
#define EINVAL 22
#define EPERM 1
#define ESRCH 3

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
    char msg[] = "cpu-times: failed at line 0000, value -000000\n";
    for (unsigned i = 29; i >= 26; i--) { msg[i] = (char)('0' + line % 10); line /= 10; }
    unsigned long v = value < 0 ? -value : value;
    msg[38] = value < 0 ? '-' : '+';
    for (unsigned i = 44; i >= 39; i--) { msg[i] = (char)('0' + v % 10); v /= 10; }
    SYS(64,2,msg,sizeof msg-1,0);
    SYS(94,1,0,0,0);
    __builtin_unreachable();
}
#define CHECK(p) do { if (!(p)) failed(__LINE__, 0); } while (0)
#define EXPECT(call, want) do { long r_ = (call); if (r_ != (want)) failed(__LINE__, r_); } while (0)
#define AT_LEAST(value, low) do { long v_ = (value); if (v_ < (low)) failed(__LINE__, v_); } while (0)
#define AT_MOST(value, high) do { long v_ = (value); if (v_ > (high)) failed(__LINE__, v_); } while (0)

static u64 clock_ms(int id) { u64 t[2]; EXPECT(SYS(113,id,t,0,0), 0); return t[0] * 1000 + t[1] / 1000000; }
static volatile u64 sink;
// Spins until this thread has used `ms` of CPU (CPU-bound, in translated
// code), so the bounds below hold however loaded the host is.
static void spin(u64 ms) {
    u64 end = clock_ms(3) + ms;
    while (clock_ms(3) < end) for (int i = 0; i < 20000; i++) sink = sink * 6364136223846793005ul + i;
}
static void nap(u64 ms) { const u64 t[2] = {ms / 1000, (ms % 1000) * 1000000}; SYS(101,t,0,0,0); }
// getrusage: user + system time in milliseconds.
static long rusage_ms(int who) {
    i64 r[18];
    EXPECT(SYS(165,who,r,0,0), 0);
    return (r[0] + r[2]) * 1000 + (r[1] + r[3]) / 1000;
}
static long fork_(void) { long pid = SYS(220,17,0,0,0); CHECK(pid >= 0); return pid; }
static void reap(long pid) { int s = -1; EXPECT(SYS(260,pid,&s,0,0), pid); EXPECT(s, 0); }
static short revents(long fd) {
    struct { int fd; short events, revents; } p = {(int)fd, 1, 0};
    const u64 zero[2] = {0, 0};
    CHECK(SYS6(73,&p,1,zero,0,8,0) >= 0);
    return p.revents;
}

int guest_main(void) {
    // Our own 300 ms of CPU shows in every view.
    i64 tms[4];
    long t0 = SYS(153,tms,0,0,0);
    CHECK(t0 > 0); // ticks since an arbitrary point, never an error
    u64 proc0 = clock_ms(2);
    long self0 = rusage_ms(0), thread0 = rusage_ms(1);
    spin(300);
    AT_LEAST(clock_ms(2) - proc0, 290);
    AT_LEAST(rusage_ms(0) - self0, 290);
    AT_LEAST(rusage_ms(1) - thread0, 290);
    i64 tms1[4];
    long t1 = SYS(153,tms1,0,0,0);
    AT_LEAST((tms1[0] + tms1[1]) - (tms[0] + tms[1]), 28); // clock ticks at 100 Hz
    AT_LEAST(t1 - t0, 28);
    EXPECT(tms1[2] + tms1[3], 0); // no child waited for yet

    // CPU clocks by id, as musl encodes them: (-id - 1) * 8, plus 2 for a
    // process (SCHED) or 6 for a thread (SCHED | PERTHREAD); id 0 is the caller.
    long me = SYS(172,0,0,0,0), tid = SYS(178,0,0,0,0);
    u64 thread_ms = clock_ms(3), proc_ms = clock_ms(2);
    AT_LEAST((long)clock_ms((int)((-tid - 1) * 8 + 6)), (long)thread_ms);
    AT_MOST((long)clock_ms((int)((-tid - 1) * 8 + 6)), (long)thread_ms + 50);
    AT_LEAST((long)clock_ms((int)((-me - 1) * 8 + 2)), (long)proc_ms);
    AT_LEAST((long)clock_ms(6), (long)thread_ms); // id 0: the calling thread
    AT_LEAST((long)clock_ms(2 - 8), (long)proc_ms); // (-0 - 1) * 8 + 2: the calling process
    u64 ts[2];
    EXPECT(SYS(113,(-0x7ffff - 1) * 8 + 2,ts,0,0), -EINVAL); // no such process
    EXPECT(SYS(113,(-tid - 1) * 8 + 7,ts,0,0), -EINVAL); // no clock type 3
    EXPECT(SYS(114,(-tid - 1) * 8 + 6,ts,0,0), 0); // clock_getres
    CHECK(ts[0] == 0 && ts[1] > 0 && ts[1] <= 1000000);
    // Setting a clock without CAP_SYS_TIME: EPERM, checked before the clock id.
    EXPECT(SYS(113,0,ts,0,0), 0);
    EXPECT(SYS(112,0,ts,0,0), -EPERM);
    EXPECT(SYS(112,1,ts,0,0), -EPERM);
    EXPECT(SYS(112,99,ts,0,0), -EPERM);
    EXPECT(rusage_ms(-1), 0);

    // Another process's work is not ours, and a child counts only once waited for.
    long pid = fork_();
    if (!pid) { spin(400); finish(0); }
    proc0 = clock_ms(2);
    self0 = rusage_ms(0);
    nap(600); // the child spins and exits meanwhile
    AT_MOST(clock_ms(2) - proc0, 100);
    AT_MOST(rusage_ms(0) - self0, 100);
    EXPECT(rusage_ms(-1), 0); // a zombie is not yet counted
    i64 ru[18];
    int st = -1;
    EXPECT(SYS(260,pid,&st,0,ru), pid); // wait4 reports the child's own usage
    EXPECT(st, 0);
    AT_LEAST((ru[0] + ru[2]) * 1000 + (ru[1] + ru[3]) / 1000, 390);
    AT_LEAST(rusage_ms(-1), 390);
    i64 tms2[4];
    SYS(153,tms2,0,0,0);
    AT_LEAST(tms2[2] + tms2[3], 38);

    // pidfd_open: quiet while the process lives, readable once it has exited.
    EXPECT(SYS(434,0x7fffffff,0,0,0), -ESRCH);
    EXPECT(SYS(434,SYS(172,0,0,0,0),1,0,0), -EINVAL); // unknown flag
    pid = fork_();
    if (!pid) { nap(300); finish(0); }
    long fd = SYS(434,pid,0,0,0);
    CHECK(fd >= 0);
    EXPECT(SYS(25,fd,1,0,0), 1); // F_GETFD: always close-on-exec
    long ep = SYS(20,0,0,0,0);
    u64 ev[2] = {1, 9}, out[2] = {0, 0};
    EXPECT(SYS(21,ep,1,fd,ev), 0);
    EXPECT(revents(fd), 0);
    EXPECT(SYS6(22,ep,out,1,0,0,8), 0);
    EXPECT(SYS6(22,ep,out,1,2000,0,8), 1); // the exit wakes the epoll wait
    CHECK(out[1] == 9);
    EXPECT(revents(fd) & 1, 1);
    char b;
    EXPECT(SYS(63,fd,&b,1,0), -EINVAL);
    reap(pid);
    EXPECT(revents(fd) & 1, 1); // still readable after the reap
    SYS(57,ep,0,0,0);
    SYS(57,fd,0,0,0);
    long nb = SYS(434,SYS(172,0,0,0,0),04000,0,0); // PIDFD_NONBLOCK, our own process
    CHECK(nb >= 0);
    EXPECT(revents(nb), 0);
    EXPECT(SYS(25,nb,3,0,0) & 04000, 04000); // F_GETFL shows O_NONBLOCK
    SYS(57,nb,0,0,0);
    const char ok[] = "cpu-times: passed\n";
    SYS(64,1,ok,sizeof ok - 1,0);
    return 0;
}
__asm__(".text\n.global _start\n_start:\n bl guest_main\n mov x8,#94\n svc #0\n");
