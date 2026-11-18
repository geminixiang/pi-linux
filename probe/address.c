#include "cpu.h"

#include <inttypes.h>
#include <stdio.h>
#include <string.h>
#include <sys/mman.h>

#define GUEST_LIMIT (UINT64_C(1) << 48)
#define PAGE_MASK (~(uint64_t)(PAGE_SIZE - 1))

// ELF64 little-endian header layout (System V ABI).
typedef struct {
    unsigned char ident[16];
    uint16_t type, machine;
    uint32_t version;
    uint64_t entry, phoff, shoff;
    uint32_t flags;
    uint16_t ehsize, phentsize, phnum, shentsize, shnum, shstrndx;
} Ehdr;
typedef struct {
    uint32_t type, flags;
    uint64_t offset, vaddr, paddr, filesz, memsz, align;
} Phdr;
_Static_assert(sizeof(Ehdr) == 64 && sizeof(Phdr) == 56, "ELF64 layout");

static PageRun *walk(Cpu *cpu, uint64_t address, unsigned perms) {
    uint64_t page = address & PAGE_MASK;
    PageRun *p = &cpu->runs[cpu->recent];
    if (page < p->start || page >= p->end) {
        for (size_t i = 0; i < cpu->nruns; i++) {
            p = &cpu->runs[i];
            if (page >= p->start && page < p->end) goto found;
        }
        fail("unmapped guest address 0x%" PRIx64, address);
    }
found:
    cpu->recent = (size_t)(p - cpu->runs);
    if ((p->perms & perms) != perms)
        fail("guest permission fault at 0x%" PRIx64 " (need %u, have %u)", address, perms, p->perms);
    return p;
}

const void *guest_page(Cpu *cpu, uint64_t address, unsigned perms) {
    return (void *)(address + walk(cpu, address, perms)->addend);
}

static unsigned char *resolve(Cpu *cpu, uint64_t address, unsigned perm) {
    uint64_t page = address & PAGE_MASK;
    // Fold in the next group of VPN bits; mirror the JIT in memory().
    uint64_t mixed = address ^ (address >> TLB_BITS);
    TlbEntry *entry = &cpu->tlb[(mixed >> PAGE_BITS) & ((1 << TLB_BITS) - 1)];
    if ((entry->tag & PAGE_MASK) == page && (entry->tag & perm)) {
        if (cpu->stats) cpu->hits++;
    } else {
        if (cpu->stats) cpu->misses++;
        PageRun *p = walk(cpu, address, perm);
        *entry = (TlbEntry){page | p->perms, p->addend};
    }
    return (unsigned char *)(address + entry->addend);
}

void *mmu_access(Cpu *cpu, uint64_t address, uint64_t operation) {
    if (!operation) {
        memcpy(cpu->split_lo, cpu->split, cpu->split_first);
        memcpy(cpu->split_hi, cpu->split + cpu->split_first, cpu->split_size - cpu->split_first);
        return NULL;
    }
    unsigned bytes = operation & 255, perm = operation >> 8;
    unsigned char *lo = resolve(cpu, address, perm);
    size_t first = PAGE_SIZE - (address & (PAGE_SIZE - 1));
    if (bytes <= first) return lo;

    unsigned char *hi = resolve(cpu, address + first, perm);
    if (perm == READ) {
        memcpy(cpu->split, lo, first);
        memcpy(cpu->split + first, hi, bytes - first);
    } else {
        cpu->split_lo = lo;
        cpu->split_hi = hi;
        cpu->split_size = bytes;
        cpu->split_first = first;
    }
    return cpu->split;
}

static void *map_run(Cpu *cpu, uint64_t addr, uint64_t size, unsigned perms) {
    if (!size || addr >= GUEST_LIMIT || size > GUEST_LIMIT - addr || size > (512u << 20))
        fail("invalid guest mapping");
    uint64_t start = addr & PAGE_MASK, end = (addr + size + PAGE_SIZE - 1) & PAGE_MASK;
    for (size_t i = 0; i < cpu->nruns; i++) {
        PageRun *p = &cpu->runs[i];
        if (start < p->end && end > p->start) fail("overlapping PT_LOAD pages");
    }
    if (cpu->nruns == sizeof cpu->runs / sizeof *cpu->runs) fail("too many guest mappings");
    if ((perms & (WRITE | EXEC)) == (WRITE | EXEC)) fail("writable executable guest pages");
    void *host = mmap(NULL, end - start, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);
    if (host == MAP_FAILED) fail("guest mmap failed");
    uintptr_t addend = (uintptr_t)host - start;
    cpu->runs[cpu->nruns++] = (PageRun){start, end, addend, perms};
    return (void *)(addr + addend);
}

static void read_at(FILE *f, uint64_t off, void *out, size_t n, uint64_t end) {
    if (off > end || n > end - off || fseeko(f, (off_t)off, SEEK_SET) || fread(out, 1, n, f) != n)
        fail("truncated ELF");
}

void load_elf(Cpu *cpu, const char *path) {
    FILE *f = fopen(path, "rb");
    if (!f || fseeko(f, 0, SEEK_END)) fail("cannot open ELF: %s", path);
    off_t end = ftello(f);
    if (end < 0) fail("cannot stat ELF: %s", path);
    Ehdr e;
    read_at(f, 0, &e, sizeof e, end);
    if (memcmp(e.ident, "\177ELF\2\1\1", 7) || e.machine != 183 || e.type != 2 || e.version != 1 ||
        e.ehsize != sizeof e || e.phentsize != sizeof(Phdr) || e.phnum > 32)
        fail("not a static little-endian AArch64 executable");
    if (e.phoff > (uint64_t)end || e.phnum * sizeof(Phdr) > (uint64_t)end - e.phoff) fail("truncated ELF headers");
    for (unsigned i = 0; i < e.phnum; i++) {
        Phdr p;
        read_at(f, e.phoff + i * sizeof p, &p, sizeof p, end);
        if (p.type == 2 || p.type == 3 || p.type == 7) fail("dynamic ELF or TLS not supported");
        if (p.type != 1 || !p.memsz) continue;
        if (p.filesz > p.memsz || ((p.offset ^ p.vaddr) & (PAGE_SIZE - 1))) fail("invalid PT_LOAD");
        unsigned perms = ((p.flags & 4) ? READ : 0) | ((p.flags & 2) ? WRITE : 0) | ((p.flags & 1) ? EXEC : 0);
        void *host = map_run(cpu, p.vaddr, p.memsz, perms);
        if (p.filesz) read_at(f, p.offset, host, p.filesz, end);
    }
    fclose(f);
    if (!cpu->nruns || (e.entry & 3)) fail("invalid ELF entry");
    guest_page(cpu, e.entry, EXEC);
    cpu->pc = e.entry;

    const uint64_t top = UINT64_C(0x7fff00000000), stack_size = 4u << 20;
    void *stack = map_run(cpu, top - stack_size, stack_size, READ | WRITE);
    size_t len = strlen(path) + 1;
    if (len > stack_size - 64) fail("argv too long");
    uint64_t argv0 = top - len;
    cpu->sp = (argv0 - 6 * sizeof(uint64_t)) & ~UINT64_C(15);
    memcpy((char *)stack + (argv0 - (top - stack_size)), path, len);
    // argc, argv[0], argv terminator, envp terminator, AT_NULL + value.
    uint64_t words[] = {1, argv0, 0, 0, 0, 0};
    memcpy((char *)stack + (cpu->sp - (top - stack_size)), words, sizeof words);
}
