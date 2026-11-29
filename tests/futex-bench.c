/* Freestanding Linux arm64 futex microbenchmark, the same ELF natively and
 * under pi-linux: wait/wake round trips between two processes on a word in
 * anonymous MAP_SHARED memory and in a MAP_SHARED /dev/shm file (what
 * sem_open uses), and the rate of FUTEX_WAKE with no waiter on a private,
 * an anonymous shared and a file-shared word. Prints "name value unit".
 * Arguments: a directory for the file (default /dev/shm), and "wakes" to
 * time only the wakes (no ping-pong before them). */
typedef unsigned long u64;
static long call(long n, long a, long b, long c, long d, long e, long f) {
    register long x0 __asm__("x0") = a, x1 __asm__("x1") = b, x2 __asm__("x2") = c;
    register long x3 __asm__("x3") = d, x4 __asm__("x4") = e, x5 __asm__("x5") = f, x8 __asm__("x8") = n;
    __asm__ volatile("svc #0" : "+r"(x0) : "r"(x1), "r"(x2), "r"(x3), "r"(x4), "r"(x5), "r"(x8) : "memory");
    return x0;
}
#define SYS(n,a,b,c,d) call(n,(long)(a),(long)(b),(long)(c),(long)(d),0,0)
#define SYS6(n,a,b,c,d,e,f) call(n,(long)(a),(long)(b),(long)(c),(long)(d),(long)(e),(long)(f))
static _Noreturn void finish(int s) { SYS(93,s,0,0,0); __builtin_unreachable(); }
static _Noreturn void failed(unsigned line) {
    char msg[] = "futex-bench: failed at line 0000\n";
    for (unsigned i = 31; i >= 28; i--) { msg[i] = (char)('0' + line % 10); line /= 10; }
    SYS(64,2,msg,sizeof msg-1,0);
    SYS(94,1,0,0,0);
    __builtin_unreachable();
}
#define CHECK(p) do { if (!(p)) failed(__LINE__); } while (0)
static u64 now(void) { u64 t[2]; SYS(113,1,t,0,0); return t[0] * 1000000000ul + t[1]; }
static void print(const char *name, u64 milli, const char *unit) {
    char buf[96];
    int n = 0;
    while (*name) buf[n++] = *name++;
    buf[n++] = ' ';
    char digits[24];
    int d = 0;
    u64 whole = milli / 1000;
    do { digits[d++] = (char)('0' + whole % 10); whole /= 10; } while (whole);
    while (d) buf[n++] = digits[--d];
    buf[n++] = '.';
    buf[n++] = (char)('0' + milli / 100 % 10);
    buf[n++] = (char)('0' + milli / 10 % 10);
    buf[n++] = (char)('0' + milli % 10);
    buf[n++] = ' ';
    while (*unit) buf[n++] = *unit++;
    buf[n++] = '\n';
    SYS(64,1,buf,n,0);
}
static int load(volatile int *w) { return __atomic_load_n(w, __ATOMIC_ACQUIRE); }
static void store(volatile int *w, int v) { __atomic_store_n(w, v, __ATOMIC_RELEASE); }

// Ping-pong: the parent sets 1 and wakes, the child sets 0 and wakes; each waits for its turn.
// Waits time out after 10 ms, so a build that loses wakes finishes (slowly) instead of hanging.
static const u64 slice[2] = {0, 10000000};
static u64 ping_pong(volatile int *w, long rounds) {
    store(w, 0);
    long pid = SYS(220,17,0,0,0);
    CHECK(pid >= 0);
    if (!pid) {
        for (long i = 0; i < rounds; i++) {
            while (load(w) != 1) SYS6(98,w,0,0,slice,0,0);
            store(w, 0);
            SYS6(98,w,1,1,0,0,0);
        }
        finish(0);
    }
    u64 start = now();
    for (long i = 0; i < rounds; i++) {
        store(w, 1);
        SYS6(98,w,1,1,0,0,0);
        while (load(w) != 0) SYS6(98,w,0,1,slice,0,0);
    }
    u64 ns = now() - start;
    int status = -1;
    CHECK(SYS(260,pid,&status,0,0) == pid && status == 0);
    return ns;
}

static u64 wakes(volatile int *w, int op, long n) {
    u64 start = now();
    for (long i = 0; i < n; i++) CHECK(SYS6(98,w,op,1,0,0,0) == 0);
    return now() - start;
}

static int private_word;

int guest_main(int argc, char **argv) {
    const char *dir = argc > 1 ? argv[1] : "/dev/shm";
    char path[256];
    int n = 0;
    while (dir[n]) { path[n] = dir[n]; n++; }
    const char name[] = "/pl-futex-bench";
    for (int i = 0; i < (int)sizeof name; i++) path[n + i] = name[i];
    long fd = SYS(56,-100,path,02|0100|01000,0600);
    CHECK(fd >= 0 && SYS(46,fd,4096,0,0) == 0);
    volatile int *file = (volatile int *)SYS6(222,0,4096,3,1,fd,0);
    SYS(57,fd,0,0,0);
    volatile int *anon = (volatile int *)SYS6(222,0,4096,3,0x21,-1,0); // MAP_SHARED|MAP_ANONYMOUS
    CHECK((u64)file < (u64)-4096l && (u64)anon < (u64)-4096l);
    long rounds = 20000;
    if (argc < 3) {
        u64 ns = ping_pong(anon, rounds);
        print("futex_rtt_anon_shared", ns / rounds, "us");
        ns = ping_pong(file, rounds);
        print("futex_rtt_file_shared", ns / rounds, "us");
    }
    long count = 200000;
    print("futex_wake_private_per_s", (u64)count * 1000000000ul / wakes(&private_word, 1 | 128, count) * 1000, "op/s");
    print("futex_wake_anon_shared_per_s", (u64)count * 1000000000ul / wakes(anon, 1, count) * 1000, "op/s");
    print("futex_wake_file_shared_per_s", (u64)count * 1000000000ul / wakes(file, 1, count) * 1000, "op/s");
    SYS(35,-100,path,0,0);
    return 0;
}
__asm__(".text\n.global _start\n_start:\n ldr x0,[sp]\n add x1,sp,#8\n bl guest_main\n mov x8,#94\n svc #0\n");
