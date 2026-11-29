// Code invalidation by guest page (docs/code-invalidation.md).
// Built with XL_TEST_HOOKS: retired code is filled with BRK and every
// invalidation ends with the audit in xlat/page.c.
#include "../xlat/emit.h"
#include <assert.h>
#include <sched.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <unistd.h>

#define MOVZ(rd, value) (0xd2800000u | (uint32_t)(value) << 5 | (rd))
#define ADDI(rd, rn, value) (0x91000000u | (uint32_t)(value) << 10 | (rn) << 5 | (rd))
#define SVC 0xd4000001u
#define B(from, to) (0x14000000u | (uint32_t)((((to) - (from)) >> 2) & 0x03ffffff))
#define CBZ(rt, from, to) (0xb4000000u | (uint32_t)((((to) - (from)) >> 2) & 0x7ffff) << 5 | (rt))
#define CBNZ(rt, from, to) (CBZ(rt, from, to) | 1u << 24)
#define BR(rn) (0xd61f0000u | (rn) << 5)
#define LDR(rt, rn) (0xf9400000u | (rn) << 5 | (rt))
#define HOST_B(from, to) (0x14000000u | (((to) - (from)) & 0x03ffffffu))

enum { BASE = 0x10000, PAGE = GUEST_PAGE_SIZE, TABLES = 3 };

// Three table pages, then `pages` guest pages mapped R+X from BASE.
typedef struct { uint64_t *root, *l2; unsigned pages; } World;

static World world_new(unsigned pages) {
    World w = {.pages = pages};
    w.root = mmap(NULL, (TABLES + pages) * PAGE, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);
    assert(w.root != MAP_FAILED && BASE / PAGE + pages <= 512);
    uint64_t *l1 = w.root + 512;
    w.l2 = l1 + 512;
    w.root[0] = (uintptr_t)l1;
    l1[0] = (uintptr_t)w.l2;
    for (unsigned i = 0; i < pages; i++) w.l2[BASE / PAGE + i] = (uintptr_t)(w.l2 + 512 * (i + 1)) | XL_READ | XL_EXEC;
    return w;
}
static void world_free(World *w) { assert(!munmap(w->root, (TABLES + w->pages) * PAGE)); }
static uint32_t *guest(const World *w, uint64_t va) {
    return (uint32_t *)(w->l2 + 512) + (va - BASE) / 4;
}
static uint64_t unmap(World *w, uint64_t va) {
    uint64_t old = w->l2[va / PAGE];
    w->l2[va / PAGE] = 0;
    return old & ~UINT64_C(8); // without CODE, as the kernel maps a page
}
static XlCpu *cpu_new(const World *w, XlCache *cache) {
    XlCpu *cpu = xl_cpu_new();
    assert(cpu);
    xl_cpu_set_pool(cpu, w->root, (TABLES + w->pages) * PAGE);
    xl_cpu_bind(cpu, w->root, cache);
    return cpu;
}
static unsigned run_at(XlCpu *cpu, uint64_t pc) {
    cpu->pc = pc;
    return xl_run(cpu);
}
static bool returns(XlCpu *cpu, uint64_t pc, uint64_t value) {
    return run_at(cpu, pc) == XL_SYSCALL && cpu->x[0] == value;
}
static Pos entry(const XlCache *cache, uint64_t pc) {
    Pos pos = xl_lookup(cache, pc);
    assert(pos);
    return pos - 1;
}
// Enter a host position as a stale edge or indirect-cache entry would.
static unsigned stale(XlCpu *cpu, const XlCache *cache, Pos pos) {
    cpu->pc = 0;
    cpu->x[0] = 0;
    return xl_enter((Cpu *)cpu, cache->exec + pos, NULL, true);
}
static void retire(XlCache *cache, uint64_t page, unsigned blocks) {
    XlRetired r;
    assert(xl_cache_invalidate(cache, page, PAGE, &r) == XL_RETIRED);
    assert(r.blocks == blocks && r.pages == (blocks != 0) && (r.bytes != 0) == (blocks != 0));
}

// P is never invalidated. Q0 returns `v` through P; Q8 returns v + 100.
enum { P = BASE, Q = BASE + PAGE, P_RET = P + 4, P_COND = P + 8, P_BR = P + 16, Q8 = Q + 8 };
static void write_p(const World *w) {
    uint32_t *p = guest(w, P);
    p[0] = B(P, Q);
    p[1] = SVC;
    p[2] = CBNZ(1, P_COND, Q8);
    p[3] = SVC;
    p[4] = BR(2);
}
static void write_q(const World *w, unsigned v) {
    uint32_t *q = guest(w, Q);
    q[0] = MOVZ(0, v);
    q[1] = B(Q + 4, P_RET);
    q[2] = MOVZ(0, v + 100);
    q[3] = SVC;
}

static void edges(FILE *out) {
    World w = world_new(2);
    XlCache *cache = xl_cache_new(1 << 20);
    XlCpu *cpu = cpu_new(&w, cache), *sleeper = cpu_new(&w, cache);
    write_p(&w);
    write_q(&w, 1);
    cpu->x[1] = 1;
    cpu->x[2] = sleeper->x[2] = Q8;
    // Q8 first, so that P's conditional branch is linked straight into it.
    assert(returns(cpu, Q8, 101) && returns(cpu, P_COND, 101));
    Pos cond = entry(cache, P_COND), q8 = entry(cache, Q8);
    assert((cache->code[cond] >> 24) == 0xb5 && cond + (Pos)sext(bits(cache->code[cond], 5, 19), 19) == q8);
    assert(returns(cpu, P, 1) && returns(cpu, P_BR, 101) && returns(sleeper, P_BR, 101));
    const IcEntry *ic = &((Cpu *)sleeper)->ic[xl_ic_index(Q8)];
    assert(ic->tag == Q8 && ic->code == cache->exec + q8);
    const uint64_t kept[] = {P, P_RET, P_COND, P_BR};
    Pos at[4], q0 = entry(cache, Q);
    for (unsigned i = 0; i < 4; i++) at[i] = entry(cache, kept[i]);
    assert(cache->code[at[0]] == HOST_B(at[0], q0));
    uint64_t blocks = cache->nblocks;

    write_q(&w, 2);
    retire(cache, Q, 2);
    assert(!xl_lookup(cache, Q) && !xl_lookup(cache, Q8) && cache->nblocks == blocks);
    // Each old reference still lands on the old first word and reaches the
    // new code: the indirect-cache entry, the conditional word, the B site.
    assert(((Cpu *)cpu)->ic[xl_ic_index(Q8)].code == cache->exec + q8);
    assert(returns(cpu, P_BR, 102) && cache->nblocks == blocks + 1);
    assert(cache->code[q8] == HOST_B(q8, entry(cache, Q8)));
    assert(returns(cpu, P_COND, 102) && cache->nblocks == blocks + 1);
    assert(returns(cpu, P, 2) && cache->nblocks == blocks + 2);
    assert(cache->code[at[0]] == HOST_B(at[0], q0) && cache->code[q0] == HOST_B(q0, entry(cache, Q)));

    // A task that slept through ten invalidations, with and without a
    // republication after the last, and a task bound afterwards.
    for (unsigned v = 3; v < 12; v++) {
        write_q(&w, v);
        retire(cache, Q, 2);
        assert(returns(cpu, Q8, v + 100) && returns(cpu, Q, v));
    }
    assert(ic->code == cache->exec + q8 && returns(sleeper, P_BR, 111));
    write_q(&w, 12);
    retire(cache, Q, 2);
    assert(ic->code == cache->exec + q8 && returns(sleeper, P_BR, 112));
    XlCpu *late = cpu_new(&w, cache);
    late->x[1] = 1;
    late->x[2] = Q8;
    assert(returns(late, P_BR, 112) && returns(late, P_COND, 112) && returns(late, P, 12));
    // No unaffected block was translated again.
    for (unsigned i = 0; i < 4; i++) assert(entry(cache, kept[i]) == at[i]);
    assert(cache->nblocks == blocks + 2 + 2 * 9 + 2);
    fputs("xlat invalidation: edges, conditional link and indirect entries reach rewritten code; other blocks stay\n", out);
    xl_cpu_free(late);
    xl_cpu_free(sleeper);
    xl_cpu_free(cpu);
    xl_cache_free(cache);
    world_free(&w);
}

// U1a. A retired block's own waiting edges must not be patched when their
// targets are published later: one is the first word, one lies in the body.
static void own_pending_links(FILE *out) {
    enum { LAST = BASE + PAGE - 4, NEXT = BASE + PAGE, FAR = BASE + 2 * PAGE };
    World w = world_new(3);
    XlCache *cache = xl_cache_new(1 << 20);
    XlCpu *cpu = cpu_new(&w, cache);
    uint64_t next = unmap(&w, NEXT), far = unmap(&w, FAR);
    // A block that is one B to an unmapped page: the link's site is word 0.
    guest(&w, BASE)[0] = B(BASE, FAR);
    assert(run_at(cpu, BASE) == XL_FAULT && cpu->pc == FAR);
    Pos first = entry(cache, BASE);
    assert(cache->links[block_slot(cache, BASE)->out[0] - 1].site == first);
    // The last instruction of a page, with both successors unmapped.
    guest(&w, LAST)[0] = CBZ(0, LAST, FAR);
    cpu->x[0] = 1;
    assert(run_at(cpu, LAST) == XL_FAULT && cpu->pc == NEXT);
    Pos both = entry(cache, LAST);
    const Block *b = block_slot(cache, LAST);
    Pos fall = cache->links[b->out[0] - 1].site, taken = cache->links[b->out[1] - 1].site;
    assert(fall == both + 1 && taken > both + 6 && taken < both + b->words);

    guest(&w, BASE)[0] = MOVZ(0, 7);
    guest(&w, BASE)[1] = SVC;
    retire(cache, BASE, 2);
    uint32_t words[4] = {cache->code[first], cache->code[both], cache->code[fall], cache->code[taken]};
    assert(words[2] >> 26 != 5 && words[3] == 0xd4200000); // a stub word and BRK, not B
    w.l2[NEXT / PAGE] = next;
    w.l2[FAR / PAGE] = far;
    guest(&w, NEXT)[0] = MOVZ(0, 11);
    guest(&w, NEXT)[1] = SVC;
    guest(&w, FAR)[0] = MOVZ(0, 22);
    guest(&w, FAR)[1] = SVC;
    assert(returns(cpu, NEXT, 11) && returns(cpu, FAR, 22));
    assert(cache->code[first] == words[0] && cache->code[both] == words[1]);
    assert(cache->code[fall] == words[2] && cache->code[taken] == words[3]);
    // The stale entries still leave for their own pcs, not for the targets.
    assert(stale(cpu, cache, first) == XL_DISPATCH && cpu->pc == BASE && cpu->x[0] == 0);
    assert(stale(cpu, cache, both) == XL_DISPATCH && cpu->pc == LAST);
    assert(returns(cpu, BASE, 7));
    assert(stale(cpu, cache, first) == XL_SYSCALL && cpu->x[0] == 7);
    cpu->x[0] = 0;
    assert(returns(cpu, LAST, 22));
    cpu->x[0] = 1;
    assert(returns(cpu, LAST, 11));
    fputs("xlat invalidation: a retired block's pending links are dead; its entry still leaves for its own pc\n", out);
    xl_cpu_free(cpu);
    xl_cache_free(cache);
    world_free(&w);
}

// A function that runs across a page boundary is two blocks; rewriting the
// second page leaves the first block where it is.
static void page_crossing(FILE *out) {
    enum { TAIL = BASE + PAGE - 8, NEXT = BASE + PAGE };
    World w = world_new(2);
    XlCache *cache = xl_cache_new(1 << 20);
    XlCpu *cpu = cpu_new(&w, cache);
    guest(&w, TAIL)[0] = ADDI(0, 0, 1);
    guest(&w, TAIL)[1] = ADDI(0, 0, 2);
    guest(&w, NEXT)[0] = ADDI(0, 0, 4);
    guest(&w, NEXT)[1] = SVC;
    cpu->x[0] = 0;
    assert(returns(cpu, TAIL, 7) && cpu->pc == NEXT + 8);
    Pos tail = entry(cache, TAIL), next = entry(cache, NEXT);
    uint64_t blocks = cache->nblocks;
    guest(&w, NEXT)[0] = ADDI(0, 0, 8);
    retire(cache, NEXT, 1);
    retire(cache, NEXT, 0); // nothing is left to retire
    cpu->x[0] = 0;
    assert(returns(cpu, TAIL, 11) && entry(cache, TAIL) == tail && cache->nblocks == blocks + 1);
    assert(cache->code[next] == HOST_B(next, entry(cache, NEXT)));
    // A range names every page it overlaps, also when it is larger than the index.
    XlRetired r;
    assert(xl_cache_invalidate(cache, TAIL + 2, 8, &r) == XL_RETIRED && r.pages == 2 && r.blocks == 2);
    cpu->x[0] = 0;
    assert(returns(cpu, TAIL, 11));
    assert(xl_cache_invalidate(cache, 0, UINT64_C(1) << 39, &r) == XL_RETIRED && r.pages == 2 && r.blocks == 2);
    assert(xl_cache_invalidate(cache, BASE, 0, &r) == XL_RETIRED && !r.blocks);
    fputs("xlat invalidation: a block ends at its page; only the rewritten page is translated again\n", out);
    xl_cpu_free(cpu);
    xl_cache_free(cache);
    world_free(&w);
}

// A block too short to hold the exit stub gets one at the end of the arena;
// without room there the invalidation becomes a flush.
static void short_block(FILE *out) {
    enum { TARGET = BASE + PAGE };
    World w = world_new(2);
    XlCache *cache = xl_cache_new(1 << 20);
    XlCpu *cpu = cpu_new(&w, cache);
    guest(&w, BASE)[0] = B(BASE, TARGET);
    guest(&w, TARGET)[0] = MOVZ(0, 5);
    guest(&w, TARGET)[1] = SVC;
    assert(returns(cpu, TARGET, 5) && returns(cpu, BASE, 5));
    Pos first = entry(cache, BASE), end = cache->end;
    assert(block_slot(cache, BASE)->words == 1);
    retire(cache, BASE, 1);
    assert(cache->end == end + 4 && cache->code[first] == HOST_B(first, end) && cache->retired == 4 * 5);
    assert(stale(cpu, cache, first) == XL_DISPATCH && cpu->pc == BASE);
    assert(returns(cpu, BASE, 5) && stale(cpu, cache, first) == XL_SYSCALL && cpu->x[0] == 5);
    XlRetired r;
    cache->end = cache->map_bytes / 4 - 3;
    assert(xl_cache_invalidate(cache, BASE, PAGE, &r) == XL_FLUSHED_ERROR);
    assert(!cache->end && !cache->retired && !xl_lookup(cache, BASE) && !xl_lookup(cache, TARGET));
    assert(returns(cpu, BASE, 5));
    fputs("xlat invalidation: a one-word block leaves through a stub at the end of the arena\n", out);
    xl_cpu_free(cpu);
    xl_cache_free(cache);
    world_free(&w);
}

// Retired code is bounded by max(live code, 1 MiB); past it the arena is flushed.
static void bound(FILE *out) {
    enum { CODE = BASE, DATA = BASE + PAGE, INSNS = PAGE / 4 };
    World w = world_new(2);
    XlCache *cache = xl_cache_new(8 << 20);
    XlCpu *cpu = cpu_new(&w, cache);
    for (unsigned i = 0; i < INSNS - 1; i++) guest(&w, CODE)[i] = LDR(1, 2);
    guest(&w, CODE)[INSNS - 1] = SVC;
    cpu->x[2] = DATA;
    uint64_t total = 0, live = 0;
    unsigned rounds = 0;
    for (;; rounds++) {
        assert(run_at(cpu, CODE) == XL_SYSCALL && cpu->pc == CODE + PAGE);
        if (!rounds) live = 4 * (uint64_t)cache->end;
        assert(cache->retired == total && total <= (1 << 20) && live < (1 << 20));
        XlRetired r;
        enum XlInvalidation result = xl_cache_invalidate(cache, CODE, PAGE, &r);
        assert(r.blocks == INSNS / MAX_INSNS && r.bytes == live);
        total += r.bytes;
        if (result == XL_FLUSHED_BOUND) break;
        assert(result == XL_RETIRED);
    }
    assert(total > (1 << 20) && !cache->end && !cache->retired && !xl_lookup(cache, CODE));
    assert(run_at(cpu, CODE) == XL_SYSCALL && xl_lookup(cache, CODE) == 1 && 4 * (uint64_t)cache->end == live);
    fprintf(out, "xlat invalidation: flushed after %u rounds, %llu bytes retired against %llu live\n",
            rounds + 1, (unsigned long long)total, (unsigned long long)live);
    xl_cpu_free(cpu);
    xl_cache_free(cache);
    world_free(&w);
}

// U4. A store into the page that holds the storing instruction. Translating
// the page takes the write away, so the kernel asks for that one instruction
// to run from the writable page, unpublished.
static void own_page_store(FILE *out) {
    enum { SLOT = BASE + 256, NEXT = BASE + 4, JUMP = BASE + 16 };
    World w = world_new(1);
    XlCache *cache = xl_cache_new(1 << 20);
    XlCpu *cpu = cpu_new(&w, cache);
    uint32_t *p = guest(&w, BASE);
    uint64_t *pte = &w.l2[BASE / PAGE];
    p[0] = 0xb9010020; // str w0, [x1, #256]
    p[1] = MOVZ(0, 7);
    p[2] = SVC;
    p[4] = B(JUMP, NEXT);
    cpu->x[0] = 42;
    cpu->x[1] = BASE;
    assert(run_at(cpu, BASE) == XL_FAULT && cpu->pc == BASE && cpu->fault_addr == SLOT && cpu->fault_access == XL_WRITE);
    // The kernel retires the page's code and enables the write. Without the
    // step the task would only be told that the page is writable, for ever.
    retire(cache, BASE, 1);
    *pte = (*pte & ~UINT64_C(8)) | XL_WRITE;
    xl_tlb_flush(cpu);
    assert(xl_run(cpu) == XL_CODE_WRITABLE && cpu->pc == BASE && !*guest(&w, SLOT));
    uint64_t blocks = cache->nblocks, retired = cache->retired;
    Pos end = cache->end;
    xl_cpu_step(cpu);
    assert(xl_run(cpu) == XL_CODE_WRITABLE && cpu->pc == NEXT && *guest(&w, SLOT) == 42);
    // Nothing was published or marked, and the words are already retired.
    assert(cache->nblocks == blocks && !xl_lookup(cache, BASE) && !(*pte & 8));
    assert(cache->end > end && cache->retired == retired + 4 * (uint64_t)(cache->end - end));
    *pte &= ~(uint64_t)XL_WRITE;
    xl_tlb_flush(cpu);
    assert(xl_run(cpu) == XL_SYSCALL && cpu->x[0] == 7 && (*pte & 8));
    // A stepped branch leaves through a plain stub; a step that faults is used up.
    end = cache->end;
    xl_cpu_step(cpu);
    assert(returns(cpu, JUMP, 7) && !xl_lookup(cache, JUMP) && cache->end > end && cache->nblocks == blocks + 1);
    xl_cpu_step(cpu);
    assert(run_at(cpu, BASE) == XL_FAULT && cpu->pc == BASE && !xl_lookup(cache, BASE));
    assert(run_at(cpu, BASE) == XL_FAULT && xl_lookup(cache, BASE));
    fputs("xlat invalidation: a store into its own page runs once from an unpublished translation\n", out);
    xl_cpu_free(cpu);
    xl_cache_free(cache);
    world_free(&w);
}

// Test 2. The harness plays the kernel: a runner holds the read lock around
// xl_run, the invalidator kicks every runner and takes the write lock.
enum { RUNNERS = 4, FRESH_PAGES = 64, FRESH = Q + PAGE, ROUNDS = 2000 };
static struct {
    World w;
    XlCache *cache;
    pthread_rwlock_t stop;
    atomic_bool stopping, done;
    unsigned version; // under the lock
    XlCpu *cpus[RUNNERS + 1];
    atomic_ullong passes[RUNNERS + 1];
} t;

static void *runner(void *arg) {
    unsigned id = (unsigned)(uintptr_t)arg;
    XlCpu *cpu = t.cpus[id];
    for (unsigned n = 0; !atomic_load(&t.done); n++) {
        while (atomic_load(&t.stopping)) sched_yield();
        assert(!pthread_rwlock_rdlock(&t.stop));
        // Runners go through P into Q by the direct edge or by BR. The last
        // thread keeps translating fresh blocks whose edges enter Q.
        bool indirect = id < RUNNERS && (n & 1);
        cpu->x[0] = 0;
        cpu->x[2] = Q8;
        unsigned event = run_at(cpu, id == RUNNERS ? FRESH + 4 * (n % (FRESH_PAGES * PAGE / 4)) : indirect ? P_BR : P);
        // A pass that was kicked out starts again; a completed one ran under
        // one hold of the lock and must have executed the current version.
        if (event == XL_SYSCALL) {
            assert(cpu->x[0] == t.version + (indirect ? 100 : 0));
            atomic_fetch_add(&t.passes[id], 1);
        } else assert(event == XL_POLL);
        assert(!pthread_rwlock_unlock(&t.stop));
    }
    return NULL;
}

static unsigned long long passes_now(void) {
    unsigned long long sum = 0;
    for (unsigned i = 0; i <= RUNNERS; i++) sum += atomic_load(&t.passes[i]);
    return sum;
}

static void threads(FILE *out) {
    t.w = world_new(2 + FRESH_PAGES);
    t.cache = xl_cache_new(32 << 20);
    assert(t.cache && !pthread_rwlock_init(&t.stop, NULL));
    write_p(&t.w);
    write_q(&t.w, t.version = 1);
    for (unsigned i = 0; i < FRESH_PAGES * PAGE / 4; i++) guest(&t.w, FRESH)[i] = B(FRESH + 4 * i, Q);
    XlCpu *first = cpu_new(&t.w, t.cache);
    first->x[2] = Q8;
    assert(returns(first, P, 1) && returns(first, P_BR, 101));
    Pos at[3] = {entry(t.cache, P), entry(t.cache, P_RET), entry(t.cache, P_BR)};
    pthread_t thread[RUNNERS + 1];
    for (uintptr_t i = 0; i <= RUNNERS; i++) {
        t.cpus[i] = cpu_new(&t.w, t.cache);
        assert(!pthread_create(&thread[i], NULL, runner, (void *)i));
    }
    uint64_t blocks = 0;
    for (unsigned round = 0; round < ROUNDS; round++) {
        usleep(200);
        atomic_store(&t.stopping, true);
        for (unsigned i = 0; i <= RUNNERS; i++) xl_kick(t.cpus[i]);
        assert(!pthread_rwlock_wrlock(&t.stop));
        write_q(&t.w, t.version = 3 - t.version);
        XlRetired r;
        assert(xl_cache_invalidate(t.cache, Q, PAGE, &r) == XL_RETIRED && r.blocks <= 2);
        blocks += r.blocks;
        unsigned long long before = passes_now();
        assert(!pthread_rwlock_unlock(&t.stop));
        atomic_store(&t.stopping, false);
        // Every pass runs Q, so once one has completed Q was translated again
        // and the next stop retires at least one block. Waiting for it makes
        // the count below independent of how the runners are scheduled: a
        // slow machine once left rounds with nothing to retire (CI, ThreadSanitizer).
        while (passes_now() == before) sched_yield();
    }
    atomic_store(&t.done, true);
    unsigned long long passes = 0, fresh = atomic_load(&t.passes[RUNNERS]);
    for (unsigned i = 0; i <= RUNNERS; i++) {
        assert(!pthread_join(thread[i], NULL) && atomic_load(&t.passes[i]));
        passes += atomic_load(&t.passes[i]);
        xl_cpu_free(t.cpus[i]);
    }
    // No flush happened, so an unchanged position is a block published once.
    assert(entry(t.cache, P) == at[0] && entry(t.cache, P_RET) == at[1] && entry(t.cache, P_BR) == at[2]);
    assert(returns(first, P, t.version));
    assert(returns(first, P_BR, t.version + 100));
    assert(blocks >= ROUNDS);
    fprintf(out, "xlat invalidation: %u stops retired %llu blocks under %llu passes (%llu through fresh edges); "
            "every pass ran the current code\n", (unsigned)ROUNDS, (unsigned long long)blocks, passes, fresh);
    xl_cpu_free(first);
    xl_cache_free(t.cache);
    world_free(&t.w);
}

// ThreadSanitizer runs this ten times slower on the CI's Mac (80 to 104 s of
// the 120, 2026-11-29); the alarm is for a hang, not for a slow machine.
#if defined(__has_feature)
#if __has_feature(thread_sanitizer)
#define CHECK_SECONDS 600
#endif
#endif
#ifndef CHECK_SECONDS
#define CHECK_SECONDS 120
#endif

int invalidation_check(FILE *out) {
    alarm(CHECK_SECONDS);
    edges(out);
    own_pending_links(out);
    page_crossing(out);
    short_block(out);
    bound(out);
    own_page_store(out);
    threads(out);
    alarm(0);
    return 0;
}

#ifndef XL_APP_TEST
void xl_test_hook(XlCache *cache, enum XlTestPoint point) { (void)cache; (void)point; }
int main(void) { return invalidation_check(stdout); }
#endif
