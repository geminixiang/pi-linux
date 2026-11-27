/* pe_open from the command line, for the real Alpine install and its timing:
 *   embed-open STORE ROOTFS BUSYBOX LOADER PI_ENV [CMD ARGS...]
 * PI_ENV "-" installs no pi-env. Installs on first use, prints the open report, then runs CMD with this
 * process's stdin, stdout and stderr and exits with its status. */
#include "embed.h"
#include <errno.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

static long file_read(void *ctx, void *buf, size_t n) {
    size_t got = fread(buf, 1, n, ctx);
    return got ? (long)got : ferror(ctx) ? -EIO : 0;
}
static int file_rewind(void *ctx) { return fseek(ctx, 0, SEEK_SET) ? -errno : 0; }
static struct pe_source source(const char *path) {
    FILE *f = fopen(path, "rb");
    if (!f) { perror(path); exit(2); }
    return (struct pe_source){f, file_read, file_rewind};
}

int main(int argc, char **argv) {
    if (argc < 6) {
        fprintf(stderr, "usage: %s STORE ROOTFS BUSYBOX LOADER PI_ENV [CMD ARGS...]\n", argv[0]);
        return 2;
    }
    const char *dns[] = {"1.1.1.1"};
    struct pe_open_config cfg = {
        .store = argv[1], .rootfs = source(argv[2]), .busybox = source(argv[3]), .loader = source(argv[4]),
        .pi_env = strcmp(argv[5], "-") ? source(argv[5]) : (struct pe_source){0}, .log_fd = 2, .dns = getenv("EMBED_DNS") ? dns : NULL,
        .ndns = getenv("EMBED_DNS") ? 1 : 0,
    };
    if (getenv("EMBED_DNS")) dns[0] = getenv("EMBED_DNS");
    struct pe_open_result r;
    int rc = pe_open(&cfg, &r);
    if (rc) { fprintf(stderr, "pe_open %d: %s\n", rc, pe_last_error()); return 1; }
    fprintf(stderr, "embed-open: installed=%u install=%.1f ms open=%.1f ms\n", r.installed,
            r.install_ns / 1e6, r.open_ns / 1e6);
    int status = 0;
    if (argc > 6) {
        uint64_t proc;
        if ((rc = pe_spawn(r.handle, (const char *const *)argv + 6, NULL, "/", 0, 1, 2, &proc)) ||
            (rc = pe_wait(proc, -1, &status))) {
            fprintf(stderr, "run %d: %s\n", rc, pe_last_error());
            return 1;
        }
        pe_release(proc);
    }
    if ((rc = pe_close(r.handle))) { fprintf(stderr, "close %d: %s\n", rc, pe_last_error()); return 1; }
    return status & 0x7f ? 128 + (status & 0x7f) : status >> 8;
}
