#include "emit.h"
#include <errno.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <unistd.h>
#if defined(__ANDROID__)
#include <sys/syscall.h>
#include <linux/memfd.h>
#endif

XlCpu *xl_cpu_new(void) {
    Cpu *cpu = calloc(1, sizeof(*cpu));
    if (!cpu) return NULL;
    cpu->leave = xl_leave;
    cpu->mmu = xl_mmu;
    atomic_init(&cpu->poll, 0);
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
void xl_tlb_flush(XlCpu *guest) { memset(((Cpu *)guest)->tlb, 0, sizeof(((Cpu *)guest)->tlb)); }
void xl_tlb_flush_range(XlCpu *guest, uint64_t start, uint64_t len) {
    Cpu *cpu = (Cpu *)guest;
    if (!len) return;
    for (unsigned i = 0; i < 1u << TLB_BITS; i++) {
        uint64_t page = cpu->tlb[i].tag & PAGE_MASK;
        if (page >= (start & PAGE_MASK) && page - start < len) cpu->tlb[i].tag = 0;
        else if (page == (start & PAGE_MASK)) cpu->tlb[i].tag = 0;
    }
}
void xl_cpu_bind(XlCpu *guest, const uint64_t *pt_root, XlCache *cache) {
    Cpu *cpu = (Cpu *)guest;
    xl_tlb_flush(guest);
    memset(cpu->ic, 0, sizeof(cpu->ic));
    // Binding never inspects the arena: a fork sibling may be running it.
    cpu->generation = 0;
    cpu->root = pt_root;
    cpu->cache = cache;
    cpu->mon_size = 0;
}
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
    if (dual) *error = map_dual(cache, len);
    else {
        void *code = mmap(NULL, len, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);
        *error = 0;
        if (code == MAP_FAILED) *error = errno;
        else if (mprotect(code, len, PROT_READ | PROT_EXEC)) {
            *error = errno;
            munmap(code, len);
        } else cache->exec = cache->code = code;
    }
    if (*error) { free(cache); return NULL; }
    cache->map_bytes = len;
    cache->host_page = (size_t)page;
    cache->poll = true;
    return cache;
}
XlCache *xl_cache_new(size_t max_bytes) {
    int error;
    return xl_cache_new_mode(max_bytes, 0, &error);
}
static int protect(XlCache *cache, Pos first, Pos end, int mode) {
    if (cache->exec != cache->code) return 0;
    size_t mask = cache->host_page - 1;
    size_t from = (first * sizeof(*cache->code)) & ~mask;
    size_t to = (end * sizeof(*cache->code) + mask) & ~mask;
    return mprotect((char *)cache->code + from, to - from, PROT_READ | mode);
}
static void sync_code(XlCache *cache, Pos first, Pos end) {
    __builtin___clear_cache((char *)&cache->code[first], (char *)&cache->code[end]);
    if (cache->exec != cache->code)
        __builtin___clear_cache((char *)&cache->exec[first], (char *)&cache->exec[end]);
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
    for (unsigned b = 0; b < BLOCKS; b++) {
        const Block *block = &cache->blocks[b];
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
void xl_cache_flush(XlCache *cache) {
    collect(cache, cache->regs);
    cache->generation++;
    cache->nsaved = 0;
    cache->end = cache->nslots = cache->nlinks = 0;
    memset(cache->blocks, 0, sizeof(cache->blocks));
}
void xl_cache_free(XlCache *cache) {
    if (!cache) return;
    if (cache->exec != cache->code) munmap(cache->exec, cache->map_bytes);
    free(cache->snapshot);
    munmap(cache->code, cache->map_bytes);
    free(cache);
}

int xl_cache_snapshot(XlCpu *guest) {
    Cpu *cpu = (Cpu *)guest;
    XlCache *cache = cpu->cache;
    if (cache->profile || cache->failed || !cache->end) return 0;
    if (!cache->snapshot) {
        cache->snapshot = malloc(REUSE_PAGES * sizeof(*cache->snapshot));
        if (!cache->snapshot) return 0;
    }
    cache->nsaved = 0;
    for (unsigned i = 0; i < BLOCKS; i++) {
        const Block *block = &cache->blocks[i];
        if (!block->code_plus1) continue;
        uint64_t va = block->pc & PAGE_MASK;
        unsigned j = 0;
        while (j < cache->nsaved && cache->snapshot[j].va != va) j++;
        if (j < cache->nsaved) continue;
        enum XlExit reason;
        const uint8_t *page = xl_code_page(cpu, va, &reason);
        if (!page || j == REUSE_PAGES) return 0;
        cache->snapshot[j].va = va;
        memcpy(cache->snapshot[j].bytes, page, PAGE_SIZE);
        cache->nsaved++;
    }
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
        reuse = page && !memcmp(page, saved->bytes, PAGE_SIZE);
    }
    if (!reuse) xl_cache_flush(cache);
    cache->nsaved = 0;
    cache->nblocks = cache->nbytes = 0;
    return reuse;
}

Block *block_slot(XlCache *cache, uint64_t pc) {
    uint64_t hash = (pc >> 2) * UINT64_C(0x9e3779b97f4a7c15);
    unsigned i = (hash >> (64 - 14)) & (BLOCKS - 1);
    while (cache->blocks[i].used && cache->blocks[i].pc != pc) i = (i + 1) & (BLOCKS - 1);
    Block *b = &cache->blocks[i];
    if (!b->used) { *b = (Block){.pc = pc, .used = true}; cache->nslots++; }
    return b;
}
static enum XlExit translate(Cpu *cpu, Block *block, void (*phase)(int)) {
    XlCache *cache = cpu->cache;
    if (cache->map_bytes / 4 - cache->end < MAX_BLOCK_WORDS || cache->nslots >= BLOCKS * 3 / 4 ||
        cache->nlinks + 2 > LINKS) return XL_CACHE_FULL;
    enum XlExit reason;
    const uint8_t *code = xl_code_page(cpu, block->pc, &reason);
    if (!code) return reason;
    Pos start = cache->end;
    Pos first = start;
    // Pending incoming edges may be on an earlier host page than the block.
    // Cover them and the worst-case emission, not the untouched reservation.
    for (unsigned link = block->pending; link; link = cache->links[link - 1].next) {
        Pos site = cache->links[link - 1].site;
        if (site < first) first = site;
    }
    Pos end = start + MAX_BLOCK_WORDS;
    if (phase) phase(2);
    int rw_error = protect(cache, first, end, PROT_WRITE);
    if (rw_error) cache->error = errno;
    if (phase) phase(1);
    if (rw_error) return XL_HOST_ERROR;
    Gen g = {.jit = cache, .block = block, .pc = block->pc};
    block->code_plus1 = start + 1;
    if (cache->profile) {
        imm(&g, A, (uintptr_t)&block->count);
        ldr(&g, T, A, 0);
        addi(&g, T, T, 1);
        str(&g, T, A, 0);
    }
    unsigned n = (PAGE_SIZE - (block->pc & (PAGE_SIZE - 1))) / 4;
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
    cold_paths(&g);
    poll_exit(&g, last_pc);
    for (unsigned link = block->pending; link; link = cache->links[link - 1].next) {
        Pos site = cache->links[link - 1].site;
        patch(cache, site, start, 0, 26);
        sync_code(cache, site, site + 1);
    }
    block->pending = 0;
    sync_code(cache, start, cache->end);
    if (phase) phase(2);
    int rx_error = protect(cache, first, end, PROT_EXEC);
    if (rx_error) cache->error = errno;
    if (phase) phase(1);
    if (rx_error) return XL_HOST_ERROR;
    cache->nblocks++;
    cache->nbytes += 4 * (cache->end - start);
    return XL_DISPATCH;
}
void xl_cpu_set_guard(XlCpu *guest, int enabled) { ((Cpu *)guest)->guard = enabled != 0; }

static unsigned enter(Cpu *cpu, const void *code) {
    if (!cpu->guard) return xl_enter(cpu, code, NULL);
    XlCache *cache = cpu->cache;
    return xl_guard_enter(cpu, code, cache->exec, cache->end * sizeof(*cache->exec), &cache->error);
}

int xl_test_wild(XlCpu *guest, int *detail) {
    Cpu *cpu = (Cpu *)guest;
    XlCache *cache = cpu->cache;
    // Only the test hook calls this, using a fresh arena (never guest input).
    if (protect(cache, 0, 3, PROT_WRITE)) { *detail = errno; return XL_HOST_ERROR; }
    cache->code[0] = 0xaa1f03e0; // mov x0, xzr
    cache->code[1] = 0xf900001f; // str xzr, [x0]
    cache->code[2] = 0xd4200000; // brk if zero was unexpectedly mapped
    cache->end = 3;
    sync_code(cache, 0, cache->end);
    if (protect(cache, 0, 3, PROT_EXEC)) { *detail = errno; return XL_HOST_ERROR; }
    int result = enter(cpu, cache->exec);
    *detail = cache->error;
    return result;
}

enum XlExit xl_run_profile(XlCpu *guest, void (*phase)(int)) {
    Cpu *cpu = (Cpu *)guest;
    XlCache *cache = cpu->cache;
    if (!cache || cache->failed) return XL_HOST_ERROR;
    if (cpu->generation != cache->generation) {
        memset(cpu->ic, 0, sizeof(cpu->ic));
        cpu->generation = cache->generation;
    }
    if (phase) phase(0);
    unsigned reason = XL_DISPATCH;
    do {
        if (atomic_exchange_explicit(&cpu->poll, 0, memory_order_relaxed)) return XL_POLL;
        Block *block = block_slot(cache, guest->pc);
        if (!block->code_plus1) {
            if (phase) phase(1);
            enum XlExit translated = translate(cpu, block, phase);
            if (phase) phase(0);
            if ((unsigned)translated != XL_DISPATCH) {
                if (translated == XL_HOST_ERROR) cache->failed = true;
                return translated;
            }
        }
        const void *code = &cache->exec[block->code_plus1 - 1];
        if (reason == XL_INDIRECT) cpu->ic[(guest->pc >> 2) & ((1 << IC_BITS) - 1)] = (IcEntry){guest->pc, code};
        if (phase) phase(3);
        reason = enter(cpu, code);
        if (phase) phase(0);
    } while (reason == XL_DISPATCH || reason == XL_INDIRECT);
    if (reason == XL_POLL) atomic_exchange_explicit(&cpu->poll, 0, memory_order_relaxed);
    return (enum XlExit)reason;
}

enum XlExit xl_run(XlCpu *guest) { return xl_run_profile(guest, NULL); }

int xl_cache_error(const XlCache *cache) { return cache->error; }
