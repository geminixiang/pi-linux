/* Guest code that is rewritten, unmapped and mapped again while it runs.
 * The same freestanding Linux arm64 ELF on pi-linux and the reference VM.
 * Under pi-linux every case ends in an invalidation of code by guest page
 * (docs/code-invalidation.md). */
typedef unsigned long u64;
typedef unsigned int u32;
#define PAGE 4096
#define RWX 7

static long call(long n, long a, long b, long c, long d, long e, long f) {
    register long x0 __asm__("x0") = a, x1 __asm__("x1") = b, x2 __asm__("x2") = c;
    register long x3 __asm__("x3") = d, x4 __asm__("x4") = e, x5 __asm__("x5") = f;
    register long x8 __asm__("x8") = n;
    __asm__ volatile("svc #0" : "+r"(x0) : "r"(x1), "r"(x2), "r"(x3), "r"(x4), "r"(x5), "r"(x8) : "memory");
    return x0;
}
#define SYS(n,a,b,c) call(n,(long)(a),(long)(b),(long)(c),0,0,0)
static _Noreturn void finish(int status) { SYS(94,status,0,0); __builtin_unreachable(); }
static _Noreturn void failed(unsigned line) {
    char msg[] = "code pages: failed at line 0000\n";
    for (unsigned i = sizeof msg - 3; i >= sizeof msg - 6; i--) {
        msg[i] = (char)('0' + line % 10); line /= 10;
    }
    SYS(64,2,msg,sizeof msg-1);
    finish(1);
}
#define CHECK(p) do { if (!(p)) failed(__LINE__); } while (0)

#define MOV(value) (0x52800000u | (u32)(value) << 5)        /* mov w0, #value */
#define ADD(value) (0x11000000u | (u32)(value) << 10)       /* add w0, w0, #value */
#define RET 0xd65f03c0u
#define B(words) (0x14000000u | (u32)(words))
typedef u32 (*Code)(void);

static u32 *map_code(void *at, u64 pages) {
    long addr = call(222, (long)at, (long)(pages * PAGE), RWX, at ? 0x32 : 0x22, -1, 0);
    CHECK(addr > 0 && (!at || addr == (long)at));
    return (u32 *)addr;
}
/* What a JIT does after writing instructions. */
static void sync(const u32 *first, unsigned words) {
    for (unsigned i = 0; i < words; i++) __asm__ volatile("dc cvau, %0" : : "r"(first + i));
    __asm__ volatile("dsb ish");
    for (unsigned i = 0; i < words; i++) __asm__ volatile("ic ivau, %0" : : "r"(first + i));
    __asm__ volatile("dsb ish\nisb");
}
static void put(u32 *at, u32 word) {
    *(volatile u32 *)at = word;
    sync(at, 1);
}

/* 1. A sibling keeps calling into a page while its code changes.
 *
 * The page starts with one B and holds a return path per version; only that B
 * is rewritten while the worker may be inside, which the architecture allows.
 * Every few changes the worker is parked, the page is unmapped and mapped
 * again at the same address, and entirely different code is written. */
enum { VERSIONS = 128, CHANGES = 2000, REMAP_EVERY = 100, STACK = 16 * PAGE };
static u32 *shared_code;
static u32 started, done, open_gate, parked, quit, child_tid;
static u64 calls;

static void write_versions(u32 *code, u32 base) {
    for (u32 v = 0; v < VERSIONS; v++) {
        code[1 + 2 * v] = MOV(base + v);
        code[2 + 2 * v] = RET;
    }
    code[0] = B(1);
    sync(code, 1 + 2 * VERSIONS);
}

/* Not inlined and not in the page: the worker's hot loop. */
__attribute__((noinline)) static void worker_loop(void) {
    while (!__atomic_load_n(&quit, __ATOMIC_ACQUIRE)) {
        if (!__atomic_load_n(&open_gate, __ATOMIC_ACQUIRE)) {
            __atomic_store_n(&parked, 1, __ATOMIC_RELEASE);
            while (!__atomic_load_n(&open_gate, __ATOMIC_ACQUIRE) && !__atomic_load_n(&quit, __ATOMIC_ACQUIRE))
                __asm__ volatile("yield");
            __atomic_store_n(&parked, 0, __ATOMIC_RELEASE);
            continue;
        }
        /* Versions only grow. A call returns one that was current at some
         * point between its start and its end. The Arm rules for code that
         * another PE changes make the bounds hold only with these barriers:
         * after the writer's IC IVAU and DSB, this PE sees the new
         * instruction only once it executes an ISB, so ISB after reading
         * `done`; and the load of `started` must come after the fetch of the
         * code that ran, so DMB and ISB after the call. Without them a
         * Neoverse-N2 ran the old B after seeing `done` in 48 of 50 runs,
         * and with only the first ISB fetched the new B before seeing
         * `started` in 23 of 50 (Linux 7.0, 2026-11-29). */
        u32 low = __atomic_load_n(&done, __ATOMIC_ACQUIRE);
        __asm__ volatile("isb" ::: "memory");
        u32 got = ((Code)shared_code)();
        __asm__ volatile("dmb ish\nisb" ::: "memory");
        u32 high = __atomic_load_n(&started, __ATOMIC_ACQUIRE);
        CHECK(low <= got && got <= high);
        __atomic_store_n(&calls, calls + 1, __ATOMIC_RELAXED);
    }
}
int worker(void) { worker_loop(); return 0; }
extern long clone_worker(void *stack, u32 *tid);
__asm__(".text\n.global clone_worker\nclone_worker:\n"
        "mov x9,x1\nmov x1,x0\nmovz x0,#0xf00\nmovk x0,#0x31,lsl #16\n"
        "mov x2,x9\nmov x3,#0\nmov x4,x9\nmov x8,#220\nsvc #0\n"
        "cbz x0,1f\nret\n"
        "1: bl worker\nmov x8,#93\nsvc #0\n");

static void park(u32 want) {
    __atomic_store_n(&open_gate, !want, __ATOMIC_RELEASE);
    while (__atomic_load_n(&parked, __ATOMIC_ACQUIRE) != want) __asm__ volatile("yield");
}

static void rewritten_under_a_sibling(void) {
    shared_code = map_code(0, 1);
    write_versions(shared_code, 0);
    long stack = call(222, 0, STACK, 3, 0x22, -1, 0);
    CHECK(stack > 0);
    __atomic_store_n(&open_gate, 1, __ATOMIC_RELEASE);
    CHECK(clone_worker((void *)(stack + STACK), &child_tid) > 0);
    u32 version = 0;
    for (u32 change = 1; change <= CHANGES; change++) {
        if (change % REMAP_EVERY == 0) {
            park(1);
            CHECK(SYS(215, shared_code, PAGE, 0) == 0);
            CHECK(map_code(shared_code, 1) == shared_code);
            /* The version numbers continue; the instructions do not. */
            version += VERSIONS - version % VERSIONS;
            __atomic_store_n(&started, version, __ATOMIC_RELEASE);
            write_versions(shared_code, version);
            __atomic_store_n(&done, version, __ATOMIC_RELEASE);
            park(0);
        } else {
            version++;
            CHECK(version % VERSIONS);
            __atomic_store_n(&started, version, __ATOMIC_RELEASE);
            /* A release orders what comes before it, not the code store after. */
            __asm__ volatile("dmb ish" ::: "memory");
            put(shared_code, B(1 + 2 * (version % VERSIONS)));
            __atomic_store_n(&done, version, __ATOMIC_RELEASE);
        }
        /* Let the worker get through a call before the next change. */
        for (u64 seen = __atomic_load_n(&calls, __ATOMIC_RELAXED); __atomic_load_n(&calls, __ATOMIC_RELAXED) == seen;)
            __asm__ volatile("yield");
    }
    __atomic_store_n(&quit, 1, __ATOMIC_RELEASE);
    while (__atomic_load_n(&child_tid, __ATOMIC_ACQUIRE)) SYS(98, &child_tid, 0, child_tid);
    CHECK(((Code)shared_code)() == version && calls >= CHANGES);
    CHECK(SYS(215, shared_code, PAGE, 0) == 0);
}

/* 2. A call through a register into code that is rewritten in place, with
 * instructions that are not B: the caller's indirect-branch entry is stale. */
static void called_through_a_register(void) {
    u32 *code = map_code(0, 1);
    Code volatile target = (Code)code;
    for (u32 v = 1; v <= 300; v++) {
        code[0] = MOV(v);
        code[1] = v & 1 ? RET : ADD(1000);
        code[2] = RET;
        sync(code, 3);
        for (unsigned again = 0; again < 3; again++) CHECK(target() == (v & 1 ? v : v + 1000));
    }
    CHECK(SYS(215, code, PAGE, 0) == 0);
}

/* 3. One store that rewrites the last instruction of a page and the first
 * of the next: both pages hold translated code of the same function. */
static void written_across_a_page_boundary(void) {
    u32 *code = map_code(0, 2), *edge = code + PAGE / 4 - 1;
    Code start = (Code)(edge - 1);
    edge[-1] = MOV(1);
    edge[0] = ADD(10);
    edge[1] = ADD(100);
    edge[2] = RET;
    sync(edge - 1, 4);
    CHECK(start() == 111);
    for (u32 v = 2; v < 50; v++) {
        __asm__ volatile("str %1, [%0]" : : "r"(edge), "r"((u64)ADD(100 + v) << 32 | ADD(10 * v)) : "memory");
        sync(edge, 2);
        CHECK(start() == 1 + 10 * v + 100 + v);
    }
    CHECK(SYS(215, code, 2 * PAGE, 0) == 0);
}

/* 4. After fork both sides rewrite the code they share and run their own. */
static void rewritten_on_both_sides_of_a_fork(void) {
    u32 *code = map_code(0, 1);
    code[0] = MOV(1);
    code[1] = RET;
    sync(code, 2);
    CHECK(((Code)code)() == 1);
    long pid = SYS(220, 17, 0, 0);
    CHECK(pid >= 0);
    u32 mine = pid ? 100 : 200;
    for (u32 v = 0; v < 20; v++) {
        if (v == 0) CHECK(((Code)code)() == 1); /* still the shared translation */
        put(code, MOV(mine + v));
        CHECK(((Code)code)() == mine + v);
    }
    if (!pid) finish(0);
    int status = -1;
    CHECK(SYS(260, pid, &status, 0) == pid && status == 0);
    CHECK(((Code)code)() == 119);
    CHECK(SYS(215, code, PAGE, 0) == 0);
}

/* With an argument only the first case runs: make check then asserts from
 * PL_XLAT_PROFILE that no block of this image was published twice. */
/* 5. A store into the page that holds the storing instruction: a counter
 * next to the loop that counts, as a JIT keeps data beside its code. */
static void stored_into_its_own_page(void) {
    u32 *code = map_code(0, 1), *slot = code + 64;
    code[0] = 0xb9410002; /* 1: ldr w2, [x0, #256] */
    code[1] = 0x11000442; /*    add w2, w2, #1 */
    code[2] = 0xb9010002; /*    str w2, [x0, #256] */
    code[3] = 0x71000421; /*    subs w1, w1, #1 */
    code[4] = 0x54ffff81; /*    b.ne 1b */
    code[5] = 0x291f0801; /*    stp w1, w2, [x0, #248] */
    code[6] = 0x2a0203e0; /*    mov w0, w2 */
    code[7] = RET;
    sync(code, 8);
    u32 (*count)(u32 *, u32) = (u32 (*)(u32 *, u32))code;
    for (u32 n = 1; n <= 40; n++) {
        *slot = 1000 * n;
        CHECK(count(code, n) == 1001 * n && slot[0] == 1001 * n && slot[-2] == 0 && slot[-1] == 1001 * n);
    }
    /* The store may also change what the function does next time. */
    code[5] = 0xd503201f; /* nop */
    sync(code + 5, 1);
    *slot = 5;
    CHECK(count(code, 3) == 8 && slot[0] == 8);
    CHECK(SYS(215, code, PAGE, 0) == 0);
}

int guest_main(u64 argc) {
    rewritten_under_a_sibling();
    if (argc > 1) return 0;
    called_through_a_register();
    written_across_a_page_boundary();
    rewritten_on_both_sides_of_a_fork();
    stored_into_its_own_page();
    SYS(64, 1, "code pages: passed\n", 19);
    return 0;
}
__asm__(".text\n.global _start\n_start:\n ldr x0,[sp]\n bl guest_main\n mov x8,#94\n svc #0\n");
