// Exercise the ELF as discovered through the initial guest auxv, not a test ABI.
#include <stdint.h>
#include <stddef.h>

struct ehdr {
    unsigned char ident[16];
    uint16_t type, machine;
    uint32_t version;
    uint64_t entry, phoff, shoff;
    uint32_t flags;
    uint16_t ehsize, phsize, phnum, shsize, shnum, shnames;
};
struct phdr { uint32_t type, flags; uint64_t off, va, pa, size, mem, align; };
struct dyn { int64_t tag; uint64_t val; };
struct sym { uint32_t name; uint8_t info, other; uint16_t section; uint64_t value, size; };
struct timestamp { int64_t sec, fraction; };
typedef int (*clock_fn)(int, struct timestamp *);
typedef int (*timeofday_fn)(struct timestamp *, void *);

static long svc(long nr, long a, long b, long c) {
    register long x0 __asm__("x0") = a, x1 __asm__("x1") = b, x2 __asm__("x2") = c, x8 __asm__("x8") = nr;
    __asm__ volatile("svc #0" : "+r"(x0) : "r"(x1), "r"(x2), "r"(x8) : "memory");
    return x0;
}

static int equal(const char *a, const char *b) {
    while (*a && *a == *b) { ++a; ++b; }
    return *a == *b;
}

static int64_t ns(struct timestamp t) { return t.sec * INT64_C(1000000000) + t.fraction; }
static int near(int64_t a, int64_t b, int64_t limit) { return a >= b - limit && a <= b + limit; }

int check(uint64_t *stack) {
    const uint64_t *p = stack + 2 + stack[0];
    while (*p++) {} // skip environment
    uintptr_t base = 0;
    for (; p[0]; p += 2) if (p[0] == 33) base = p[1];
    if (!base) return 1;
    const struct ehdr *elf = (void *)base;
    if (elf->ident[0] != 0x7f || elf->type != 3 || elf->machine != 183 || elf->phsize != sizeof(struct phdr)) return 2;
    const struct phdr *ph = (void *)(base + elf->phoff);
    const struct dyn *dy = 0;
    for (unsigned i = 0; i < elf->phnum; i++) if (ph[i].type == 2) dy = (void *)(base + ph[i].va);
    if (!dy) return 3;
    const struct sym *syms = 0;
    const char *str = 0;
    const uint32_t *hash = 0;
    const uint16_t *versions = 0;
    for (; dy->tag; dy++) {
        if (dy->tag == 4) hash = (void *)(base + dy->val);
        if (dy->tag == 5) str = (void *)(base + dy->val);
        if (dy->tag == 6) syms = (void *)(base + dy->val);
        if (dy->tag == 0x6ffffff0) versions = (void *)(base + dy->val);
    }
    if (!hash || !str || !syms || !versions) return 4;
    clock_fn now = 0, res = 0;
    timeofday_fn tod = 0;
    for (uint32_t i = 1; i < hash[1]; i++) {
        if ((versions[i] & 0x7fff) != 2 || !syms[i].section) continue;
        const char *name = str + syms[i].name;
        uintptr_t addr = base + syms[i].value;
        if (equal(name, "__kernel_clock_gettime")) now = (clock_fn)addr;
        if (equal(name, "__kernel_clock_getres")) res = (clock_fn)addr;
        if (equal(name, "__kernel_gettimeofday")) tod = (timeofday_fn)addr;
    }
    if (!now || !res || !tod) return 5;
    int64_t last[8] = {0};
    for (int pass = 0; pass < 8; pass++) {
        const int ids[] = {0, 1, 7, 5, 6, 2, 3};
        for (unsigned i = 0; i < sizeof(ids) / sizeof(ids[0]); i++) {
            struct timestamp a, b, r;
            int id = ids[i];
            if (now(id, &a) || svc(113, id, (long)&b, 0) || !near(ns(a), ns(b), 125000000)) return 10 + id;
            if (a.fraction < 0 || a.fraction >= 1000000000 || (id != 0 && id != 5 && ns(a) < last[id])) return 30 + id;
            last[id] = ns(a);
            if (res(id, &a) || svc(114, id, (long)&r, 0) || ns(a) != ns(r)) return 20 + id;
        }
        struct timestamp a, b, delay = {0, 4000000};
        if (tod(&a, 0) || svc(169, (long)&b, 0, 0) || !near(a.sec * 1000000 + a.fraction, b.sec * 1000000 + b.fraction, 125000)) return 40;
        if (now(-1, &a) != -22 || res(-1, &a) != -22 || now(1, 0) != -14 || res(1, 0)) return 41;
        if (svc(101, (long)&delay, 0, 0)) return 42;
    }
    if (svc(226, base - 4096, 4096, 3) != -13) return 43; // vvar cannot be promoted to W
    if (svc(226, base - 4096, 4096, 1)) return 44;
    static const char ok[] = "vDSO ABI, clocks, fallback and vvar permissions: passed\n";
    svc(64, 1, (long)ok, sizeof(ok) - 1);
    return 0;
}

__asm__(".text\n.global _start\n_start:\nmov x0, sp\nbl check\nmov x8, #93\nsvc #0\n");
