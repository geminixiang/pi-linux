/* Same freestanding Linux arm64 ELF on pi-linux and the reference VM.
 * waitid: P_PID, P_ALL and P_PGID, WNOWAIT leaves the child to reap, WNOHANG
 * with a running child, the siginfo of an exit and of a kill, ECHILD and
 * EINVAL. Python's asyncio waits for subprocesses with
 * waitid(P_PID, pid, WEXITED | WNOWAIT) and has no fallback. */
typedef unsigned long u64;
#define P_ALL 0
#define P_PID 1
#define P_PGID 2
#define WNOHANG 1
#define WEXITED 4
#define WNOWAIT 0x1000000
#define SIGCHLD 17

static long call(long n, long a, long b, long c, long d, long e) {
    register long x0 __asm__("x0") = a, x1 __asm__("x1") = b, x2 __asm__("x2") = c;
    register long x3 __asm__("x3") = d, x4 __asm__("x4") = e, x8 __asm__("x8") = n;
    __asm__ volatile("svc #0" : "+r"(x0) : "r"(x1), "r"(x2), "r"(x3), "r"(x4), "r"(x8) : "memory");
    return x0;
}
#define SYS(n,a,b,c,d) call(n,(long)(a),(long)(b),(long)(c),(long)(d),0)
static _Noreturn void finish(int status) { SYS(94,status,0,0,0); __builtin_unreachable(); }
static _Noreturn void failed(unsigned line) {
    char msg[] = "waitid: failed at line 0000\n";
    for (unsigned i = sizeof msg - 3; i >= sizeof msg - 6; i--) {
        msg[i] = (char)('0' + line % 10); line /= 10;
    }
    SYS(64,2,msg,sizeof msg-1,0);
    finish(1);
}
#define CHECK(p) do { if (!(p)) failed(__LINE__); } while (0)

struct info { int signo, errno_, code, pad; int pid; unsigned uid; int status; char rest[100]; };
static long waitid(int idtype, long id, struct info *si, int options) { return call(95,idtype,id,(long)si,options,0); }
static long child(int code) {
    long pid = SYS(220,SIGCHLD,0,0,0);
    CHECK(pid >= 0);
    if (!pid) {
        if (code < 0) { const u64 nap[2] = {5, 0}; SYS(101,nap,0,0,0); }
        finish(code);
    }
    return pid;
}

int guest_main(void) {
    struct info si;
    long a = child(7);
    for (int i = 0; i < 32; i++) ((char *)&si)[i] = (char)0x55;
    CHECK(waitid(P_PID, a, &si, WEXITED | WNOWAIT) == 0);
    CHECK(si.signo == SIGCHLD && si.code == 1 && si.pid == a && si.status == 7 && si.uid == 0);
    CHECK(waitid(P_ALL, 0, &si, WEXITED) == 0 && si.pid == a && si.status == 7); // still there, now reaped
    CHECK(waitid(P_PID, a, &si, WEXITED | WNOHANG) == -10);         // ECHILD

    long b = child(-1);                                               // sleeps
    for (int i = 0; i < 32; i++) ((char *)&si)[i] = (char)0x55;
    CHECK(waitid(P_PID, b, &si, WEXITED | WNOHANG) == 0 && si.pid == 0 && si.signo == 0);
    CHECK(SYS(129,b,9,0,0) == 0);                                     // SIGKILL
    long group = SYS(155,0,0,0,0);                                    // getpgid
    CHECK(waitid(P_PGID, group, &si, WEXITED) == 0);
    CHECK(si.signo == SIGCHLD && si.code == 2 && si.pid == b && si.status == 9);

    CHECK(waitid(P_ALL, 0, &si, 0) == -22);                           // EINVAL: no event asked for
    CHECK(waitid(P_ALL, 0, &si, WEXITED) == -10);                     // ECHILD
    const char ok[] = "waitid: passed\n";
    SYS(64,1,ok,sizeof ok - 1,0);
    return 0;
}
__asm__(".text\n.global _start\n_start:\n bl guest_main\n mov x8,#94\n svc #0\n");
