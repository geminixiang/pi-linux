// Profile only: where translated code spends its host instructions. Nothing
// here changes what a block does; an arena without tags never reaches it.
#include "emit.h"
#include <dlfcn.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#if defined(__APPLE__)
#include <mach/mach.h>
#include <pthread.h>
#endif

// Block.regs in a tagged arena: hot words per tag, guest instructions per
// bucket (two per slot), then spill loads and stores per spilled register.
enum { R_TAGS = 0, R_BUCKETS = XL_NTAGS, R_SPILL = R_BUCKETS + XL_NBUCKETS / 2, R_SHARE = R_SPILL + XL_NSPILLED };
_Static_assert(R_SHARE < 32, "Block.regs holds the static mix");
static const unsigned spilled_regs[XL_NSPILLED] = {13, 14, 18, 25, 26, 27, 28};

static pthread_mutex_t registry = PTHREAD_MUTEX_INITIALIZER;
static XlCache *tagged;
static _Atomic uint64_t total_blocks, total_tags[XL_NTAGS], total_buckets[XL_NBUCKETS],
                        total_spill[XL_NSPILLED], static_words[XL_NTAGS], published, total_share[2];

static bool hot(unsigned tag) { return tag != TAG_COLD && tag != TAG_STUB && tag != TAG_PROFILE; }

unsigned set_tag(Gen *g, unsigned tag) {
    unsigned old = g->tag;
    if (old != TAG_COLD) g->tag = (uint8_t)tag;
    return old;
}

void xl_prof_spill(Gen *g, unsigned r) {
    if (!g->jit->tags || g->tag != TAG_SPILL) return;
    for (unsigned i = 0; i < XL_NSPILLED; i++) if (spilled_regs[i] == r) g->spill[i]++;
}

// One executed-block counter, atomic so that sibling threads do not lose counts.
void xl_prof_counter(Gen *g) {
    if (!g->jit->mix) return;
    unsigned old = set_tag(g, TAG_PROFILE);
    imm(g, A, (uintptr_t)&g->block->count);
    imm(g, T, 1);
    emit(g, 0xf820001f | T << 16 | A << 5); // STADD x13, [x12]
    g->tag = old;
}

static unsigned bucket(uint32_t w, Decode d) {
    enum { ALU, FP, SIMD, LOAD, STORE, PAIR, SPMEM, VECMEM, PCREL, B, BCOND, BIND, ATOMIC, SYS, EXIT, OTHER };
    switch (d.cls) {
    case XL_INTEGER: case XL_CRC32: return ALU;
    case XL_FP: return FP;
    case XL_SIMD: case XL_AES: case XL_PMULL: case XL_SHA1: case XL_SHA2: case XL_SHA512: return SIMD;
    case XL_MEM: case XL_VECMEM: case XL_STRUCT:
        if ((w & 0x3b000000) != 0x18000000 && bits(w, 5, 5) == 31) return SPMEM;
        if (d.cls != XL_MEM) return VECMEM;
        if ((w & 0x3a000000) == 0x28000000) return PAIR;
        return (w & 0x3b000000) == 0x18000000 || bits(w, 22, 2) ? LOAD : STORE;
    case XL_PC_REL: return PCREL;
    case XL_BRANCH:
        if ((w & 0x7c000000) == 0x14000000) return B;
        return (w & 0xfe000000) == 0xd6000000 ? BIND : BCOND;
    case XL_EXCLUSIVE: case XL_ORDERED: case XL_LSE: return ATOMIC;
    case XL_SYSTEM: case XL_BARRIER: case XL_HINT: return SYS;
    case XL_SVC: case XL_BREAK: case XL_ILLEGAL: return EXIT;
    default: return OTHER;
    }
}

// Accesses in this block whose base register an earlier access of the block
// already used, with no write to that register in between (writeback by an
// immediate keeps the base known): low byte any base, high byte SP. An upper
// bound for sharing one address check; offsets are not compared.
static unsigned shareable(const uint32_t *words, unsigned n) {
    uint32_t used = 0;
    unsigned any = 0, sp = 0;
    for (unsigned i = 0; i < n; i++) {
        uint32_t w = words[i];
        Decode d = xl_decode(w);
        unsigned rd = w & 31;
        bool mem = d.cls == XL_MEM || d.cls == XL_VECMEM || d.cls == XL_STRUCT;
        if (mem && (w & 0x3b000000) != 0x18000000) {
            unsigned rn = bits(w, 5, 5);
            if (used >> rn & 1) { any++; sp += rn == 31; }
            used |= UINT32_C(1) << rn;
            bool load = d.cls == XL_STRUCT ? bits(w, 22, 1) : (w & 0x3a000000) == 0x28000000 ? bits(w, 22, 1) :
                d.cls == XL_VECMEM ? 0 : bits(w, 22, 2) != 0;
            if (load && rd != 31) used &= ~(UINT32_C(1) << rd);
            if (load && (w & 0x3a000000) == 0x28000000) used &= ~(UINT32_C(1) << bits(w, 10, 5));
            if (d.cls == XL_STRUCT && bits(w, 23, 1) && bits(w, 16, 5) != 31) used &= ~(UINT32_C(1) << rn);
        } else if ((d.fields & RD) && !(rd == 31 && !(d.fields & SP_RD))) used &= ~(UINT32_C(1) << rd);
        else if (d.cls == XL_PC_REL || d.cls == XL_SYSTEM) used &= ~(UINT32_C(1) << rd);
        else if (d.cls != XL_BRANCH && d.cls != XL_BARRIER && d.cls != XL_HINT) used = 0;
    }
    return (any > 255 ? 255 : any) | (sp > 255 ? 255 : sp) << 8;
}

// After emission, before publication: the static mix of this block.
void xl_prof_block(Gen *g, const uint32_t *words, unsigned n) {
    XlCache *c = g->jit;
    if (!c->tags || g->step) return;
    uint16_t *r = g->block->regs;
    memset(r, 0, sizeof(g->block->regs));
    for (Pos p = g->start; p < c->end; p++) {
        if (hot(c->tags[p])) r[R_TAGS + c->tags[p]]++;
        atomic_fetch_add_explicit(&static_words[c->tags[p]], 1, memory_order_relaxed);
    }
    for (unsigned i = 0; i < n; i++) {
        uint32_t w = words[i];
        ((uint8_t *)&r[R_BUCKETS])[bucket(w, xl_decode(w))]++;
    }
    for (unsigned i = 0; i < XL_NSPILLED; i++) r[R_SPILL + i] = g->spill[i];
    r[R_SHARE] = (uint16_t)shareable(words, n);
    atomic_fetch_add_explicit(&published, 1, memory_order_relaxed);
}

void xl_prof_publish(XlCache *c, Block *b, Pos start) {
    if (!c->tags) return;
    pthread_mutex_lock(&registry);
    if (c->nstarts == c->starts_cap) {
        unsigned cap = c->starts_cap ? 2 * c->starts_cap : 4096;
        struct XlStart *p = realloc(c->starts, cap * sizeof(*p));
        if (p) { c->starts = p; c->starts_cap = cap; }
    }
    if (c->nstarts < c->starts_cap) c->starts[c->nstarts++] = (struct XlStart){start, b};
    pthread_mutex_unlock(&registry);
}

void xl_prof_retire(XlCache *c, Block *b) {
    if (!c->mix || !b->count) return;
    uint64_t n = b->count;
    const uint16_t *r = b->regs;
    atomic_fetch_add_explicit(&total_blocks, n, memory_order_relaxed);
    for (unsigned i = 0; i < XL_NTAGS; i++) atomic_fetch_add_explicit(&total_tags[i], n * r[R_TAGS + i], memory_order_relaxed);
    for (unsigned i = 0; i < XL_NBUCKETS; i++)
        atomic_fetch_add_explicit(&total_buckets[i], n * ((const uint8_t *)&r[R_BUCKETS])[i], memory_order_relaxed);
    for (unsigned i = 0; i < XL_NSPILLED; i++) atomic_fetch_add_explicit(&total_spill[i], n * r[R_SPILL + i], memory_order_relaxed);
    atomic_fetch_add_explicit(&total_share[0], n * (r[R_SHARE] & 255), memory_order_relaxed);
    atomic_fetch_add_explicit(&total_share[1], n * (r[R_SHARE] >> 8), memory_order_relaxed);
    b->count = 0;
}

static void retire_all(XlCache *c) {
    unsigned cursor = 0;
    for (Block *b; (b = (Block *)xl_table_next(c, &cursor));) xl_prof_retire(c, b);
}

void xl_prof_flush(XlCache *c) {
    if (!c->tags) return;
    retire_all(c);
    pthread_mutex_lock(&registry);
    c->nstarts = 0;
    pthread_mutex_unlock(&registry);
}

int xl_cache_enable_tags(XlCache *c, int mix) {
    if (c->end || c->profile || c->tags) return 0;
    void *p = mmap(NULL, c->map_bytes / 4, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);
    if (p == MAP_FAILED) return 0;
    pthread_mutex_lock(&registry);
    c->tags = p;
    c->mix = mix != 0;
    c->prof_next = tagged;
    tagged = c;
    pthread_mutex_unlock(&registry);
    return 1;
}

void xl_prof_free(XlCache *c) {
    if (!c->tags) return;
    retire_all(c);
    pthread_mutex_lock(&registry);
    for (XlCache **p = &tagged; *p; p = &(*p)->prof_next)
        if (*p == c) { *p = c->prof_next; break; }
    pthread_mutex_unlock(&registry);
    munmap(c->tags, c->map_bytes / 4);
    free(c->starts);
}

// Totals of retired, flushed and freed blocks, plus the live ones.
_Static_assert(XL_PROF_TOTALS == 4 + 2 * XL_NTAGS + XL_NBUCKETS + XL_NSPILLED, "totals layout");
void xl_prof_totals(uint64_t out[XL_PROF_TOTALS]) {
    pthread_mutex_lock(&registry);
    for (XlCache *c = tagged; c; c = c->prof_next) retire_all(c);
    pthread_mutex_unlock(&registry);
    unsigned k = 0;
    out[k++] = total_blocks;
    out[k++] = published;
    for (unsigned i = 0; i < XL_NTAGS; i++) out[k++] = total_tags[i];
    for (unsigned i = 0; i < XL_NTAGS; i++) out[k++] = static_words[i];
    for (unsigned i = 0; i < XL_NBUCKETS; i++) out[k++] = total_buckets[i];
    for (unsigned i = 0; i < XL_NSPILLED; i++) out[k++] = total_spill[i];
    out[k++] = total_share[0];
    out[k++] = total_share[1];
}

unsigned xl_prof_thread_self(void) {
#if defined(__APPLE__)
    return pthread_mach_thread_np(pthread_self());
#else
    return 0;
#endif
}

int xl_prof_sample(unsigned thread, XlSample *out) {
    memset(out, 0, sizeof(*out));
#if defined(__APPLE__)
    arm_thread_state64_t st;
    mach_msg_type_number_t count = ARM_THREAD_STATE64_COUNT;
    if (!thread || thread_get_state(thread, ARM_THREAD_STATE64, (thread_state_t)&st, &count) != KERN_SUCCESS) return 0;
    out->pc = arm_thread_state64_get_pc(st);
#else
    (void)thread;
    return 0;
#endif
    int kind = 0;
    pthread_mutex_lock(&registry);
    for (XlCache *c = tagged; c && !kind; c = c->prof_next) {
        uint64_t base = (uintptr_t)c->exec;
        if (out->pc < base || out->pc - base >= 4 * (uint64_t)c->end) continue;
        Pos pos = (Pos)((out->pc - base) / 4);
        out->tag = c->tags[pos];
        kind = 1;
        unsigned lo = 0, hi = c->nstarts;
        while (hi - lo > 1) {
            unsigned mid = (lo + hi) / 2;
            if (c->starts[mid].start <= pos) lo = mid; else hi = mid;
        }
        if (lo < c->nstarts && c->starts[lo].start <= pos) {
            const Block *b = c->starts[lo].block;
            Pos code = atomic_load_explicit(&b->code_plus1, memory_order_relaxed);
            if (code == c->starts[lo].start + 1 && pos < c->starts[lo].start + b->words) {
                out->guest_pc = b->pc;
                out->words = b->words;
                memcpy(out->mix, b->regs, sizeof(out->mix));
            }
        }
    }
    pthread_mutex_unlock(&registry);
    if (kind) return kind;
    Dl_info info;
    if (dladdr((void *)(uintptr_t)out->pc, &info) && info.dli_sname) out->symbol = info.dli_sname;
    return 2;
}
