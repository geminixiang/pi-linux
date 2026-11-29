/* CPU-time call costs and the task-exit path, same ELF on pi-linux and native:
 * getrusage(RUSAGE_SELF) with 1 and with 8 threads in the process, times,
 * clock_gettime(CLOCK_PROCESS_CPUTIME_ID), and fork + _exit + wait4. */
typedef unsigned long u64;
static long call(long n, long a, long b, long c, long d, long e) {
    register long x0 __asm__("x0") = a, x1 __asm__("x1") = b, x2 __asm__("x2") = c;
    register long x3 __asm__("x3") = d, x4 __asm__("x4") = e, x8 __asm__("x8") = n;
    __asm__ volatile("svc #0" : "+r"(x0) : "r"(x1), "r"(x2), "r"(x3), "r"(x4), "r"(x8) : "memory");
    return x0;
}
#define SYS(n,a,b,c,d) call(n,(long)(a),(long)(b),(long)(c),(long)(d),0)
static void out(const char *s) { long n = 0; while (s[n]) n++; SYS(64,1,s,n,0); }
static void num(u64 tenths) { // prints tenths / 10 with one decimal
    char b[32]; int i = 31; b[i--] = 0;
    b[i--] = (char)('0' + tenths % 10); b[i--] = '.';
    u64 v = tenths / 10;
    do { b[i--] = (char)('0' + v % 10); v /= 10; } while (v);
    out(b + i + 1);
}
static u64 now_ns(void) { u64 t[2]; SYS(113,1,t,0,0); return t[0] * 1000000000ul + t[1]; }
static void report(const char *name, u64 ns, u64 n, const char *unit) { out(name); out(" "); num(ns * 10 / n); out(unit); out("\n"); }

// Threads that sleep, so the process has 8 tasks whose clocks are summed.
static char stacks[7][16384] __attribute__((aligned(16)));
static void spawn_sleeper(int i) {
    // CLONE_VM|FS|FILES|SIGHAND|THREAD|SYSVSEM; the child sleeps forever.
    register long x0 __asm__("x0") = 0x50f00, x1 __asm__("x1") = (long)(stacks[i] + sizeof stacks[i]);
    register long x2 __asm__("x2") = 0, x3 __asm__("x3") = 0, x4 __asm__("x4") = 0, x8 __asm__("x8") = 220;
    __asm__ volatile("svc #0\n cbnz x0, 1f\n"
                     "2: mov x0, #0\n mov x1, #0\n mov x2, #0\n mov x3, #0\n mov x8, #73\n svc #0\n b 2b\n" // ppoll(NULL, 0, NULL): forever
                     "1:" : "+r"(x0) : "r"(x1), "r"(x2), "r"(x3), "r"(x4), "r"(x8) : "memory", "x5");
}

static u64 rusage_loop(u64 n) { long r[18]; u64 t = now_ns(); for (u64 i = 0; i < n; i++) SYS(165,0,r,0,0); return now_ns() - t; }

int bench_main(void) {
    enum { N = 20000, FORKS = 400 };
    long r[18]; long tms[4]; u64 ts[2];
    report("getrusage_1thread", rusage_loop(N), N, " ns");
    u64 t = now_ns(); for (int i = 0; i < N; i++) SYS(153,tms,0,0,0); report("times", now_ns() - t, N, " ns");
    t = now_ns(); for (int i = 0; i < N; i++) SYS(113,2,ts,0,0); report("clock_process_cputime", now_ns() - t, N, " ns");
    t = now_ns();
    for (int i = 0; i < FORKS; i++) {
        long pid = SYS(220,17,0,0,0);
        if (pid == 0) SYS(94,0,0,0,0);
        SYS(260,pid,0,0,0);
    }
    report("fork_exit_wait", now_ns() - t, FORKS * 1000ul, " us");
    for (int i = 0; i < 7; i++) spawn_sleeper(i);
    const u64 nap[2] = {0, 50000000}; SYS(101,nap,0,0,0);
    report("getrusage_8threads", rusage_loop(N), N, " ns");
    (void)r;
    SYS(94,0,0,0,0); // exit_group ends the sleepers
    return 0;
}
__asm__(".text\n.global _start\n_start:\n bl bench_main\n mov x8,#94\n svc #0\n");
