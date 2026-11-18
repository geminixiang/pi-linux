#include "cpu.h"

#include <errno.h>
#include <inttypes.h>
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

_Noreturn void fail(const char *fmt, ...) {
    va_list args;
    va_start(args, fmt);
    fputs("probe: ", stderr);
    vfprintf(stderr, fmt, args);
    va_end(args);
    fputc('\n', stderr);
    exit(1);
}

// The probe's only I/O is to the inherited stdout/stderr. Resolve each
// guest page separately; the next page need not be adjacent in host memory.
static uint64_t guest_write(Cpu *cpu) {
    uint64_t fd = cpu->x[0], address = cpu->x[1], count = cpu->x[2], done = 0;
    if (fd != STDOUT_FILENO && fd != STDERR_FILENO) return (uint64_t)-EBADF;
    while (done < count) {
        uint64_t n = PAGE_SIZE - (address & (PAGE_SIZE - 1));
        if (n > count - done) n = count - done;
        ssize_t written = write((int)fd, guest_page(cpu, address, READ), n);
        if (written < 0) return done ? done : (uint64_t)-errno;
        done += written;
        if ((uint64_t)written != n) break;
        address += n;
    }
    return done;
}

int main(int argc, char **argv) {
    static Cpu cpu;
    cpu.stage = 4;
    cpu.leave = guest_leave;
    cpu.mmu = guest_mmu;
    const char *path = NULL;
    for (int i = 1; i < argc; i++) {
        if (!strcmp(argv[i], "--stats")) cpu.stats = true;
        else if (!strncmp(argv[i], "--stage=", 8) && strlen(argv[i]) == 9 && argv[i][8] >= '1' && argv[i][8] <= '4')
            cpu.stage = argv[i][8] - '0';
        else if (!path && argv[i][0] != '-') path = argv[i];
        else fail("usage: probe [--stage=1..4] [--stats] <guest-elf>");
    }
    if (!path) fail("usage: probe [--stage=1..4] [--stats] <guest-elf>");
    for (size_t i = 0; i < sizeof cpu.ic / sizeof *cpu.ic; i++) cpu.ic[i].pc = UINT64_MAX;
    load_elf(&cpu, path);
    Jit *jit = jit_create();
    uint64_t exits = 0, indirect_exits = 0;
    for (;;) {
        const void *code = jit_block(jit, &cpu, cpu.pc);
        if (cpu.stage >= 4 && cpu.reason == INDIRECT) {
            size_t index = (cpu.pc >> 2) & ((1 << IC_BITS) - 1);
            cpu.ic[index] = (IcEntry){cpu.pc, code};
        }
        guest_enter(&cpu, code);
        if (cpu.stats) { exits++; indirect_exits += cpu.reason == INDIRECT; }
        if (cpu.reason != SYSCALL) continue;
        switch (cpu.x[8]) {
        case 64: cpu.x[0] = guest_write(&cpu); break;
        case 94:
            if (cpu.stats) {
                uint64_t lookups = cpu.hits + cpu.misses;
                fprintf(stderr, "blocks=%zu tlb_hits=%" PRIu64 " tlb_misses=%" PRIu64 " tlb_hit_rate=%.4f%% dispatcher_exits=%" PRIu64 " indirect_exits=%" PRIu64 "\n",
                        jit_count(jit), cpu.hits, cpu.misses, lookups ? 100.0 * cpu.hits / lookups : 0.0,
                        exits, indirect_exits);
            }
            return (int)(cpu.x[0] & 255);
        default: fail("unsupported syscall %" PRIu64 " at pc 0x%" PRIx64, cpu.x[8], cpu.pc - 4);
        }
    }
}
