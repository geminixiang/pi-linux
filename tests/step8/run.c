// Step 8 only: run one StoreFs command with an explicit guest pool and deadline.
#include "pilinux.h"
#include <fcntl.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <time.h>
#include <unistd.h>

static double now(void) {
    struct timespec ts;
    if (clock_gettime(CLOCK_MONOTONIC, &ts)) abort();
    return (double)ts.tv_sec + (double)ts.tv_nsec / 1e9;
}

int main(int argc, char **argv) {
    if (argc < 6) {
        fprintf(stderr, "usage: run STORE RAM_MIB TIMEOUT_MS LOG /PROGRAM [ARGS...]\n");
        return 2;
    }
    const char *const env[] = {"PATH=/bin:/usr/bin:/sbin:/usr/sbin", "HOME=/root", "LC_ALL=C", NULL};
    int log_fd = open(argv[4], O_WRONLY | O_CREAT | O_TRUNC, 0600);
    if (log_fd < 0) { perror(argv[4]); return 2; }
    const char *dns[] = {"1.1.1.1"};
    struct pl_config cfg = { .abi = PL_ABI_VERSION, .store_dir = argv[1], .cpus = 4,
        .ram_bytes = (uint64_t)strtoul(argv[2], NULL, 10) << 20, .log_fd = log_fd,
        .dns = dns, .ndns = 1 };
    struct pl_spawn spawn = { .argv = (const char *const *)&argv[5], .envp = env, .cwd = "/",
        .stdin_fd = -1, .stdout_fd = 1, .stderr_fd = 2 };
    pl_instance *inst;
    pl_proc *proc;
    int status = 0;
    double start = now();
    int rc = pl_open(&cfg, &inst);
    if (rc) { fprintf(stderr, "pl_open: %d\n", rc); return 2; }
    double opened = now();
    rc = pl_spawn(inst, &spawn, &proc);
    if (!rc) {
        rc = pl_wait(proc, strtoll(argv[3], NULL, 10), &status);
        if (rc) pl_kill(proc, 9);
        pl_proc_free(proc);
    }
    double done = now();
    int closed = pl_close(inst);
    double end = now();
    fprintf(stderr, "wall %.6f incl_close %.6f api %d close %d status %d\n",
        done - start, end - start, rc, closed, status);
    fprintf(stderr, "open %.6f command %.6f close %.6f\n", opened - start, done - opened, end - done);
    close(log_fd);
    if (rc == -110) return 124;
    if (rc || closed) return 2;
    return (status & 127) ? 128 + (status & 127) : status >> 8;
}
