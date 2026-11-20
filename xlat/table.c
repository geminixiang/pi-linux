#include "emit.h"
#include <assert.h>
#include <stdlib.h>
#include <string.h>

// A table generation may still be read by a dispatcher after the next is
// published. Retire it at the next stopped flush, not in the translator.
struct BlockTable {
    BlockTable *older;
    unsigned bits;
    _Atomic(Block *) slots[];
};
_Static_assert(offsetof(XlCache, table) == XL_CACHE_TABLE && offsetof(XlCache, exec) == XL_CACHE_EXEC &&
               offsetof(XlCache, publication) == XL_CACHE_PUBLICATION, "assembly cache offsets");
_Static_assert(offsetof(BlockTable, bits) == XL_TABLE_BITS && offsetof(BlockTable, slots) == XL_TABLE_SLOTS, "assembly table offsets");
_Static_assert(offsetof(Block, pc) == XL_BLOCK_KEY && offsetof(Block, code_plus1) == XL_BLOCK_POS, "assembly block offsets");
enum { SLAB_BLOCKS = 512 };
struct BlockSlab {
    BlockSlab *older;
    unsigned used;
    Block entries[SLAB_BLOCKS];
};

static unsigned capacity(const BlockTable *t) { return 1u << t->bits; }
static size_t table_bytes(unsigned bits) {
    return sizeof(BlockTable) + ((size_t)1 << bits) * sizeof(_Atomic(Block *));
}
static BlockTable *table_new(XlCache *cache, BlockTable *older) {
    unsigned bits = older ? older->bits + 1 : INITIAL_BLOCK_BITS;
    size_t bytes = table_bytes(bits);
    BlockTable *t = malloc(bytes);
    if (!t) return NULL;
    t->bits = bits;
    t->older = older;
    for (unsigned i = 0; i < capacity(t); i++) atomic_init(&t->slots[i], NULL);
    cache->metadata_bytes += bytes;
    return t;
}
static void table_free(XlCache *cache, BlockTable *t) {
    cache->metadata_bytes -= table_bytes(t->bits);
    free(t);
}
static _Atomic(Block *) *probe(BlockTable *t, uint64_t pc) {
    uint64_t hash = (pc >> 2) * XL_BLOCK_HASH;
    unsigned i = hash >> (64 - t->bits);
    for (;;) {
        Block *b = atomic_load_explicit(&t->slots[i], memory_order_acquire);
        if (!b || b->pc == pc) return &t->slots[i];
        i = (i + 1) & (capacity(t) - 1);
    }
}

bool xl_table_init(XlCache *cache) {
    BlockTable *t = table_new(cache, NULL);
    if (!t) return false;
    atomic_init(&cache->table, t);
    return true;
}

static void drop_slabs(XlCache *cache) {
    while (cache->blocks) {
        BlockSlab *s = cache->blocks;
        cache->blocks = s->older;
        cache->metadata_bytes -= sizeof(*s);
        free(s);
    }
}

void xl_table_clear(XlCache *cache) {
    BlockTable *current = atomic_load_explicit(&cache->table, memory_order_relaxed);
    while (current->older) {
        BlockTable *t = current->older;
        current->older = t->older;
        table_free(cache, t);
    }
    for (unsigned i = 0; i < capacity(current); i++)
        atomic_store_explicit(&current->slots[i], NULL, memory_order_relaxed);
    drop_slabs(cache);
    cache->nslots = cache->nlinks = 0;
}

void xl_table_drop(XlCache *cache) {
    BlockTable *t = atomic_load_explicit(&cache->table, memory_order_relaxed);
    while (t) {
        BlockTable *older = t->older;
        table_free(cache, t);
        t = older;
    }
    drop_slabs(cache);
    free(cache->links);
}

bool xl_table_reserve(XlCache *cache) {
    BlockTable *current = atomic_load_explicit(&cache->table, memory_order_relaxed);
    if (cache->nslots + 3 > capacity(current) * 3 / 4) {
        BlockTable *t = table_new(cache, current);
        if (!t) return false;
        for (unsigned i = 0; i < capacity(current); i++) {
            Block *b = atomic_load_explicit(&current->slots[i], memory_order_relaxed);
            if (b) atomic_store_explicit(probe(t, b->pc), b, memory_order_relaxed);
        }
        xl_test_hook(cache, XL_TABLE_PREPARED);
        atomic_store_explicit(&cache->table, t, memory_order_release);
    }
    if (!cache->blocks || cache->blocks->used + 3 > SLAB_BLOCKS) {
        BlockSlab *s = malloc(sizeof(*s));
        if (!s) return false;
        s->older = cache->blocks;
        s->used = 0;
        cache->blocks = s;
        cache->metadata_bytes += sizeof(*s);
    }
    return xl_links_reserve(cache, 2);
}

bool xl_links_reserve(XlCache *cache, unsigned n) {
    if (cache->nlinks + n <= cache->link_cap) return true;
    unsigned cap = cache->link_cap ? cache->link_cap * 2 : 1024;
    Link *p = realloc(cache->links, cap * sizeof(*p));
    if (!p) return false;
    cache->links = p;
    cache->metadata_bytes += (cap - cache->link_cap) * sizeof(*p);
    cache->link_cap = cap;
    return true;
}

Pos xl_lookup(const XlCache *cache, uint64_t pc) {
    BlockTable *t = atomic_load_explicit(&cache->table, memory_order_acquire);
    Block *b = atomic_load_explicit(probe(t, pc), memory_order_acquire);
    // Another key may have filled a slot that probe observed empty.
    return b && b->pc == pc ? atomic_load_explicit(&b->code_plus1, memory_order_acquire) : 0;
}
Block *block_slot(XlCache *cache, uint64_t pc) {
    BlockTable *t = atomic_load_explicit(&cache->table, memory_order_relaxed);
    _Atomic(Block *) *slot = probe(t, pc);
    Block *b = atomic_load_explicit(slot, memory_order_relaxed);
    if (b) return b;
    assert(cache->blocks && cache->blocks->used < SLAB_BLOCKS);
    b = &cache->blocks->entries[cache->blocks->used++];
    memset(b, 0, sizeof(*b));
    b->pc = pc;
    atomic_init(&b->code_plus1, 0);
    atomic_store_explicit(slot, b, memory_order_release);
    cache->nslots++;
    return b;
}
Block *xl_table_next(const XlCache *cache, unsigned *cursor) {
    BlockTable *t = atomic_load_explicit(&cache->table, memory_order_relaxed);
    while (*cursor < capacity(t)) {
        Block *b = atomic_load_explicit(&t->slots[(*cursor)++], memory_order_relaxed);
        if (b) return b;
    }
    return NULL;
}
