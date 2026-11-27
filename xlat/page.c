#include "emit.h"
#include <assert.h>
#include <stdlib.h>
#include <string.h>

// Published blocks by the guest page they were translated from, and their
// retirement when that page stops being valid code (docs/code-invalidation.md).
// All of it is written under the translator mutex or under the stop, and is
// never read by generated code or by the lock-free lookup.
enum { INITIAL_PAGE_BITS = 8, RETIRED_FLOOR = 1 << 20 };

static unsigned capacity(const XlCache *cache) { return cache->pages ? 1u << cache->page_bits : 0; }

static PageSlot *page_slot(PageSlot *slots, unsigned bits, uint64_t page) {
    unsigned i = ((page >> GUEST_PAGE_BITS) * XL_BLOCK_HASH) >> (64 - bits);
    while (slots[i].key && slots[i].key != (page | 1)) i = (i + 1) & ((1u << bits) - 1);
    return &slots[i];
}

bool xl_pages_reserve(XlCache *cache) {
    unsigned cap = capacity(cache);
    if (cache->npages + 1 <= cap * 3 / 4) return true;
    unsigned bits = cap ? cache->page_bits + 1 : INITIAL_PAGE_BITS;
    PageSlot *slots = calloc((size_t)1 << bits, sizeof(*slots));
    if (!slots) return false;
    for (unsigned i = 0; i < cap; i++) {
        PageSlot old = cache->pages[i];
        if (old.key) *page_slot(slots, bits, old.key & GUEST_PAGE_MASK) = old;
    }
    free(cache->pages);
    cache->metadata_bytes += (((size_t)1 << bits) - cap) * sizeof(*slots);
    cache->pages = slots;
    cache->page_bits = bits;
    return true;
}

void xl_pages_add(XlCache *cache, Block *b) {
    uint64_t page = b->pc & GUEST_PAGE_MASK;
    PageSlot *slot = page_slot(cache->pages, cache->page_bits, page);
    if (!slot->key) {
        slot->key = page | 1;
        cache->npages++;
    }
    b->page_next = slot->first;
    slot->first = b;
}

void xl_pages_clear(XlCache *cache) {
    if (cache->pages) memset(cache->pages, 0, capacity(cache) * sizeof(*cache->pages));
    cache->npages = 0;
}

void xl_pages_drop(XlCache *cache) { free(cache->pages); }

// The exit stub of an edge: load the guest pc and leave to the dispatcher.
// A guest pc is below 2^39, so the stub is four to six words.
enum { STUB_MAX = 8 };
static unsigned exit_stub(uint64_t pc, uint32_t words[STUB_MAX]) {
    XlCache scratch = {.code = words};
    Gen g = {.jit = &scratch, .start = XL_DEAD_SITE};
    imm(&g, A, pc);
    leave(&g, XL_DISPATCH);
    return scratch.end;
}

// Under the stop. The block goes back to "not translated yet": its table entry
// loses its position, and its first word, the only word entered from outside
// the block, becomes a B to a stub that leaves with the block's guest pc.
// Incoming edges and indirect-cache entries are not searched.
static bool retire(XlCache *cache, Block *b, XlRetired *out) {
    Pos first = atomic_load_explicit(&b->code_plus1, memory_order_relaxed) - 1;
    uint32_t words[STUB_MAX];
    unsigned n = exit_stub(b->pc, words);
    bool inside = b->words > n;
    if (!xl_links_reserve(cache, 1)) return false;
    if (!inside && cache->map_bytes / 4 - cache->end < n) return false;
    Pos stub = inside ? first + 1 : cache->end;
    if (!inside) cache->end += n;
    atomic_store_explicit(&b->code_plus1, 0, memory_order_release);
    // The block's own waiting edges are words of the retired code, possibly
    // the first one. A later publication of their target must not patch them.
    for (unsigned i = 0; i < 2; i++) {
        if (b->out[i]) cache->links[b->out[i] - 1].site = XL_DEAD_SITE;
        b->out[i] = 0;
    }
    memcpy(&cache->code[stub], words, n * sizeof(*words));
    cache->code[first] = 0x14000000u | ((stub - first) & 0x03ffffffu);
#ifdef XL_TEST_HOOKS
    for (Pos p = inside ? stub + n : first + 1; p < first + b->words; p++) cache->code[p] = 0xd4200000u; // BRK
#endif
    xl_sync_code(cache, first, first + b->words);
    if (!inside) xl_sync_code(cache, stub, stub + n);
    // A later block for this pc redirects the old first word to itself.
    cache->links[cache->nlinks++] = (Link){first, b->forward};
    b->forward = cache->nlinks;
    xl_prof_retire(cache, b);
    if (cache->profile) {
        for (unsigned r = 0; r < 32; r++) cache->regs[r] += b->count * b->regs[r];
        b->count = 0;
        memset(b->regs, 0, sizeof(b->regs));
    }
    cache->retired += 4 * (uint64_t)(b->words + (inside ? 0 : n));
    out->blocks++;
    out->bytes += 4 * (uint64_t)b->words;
    b->words = 0;
    return true;
}

static bool retire_page(XlCache *cache, PageSlot *slot, XlRetired *out) {
    if (!slot->first) return true;
    out->pages++;
    while (slot->first) {
        Block *b = slot->first;
        if (!retire(cache, b, out)) return false;
        slot->first = b->page_next;
        b->page_next = NULL;
    }
    return true;
}

#ifdef XL_TEST_HOOKS
static int by_site(const void *a, const void *b) {
    Pos x = *(const Pos *)a, y = *(const Pos *)b;
    return (x > y) - (x < y);
}

// Every recorded site goes to its own stub or to the first word of a block,
// published or retired; every page list holds exactly the published blocks
// of that page.
static void audit(const XlCache *cache) {
    Pos *old = malloc((cache->nlinks + 1) * sizeof(*old));
    assert(old);
    unsigned nold = 0, published = 0, listed = 0, cursor = 0;
    for (const Block *b; (b = xl_table_next(cache, &cursor));) {
        Pos pos = atomic_load_explicit(&b->code_plus1, memory_order_relaxed);
        published += pos != 0;
        if (pos) assert(b->words && pos - 1 + b->words <= cache->end);
        else assert(!b->words && !b->out[0] && !b->out[1] && !b->page_next);
        for (unsigned link = b->forward; link; link = cache->links[link - 1].next) {
            Pos site = cache->links[link - 1].site;
            uint32_t w = cache->code[site], stub[STUB_MAX];
            assert((w & 0xfc000000u) == 0x14000000u);
            Pos to = site + (Pos)sext(bits(w, 0, 26), 26);
            // Older first words were forwarded to the code retired last.
            if (pos) assert(to == pos - 1);
            else if (link != b->forward) assert(to == cache->links[b->forward - 1].site);
            else assert(!memcmp(&cache->code[to], stub, exit_stub(b->pc, stub) * sizeof(*stub)));
            old[nold++] = site;
        }
    }
    qsort(old, nold, sizeof(*old), by_site);
    cursor = 0;
    for (const Block *b; (b = xl_table_next(cache, &cursor));) {
        for (unsigned link = b->pending; link; link = cache->links[link - 1].next) {
            Pos site = cache->links[link - 1].site;
            if (site == XL_DEAD_SITE) continue;
            assert(!atomic_load_explicit(&b->code_plus1, memory_order_relaxed));
            assert(cache->code[site] == 0x14000001u && !bsearch(&site, old, nold, sizeof(*old), by_site));
        }
    }
    for (unsigned i = 0; i < capacity(cache); i++) {
        for (const Block *b = cache->pages[i].first; b; b = b->page_next, listed++) {
            assert(atomic_load_explicit(&b->code_plus1, memory_order_relaxed));
            assert((b->pc & GUEST_PAGE_MASK) == (cache->pages[i].key & GUEST_PAGE_MASK));
        }
    }
    assert(listed == published);
    free(old);
}
#else
#define audit(cache) ((void)0)
#endif

enum XlInvalidation xl_cache_invalidate(XlCache *cache, uint64_t start, uint64_t len, XlRetired *out) {
    XlRetired ignored;
    if (!out) out = &ignored;
    *out = (XlRetired){0};
    // Free under the stop; taking it keeps one rule for the metadata.
    int locked = pthread_mutex_lock(&cache->translator);
    uint64_t first = start >> GUEST_PAGE_BITS, last = (start + len - 1) >> GUEST_PAGE_BITS;
    uint64_t pages = !len ? 0 : start + len - 1 < start ? UINT64_MAX : last - first + 1;
    unsigned cap = capacity(cache);
    bool ok = !locked;
    if (pages <= cap) {
        for (uint64_t i = 0; ok && i < pages; i++) {
            PageSlot *slot = page_slot(cache->pages, cache->page_bits, (first + i) << GUEST_PAGE_BITS);
            ok = retire_page(cache, slot, out);
        }
    } else {
        for (unsigned i = 0; ok && i < cap; i++) {
            PageSlot *slot = &cache->pages[i];
            if (slot->key && (slot->key >> GUEST_PAGE_BITS) - first < pages) ok = retire_page(cache, slot, out);
        }
    }
    if (out->blocks) {
        // Words changed that were not B: every task synchronises on its next entry.
        uint64_t publication = atomic_load_explicit(&cache->publication, memory_order_relaxed);
        assert(!(publication & 1));
        atomic_store_explicit(&cache->publication, publication + 2, memory_order_release);
    }
    uint64_t live = 4 * (uint64_t)cache->end - cache->retired;
    enum XlInvalidation result = !ok ? XL_FLUSHED_ERROR :
        cache->retired > (live > RETIRED_FLOOR ? live : RETIRED_FLOOR) ? XL_FLUSHED_BOUND : XL_RETIRED;
    if (result != XL_RETIRED) xl_cache_flush(cache);
    else {
        audit(cache);
        if (out->blocks) xl_cache_usage(cache);
    }
    if (!locked) pthread_mutex_unlock(&cache->translator);
    return result;
}
