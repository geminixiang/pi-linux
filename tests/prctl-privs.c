/* Same freestanding Linux arm64 ELF on pi-linux and the reference VM.
 * prctl PR_GET/SET_DUMPABLE, PR_GET/SET_NO_NEW_PRIVS and PR_GET/SET_KEEPCAPS:
 * values, errors, inheritance by a fork child, and execve resetting "dumpable"
 * and "keep caps" but keeping "no new privs". coreutils' timeout warned
 * "disabling core dumps failed", and sandboxes (setpriv, Chromium) refuse to
 * start without NO_NEW_PRIVS. */
typedef unsigned long u64;
#define PR_GET_DUMPABLE 3
#define PR_SET_DUMPABLE 4
#define PR_GET_KEEPCAPS 7
#define PR_SET_KEEPCAPS 8
#define PR_SET_NO_NEW_PRIVS 38
#define PR_GET_NO_NEW_PRIVS 39

static long call(long n, long a, long b, long c, long d, long e) {
    register long x0 __asm__("x0") = a, x1 __asm__("x1") = b, x2 __asm__("x2") = c;
    register long x3 __asm__("x3") = d, x4 __asm__("x4") = e, x8 __asm__("x8") = n;
    __asm__ volatile("svc #0" : "+r"(x0) : "r"(x1), "r"(x2), "r"(x3), "r"(x4), "r"(x8) : "memory");
    return x0;
}
#define SYS(n,a,b,c,d) call(n,(long)(a),(long)(b),(long)(c),(long)(d),0)
#define PR(op,a) call(167,op,(long)(a),0,0,0)
static _Noreturn void finish(int status) { SYS(94,status,0,0,0); __builtin_unreachable(); }
static _Noreturn void failed(unsigned line) {
    char msg[] = "prctl privs: failed at line 0000\n";
    for (unsigned i = sizeof msg - 3; i >= sizeof msg - 6; i--) {
        msg[i] = (char)('0' + line % 10); line /= 10;
    }
    SYS(64,2,msg,sizeof msg-1,0);
    finish(1);
}
#define CHECK(p) do { if (!(p)) failed(__LINE__); } while (0)

int guest_main(long argc, char **argv) {
    if (argc > 1) {                                                      // after execve
        CHECK(PR(PR_GET_DUMPABLE,0) == 1);                              // reset to 1
        CHECK(PR(PR_GET_NO_NEW_PRIVS,0) == 1);                          // kept
        CHECK(PR(PR_GET_KEEPCAPS,0) == 0);                              // cleared
        finish(0);
    }
    CHECK(PR(PR_GET_DUMPABLE,0) == 1);
    CHECK(PR(PR_SET_DUMPABLE,0) == 0 && PR(PR_GET_DUMPABLE,0) == 0);
    CHECK(PR(PR_SET_DUMPABLE,2) == -22);                                // SUID_DUMP_ROOT is not settable
    CHECK(PR(PR_GET_NO_NEW_PRIVS,0) == 0);
    CHECK(PR(PR_GET_KEEPCAPS,0) == 0 && PR(PR_SET_KEEPCAPS,2) == -22);
    CHECK(PR(PR_SET_KEEPCAPS,1) == 0 && PR(PR_GET_KEEPCAPS,0) == 1);
    CHECK(call(167,PR_SET_NO_NEW_PRIVS,1,1,0,0) == -22);                // other args must be 0
    CHECK(PR(PR_SET_NO_NEW_PRIVS,0) == -22);                            // only 1
    CHECK(PR(PR_SET_NO_NEW_PRIVS,1) == 0 && PR(PR_GET_NO_NEW_PRIVS,0) == 1);
    CHECK(PR(PR_SET_NO_NEW_PRIVS,1) == 0);                              // again: fine
    long child = SYS(220,17,0,0,0);                                     // fork
    CHECK(child >= 0);
    if (child == 0) {
        if (PR(PR_GET_NO_NEW_PRIVS,0) != 1 || PR(PR_GET_DUMPABLE,0) != 0 || PR(PR_GET_KEEPCAPS,0) != 1) finish(3);
        const char *args[] = {argv[0], "child", 0}, *env[] = {0};
        SYS(221,argv[0],args,env,0);
        finish(4);
    }
    int status = -1;
    CHECK(SYS(260,child,&status,0,0) == child && status == 0);
    const char ok[] = "prctl privs: passed\n";
    SYS(64,1,ok,sizeof ok - 1,0);
    return 0;
}
__asm__(".text\n.global _start\n_start:\n ldr x0,[sp]\n add x1,sp,#8\n bl guest_main\n mov x8,#94\n svc #0\n");
