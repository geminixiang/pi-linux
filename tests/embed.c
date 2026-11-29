// Check the exported C ABI against the shared library, not Rust internals.
#include "pilinux.h"
#include <assert.h>
#include <signal.h>
#include <stddef.h>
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

// pilinux.h as this compiler sees it against the library's hand-written copy
// (kernel/src/api.rs), in pl_test_abi's order: a field moved or a flag renumbered on one
// side only fails here, not in an embedder.
static void check_abi(void) {
#define FIELDS(s, ...) sizeof(struct s), __VA_ARGS__
#define AT(s, f) offsetof(struct s, f)
    const uint64_t header[] = {
        FIELDS(pl_mount, AT(pl_mount, host_dir), AT(pl_mount, guest_path), AT(pl_mount, flags)),
        FIELDS(pl_config, AT(pl_config, abi), AT(pl_config, store_dir), AT(pl_config, ram_bytes), AT(pl_config, max_tasks),
               AT(pl_config, cpus), AT(pl_config, log_fd), AT(pl_config, mounts), AT(pl_config, nmounts), AT(pl_config, dns),
               AT(pl_config, ndns), AT(pl_config, flags)),
        FIELDS(pl_spawn, AT(pl_spawn, argv), AT(pl_spawn, envp), AT(pl_spawn, cwd), AT(pl_spawn, stdin_fd),
               AT(pl_spawn, stdout_fd), AT(pl_spawn, stderr_fd)),
        FIELDS(pl_stat, AT(pl_stat, ino), AT(pl_stat, size), AT(pl_stat, mode), AT(pl_stat, uid), AT(pl_stat, gid)),
        PL_ABI_VERSION, -PL_E_ARG, -PL_E_ABI, -PL_E_FAILED, PL_MOUNT_RDONLY, PL_MOUNT_NOMODE,
        PL_FAULT_GUARD, PL_CACHE_DUAL, PL_STORE_BOOTSTRAP,
        PL_O_RDONLY, PL_O_WRONLY, PL_O_RDWR, PL_O_CREAT, PL_O_EXCL, PL_O_TRUNC, PL_O_APPEND,
        PL_TEST_PANIC, PL_TEST_WILD,
    };
    enum { N = sizeof header / sizeof *header };
    uint64_t library[N + 1] = {0};
    assert(pl_test_abi(NULL, 0) == PL_E_ARG);
    int n = pl_test_abi(library, N + 1);
    for (int i = 0; i < N && i < n; i++) {
        if (header[i] != library[i]) {
            fprintf(stderr, "pilinux.h and kernel/src/api.rs disagree at value %d: %llu and %llu\n",
                    i, (unsigned long long)header[i], (unsigned long long)library[i]);
            assert(header[i] == library[i]);
        }
    }
    assert(n == N);
}

int main(void) {
    alarm(15);
    check_abi();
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
