// Check the exported C ABI against the shared library, not Rust internals.
#include "pilinux.h"
#include <assert.h>
#include <signal.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>
#include <unistd.h>

enum { LINUX_EROFS = 30, LINUX_ETIMEDOUT = 110 };

static int find(void *ctx, const char *name, uint64_t ino, uint32_t type) {
    (void)ino;
    if (strcmp(name, "embed-read") != 0) return 0;
    assert(type == 8); // Linux DT_REG
    *(int *)ctx = 1;
    return 1;
}

static pl_proc *spawn(pl_instance *inst, int in, int out, int timed) {
    const char *argv[] = {"/build/embed-read", NULL};
    const struct pl_spawn args = {argv, NULL, "/", in, out, -1};
    pl_proc *p = NULL;
    assert((timed ? pl_test_spawn_timed(inst, &args, &p) : pl_spawn(inst, &args, &p)) == 0 && p);
    return p;
}

int main(void) {
    alarm(15);
    const struct pl_mount mount = {".", "/", PL_MOUNT_RDONLY};
    struct pl_config config = {.store_dir = "build", .log_fd = -1,
                               .mounts = &mount, .nmounts = 1};
    pl_instance *inst = NULL;
    assert(pl_open(&config, &inst) == PL_E_ABI && !inst);
    config.abi = PL_ABI_VERSION;
    assert(pl_open(&config, &inst) == 0 && inst);

    struct pl_stat st = {0};
    assert(pl_stat(inst, "/build/embed-read", &st) == 0 && st.size > 64);
    int found = 0;
    assert(pl_readdir(inst, "/build", find, &found) == 0 && found);
    pl_file *f = NULL;
    assert(pl_file_open(inst, "/build/embed-read", 0, 0, &f) == 0 && f);
    unsigned char elf[4] = {0};
    assert(pl_file_read(f, elf, sizeof elf, 0) == 4 && memcmp(elf, "\177ELF", 4) == 0);
    assert(pl_file_write(f, elf, sizeof elf, 0) == -LINUX_EROFS);

    int in[2], out[2], status = -1;
    assert(pipe(in) == 0 && pipe(out) == 0);
    pl_proc *p = spawn(inst, in[0], out[1], 1);
    uint64_t cpu_ns = 0;
    assert(pl_test_cpu_ns(p, &cpu_ns) < 0 && cpu_ns == 0);
    close(in[0]);
    close(out[1]);
    assert(pl_wait(p, 0, &status) == -LINUX_ETIMEDOUT && status == -1);
    assert(write(in[1], "X", 1) == 1);
    assert(pl_wait(p, 5000, &status) == 0 && status == (7 << 8));
    assert(pl_test_cpu_ns(p, &cpu_ns) == 0 && cpu_ns > 0);
    assert(read(out[0], elf, 1) == 1 && elf[0] == 'X');
    assert(read(out[0], elf, 1) == 0);
    close(in[1]);
    close(out[0]);
    pl_proc_free(p);

    assert(pipe(in) == 0);
    p = spawn(inst, in[0], -1, 0);
    close(in[0]);
    assert(pl_test_cpu_ns(p, &cpu_ns) < 0);
    assert(pl_kill(p, SIGKILL) == 0 && pl_wait(p, 5000, &status) == 0 && status == SIGKILL);
    close(in[1]);
    pl_proc_free(p);

    assert(pipe(in) == 0);
    p = spawn(inst, in[0], -1, 0);
    close(in[0]);
    assert(pl_test_fault(inst, PL_TEST_PANIC) == PL_E_FAILED);
    assert(strstr(pl_last_error(inst), "injected Linux-layer panic"));
    assert(pl_wait(p, 5000, &status) == PL_E_FAILED);
    assert(pl_stat(inst, "/build/embed-read", &st) == PL_E_FAILED);
    assert(pl_file_read(f, elf, sizeof elf, 0) == PL_E_FAILED);
    assert(pl_close(inst) == 0);
    assert(pl_file_close(f) == 0);
    close(in[1]);
    pl_proc_free(p);

    assert(pl_open(&config, &inst) == 0 && inst);
    assert(pl_close(inst) == 0);
    puts("C ABI: files, descriptor ownership/EOF, timeout/status, kill, panic and reopen");
}
