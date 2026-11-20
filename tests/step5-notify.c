/* Raw aarch64 Linux API fixture; builds without a libc/sysroot. */
typedef unsigned long u64;
typedef unsigned int u32;
static long call(long n, long a, long b, long c, long d, long e, long f) {
    register long x0 __asm__("x0") = a, x1 __asm__("x1") = b, x2 __asm__("x2") = c;
    register long x3 __asm__("x3") = d, x4 __asm__("x4") = e, x5 __asm__("x5") = f;
    register long x8 __asm__("x8") = n;
    __asm__ volatile("svc #0" : "+r"(x0) : "r"(x1),"r"(x2),"r"(x3),"r"(x4),"r"(x5),"r"(x8) : "memory");
    return x0;
}
#define SYS(n,a,b,c,d) call(n,(long)(a),(long)(b),(long)(c),(long)(d),0,0)
#define CHECK(p) do { if (!(p)) return __LINE__; } while (0)
struct event { u32 events; u64 data; };
static volatile int alarmed;
static void alarm_handler(int sig) { alarmed = sig; }
int guest_main(void) {
    long e = SYS(19,0,0x801,0,0);
    long ep = SYS(20,0,0,0,0);
    CHECK(e >= 0 && ep >= 0);
    struct event ev = {1u | (1u << 31), 77};
    CHECK(SYS(21,ep,1,e,&ev) == 0);
    u64 count = 2;
    CHECK(SYS(64,e,&count,8,0) == 8);
    CHECK(SYS(22,ep,&ev,1,0) == 1 && ev.events == 1 && ev.data == 77);
    CHECK(SYS(22,ep,&ev,1,0) == 0);
    CHECK(SYS(63,e,&count,8,0) == 8 && count == 1);
    CHECK(SYS(63,e,&count,8,0) == 8 && count == 1);
    CHECK(SYS(63,e,&count,8,0) == -11);
    CHECK(SYS(64,e,&count,8,0) == 8);
    CHECK(SYS(22,ep,&ev,1,0) == 1);
    long t = SYS(85,1,0,0,0);
    CHECK(t >= 0);
    ev.events = 1;
    ev.data = 99;
    CHECK(SYS(21,ep,1,t,&ev) == 0);
    const u64 when[4] = {0,0,0,10000000};
    CHECK(SYS(86,t,0,when,0) == 0);
    CHECK(SYS(22,ep,&ev,1,1000) == 1 && ev.data == 99);
    CHECK(SYS(63,t,&count,8,0) == 8 && count == 1);
    const u64 sa[4] = {(u64)alarm_handler,0,0,0};
    CHECK(SYS(134,14,sa,0,8) == 0);
    const u64 setitimer[4] = {0,0,0,10000};
    CHECK(SYS(103,0,setitimer,0,0) == 0);
    // A busy guest must be removed from generated code to deliver the alarm.
    while (!alarmed) __asm__ volatile("yield");
    CHECK(alarmed == 14);
    return 0;
}
__asm__(".text\n.global _start\n_start:\n bl guest_main\n mov x8, #94\n svc #0\n");
