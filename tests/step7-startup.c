// Same store and process, but a new instance (cold arena) for each pair.
#include "pilinux.h"
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <time.h>

static void check(int rc, const char *op) {
    if (rc == 0) return;
    fprintf(stderr, "%s: %d (%s)\n", op, rc, pl_last_error(NULL));
    exit(1);
}

static double now(void) {
    struct timespec ts;
    check(clock_gettime(CLOCK_MONOTONIC, &ts), "clock_gettime");
    return (double)ts.tv_sec + (double)ts.tv_nsec / 1e9;
}

static double start_python(pl_instance *instance) {
    const char *argv[] = { "/usr/bin/python3", "-c", "pass", NULL };
    const char *env[] = { "PATH=/bin:/usr/bin:/sbin:/usr/sbin", "HOME=/root", "LC_ALL=C", NULL };
    struct pl_spawn sp = { .argv = argv, .envp = env, .stdin_fd = -1, .stdout_fd = 1, .stderr_fd = 2 };
    pl_proc *p;
    int status;
    double start = now();
    check(pl_spawn(instance, &sp, &p), "spawn Python");
    check(pl_wait(p, 10000, &status), "wait for Python");
    double elapsed = now() - start;
    pl_proc_free(p);
    check(status, "Python exit status");
    return elapsed;
}

int main(int argc, char **argv) {
    if (argc != 3) {
        fprintf(stderr, "usage: %s STORE PAIRS\n", argv[0]);
        return 2;
    }
    int count = atoi(argv[2]);
    if (count < 1 || (count != 1 && getenv("PL_MEMORY_PROFILE"))) return 2;
    const struct pl_config cfg = {
        .abi = PL_ABI_VERSION, .store_dir = argv[1], .ram_bytes = UINT64_C(256) << 20, .log_fd = 2,
    };
    puts("open_seconds\tcold_seconds\twarm_seconds");
    for (int i = 0; i < count; i++) {
        pl_instance *instance;
        double start = now();
        check(pl_open(&cfg, &instance), "open store");
        double open = now() - start;
        double cold = start_python(instance);
        double warm = start_python(instance);
        printf("%.9f\t%.9f\t%.9f\n", open, cold, warm);
        check(pl_close(instance), "close store");
    }
}
