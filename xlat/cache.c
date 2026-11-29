#include "emit.h"
#include <errno.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <unistd.h>
#include <assert.h>
#include <time.h>
#if defined(__APPLE__)
#include <mach/mach.h>
#include <mach/mach_vm.h>
#elif defined(__ANDROID__)
#include <sys/syscall.h>
#include <linux/memfd.h>
#endif

XlCpu *xl_cpu_new(void) {
    Cpu *cpu = calloc(1, sizeof(*cpu));
    if (!cpu) return NULL;
    cpu->leave = xl_leave;
    cpu->mmu = xl_mmu;
    cpu->indirect = xl_indirect;
    atomic_init(&cpu->poll, 0);
    xl_tlb_flush(&cpu->guest);
    return &cpu->guest;
}
void xl_cpu_free(XlCpu *cpu) { free(cpu); }
void xl_cpu_set_pool(XlCpu *guest, const void *base, size_t bytes) {
    Cpu *cpu = (Cpu *)guest;
    cpu->pool = (uintptr_t)base;
    cpu->pool_bytes = bytes;
    xl_tlb_flush(guest);
}
int xl_abi_check(const uint32_t *offsets, size_t n) {
#define O(member) offsetof(XlCpu, member)
    const uint32_t want[] = {sizeof(XlCpu), _Alignof(XlCpu), O(x), O(sp), O(pc), O(nzcv), O(tpidr),
                             O(fpcr), O(fpsr), O(v), O(fault_addr), O(fault_access), O(insn)};
#undef O
    return n == sizeof(want) / sizeof(*want) && !memcmp(want, offsets, sizeof(want));
}
// All-ones tags (XL_TLB_INVALID): a zero tag would be page 0.
void xl_tlb_flush(XlCpu *guest) { memset(((Cpu *)guest)->tlb, 0xff, sizeof(((Cpu *)guest)->tlb)); }
static bool tlb_covers(uint64_t tag, uint64_t start, uint64_t len) {
    return tag != XL_TLB_INVALID && ((tag >= (start & GUEST_PAGE_MASK) && tag - start < len) ||
                                     tag == (start & GUEST_PAGE_MASK));
}
void xl_tlb_flush_range(XlCpu *guest, uint64_t start, uint64_t len) {
    Cpu *cpu = (Cpu *)guest;
    if (!len) return;
    for (unsigned i = 0; i < 1u << TLB_BITS; i++) {
        TlbEntry *e = &cpu->tlb[i];
        if (tlb_covers(e->read.tag, start, len) || tlb_covers(e->write.tag, start, len))
            e->read.tag = e->write.tag = XL_TLB_INVALID;
    }
}
void xl_cpu_bind(XlCpu *guest, const uint64_t *pt_root, XlCache *cache) {
    Cpu *cpu = (Cpu *)guest;
    xl_tlb_flush(guest);
    memset(cpu->ic, 0, sizeof(cpu->ic));
    // Binding never inspects the arena: a fork sibling may be running it.
    cpu->generation = 0;
    cpu->seen_publication = UINT64_MAX;
    cpu->root = pt_root;
    cpu->cache = cache;
    cpu->mon_size = 0;
    cpu->step = false;
}
void xl_cpu_step(XlCpu *guest) { ((Cpu *)guest)->step = true; }
void xl_kick(XlCpu *guest) { atomic_store_explicit(&((Cpu *)guest)->poll, 1, memory_order_relaxed); }

static int map_dual(XlCache *cache, size_t len) {
#if defined(__ANDROID__)
    int fd = syscall(SYS_memfd_create, "pilinux-code", MFD_CLOEXEC);
    if (fd < 0) return errno;
    int error = 0;
    if (ftruncate(fd, len)) error = errno;
    else {
        void *rw = mmap(NULL, len, PROT_READ | PROT_WRITE, MAP_SHARED, fd, 0);
        if (rw == MAP_FAILED) error = errno;
        else {
            void *rx = mmap(NULL, len, PROT_READ | PROT_EXEC, MAP_SHARED, fd, 0);
            if (rx == MAP_FAILED) { error = errno; munmap(rw, len); }
            else { cache->code = rw; cache->exec = rx; }
        }
    }
    close(fd);
    return error;
#elif defined(__APPLE__)
    void *rw = mmap(NULL, len, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);
    if (rw == MAP_FAILED) return errno;
    mach_port_t task = mach_task_self();
    mach_vm_address_t rx = 0;
    vm_prot_t cur, max;
    kern_return_t kr = mach_vm_remap(task, &rx, len, 0, VM_FLAGS_ANYWHERE, task,
                                    (mach_vm_address_t)rw, FALSE, &cur, &max, VM_INHERIT_NONE);
    int error = 0;
    if (kr != KERN_SUCCESS) {
        error = kr == KERN_NO_SPACE ? ENOMEM : kr == KERN_PROTECTION_FAILURE ? EACCES : EIO;
    } else if (mprotect((void *)rx, len, PROT_READ | PROT_EXEC)) {
        error = errno;
        mach_vm_deallocate(task, rx, len);
    }
    if (error) munmap(rw, len);
    else { cache->code = rw; cache->exec = (uint32_t *)rx; }
    return error;
#else
    (void)cache;
    (void)len;
    return ENOTSUP;
#endif
}

XlCache *xl_cache_new_mode(size_t max_bytes, int dual, int *error) {
    long page = sysconf(_SC_PAGESIZE);
    *error = EINVAL;
    if (page <= 0 || max_bytes < 4 * MAX_BLOCK_WORDS || max_bytes > 32u * 1024 * 1024) return NULL;
    size_t len = (max_bytes + page - 1) & ~(size_t)(page - 1);
    XlCache *cache = calloc(1, sizeof(*cache));
    if (!cache) { *error = ENOMEM; return NULL; }
    (void)dual; // compatibility until PL_CACHE_DUAL is removed from callers
    *error = pthread_mutex_init(&cache->translator, NULL);
    if (*error) { free(cache); return NULL; }
    cache->metadata_bytes = sizeof(*cache);
    if (xl_table_init(cache)) {
        *error = map_dual(cache, len);
        if (*error) xl_table_drop(cache);
    } else *error = ENOMEM;
    if (*error) { pthread_mutex_destroy(&cache->translator); free(cache); return NULL; }
    cache->map_bytes = len;
    atomic_init(&cache->publication, 0);
    cache->poll = true;
    return cache;
}
XlCache *xl_cache_new(size_t max_bytes) {
    int error;
    return xl_cache_new_mode(max_bytes, 0, &error);
}
// Words written through the RW view become visible to instruction fetch
// through the RX view: clean the data cache to the point of unification and
// invalidate the instruction cache for those words. Both are by virtual
// address and the data cache is physically indexed, so one pass over the
// executed view does both (it is readable, as DC CVAU needs).
void xl_sync_code(XlCache *cache, Pos first, Pos end) {
    __builtin___clear_cache((char *)&cache->exec[first], (char *)&cache->exec[end]);
}

void xl_patch_branch(XlCache *cache, Pos site, Pos target) {
    // This is the only store to published code. Both words must be B.
    assert((cache->code[site] & 0xfc000000u) == 0x14000000u);
    uint32_t word = 0x14000000u | ((target - site) & 0x03ffffffu);
    __atomic_store_n(&cache->code[site], word, __ATOMIC_RELAXED);
    xl_sync_code(cache, site, site + 1);
}
void xl_cache_set_poll(XlCache *cache, int enable) {
    if (!cache->end) cache->poll = enable != 0;
}
void xl_clear_exclusive(XlCpu *guest) { ((Cpu *)guest)->mon_size = 0; }
void xl_cache_set_regprof(XlCache *cache, int enable) {
    if (!cache->end) cache->profile = enable != 0;
}
static void collect(const XlCache *cache, uint64_t out[32]) {
    if (!cache->profile) return;
    unsigned cursor = 0;
    for (const Block *block; (block = xl_table_next(cache, &cursor));) {
        if (!block->count) continue;
        for (unsigned r = 0; r < 32; r++) out[r] += block->count * block->regs[r];
    }
}
void xl_regprof(const XlCache *cache, uint64_t out[32]) {
    memcpy(out, cache->regs, sizeof(cache->regs));
    collect(cache, out);
}
void xl_cache_stats(const XlCache *cache, uint64_t out[2]) {
    out[0] = cache->nblocks;
    out[1] = cache->nbytes;
}
size_t xl_cache_observe(XlCache *cache, void (*observe)(const void *, const XlCache *, size_t, size_t, size_t), const void *ctx) {
    cache->observer = observe;
    cache->observer_ctx = ctx;
    return cache->metadata_bytes;
}
void xl_cache_usage(const XlCache *cache) {
    if (cache->observer) cache->observer(cache->observer_ctx, cache, 4u * cache->end, cache->nslots, cache->metadata_bytes);
}
void xl_cache_flush(XlCache *cache) {
    collect(cache, cache->regs);
    xl_prof_flush(cache);
    cache->generation++;
    cache->nsaved = 0;
    cache->end = 0;
    cache->retired = 0;
    xl_table_clear(cache);
    xl_pages_clear(cache);
    xl_cache_usage(cache);
}
void xl_cache_free(XlCache *cache) {
    if (!cache) return;
    xl_prof_free(cache);
    munmap(cache->exec, cache->map_bytes);
    pthread_mutex_destroy(&cache->translator);
    free(cache->snapshot);
    xl_pages_drop(cache);
    xl_table_drop(cache);
    munmap(cache->code, cache->map_bytes);
    free(cache);
}

int xl_cache_snapshot(XlCpu *guest) {
    Cpu *cpu = (Cpu *)guest;
    XlCache *cache = cpu->cache;
    if (cache->profile || !cache->end) return 0;
    cache->nsaved = 0;
    // Guest pages are aligned, so va|1 can represent page zero in the set.
    uint64_t seen[2 * REUSE_PAGES] = {0};
    unsigned cursor = 0;
    for (const Block *block; (block = xl_table_next(cache, &cursor));) {
        if (!block->code_plus1) continue;
        uint64_t va = block->pc & GUEST_PAGE_MASK;
        size_t i = ((va >> GUEST_PAGE_BITS) * UINT64_C(0x9e3779b97f4a7c15)) >> (63 - REUSE_PAGE_BITS);
        while (seen[i] && seen[i] != (va | 1)) i = (i + 1) % (2 * REUSE_PAGES);
        if (seen[i]) continue;
        if (cache->nsaved == REUSE_PAGES) return 0;
        enum XlExit reason;
        const uint8_t *page = xl_code_page(cpu, va, &reason);
        if (!page) return 0;
        if (cache->nsaved == cache->snapshot_cap) {
            unsigned cap = cache->snapshot_cap ? cache->snapshot_cap * 2 : 64;
            SavedPage *p = realloc(cache->snapshot, cap * sizeof(*p));
            if (!p) return 0;
            cache->snapshot = p;
            cache->metadata_bytes += (cap - cache->snapshot_cap) * sizeof(*p);
            cache->snapshot_cap = cap;
        }
        seen[i] = va | 1;
        SavedPage *saved = &cache->snapshot[cache->nsaved++];
        saved->va = va;
        memcpy(saved->bytes, page, GUEST_PAGE_SIZE);
    }
    xl_cache_usage(cache);
    return cache->nsaved != 0;
}

size_t xl_cache_saved_pages(const XlCache *cache, uint64_t *out, size_t cap) {
    if (!out) return cache->nsaved;
    if (cap > cache->nsaved) cap = cache->nsaved;
    for (size_t i = 0; i < cap; i++) out[i] = cache->snapshot[i].va;
    return cap;
}

int xl_cache_reuse(XlCpu *guest) {
    Cpu *cpu = (Cpu *)guest;
    XlCache *cache = cpu->cache;
    // The caller bound an entirely fresh mm and CPU state. Validating each
    // page also reinstates CODE protection for every chained block, not just
    // the entry block. Never keep generated code if any backing bytes differ.
    bool reuse = cache->nsaved != 0;
    for (unsigned i = 0; reuse && i < cache->nsaved; i++) {
        const SavedPage *saved = &cache->snapshot[i];
        enum XlExit reason;
        const uint8_t *page = xl_code_page(cpu, saved->va, &reason);
        reuse = page && !memcmp(page, saved->bytes, GUEST_PAGE_SIZE);
    }
    if (!reuse) xl_cache_flush(cache);
    cache->nsaved = 0;
    cache->nblocks = cache->nbytes = 0;
    return reuse;
}

typedef struct { const uint8_t *code; size_t len; } GuestBlock;

static enum XlExit translate(Cpu *cpu, Pos *pos, GuestBlock *sample) {
    XlCache *cache = cpu->cache;
    uint64_t pc = cpu->guest.pc;
    // Don't insert on a fault or full arena; repeated bad guest PCs could
    // otherwise fill all remaining slots and make probing loop forever.
    if (cache->map_bytes / 4 - cache->end < MAX_BLOCK_WORDS) return XL_CACHE_FULL;
    enum XlExit reason;
    const uint8_t *code = xl_code_page(cpu, pc, &reason);
    if (!code) return reason;
    if (!xl_table_reserve(cache) || !xl_pages_reserve(cache)) { cpu->error = ENOMEM; return XL_HOST_ERROR; }
    Block *block = block_slot(cache, pc);
    Pos start = cache->end;
    Gen g = {.jit = cache, .block = block, .pc = pc, .start = start};
    if (cache->profile) {
        imm(&g, A, (uintptr_t)&block->count);
        ldr(&g, T, A, 0);
        addi(&g, T, T, 1);
        str(&g, T, A, 0);
    }
    xl_prof_counter(&g);
    unsigned n = (GUEST_PAGE_SIZE - (pc & (GUEST_PAGE_SIZE - 1))) / 4;
    if (n > MAX_INSNS) n = MAX_INSNS;
    bool terminal = false;
    uint64_t last_pc = g.pc;
    for (unsigned i = 0; i < n; i++, g.pc += 4) {
        memcpy(&g.w, code + 4 * i, 4);
        g.regs = 0;
        last_pc = g.pc;
        terminal = instruction(&g, xl_decode(g.w));
        if (cache->profile)
            for (unsigned r = 0; r < 32; r++) block->regs[r] += (g.regs >> r) & 1;
        if (terminal) break;
    }
    if (!terminal) direct(&g, g.pc);
    // Invalidation by guest page relies on this: a block reads one page.
    assert(!((pc ^ last_pc) & GUEST_PAGE_MASK));
    cold_paths(&g);
    poll_exit(&g, last_pc);
    block->words = cache->end - start;
    xl_prof_block(&g, (const uint32_t *)code, (unsigned)((last_pc - pc) / 4 + 1));
    xl_test_hook(cache, XL_LAST_WORD);
    xl_sync_code(cache, start, cache->end);
    xl_test_hook(cache, XL_SYNCED);
    *pos = start + 1;
    // Keep the window between slot publication and the generation increment
    // visible. A reader that acquires the slot cannot then miss this odd mark.
    uint64_t generation = atomic_load_explicit(&cache->publication, memory_order_relaxed);
    atomic_store_explicit(&cache->publication, generation | 1, memory_order_relaxed);
    atomic_store_explicit(&block->code_plus1, *pos, memory_order_release);
    xl_test_hook(cache, XL_PUBLISHED);
    atomic_store_explicit(&cache->publication, generation + 2, memory_order_release);
    xl_test_hook(cache, XL_EPOCH_COMMITTED);
    for (unsigned link = block->pending; link; link = cache->links[link - 1].next)
        if (cache->links[link - 1].site != XL_DEAD_SITE) xl_patch_branch(cache, cache->links[link - 1].site, start);
    xl_test_hook(cache, XL_PATCHED);
    block->pending = 0;
    // First words of this pc's retired code: kept, so no chain of branches forms.
    for (unsigned link = block->forward; link; link = cache->links[link - 1].next)
        xl_patch_branch(cache, cache->links[link - 1].site, start);
    xl_pages_add(cache, block);
    xl_prof_publish(cache, block, start);
    cache->nblocks++;
    cache->nbytes += 4 * (cache->end - start);
    xl_cache_usage(cache);
    if (sample) *sample = (GuestBlock){code, last_pc - pc + 4};
    return XL_DISPATCH;
}
void xl_cpu_set_guard(XlCpu *guest, int enabled) { ((Cpu *)guest)->guard = enabled != 0; }

// One guest instruction, translated from its page as it is now. The code is
// entered once by this task and by nothing else: it has no table entry, no
// page list, no links, and its edges are plain exit stubs. Its bytes count as
// retired from the start.
static enum XlExit translate_step(Cpu *cpu, Pos *pos) {
    XlCache *cache = cpu->cache;
    uint64_t pc = cpu->guest.pc;
    if (cache->map_bytes / 4 - cache->end < MAX_BLOCK_WORDS) return XL_CACHE_FULL;
    const uint8_t *code = xl_step_page(cpu, pc);
    if (!code) return XL_FAULT;
    Pos start = cache->end;
    Gen g = {.jit = cache, .pc = pc, .start = XL_DEAD_SITE, .step = true};
    memcpy(&g.w, code, 4); // a snapshot: a sibling may be writing the page
    if (!instruction(&g, xl_decode(g.w))) direct(&g, pc + 4);
    cold_paths(&g);
    poll_exit(&g, pc);
    xl_sync_code(cache, start, cache->end);
    // New words: this task synchronises before it enters them.
    atomic_fetch_add_explicit(&cache->publication, 2, memory_order_release);
    cache->retired += 4 * (uint64_t)(cache->end - start);
    xl_cache_usage(cache);
    *pos = start + 1;
    return XL_DISPATCH;
}

static unsigned enter(Cpu *cpu, const void *code) {
    XlCache *cache = cpu->cache;
    uint64_t publication = atomic_load_explicit(&cache->publication, memory_order_acquire);
    bool stable = !(publication & 1);
    bool synchronize = !stable || publication != cpu->seen_publication;
    unsigned event = !cpu->guard ? xl_enter(cpu, code, NULL, synchronize) :
        (unsigned)xl_guard_enter(cpu, code, cache->exec, cache->map_bytes, &cpu->error, synchronize);
    if (synchronize && stable && event != XL_HOST_ERROR) cpu->seen_publication = publication;
    return event;
}

int xl_test_wild(XlCpu *guest, int *detail) {
    Cpu *cpu = (Cpu *)guest;
    XlCache *cache = cpu->cache;
    // Only the test hook calls this, using a fresh arena (never guest input).
    cache->code[0] = 0xaa1f03e0; // mov x0, xzr
    cache->code[1] = 0xf900001f; // str xzr, [x0]
    cache->code[2] = 0xd4200000; // brk if zero was unexpectedly mapped
    cache->end = 3;
    xl_sync_code(cache, 0, cache->end);
    int result = enter(cpu, cache->exec);
    *detail = cpu->error;
    return result;
}

static uint64_t now_ns(void) {
    struct timespec ts;
    if (clock_gettime(CLOCK_MONOTONIC, &ts)) return 0;
    return (uint64_t)ts.tv_sec * 1000000000 + ts.tv_nsec;
}

static enum XlExit run(XlCpu *guest, void (*phase)(int), XlCounts *counts, XlPublished published, void *ctx) {
    Cpu *cpu = (Cpu *)guest;
    XlCache *cache = cpu->cache;
    if (!cache) { cpu->error = EINVAL; return XL_HOST_ERROR; }
    if (cpu->generation != cache->generation) {
        memset(cpu->ic, 0, sizeof(cpu->ic));
        cpu->generation = cache->generation;
        cpu->seen_publication = UINT64_MAX;
    }
    if (phase) phase(0);
    unsigned reason = XL_DISPATCH;
    do {
        if (atomic_exchange_explicit(&cpu->poll, 0, memory_order_relaxed)) return XL_POLL;
        if ((guest->pc & 3) || guest->pc >= VA_LIMIT) {
            enum XlExit why;
            xl_code_page(cpu, guest->pc, &why);
            return why;
        }
        bool step = cpu->step;
        Pos pos = step ? 0 : xl_lookup(cache, guest->pc);
        if (counts && !step) { counts->lookups++; counts->misses += !pos; }
        if (!pos) {
            if (phase) phase(2);
            if (!step) xl_test_hook(cache, XL_LOCK_MISS);
            int error = pthread_mutex_lock(&cache->translator);
            if (error) { cpu->error = error; return XL_HOST_ERROR; }
            if (phase) phase(1);
            if (!step) pos = xl_lookup(cache, guest->pc);
            GuestBlock block;
            uint64_t start = counts && !pos && !step ? now_ns() : 0;
            if (counts && pos) counts->recheck_hits++;
            enum XlExit translated = pos ? XL_DISPATCH : step ? translate_step(cpu, &pos) :
                translate(cpu, &pos, counts ? &block : NULL);
            uint64_t end = start ? now_ns() : 0;
            pthread_mutex_unlock(&cache->translator);
            if (counts && start && translated == XL_DISPATCH && published)
                published(ctx, guest->pc, block.code, block.len, end > start ? end - start : 0);
            if (phase) phase(0);
            if ((unsigned)translated != XL_DISPATCH) return translated;
        }
        const void *code = &cache->exec[pos - 1];
        // Unpublished code must not be found again: not by the indirect cache either.
        if (reason == XL_INDIRECT && !step) cpu->ic[xl_ic_index(guest->pc)] = (IcEntry){guest->pc, code};
        cpu->step = false;
        if (phase) phase(3);
        reason = enter(cpu, code);
        if (counts) {
            counts->direct_exits += reason == XL_DISPATCH;
            counts->indirect_full_exits += reason == XL_INDIRECT;
        }
        if (phase) phase(0);
    } while (reason == XL_DISPATCH || reason == XL_INDIRECT);
    if (reason == XL_POLL) atomic_exchange_explicit(&cpu->poll, 0, memory_order_relaxed);
    return (enum XlExit)reason;
}

enum XlExit xl_run_profile(XlCpu *guest, void (*phase)(int)) { return run(guest, phase, NULL, NULL, NULL); }
enum XlExit xl_run(XlCpu *guest) { return run(guest, NULL, NULL, NULL, NULL); }

void xl_cache_enable_counts(XlCache *cache) { if (!cache->end) cache->counts = true; }

enum XlExit xl_run_counted(XlCpu *guest, XlCounts *counts, XlPublished published, void *ctx) {
    Cpu *cpu = (Cpu *)guest;
    cpu->ic_probes = cpu->ic_misses = 0;
    memset(cpu->mmu_counts, 0, sizeof(cpu->mmu_counts));
    cpu->counting = true;
    enum XlExit result = run(guest, NULL, counts, published, ctx);
    cpu->counting = false;
    counts->indirect_probes += cpu->ic_probes;
    counts->indirect_misses += cpu->ic_misses;
    uint64_t *mmu = &counts->mmu_refills;
    for (unsigned i = 0; i < XL_MMU_COUNTS; i++) mmu[i] += cpu->mmu_counts[i];
    return result;
}

int xl_cpu_error(const XlCpu *guest) { return ((const Cpu *)guest)->error; }
