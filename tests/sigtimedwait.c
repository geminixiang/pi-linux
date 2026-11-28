/* Same freestanding Linux arm64 ELF on pi-linux and the reference VM.
 * rt_sigtimedwait: takes a blocked pending signal with its siginfo, gives
 * EAGAIN at once for a zero timeout and after the timeout otherwise, waits for
 * a signal a child sends later (thread- and process-directed), and EINVAL for
 * a bad size or timeout. Python's signal.sigtimedwait/sigwait use it; it was
 * ENOSYS. */
typedef unsigned long u64;
#define SIGUSR1 10
#define SIGUSR2 12
#define BIT(s) (1ul << ((s) - 1))

static long call(long n, long a, long b, long c, long d) {
    register long x0 __asm__("x0") = a, x1 __asm__("x1") = b, x2 __asm__("x2") = c;
    register long x3 __asm__("x3") = d, x8 __asm__("x8") = n;
    __asm__ volatile("svc #0" : "+r"(x0) : "r"(x1), "r"(x2), "r"(x3), "r"(x8) : "memory");
    return x0;
}
#define SYS(n,a,b,c,d) call(n,(long)(a),(long)(b),(long)(c),(long)(d))
static _Noreturn void finish(int status) { SYS(94,status,0,0,0); __builtin_unreachable(); }
static _Noreturn void failed(unsigned line) {
    char msg[] = "sigtimedwait: failed at line 0000\n";
    for (unsigned i = sizeof msg - 3; i >= sizeof msg - 6; i--) {
        msg[i] = (char)('0' + line % 10); line /= 10;
    }
    SYS(64,2,msg,sizeof msg-1,0);
    finish(1);
}
#define CHECK(p) do { if (!(p)) failed(__LINE__); } while (0)
static u64 now_ms(void) { u64 ts[2]; SYS(113,1,ts,0,0); return ts[0] * 1000 + ts[1] / 1000000; }

int guest_main(void) {
    u64 both = BIT(SIGUSR1) | BIT(SIGUSR2), one = BIT(SIGUSR1), two = BIT(SIGUSR2);
    int info[32];
    u64 zero[2] = {0, 0}, short_wait[2] = {0, 200000000}, long_wait[2] = {5, 0}, bad[2] = {0, 1000000000};
    CHECK(SYS(135,0,&both,0,8) == 0);                                     // block both
    long pid = SYS(172,0,0,0,0), tid = SYS(178,0,0,0,0);

    CHECK(SYS(137,&one,info,zero,8) == -11);                              // nothing pending: EAGAIN at once
    u64 t0 = now_ms();
    CHECK(SYS(137,&one,info,short_wait,8) == -11);                        // after the timeout
    u64 waited = now_ms() - t0;
    CHECK(waited >= 150 && waited < 2000);

    CHECK(call(131,pid,tid,SIGUSR1,0) == 0);                              // tgkill self
    for (int i = 0; i < 32; i++) info[i] = -1;
    CHECK(SYS(137,&both,info,zero,8) == SIGUSR1);
    CHECK(info[0] == SIGUSR1 && info[2] == -6 && info[4] == pid);           // SI_TKILL from us
    CHECK(SYS(137,&both,info,zero,8) == -11);                             // consumed

    CHECK(call(131,pid,tid,SIGUSR2,0) == 0 && call(131,pid,tid,SIGUSR1,0) == 0);
    CHECK(SYS(137,&two,0,zero,8) == SIGUSR2);                             // only from the set, info may be NULL
    CHECK(SYS(137,&one,0,0,8) == SIGUSR1);                                // NULL timeout: no wait needed

    long child = SYS(220,17,0,0,0);                                       // fork
    CHECK(child >= 0);
    if (child == 0) {
        u64 nap[2] = {0, 300000000};
        SYS(101,nap,0,0,0);
        SYS(129,pid,SIGUSR2,0,0);                                         // kill(parent): process-directed
        finish(0);
    }
    t0 = now_ms();
    CHECK(SYS(137,&two,info,long_wait,8) == SIGUSR2 && info[0] == SIGUSR2);  // woken by the child
    CHECK(info[2] == 0 && info[4] == child);                              // SI_USER, sent by the child
    waited = now_ms() - t0;
    CHECK(waited >= 200 && waited < 4000);
    int status = -1;
    CHECK(SYS(260,child,&status,0,0) == child);

    CHECK(SYS(137,&one,info,zero,4) == -22);                              // sigsetsize
    CHECK(SYS(137,&one,info,bad,8) == -22);                               // tv_nsec out of range
    const char ok[] = "sigtimedwait: passed\n";
    SYS(64,1,ok,sizeof ok - 1,0);
    return 0;
}
__asm__(".text\n.global _start\n_start:\n bl guest_main\n mov x8,#94\n svc #0\n");
