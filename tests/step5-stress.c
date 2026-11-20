/* Eight workers exercise exclusive retry, shared-mm COW, and frame recycling.
 * Duration in seconds comes from argv[1]; the long gate passes 600. */
typedef unsigned long u64;
typedef unsigned int u32;
static long call(long n, long a, long b, long c, long d, long e, long f) {
    register long x0 __asm__("x0") = a, x1 __asm__("x1") = b, x2 __asm__("x2") = c;
    register long x3 __asm__("x3") = d, x4 __asm__("x4") = e, x5 __asm__("x5") = f;
    register long x8 __asm__("x8") = n;
    __asm__ volatile("svc #0" : "+r"(x0) : "r"(x1),"r"(x2),"r"(x3),"r"(x4),"r"(x5),"r"(x8) : "memory");
    return x0;
}
#define SYS(n,a,b,c) call(n,(long)(a),(long)(b),(long)(c),0,0,0)
#define FAIL_IF(p) if (p) { SYS(94,__LINE__,0,0); __builtin_unreachable(); }
#define THREADS 8
#define PAGE 4096
#define STACK (16*PAGE)
struct Thread { u32 tid; u64 increments, rounds, forks; };
static struct Thread threads[THREADS];
static u64 count;
static u32 go, stop;
static const u64 delay[2] = {0, 20000000};

extern long clone_worker(void *stack, struct Thread *thread);
__asm__(".text\n.global clone_worker\nclone_worker:\n"
        "stp x19,x30,[sp,#-16]!\nmov x19,x1\n"
        "mov x1,x0\nmovz x0,#0xf00\nmovk x0,#0x31,lsl #16\n"
        "mov x2,x19\nmov x3,#0\nmov x4,x19\nmov x8,#220\nsvc #0\n"
        "cbz x0,1f\nldp x19,x30,[sp],#16\nret\n"
        "1: mov x0,x19\nbl worker\nmov x8,#93\nsvc #0\n");

int worker(struct Thread *thread) {
    while (!__atomic_load_n(&go, __ATOMIC_ACQUIRE)) __asm__ volatile("yield");
    const u64 marker = (u64)thread;
    while (!__atomic_load_n(&stop, __ATOMIC_ACQUIRE)) {
        for (unsigned n = 0; n < 256; n++) __atomic_fetch_add(&count, 1, __ATOMIC_RELAXED);
        thread->increments += 256;
        long addr = call(222,0,2*PAGE,3,0x22,-1,0);
        FAIL_IF(addr <= 0);
        volatile u64 *map = (void *)addr;
        map[0] = map[PAGE/8] = marker;
        if (!(thread->rounds & 31)) {
            long pid = SYS(220,17,0,0);
            FAIL_IF(pid < 0);
            if (!pid) {
                FAIL_IF(map[0] != marker || map[PAGE/8] != marker);
                map[0] = marker + 1;
                SYS(94,0,0,0);
                __builtin_unreachable();
            }
            u32 status = 0xff;
            FAIL_IF(SYS(260,pid,&status,0) != pid || status || map[0] != marker);
            thread->forks++;
        }
        FAIL_IF(SYS(215,addr,2*PAGE,0));
        thread->rounds++;
    }
    return 0;
}

static void number(u64 n) {
    char digits[32];
    unsigned i = sizeof digits;
    do { digits[--i] = (char)('0' + n % 10); n /= 10; } while (n);
    SYS(64,1,digits+i,sizeof digits-i);
}

static u64 seconds(void) {
    u64 time[2];
    FAIL_IF(SYS(113,1,time,0));
    return time[0];
}

int guest_main(u64 argc, const char **argv) {
    u64 duration = 0;
    if (argc > 1) for (const char *p = argv[1]; *p; p++) duration = duration*10+(unsigned)(*p-'0');
    FAIL_IF(!duration);
    long base = call(222,0,THREADS*STACK,3,0x22,-1,0);
    FAIL_IF(base <= 0);
    for (unsigned i = 0; i < THREADS; i++) FAIL_IF(clone_worker((void *)(base+(i+1)*STACK), &threads[i]) <= 0);
    u64 start = seconds();
    __atomic_store_n(&go, 1, __ATOMIC_RELEASE);
    while (seconds()-start <= duration) SYS(101,delay,0,0);
    __atomic_store_n(&stop, 1, __ATOMIC_RELEASE);
    u64 increments = 0, rounds = 0, forks = 0;
    for (unsigned i = 0; i < THREADS; i++) {
        struct Thread *thread = &threads[i];
        for (;;) {
            u32 tid = __atomic_load_n(&thread->tid, __ATOMIC_ACQUIRE);
            if (!tid) break;
            long r = SYS(98,&thread->tid,0,tid);
            FAIL_IF(r && r != -11);
        }
        FAIL_IF(!thread->increments || !thread->rounds || !thread->forks);
        increments += thread->increments;
        rounds += thread->rounds;
        forks += thread->forks;
    }
    FAIL_IF(count != increments || SYS(215,base,THREADS*STACK,0));
    SYS(64,1,"increments=",11); number(increments);
    SYS(64,1," maps=",6); number(rounds);
    SYS(64,1," forks=",7); number(forks);
    SYS(64,1,"\n",1);
    return 0;
}
__asm__(".text\n.global _start\n_start:\n ldr x0,[sp]\n add x1,sp,#8\n bl guest_main\n mov x8,#94\n svc #0\n");
