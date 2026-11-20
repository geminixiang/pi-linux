#include "../xlat/emit.h"
#include <assert.h>
#include <errno.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <unistd.h>

static atomic_bool patched;
static void *rewrite(void *arg) {
    XlCache *cache = arg;
    for (unsigned i = 0; i < 1000000; i++) xl_patch_branch(cache, 0, i & 1 ? 1 : 3);
    atomic_store_explicit(&patched, true, memory_order_release);
    return NULL;
}

static void patch_stress(FILE *out) {
    atomic_store(&patched, false);
    XlCache *cache = xl_cache_new(1 << 20);
    assert(cache && cache->code != cache->exec);
    const uint32_t code[] = {0x14000001, 0xd2800020, 0xd65f03c0, 0xd2800040, 0xd65f03c0};
    memcpy(cache->code, code, sizeof code);
    xl_sync_code(cache, 0, sizeof code / sizeof *code);
    unsigned (*run)(void) = (void *)cache->exec;
    assert(run() == 1);
    pthread_t writer;
    assert(!pthread_create(&writer, NULL, rewrite, cache));
    unsigned long long hits[2] = {0};
    do {
        unsigned target = run();
        assert(target == 1 || target == 2);
        hits[target - 1]++;
    } while (!atomic_load_explicit(&patched, memory_order_acquire));
    assert(!pthread_join(writer, NULL));
    assert(hits[0] && hits[1]);
    fprintf(out, "xlat dual view: 1000000 B rewrites; targets seen %llu and %llu times\n", hits[0], hits[1]);
    xl_cache_free(cache);
}

static XlCache *hook_cache;
static pthread_mutex_t gate = PTHREAD_MUTEX_INITIALIZER;
static pthread_cond_t changed = PTHREAD_COND_INITIALIZER;
static int stage = -1, resumed = -1;
static unsigned misses;

void xl_test_hook(XlCache *cache, enum XlTestPoint point) {
    if (cache != hook_cache) return;
    assert(!pthread_mutex_lock(&gate));
    if (point == XL_LOCK_MISS) {
        misses++;
        assert(!pthread_cond_broadcast(&changed));
    } else {
        assert((int)point == stage + 1);
        stage = point;
        assert(!pthread_cond_broadcast(&changed));
        while (resumed < stage) assert(!pthread_cond_wait(&changed, &gate));
    }
    assert(!pthread_mutex_unlock(&gate));
}

enum { SOURCE = 0x10000, TARGET = SOURCE + 8, INDIRECT_SOURCE = SOURCE + 16 };
static XlCpu *cpu_new(const uint64_t *root, XlCache *cache, uint64_t pc) {
    XlCpu *cpu = xl_cpu_new();
    assert(cpu);
    xl_cpu_set_pool(cpu, root, 4 * GUEST_PAGE_SIZE);
    xl_cpu_bind(cpu, root, cache);
    cpu->pc = pc;
    cpu->nzcv = 0xa0000000;
    return cpu;
}

static atomic_uint completed;
static void assert_target(const XlCpu *cpu, unsigned event) {
    assert(event == XL_SYSCALL && cpu->pc == TARGET + 8);
    assert(cpu->x[0] == 42 && cpu->nzcv == 0xa0000000);
}
static void *translate_target(void *arg) {
    XlCpu *cpu = arg;
    unsigned event = xl_run(cpu);
    assert_target(cpu, event);
    atomic_fetch_add_explicit(&completed, 1, memory_order_release);
    return NULL;
}

static void pause_test(FILE *out) {
    stage = resumed = -1;
    misses = 0;
    atomic_store(&completed, 0);
    XlCache *cache = xl_cache_new(1 << 20);
    assert(cache);
    uint64_t *root = mmap(NULL, 4 * GUEST_PAGE_SIZE, PROT_READ | PROT_WRITE,
                          MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);
    assert(root != MAP_FAILED);
    uint64_t *l1 = root + 512, *l2 = l1 + 512;
    uint32_t *guest = (void *)(l2 + 512);
    root[0] = (uintptr_t)l1;
    l1[0] = (uintptr_t)l2;
    l2[SOURCE >> GUEST_PAGE_BITS] = (uintptr_t)guest | XL_READ | XL_EXEC;
    guest[0] = 0xb4000040; // cbz x0, TARGET
    guest[1] = 0xd4000001; // svc #0 (untaken path)
    guest[2] = 0xd2800540; // mov x0, #42
    guest[3] = 0xd4000001;
    guest[4] = 0xd61f0020; // br x1
    XlCpu *runner = cpu_new(root, cache, SOURCE);
    runner->x[0] = 1;
    assert(xl_run(runner) == XL_SYSCALL && runner->pc == TARGET);
    runner->pc = INDIRECT_SOURCE;
    runner->x[1] = SOURCE;
    assert(xl_run(runner) == XL_SYSCALL && runner->pc == TARGET);
    Pos indirect = xl_lookup(cache, INDIRECT_SOURCE);
    assert(indirect);
    uint64_t seen = ((Cpu *)runner)->seen_publication;
    assert(!(seen & 1) && seen == atomic_load(&cache->publication));
    Pos source = xl_lookup(cache, SOURCE);
    assert(source && !xl_lookup(cache, TARGET));
    const Block *target = block_slot(cache, TARGET); // already reserved by SOURCE
    // Fill the table to the threshold without making megabytes of synthetic
    // code. The target miss below must grow it while SOURCE remains runnable.
    for (uint64_t pc = 0; cache->nslots < ((1u << INITIAL_BLOCK_BITS) * 3 / 4) - 2; pc += 4) {
        assert(xl_table_reserve(cache));
        block_slot(cache, pc);
    }
    BlockTable *before_growth = atomic_load(&cache->table);
    unsigned link = target->pending;
    assert(link && !cache->links[link - 1].next);
    Pos site = cache->links[link - 1].site, old_end = cache->end;
    uint32_t *old = malloc(old_end * sizeof *old);
    assert(old);
    memcpy(old, cache->code, old_end * sizeof *old);

    hook_cache = cache;
    XlCpu *a = cpu_new(root, cache, TARGET), *b = cpu_new(root, cache, TARGET);
    XlCpu stubs[XL_PATCHED];
    pthread_t writer, waiter;
    assert(!pthread_create(&writer, NULL, translate_target, a));
    assert(!pthread_mutex_lock(&gate));
    for (int p = XL_TABLE_PREPARED; p <= XL_PATCHED; p++) {
        while (stage < p) assert(!pthread_cond_wait(&changed, &gate));
        assert(stage == p && pthread_mutex_trylock(&cache->translator) == EBUSY);
        assert((atomic_load(&cache->table) == before_growth) == (p == XL_TABLE_PREPARED));
        assert(xl_lookup(cache, SOURCE) == source);
        if (p == XL_FIRST_WORD) {
            assert(!pthread_create(&waiter, NULL, translate_target, b));
            while (misses != 2) assert(!pthread_cond_wait(&changed, &gate));
        }
        assert(!atomic_load_explicit(&completed, memory_order_acquire));
        Pos pos = xl_lookup(cache, TARGET);
        assert((pos != 0) == (p >= XL_PUBLISHED));
        *runner = (XlCpu){.pc = SOURCE, .nzcv = 0xa0000000};
        unsigned event = xl_enter((Cpu *)runner, cache->exec + source - 1, NULL, true);
        if (p < XL_PATCHED) {
            assert(event == XL_DISPATCH && runner->pc == TARGET && runner->x[0] == 0);
            stubs[p] = *runner;
        } else assert_target(runner, event);
        if (p == XL_PUBLISHED || p == XL_EPOCH_COMMITTED) {
            // Enter the newly visible target even while the publishing
            // worker holds the mutex. An odd epoch is never recorded.
            assert(atomic_load(&cache->publication) == seen + (p == XL_PUBLISHED ? 1 : 2));
            assert_target(runner, xl_run(runner));
            assert(((Cpu *)runner)->seen_publication == seen + (p == XL_PUBLISHED ? 0 : 2));
        }
        // Force an indirect tag miss at every publication pause. No ISB
        // on entry to this already-known source; the fast hit does its own.
        ((Cpu *)runner)->ic[xl_ic_index(TARGET)] = (IcEntry){0};
        *runner = (XlCpu){.pc = INDIRECT_SOURCE, .nzcv = 0xa0000000};
        runner->x[1] = TARGET;
        unsigned indirect_event = xl_enter((Cpu *)runner, cache->exec + indirect - 1, NULL, false);
        if (p < XL_PUBLISHED) {
            assert(indirect_event == XL_INDIRECT && runner->pc == TARGET && runner->x[0] == 0);
        } else assert_target(runner, indirect_event);
        for (Pos i = 0; i < old_end; i++) {
            if (i == site && p == XL_PATCHED)
                assert(cache->code[i] == (0x14000000u | ((pos - 1 - i) & 0x03ffffffu)));
            else assert(cache->code[i] == old[i]);
        }
        resumed = p;
        assert(!pthread_cond_broadcast(&changed));
    }
    assert(!pthread_mutex_unlock(&gate));
    assert(!pthread_join(writer, NULL) && !pthread_join(waiter, NULL));
    hook_cache = NULL;
    assert(cache->nblocks == 4 && atomic_load(&completed) == 2);
    for (int p = XL_TABLE_PREPARED; p < XL_PATCHED; p++) {
        *runner = stubs[p];
        assert_target(runner, xl_run(runner));
    }
    fputs("xlat publication: growth, seven pauses, odd epoch not cached, old stub valid, one B patched\n", out);
    free(old);
    xl_cpu_free(a);
    xl_cpu_free(b);
    xl_cpu_free(runner);
    xl_cache_free(cache);
    assert(!munmap(root, 4 * GUEST_PAGE_SIZE));
}

int shared_check(FILE *out) {
    alarm(30);
    patch_stress(out);
    pause_test(out);
    alarm(0);
    return 0;
}

#ifndef XL_APP_TEST
int main(void) { return shared_check(stdout); }
#endif
