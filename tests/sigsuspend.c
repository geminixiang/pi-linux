/* Same freestanding Linux arm64 ELF on pi-linux and the reference VM.
 * rt_sigsuspend replaces the signal mask, waits for a signal, runs its
 * handler, returns EINTR and restores the mask; a signal that the new mask
 * unblocks and that is already pending ends it at once. musl's sigsuspend
 * (BusyBox ash, Go's test children) calls it. */
typedef unsigned long u64;
#define SIGUSR1 10
#define EINTR 4

static long call(long n, long a, long b, long c, long d) {
    register long x0 __asm__("x0") = a, x1 __asm__("x1") = b, x2 __asm__("x2") = c;
    register long x3 __asm__("x3") = d, x8 __asm__("x8") = n;
    __asm__ volatile("svc #0" : "+r"(x0) : "r"(x1), "r"(x2), "r"(x3), "r"(x8) : "memory");
    return x0;
}
#define SYS(n,a,b,c,d) call(n,(long)(a),(long)(b),(long)(c),(long)(d))
static _Noreturn void finish(int status) { SYS(94,status,0,0,0); __builtin_unreachable(); }
static _Noreturn void failed(unsigned line) {
    char msg[] = "sigsuspend: failed at line 0000\n";
    for (unsigned i = sizeof msg - 3; i >= sizeof msg - 6; i--) {
        msg[i] = (char)('0' + line % 10); line /= 10;
    }
    SYS(64,2,msg,sizeof msg-1,0);
    finish(1);
}
#define CHECK(p) do { if (!(p)) failed(__LINE__); } while (0)

static volatile int handled;
static void on_usr1(int sig) { if (sig == SIGUSR1) handled++; }
extern void restorer(void);
__asm__(".text\nrestorer:\n mov x8,#139\n svc #0\n");

static u64 mask_now(void) { u64 old = 0; CHECK(SYS(135,0,0,&old,8) == 0); return old; }

int guest_main(void) {
    const u64 action[4] = {(u64)on_usr1, 0x04000000, (u64)restorer, 0}; // SA_RESTORER
    CHECK(SYS(134,SIGUSR1,action,0,8) == 0);
    u64 usr1 = 1ul << (SIGUSR1 - 1), none = 0;
    CHECK(SYS(135,0,&usr1,0,8) == 0); // block SIGUSR1
    long parent = SYS(172,0,0,0,0);

    // A child signals the blocked parent after 0.1 s; sigsuspend with an empty mask waits for it.
    long pid = SYS(220,17,0,0,0);
    CHECK(pid >= 0);
    if (!pid) {
        const u64 pause[2] = {0, 100000000};
        SYS(101,pause,0,0,0);
        finish(SYS(129,parent,SIGUSR1,0,0) == 0 ? 0 : 2); // kill
    }
    CHECK(SYS(133,&none,8,0,0) == -EINTR);
    CHECK(handled == 1);
    CHECK(mask_now() == usr1); // the blocked mask is back
    int status = -1;
    CHECK(SYS(260,pid,&status,0,0) == pid && status == 0);

    // Already pending and unblocked by the new mask: returns at once.
    CHECK(SYS(129,parent,SIGUSR1,0,0) == 0);
    CHECK(handled == 1); // still blocked
    CHECK(SYS(133,&none,8,0,0) == -EINTR);
    CHECK(handled == 2 && mask_now() == usr1);

    CHECK(SYS(133,0,8,0,0) == -14); // EFAULT
    CHECK(SYS(133,&none,4,0,0) == -22); // EINVAL
    const char ok[] = "sigsuspend: passed\n";
    SYS(64,1,ok,sizeof ok - 1,0);
    return 0;
}
__asm__(".text\n.global _start\n_start:\n bl guest_main\n mov x8,#94\n svc #0\n");
