#include "xlat.h"
#include "../xlat/cpu.h" // xl_tlb_index, for the TLB neighbour fixture
#include <assert.h>
#include <pthread.h>
#include <stdatomic.h>
#include <sched.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <sys/wait.h>
#include <unistd.h>

// Operand field bits are specified by the tests, independently of xl_decode.
enum { D=1, N=2, M=4, A=8, PAGE=4096, DATA=PAGE*3, POOL=PAGE*12 };
static const struct Case {
    int cls;
    uint32_t word, imm;
    unsigned regs, gprs, bytes;
    int off, index;
} cases[] = {
#define G(c,w,r)       { XL_##c, w, 0, r, r, 0, 0, 0 }
#define A(c,w,r,i)     { XL_##c, w, i, r, r, 0, 0, 0 }
#define V(c,w,r,g)     { XL_##c, w, 0, r, g, 0, 0, 0 }
#define T(c,w,r,g,s,o,i) { XL_##c, w, 0, r, g, s, o, i }
#define MCASE(c,w,mask,r,g,s) { XL_##c, w, mask, r, g, s, 0, 0 }
#include "t1-cases.inc"
#undef G
#undef A
#undef V
#undef T
#undef MCASE
};
extern const uint8_t t1_native_begin[], t1_native_word[], t1_native_end[];
static uint64_t rng = 0x4317848f27d76302;
static uint64_t random64(void) {
    rng ^= rng << 13;
    rng ^= rng >> 7;
    return rng ^= rng << 17;
}
static void *pages(size_t size, int shared, uintptr_t hint) {
    void *p = mmap((void *)hint, size, PROT_READ|PROT_WRITE,
                   MAP_ANON | (shared ? MAP_SHARED : MAP_PRIVATE), -1, 0);
    assert(p != MAP_FAILED);
    if (hint && (uintptr_t)p >= (UINT64_C(1) << 39) - size) {
        fputs("T1 oracle needs matching host and guest addresses within 39 bits\n", stderr);
        exit(1);
    }
    return p;
}

// Frames 0..3 and 8..11 are reserved for tables; code and data use 4..7.
static unsigned next_table = 1;
static uint64_t *table(uint8_t *pool, uint64_t *entry) {
    if (!*entry) {
        if (next_table == 4) next_table = 8;
        assert(next_table < 12);
        *entry = (uintptr_t)(pool + PAGE * next_table++);
    }
    return (void *)(uintptr_t)*entry;
}
static void map(uint8_t *pool, unsigned frame, uint64_t va, unsigned perm) {
    assert(va < (UINT64_C(1) << 39));
    uint64_t *root = (void *)pool;
    uint64_t *l1 = table(pool, &root[(va >> 30) & 511]);
    uint64_t *l2 = table(pool, &l1[(va >> 21) & 511]);
    l2[(va >> 12) & 511] = (uintptr_t)(pool + frame*PAGE) | perm;
}
static uint32_t variant(const struct Case *t) {
    static const unsigned shifts[] = {0, 5, 16, 10};
    uint32_t w = (t->word & ~t->imm) | ((uint32_t)random64() & t->imm);
    for (unsigned i = 0, used = 0; i < 4; i++) {
        if (!(t->regs & (1u << i))) continue;
        unsigned r;
        do { r = random64() % 32; }
        while ((used & (1u << r)) || ((t->gprs >> i & 1) &&
              (r == 18 || r >= 30 || (t->bytes && (r == 12 || r == 13)))));
        used |= 1u << r;
        w = (w & ~(31u << shifts[i])) | r << shifts[i];
    }
    return w;
}
static void setup(XlCpu *s, uint8_t *data, const struct Case *t, unsigned sample, uint64_t pc) {
    memset(s,0,sizeof *s);
    for (unsigned i = 0; i < 31; i++) s->x[i] = random64();
    for (unsigned i = 0; i < sizeof s->v; i++) ((uint8_t *)s->v)[i] = random64();
    s->nzcv = (random64() & 15) << 28;
    s->fpcr = (random64() & 3) << 22; // rounding only; never enable traps
    s->fpsr = random64() & 31;
    s->sp = (uintptr_t)data + (sample & 1 ? PAGE-16 : PAGE+64);
    s->x[12] = (uintptr_t)data + (sample & 1 ? PAGE - t->off - (t->bytes+1)/2 : PAGE+64);
    if (t->cls == XL_ORDERED || t->cls == XL_LSE) s->x[12] &= ~(uint64_t)(t->bytes-1);
    s->x[13] = (uint64_t)t->index;
    s->pc = pc;
}
// The W^X page the oracle runs and its word under test (T1 is serialized).
static uint8_t *native;
static size_t native_page, native_len;
static uint32_t *native_word;

// Runs WORD natively on ORACLE in a child; LITERAL (16 bytes) follows the word
// at +1 KiB for PC-relative loads. Returns the wait status.
static int run_native(uint32_t word, XlCpu *oracle, const uint8_t *literal) {
    assert(!mprotect(native,native_page,PROT_READ|PROT_WRITE));
    *native_word = word;
    if (literal) memcpy(native_word + 256, literal, 16);
    __builtin___clear_cache((char *)native,(char *)native+native_len);
    assert(!mprotect(native,native_page,PROT_READ|PROT_EXEC));
    pid_t pid = fork();
    assert(pid >= 0);
    if (!pid) { ((void (*)(XlCpu *))(uintptr_t)native)(oracle); _exit(0); }
    int status;
    assert(waitpid(pid,&status,0) == pid);
    return status;
}

static bool same_state(const XlCpu *a, const XlCpu *b) {
    return !memcmp(a->x,b->x,sizeof a->x) && a->sp == b->sp && a->nzcv == b->nzcv &&
           a->fpcr == b->fpcr && a->fpsr == b->fpsr && !memcmp(a->v,b->v,sizeof a->v);
}

// Every access size at every offset within 64 bytes of a page end, with the
// next page writable, read-only and absent, and both pages already in the
// TLB: an access that crosses must still be checked on its second page, and a
// fault names the first byte without permission and changes no register and
// no memory. Uses the boundary between data pages 1 and 2.
static int page_ends(FILE *out, XlCpu *oracle, XlCpu *guest, XlCache *cache, uint8_t *pool,
                     uint32_t *code, uint64_t pc, uint8_t *data) {
    static const struct { uint32_t word; unsigned bytes, need; int off; } forms[] = {
        {0x39400180, 1, XL_READ, 0},   // ldrb w0,[x12]
        {0x39000180, 1, XL_WRITE, 0},  // strb w0,[x12]
        {0x79800180, 2, XL_READ, 0},   // ldrsh x0,[x12]
        {0x79000180, 2, XL_WRITE, 0},  // strh w0,[x12]
        {0xb9800180, 4, XL_READ, 0},   // ldrsw x0,[x12]
        {0xb9000180, 4, XL_WRITE, 0},  // str w0,[x12]
        {0xf9400180, 8, XL_READ, 0},   // ldr x0,[x12]
        {0xf9000180, 8, XL_WRITE, 0},  // str x0,[x12]
        {0xf86d6980, 8, XL_READ, 8},   // ldr x0,[x12,x13]
        {0xf82d6980, 8, XL_WRITE, 8},  // str x0,[x12,x13]
        {0xf85ff180, 8, XL_READ, -1},  // ldur x0,[x12,#-1]
        {0xf8008d80, 8, XL_WRITE, 8},  // str x0,[x12,#8]!
        {0x7d400180, 2, XL_READ, 0},   // ldr h0,[x12]
        {0xfd000180, 8, XL_WRITE, 0},  // str d0,[x12]
        {0x3dc00180, 16, XL_READ, 0},  // ldr q0,[x12]
        {0x3d800180, 16, XL_WRITE, 0}, // str q0,[x12]
        {0x3ced6980, 16, XL_READ, 8},  // ldr q0,[x12,x13]
        {0x29400580, 8, XL_READ, 0},   // ldp w0,w1,[x12]
        {0xa9000580, 16, XL_WRITE, 0}, // stp x0,x1,[x12]
        {0xad400580, 32, XL_READ, 0},  // ldp q0,q1,[x12]
        {0xad000580, 32, XL_WRITE, 0}, // stp q0,q1,[x12]
        {0x4c40a180, 32, XL_READ, 0},  // ld1 {v0.16b,v1.16b},[x12]
        {0x4c00a180, 32, XL_WRITE, 0}, // st1 {v0.16b,v1.16b},[x12]
    };
    static const unsigned perms[] = {XL_READ|XL_WRITE, XL_READ, 0};
    // Warm-up code: both pages, or only the first when the second is absent.
    enum { WARM_BOTH = 32, WARM_FIRST = 36 };
    code[WARM_BOTH] = code[WARM_FIRST] = 0x385ff19f; // ldurb wzr,[x12,#-1]: the last page-1 byte
    code[WARM_BOTH+1] = 0x3940019f;                  // ldrb wzr,[x12]: the first page-2 byte
    code[WARM_BOTH+2] = code[WARM_FIRST+1] = 0xd4200000;
    uint64_t end = (uintptr_t)data + 2*PAGE;
    unsigned runs = 0;
    for (size_t f = 0; f < sizeof forms / sizeof *forms; f++) {
        uint32_t word = forms[f].word;
        unsigned bytes = forms[f].bytes, need = forms[f].need;
        code[0] = word;
        code[1] = 0xd4200000; // brk
        xl_cache_flush(cache);
        for (size_t p = 0; p < sizeof perms / sizeof *perms; p++) {
            map(pool,7,end,perms[p]);
            xl_tlb_flush(guest);
            for (uint64_t a = end - 64; a < end + 8; a++) {
                uint8_t pre[DATA], post[DATA];
                for (size_t k = 0; k < DATA; k++) pre[k] = random64();
                setup(oracle,data,&cases[0],0,pc);
                oracle->x[12] = a - forms[f].off;
                oracle->x[13] = (uint64_t)forms[f].off;
                // Both pages in the TLB, as far as their permissions allow.
                *guest = *oracle;
                guest->x[12] = end;
                guest->pc = pc + 4*(perms[p] & XL_READ ? WARM_BOTH : WARM_FIRST);
                assert(xl_run(guest) == XL_BRK);
                bool faults = a + bytes > end && !(perms[p] & need);
                memcpy(data,pre,DATA);
                memcpy(post,pre,DATA);
                XlCpu start = *oracle; // the oracle is shared with the native child
                if (!faults) {
                    int status = run_native(word,oracle,NULL);
                    if (status) { fprintf(out,"T1 page end native %08x wait=%x\n",word,status); return 1; }
                    memcpy(post,data,DATA);
                    memcpy(data,pre,DATA);
                }
                XlCpu want = *oracle;
                *guest = start;
                enum XlExit reason = xl_run(guest);
                bool ok = faults ? reason == XL_FAULT && guest->pc == pc &&
                                   guest->fault_addr == (a > end ? a : end) && guest->fault_access == need
                                 : reason == XL_BRK && guest->pc == pc + 4;
                if (!ok || !same_state(&want,guest) || memcmp(data,post,DATA)) {
                    fprintf(out,"T1 page end %08x at end%+d, next page perm %u: exit=%u pc=%llx fault=%llx\n",
                            word,(int)(a - end),perms[p],reason,(unsigned long long)guest->pc,
                            (unsigned long long)guest->fault_addr);
                    return 1;
                }
                runs++;
            }
        }
    }
    map(pool,7,end,XL_READ|XL_WRITE);
    xl_tlb_flush(guest);
    fprintf(out,"T1 page ends: %u accesses within 64 bytes of a page end, next page RW, R and absent\n",runs);
    return 0;
}

// Two neighbouring pages whose TLB index is the same: an access that crosses
// from the first into the second must not be served by the second page's
// entry (which would read the bytes before its frame). The second page is
// mapped to a frame below the first one's.
static int tlb_neighbours(FILE *out, XlCpu *guest, XlCache *cache, uint8_t *pool, uint32_t *code,
                          uint64_t pc, uint8_t *data) {
    // Away from the oracle's mappings; up to four new tables.
    uint64_t hi = UINT64_C(0x4000000000) + PAGE;
    while (xl_tlb_index(hi) != xl_tlb_index(hi - PAGE)) hi += PAGE;
    assert(hi < (UINT64_C(1) << 39) && (hi + PAGE <= (uintptr_t)data || hi - PAGE >= (uintptr_t)data + DATA) &&
           (hi + PAGE <= pc || hi - PAGE > pc));
    map(pool,6,hi - PAGE,XL_READ|XL_WRITE);
    map(pool,5,hi,XL_READ|XL_WRITE);
    uint8_t *first = data + PAGE, *second = data;
    memset(first + PAGE - 4, 0x11, 4);
    memset(second, 0x22, 4);
    code[0] = 0x3940003f; // ldrb wzr,[x1]: the first page
    code[1] = 0x3940005f; // ldrb wzr,[x2]: the second page, same TLB index
    code[2] = 0xf9400060; // ldr x0,[x3]: 4 bytes on each
    code[3] = 0xf9000064; // str x4,[x3]
    code[4] = 0xd4200000;
    xl_cache_flush(cache);
    xl_tlb_flush(guest);
    guest->pc = pc;
    guest->x[1] = hi - PAGE;
    guest->x[2] = hi;
    guest->x[3] = hi - 4;
    guest->x[4] = UINT64_C(0x4444444433333333);
    enum XlExit reason = xl_run(guest);
    uint32_t lo_bytes, hi_bytes;
    memcpy(&lo_bytes, first + PAGE - 4, 4);
    memcpy(&hi_bytes, second, 4);
    if (reason != XL_BRK || guest->x[0] != UINT64_C(0x2222222211111111) ||
        lo_bytes != 0x33333333 || hi_bytes != 0x44444444) {
        fprintf(out,"T1 TLB neighbours at %#llx: exit=%u x0=%#llx stored %08x %08x\n",(unsigned long long)hi,
                reason,(unsigned long long)guest->x[0],lo_bytes,hi_bytes);
        return 1;
    }
    map(pool,6,hi - PAGE,0);
    map(pool,5,hi,0);
    xl_tlb_flush(guest);
    fputs("xlat TLB neighbours: a crossing access between pages of one TLB index is checked on both\n", out);
    return 0;
}

static void events(FILE *out, XlCpu *cpu, XlCache *cache, uint32_t *code, uint64_t pc, uint8_t *data) {
    // LDAXR x14,[x12]; STLXR w15,x13,[x12]; SVC. Both result registers spill.
    const uint32_t a[] = {0xc85ffd8e, 0xc80ffd8d, 0xd4000001};
    const uint64_t old = 42, value = 43;
    for (unsigned clear = 0; clear <= 1; clear++) {
        memcpy(data, &old, 8);
        code[0] = a[0];
        code[1] = clear ? 0xd5033f5f : 0xd503201f;
        code[2] = a[1];
        code[3] = a[2];
        xl_cache_flush(cache);
        cpu->pc = pc;
        cpu->x[12] = (uintptr_t)data;
        cpu->x[13] = value;
        assert(xl_run(cpu) == XL_SYSCALL && cpu->pc == pc + 16);
        assert(cpu->x[14] == old && cpu->x[15] == clear);
        uint64_t memory;
        memcpy(&memory,data,8);
        assert(memory == (clear ? old : value));
    }
    cpu->pc = pc;
    cpu->x[12] = (uintptr_t)data + 1;
    assert(xl_run(cpu) == XL_FAULT && cpu->pc == pc);
    assert(cpu->fault_addr == (uintptr_t)data + 1 && cpu->fault_access == (XL_READ | XL_ALIGN));
    cpu->pc = pc + 2;
    assert(xl_run(cpu) == XL_FAULT && cpu->fault_access == (XL_EXEC | XL_ALIGN));

    // A vector pair store crossing off the end of the mapped data must leave
    // both first-page bytes and the pre-index base exactly as before the store.
    code[0] = 0xd503201f;
    code[1] = 0xad811181; // stp q1,q4,[x12,#32]!
    code[2] = 0xd4000001;
    memset(data + DATA - 16, 0xc5, 16);
    xl_cache_flush(cache);
    cpu->pc = pc;
    uint64_t original = (uintptr_t)data + DATA - 48;
    cpu->x[12] = original;
    assert(xl_run(cpu) == XL_FAULT && cpu->pc == pc + 4);
    assert(cpu->fault_addr == (uintptr_t)data + DATA && cpu->fault_access == XL_WRITE);
    assert(cpu->x[12] == original);
    for (unsigned i = 1; i <= 16; i++) assert(data[DATA-i] == 0xc5);

    // Unknown encoding on the untaken side of a branch is not executed.
    code[0] = 0xb4000040; // cbz x0, pc+8
    code[1] = 0xffffffff;
    code[2] = 0xd4200000;
    xl_cache_flush(cache);
    cpu->pc = pc;
    cpu->x[0] = 0;
    assert(xl_run(cpu) == XL_BRK && cpu->pc == pc + 8);
    cpu->pc = pc;
    cpu->x[0] = 1;
    assert(xl_run(cpu) == XL_UNDEF && cpu->pc == pc + 4 && cpu->insn == code[1]);
    fputs("xlat events: exclusive success/CLREX, split-store precision, branch/BRK/UNDEF\n", out);
}

struct Kick { XlCpu *cpu; _Atomic uint32_t *ready; };

static void *kick_running(void *arg) {
    const struct Kick *kick = arg;
    while (!atomic_load_explicit(kick->ready, memory_order_acquire)) sched_yield();
    xl_kick(kick->cpu);
    return NULL;
}

static void safe_points(FILE *out, XlCpu *cpu, XlCache *cache, uint32_t *code, uint64_t pc, uint8_t *data) {
    _Atomic uint32_t *ready = (void *)data;
    for (unsigned indirect = 0; indirect < 2; indirect++) {
        atomic_init(ready, 0);
        code[0] = 0x889ffc20; // stlr w0, [x1]: tell helper we are inside the JIT
        code[1] = indirect ? 0xd61f0040 : 0x14000000; // br x2 or b .
        xl_cache_flush(cache);
        cpu->pc = pc;
        cpu->x[0] = 1;
        cpu->x[1] = (uintptr_t)data;
        cpu->x[2] = pc + 4;
        cpu->nzcv = 0x90000000;
        struct Kick kick = {cpu, ready};
        pthread_t thread;
        alarm(5);
        assert(!pthread_create(&thread, NULL, kick_running, &kick));
        assert(xl_run(cpu) == XL_POLL && cpu->pc == pc + 4 && cpu->nzcv == 0x90000000);
        assert(!pthread_join(thread, NULL));
        alarm(0);
    }
    fputs("xlat safe points: direct loop and indirect loop preserve PC and NZCV\n", out);
}

static void cache_reuse(FILE *out, XlCpu *cpu, XlCache *cache, uint32_t *code, uint64_t pc) {
    xl_cache_flush(cache);
    code[0] = 0xd2800020; // mov x0, #1
    code[1] = 0xd4000001;
    cpu->pc = pc;
    assert(xl_run(cpu) == XL_SYSCALL && cpu->x[0] == 1);
    assert(xl_cache_snapshot(cpu));
    assert(xl_cache_reuse(cpu));
    cpu->pc = pc;
    assert(xl_run(cpu) == XL_SYSCALL && cpu->x[0] == 1);
    uint64_t stats[2];
    xl_cache_stats(cache, stats);
    assert(stats[0] == 0 && stats[1] == 0);
    assert(xl_cache_snapshot(cpu));
    code[0] = 0xd2800040; // a different executable at the same guest address
    assert(!xl_cache_reuse(cpu));
    cpu->pc = pc;
    assert(xl_run(cpu) == XL_SYSCALL && cpu->x[0] == 2);
    fputs("xlat exec reuse: identical code hits, changed bytes invalidate\n", out);
}

static void distant_link(FILE *out, XlCpu *cpu, XlCache *cache, uint32_t *code, uint64_t pc, uint8_t *data) {
    xl_cache_flush(cache);
    code[0] = 0xb4000000 | (250u << 5); // cbz x0, target; initially untaken
    code[1] = code[250] = 0xd4000001;
    cpu->pc = pc;
    cpu->x[0] = 1;
    assert(xl_run(cpu) == XL_SYSCALL && cpu->pc == pc + 8);
    // Emit enough memory operations to put the target on a later host page.
    for (unsigned start = 2; start < 242; start += 48) {
        for (unsigned j = 0; j < 47; j++) code[start+j] = 0xf9400180; // ldr x0,[x12]
        code[start+47] = 0xd4000001;
        cpu->pc = pc + start * 4;
        cpu->x[12] = (uintptr_t)data;
        assert(xl_run(cpu) == XL_SYSCALL);
    }
    uint64_t before[2], after[2];
    xl_cache_stats(cache, before);
    assert(before[1] > 16384);
    for (unsigned i = 0; i < 2; i++) {
        cpu->pc = pc;
        cpu->x[0] = 0;
        assert(xl_run(cpu) == XL_SYSCALL && cpu->pc == pc + 251 * 4);
    }
    xl_cache_stats(cache, after);
    assert(after[0] == before[0] + 1);
    fputs("xlat chaining: patch an incoming edge on an older host page\n", out);
}

// T1 is serialized, like the PRNG and guest page-table fixture above.
static unsigned entries;
static void count_entries(int phase) { entries += phase == 3; }

static void count_blocks(void *data, uint64_t pc, const uint8_t *code, size_t len, uint64_t ns) {
    (void)pc; (void)code; (void)ns;
    assert(len == 4);
    (*(unsigned *)data)++;
}

static void indirect_aliases(FILE *out, XlCpu *cpu, XlCache *cache, const uint64_t *root, uint32_t *code, uint64_t pc) {
    xl_cache_flush(cache);
    // The destinations are 512 instruction words apart, aliases even in a
    // larger cache indexed by low bits. Both should stay hot after one run.
    enum { FIRST = 0x100, SECOND = FIRST + 0x800 };
    assert((pc & (PAGE - 1)) + SECOND < PAGE);
    code[0] = 0xd61f0020;          // br x1
    code[FIRST / 4] = 0xd65f03c0;  // ret
    code[SECOND / 4] = 0xd4000001; // svc #0
    for (unsigned run = 0; run < 2; run++) {
        cpu->pc = pc;
        cpu->x[1] = pc + FIRST;
        cpu->x[30] = pc + SECOND;
        cpu->nzcv = 0x90000000;
        entries = 0;
        assert(xl_run_profile(cpu, count_entries) == XL_SYSCALL);
        assert(cpu->pc == pc + SECOND + 4 && cpu->nzcv == 0x90000000);
        if (run) assert(entries == 1);
    }
    xl_cache_flush(cache);
    xl_cache_enable_counts(cache);
    unsigned blocks = 0;
    for (unsigned run = 0; run < 2; run++) {
        XlCounts counts = {0};
        cpu->pc = pc;
        assert(xl_run_counted(cpu, &counts, count_blocks, &blocks) == XL_SYSCALL);
        assert(cpu->pc == pc + SECOND + 4 && cpu->nzcv == 0x90000000);
        assert(counts.indirect_probes == 2 && counts.indirect_misses == (run ? 0 : 2));
        assert(counts.indirect_full_exits == counts.indirect_misses);
        assert(counts.lookups == (run ? 1 : 3) && counts.misses == (run ? 0 : 3));
        assert(blocks == 3 && counts.direct_exits == 0 && counts.recheck_hits == 0);
    }
    // Rebinding drops only this CPU's indirect cache. On a tag miss both
    // already-published targets should be reached without a full exit.
    xl_cpu_bind(cpu, root, cache);
    XlCounts counts = {0};
    cpu->pc = pc;
    assert(xl_run_counted(cpu, &counts, count_blocks, &blocks) == XL_SYSCALL);
    assert(cpu->pc == pc + SECOND + 4 && cpu->nzcv == 0x90000000);
    assert(counts.indirect_probes == 2 && counts.indirect_misses == 2);
    assert(counts.lookups == 1 && counts.misses == 0 && blocks == 3 && counts.indirect_full_exits == 0);
    fputs("xlat indirect cache: known BR and RET targets avoid a full exit\n", out);
}

// Two targets whose keys start at the same block-table slot (the second one
// lands in a later slot): after a rebind empties the indirect cache, the
// assembly probe must walk to the second one rather than exit to C. Keys of
// one page never share a slot (Fibonacci hashing spreads consecutive keys),
// so the second target is in an alias of the code page at another address.
static unsigned home(uint64_t pc) {
    enum { TABLE_BITS = 15 }; // INITIAL_BLOCK_BITS in xlat/emit.h: a fresh cache's table
    return (unsigned)(((pc >> 2) * XL_BLOCK_HASH) >> (64 - TABLE_BITS));
}
static void indirect_chain(FILE *out, XlCpu *cpu, XlCache *cache, uint8_t *pool, uint32_t *code, uint64_t pc,
                           const uint8_t *data) {
    uint64_t page = pc & ~(uint64_t)(PAGE - 1), first = 0, second = 0;
    unsigned words = (PAGE - (pc & (PAGE - 1))) / 4; // the rest of the code page; 256..259 hold a literal
    // Another page of the code page's 2 MiB, so that no new table is needed.
    for (uint64_t alias = page >> 21 << 21; !second && alias < (page >> 21 << 21) + (UINT64_C(1) << 21); alias += PAGE) {
        if (alias == page || (alias + PAGE > (uintptr_t)data - PAGE * 5 && alias < (uintptr_t)data - PAGE * 5 + POOL)) continue;
        for (unsigned i = 8; i < words && !second; i++)
            for (unsigned j = 8; j < words && !second; j++) {
                if (i == j || (i >= 256 && i < 260) || (j >= 256 && j < 260)) continue;
                if (home(pc + 4 * j) == home(alias + (pc & (PAGE - 1)) + 4 * i) && home(pc) != home(pc + 4 * j))
                    first = pc + 4 * j, second = alias + (pc & (PAGE - 1)) + 4 * i;
            }
    }
    assert(second);
    uint64_t alias = second & ~(uint64_t)(PAGE - 1);
    unsigned j = (unsigned)((first - pc) / 4), i = (unsigned)((second - alias - (pc & (PAGE - 1))) / 4);
    map(pool,4,alias,XL_READ|XL_EXEC);
    xl_cache_flush(cache);
    code[0] = 0xd61f0020; // br x1
    code[j] = 0xd65f03c0; // ret
    code[i] = 0xd4000001; // svc #0, run at the alias
    xl_cache_enable_counts(cache);
    unsigned blocks = 0;
    for (unsigned rebind = 0; rebind < 2; rebind++) {
        if (rebind) xl_cpu_bind(cpu, (const uint64_t *)pool, cache);
        XlCounts counts = {0};
        cpu->pc = pc;
        cpu->x[1] = first;
        cpu->x[30] = second;
        assert(xl_run_counted(cpu, &counts, count_blocks, &blocks) == XL_SYSCALL && cpu->pc == second + 4);
        assert(counts.indirect_probes == 2 && counts.indirect_misses == 2);
        if (rebind) assert(counts.indirect_full_exits == 0 && counts.lookups == 1);
    }
    code[i] = code[j] = 0;
    map(pool,4,alias,0);
    xl_tlb_flush(cpu);
    fputs("xlat indirect chain: a target behind a colliding block-table slot avoids a full exit\n", out);
}

int t1_check(FILE *out) {
    fprintf(out, "T1 host HWCAP=%#llx guest HWCAP=%#llx\n",
            (unsigned long long)xl_host_hwcap(), (unsigned long long)xl_guest_hwcap());
    native_page = (size_t)sysconf(_SC_PAGESIZE);
    native_len = (uintptr_t)t1_native_end - (uintptr_t)t1_native_begin;
    assert(native_len < native_page);
    // A 48-bit Android host may select an address above the guest's 39-bit
    // limit by default. Non-fixed hints keep the two oracle mappings low.
    native = pages(native_page,0,UINT64_C(0x2000000000));
    uint8_t *pool = pages(POOL,1,UINT64_C(0x2000100000));
    XlCpu *oracle = pages(sizeof *oracle,1,0), *guest = xl_cpu_new();
    XlCache *cache = xl_cache_new(1u << 20);
    assert(guest && cache);
    uint8_t *data = pool + PAGE*5;
    memcpy(native,t1_native_begin,native_len);
    native_word = (void *)(native + ((uintptr_t)t1_native_word - (uintptr_t)t1_native_begin));
    // The PC-relative oracle uses the same numeric guest and host PC.
    uint64_t pc = (uintptr_t)native_word;
    uint32_t *code = (void *)(pool + PAGE*4 + (pc & 4095));
    assert((pc & 4095) + 1024 + 16 <= PAGE);
    map(pool,4,pc,XL_READ|XL_EXEC);
    for (unsigned p = 0; p < 3; p++) map(pool,5+p,(uintptr_t)data+p*PAGE,XL_READ|XL_WRITE);
    xl_cpu_set_pool(guest,pool,POOL);
    xl_cpu_bind(guest,(const uint64_t *)pool,cache);
    unsigned counts[XL_NCLASSES] = {0};
    for (size_t i = 0; i < sizeof cases / sizeof *cases; i++) for (unsigned j = 0; j < 8; j++) {
        const struct Case *t = &cases[i];
        uint64_t required = xl_class_hwcap(t->cls);
        if (required && !(xl_host_hwcap() & required)) continue;
        uint32_t word = variant(t);
        if (xl_classify(word) != t->cls) {
            fprintf(out,"T1 fixture %zu: %08x class %d, want %d\n",i,word,xl_classify(word),t->cls);
            return 1;
        }
        uint8_t literal[16];
        for (unsigned k = 0; k < 16; k++) literal[k] = random64();
        memcpy(code + 256, literal, 16);
        uint8_t pre[DATA], post[DATA];
        for (size_t k = 0; k < DATA; k++) pre[k] = random64();
        memcpy(data,pre,DATA);
        setup(oracle,data,t,j,pc);
        if (t->cls == XL_LSE && (word & 0x30000000) == 0 && (j & 2)) {
            // Explicitly exercise CAS success, not just randomized misses.
            unsigned rs = (word >> 16) & 31, len = t->bytes;
            size_t off = oracle->x[12] - (uintptr_t)data;
            if (!(word & (1u << 23))) {
                len /= 2;
                memcpy(pre + off + len, &oracle->x[rs+1], len);
            }
            uint64_t expected = rs == 31 ? 0 : oracle->x[rs];
            memcpy(pre + off, &expected, len);
            memcpy(data,pre,DATA);
        }
        if ((word & ~31u) == 0xd51b4400) oracle->x[word & 31] &= 0x03c00000;
        *guest = *oracle;
        int status = run_native(word,oracle,literal);
        if (status != 0) { fprintf(out,"T1 native fixture %zu word %08x wait=%x\n",i,word,status); return 1; }
        memcpy(post,data,DATA);
        memcpy(data,pre,DATA);
        code[0] = word;
        code[1] = 0xd4200000; // BRK before any other guest instruction can run
        xl_cache_flush(cache);
        enum XlExit reason = xl_run(guest);
        if (reason != XL_BRK || guest->pc != pc+4 || !same_state(oracle,guest) || memcmp(data,post,DATA)) {
            fprintf(out,"T1 fixture %zu word %08x exit=%u pc=%llx fault=%llx\n",i,word,reason,
                    (unsigned long long)guest->pc,(unsigned long long)guest->fault_addr);
            return 1;
        }
        counts[t->cls]++;
    }
    static const char *const names[] = {NULL,"integer","FP","SIMD","memory","vector memory","PC-relative",
        NULL,NULL,"ordered","system register","barrier","hint", NULL,NULL,NULL,"structure",
        "AES","PMULL","SHA1","SHA256","SHA512","CRC32","LSE"};
    for (unsigned i = 0; i < sizeof names / sizeof *names; i++) if (names[i]) {
        assert(!(xl_guest_hwcap() & xl_class_hwcap(i)) || counts[i] > 0);
        fprintf(out,"T1 %-15s %u native comparisons\n",names[i],counts[i]);
    }
    if (page_ends(out,oracle,guest,cache,pool,code,pc,data)) return 1;
    if (tlb_neighbours(out,guest,cache,pool,code,pc,data)) return 1;
    events(out,guest,cache,code,pc,data);
    safe_points(out,guest,cache,code,pc,data);
    cache_reuse(out,guest,cache,code,pc);
    distant_link(out,guest,cache,code,pc,data);
    indirect_aliases(out,guest,cache,(const uint64_t *)pool,code,pc);
    indirect_chain(out,guest,cache,pool,code,pc,data);
    xl_cpu_free(guest);
    xl_cache_free(cache);
    munmap(pool,POOL);
    munmap(native,native_page);
    munmap(oracle,sizeof *oracle);
    return 0;
}

#ifndef XL_APP_TEST
int main(void) { return t1_check(stdout); }
#endif
