/* Page faults against concurrent changes of the same address space
 * (docs/kernel-lock.md §2 B). Six threads write fresh pages of shared slots
 * (faults that pi-linux takes without the kernel lock) while a mapper thread
 * unmaps, maps again and mprotects those slots, and a third kind of thread
 * forks and vfork-execs this binary. A slot is remapped only while no writer
 * holds it; each remap bumps its generation, and a page must read zero or a
 * marker of the current generation: a stale page, a lost store or a wrong
 * fault fails the run. argv[1]: seconds; "child" as argv[1] exits at once.
 * PL_TEST_FAULT_HOLD_US makes every fast fault hold the address space's lock
 * that long, so that stops start while one is held (the stop-race test). */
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
#define PAGE 4096
#define STACK (16*PAGE)
#define SLOTS 16
#define SLOT_PAGES 8
#define WRITERS 6
#define THREADS (WRITERS+2)
struct Thread { u32 tid; u64 writes, remaps, forks; u64 seed; };
static struct Thread threads[THREADS];
static u32 go, stop;
static u64 area;
static u32 users[SLOTS];  /* writers in a slot; ~0u while the mapper owns it */
static u64 generation[SLOTS];
static const char *self_path;
static u64 forked;  /* a forked child's store must stay in the child */
static const u64 nap[2] = {0, 200000};

extern long clone_worker(void *stack, struct Thread *thread);
__asm__(".text\n.global clone_worker\nclone_worker:\n"
        "stp x19,x30,[sp,#-16]!\nmov x19,x1\n"
        "mov x1,x0\nmovz x0,#0xf00\nmovk x0,#0x31,lsl #16\n"
        "mov x2,x19\nmov x3,#0\nmov x4,x19\nmov x8,#220\nsvc #0\n"
        "cbz x0,1f\nldp x19,x30,[sp],#16\nret\n"
        "1: mov x0,x19\nbl worker\nmov x8,#93\nsvc #0\n");

static u64 next(struct Thread *t) { t->seed ^= t->seed << 13; t->seed ^= t->seed >> 7; t->seed ^= t->seed << 17; return t->seed; }
static volatile u64 *slot(unsigned s) { return (volatile u64 *)(area + (u64)s * SLOT_PAGES * PAGE); }

static void write_slot(struct Thread *t) {
    unsigned s = (unsigned)(next(t) % SLOTS);
    u32 n = __atomic_load_n(&users[s], __ATOMIC_ACQUIRE);
    if (n == ~0u || !__atomic_compare_exchange_n(&users[s], &n, n + 1, 0, __ATOMIC_ACQ_REL, __ATOMIC_RELAXED)) return;
    u64 gen = __atomic_load_n(&generation[s], __ATOMIC_ACQUIRE);
    u64 marker = gen << 32 | (u64)(t - threads) << 24 | (t->writes & 0xffffff);
    for (unsigned p = 0; p < SLOT_PAGES; p++) {
        volatile u64 *word = slot(s) + p * (PAGE / 8) + (t - threads);
        u64 old = *word;
        FAIL_IF(old && old >> 32 != gen);  /* a page from before the last remap */
        *word = marker;
        FAIL_IF(*word != marker);
    }
    t->writes++;
    __atomic_fetch_sub(&users[s], 1, __ATOMIC_RELEASE);
}

static void remap_slot(struct Thread *t) {
    unsigned s = (unsigned)(next(t) % SLOTS);
    u32 idle = 0;
    if (!__atomic_compare_exchange_n(&users[s], &idle, ~0u, 0, __ATOMIC_ACQ_REL, __ATOMIC_RELAXED)) return;
    u64 at = (u64)slot(s);
    if (next(t) & 1) FAIL_IF(SYS(215, at, SLOT_PAGES * PAGE, 0));
    FAIL_IF(call(222, (long)at, SLOT_PAGES * PAGE, 3, 0x32, -1, 0) != (long)at); /* MAP_FIXED|PRIVATE|ANON */
    if (next(t) & 1) {  /* read-only and back: a stop while others fault in other slots */
        FAIL_IF(SYS(226, at, SLOT_PAGES * PAGE, 1));
        FAIL_IF(slot(s)[0]);
        FAIL_IF(SYS(226, at, SLOT_PAGES * PAGE, 3));
    }
    __atomic_store_n(&generation[s], generation[s] + 1, __ATOMIC_RELEASE);
    t->remaps++;
    __atomic_store_n(&users[s], 0, __ATOMIC_RELEASE);
}

static void fork_or_exec(struct Thread *t) {
    u32 status = 0xff;
    long pid;
    if (next(t) & 1) {
        pid = SYS(220, 17, 0, 0);  /* fork: the child sees a copy */
        FAIL_IF(pid < 0);
        if (!pid) { __atomic_store_n(&forked, 1, __ATOMIC_RELAXED); SYS(94, 0, 0, 0); }
    } else {
        pid = SYS(220, 0x4111, 0, 0);  /* vfork, then exec this binary */
        FAIL_IF(pid < 0);
        if (!pid) {
            const char *argv[] = {self_path, "child", 0}, *envp[] = {0};
            SYS(221, self_path, argv, envp);
            SYS(93, 127, 0, 0);
        }
    }
    FAIL_IF(SYS(260, pid, &status, 0) != pid || status);
    t->forks++;
    SYS(101, nap, 0, 0);
}

int worker(struct Thread *t) {
    while (!__atomic_load_n(&go, __ATOMIC_ACQUIRE)) __asm__ volatile("yield");
    unsigned kind = t - threads < WRITERS ? 0 : t - threads == WRITERS ? 1 : 2;
    while (!__atomic_load_n(&stop, __ATOMIC_ACQUIRE)) {
        if (kind == 0) write_slot(t); else if (kind == 1) remap_slot(t); else fork_or_exec(t);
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
    if (argc > 1 && argv[1][0] == 'c') return 0;
    u64 duration = 0;
    if (argc > 1) for (const char *p = argv[1]; *p; p++) duration = duration*10+(unsigned)(*p-'0');
    FAIL_IF(!duration);
    self_path = argv[0];
    area = (u64)call(222, 0, SLOTS * SLOT_PAGES * PAGE, 3, 0x22, -1, 0);
    FAIL_IF((long)area <= 0);
    long base = call(222,0,THREADS*STACK,3,0x22,-1,0);
    FAIL_IF(base <= 0);
    for (unsigned i = 0; i < THREADS; i++) {
        threads[i].seed = 0x9e3779b97f4a7c15ull * (i + 1);
        FAIL_IF(clone_worker((void *)(base+(i+1)*STACK), &threads[i]) <= 0);
    }
    u64 start = seconds();
    __atomic_store_n(&go, 1, __ATOMIC_RELEASE);
    static const u64 delay[2] = {0, 20000000};
    while (seconds()-start <= duration) SYS(101,delay,0,0);
    __atomic_store_n(&stop, 1, __ATOMIC_RELEASE);
    u64 writes = 0, remaps = 0, forks = 0;
    for (unsigned i = 0; i < THREADS; i++) {
        struct Thread *t = &threads[i];
        for (;;) {
            u32 tid = __atomic_load_n(&t->tid, __ATOMIC_ACQUIRE);
            if (!tid) break;
            long r = SYS(98,&t->tid,0,tid);
            FAIL_IF(r && r != -11);
        }
        writes += t->writes; remaps += t->remaps; forks += t->forks;
    }
    FAIL_IF(!writes || !remaps || !forks);
    FAIL_IF(__atomic_load_n(&forked, __ATOMIC_RELAXED));
    SYS(64,1,"writes=",7); number(writes);
    SYS(64,1," remaps=",8); number(remaps);
    SYS(64,1," forks=",7); number(forks);
    SYS(64,1,"\n",1);
    return 0;
}
__asm__(".text\n.global _start\n_start:\n ldr x0,[sp]\n add x1,sp,#8\n bl guest_main\n mov x8,#94\n svc #0\n");
