// The embedding layer (embed/embed.c) on the Mac: first install, its marker and
// idempotence, pi-env refresh, and a control path that a pending wait never blocks.
#include "embed.h"
#include "pilinux.h"
#include <assert.h>
#include <errno.h>
#include <pthread.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <time.h>
#include <unistd.h>
#include <zlib.h>

enum { LINUX_ETIMEDOUT = 110, KILLED = 9, ECHOED = 7 << 8 };

static void check(int ok, const char *what) {
    if (ok) return;
    fprintf(stderr, "embed-host: %s (last error: %s)\n", what, pe_last_error());
    exit(1);
}

static long file_read(void *ctx, void *buf, size_t n) {
    size_t got = fread(buf, 1, n, ctx);
    return got ? (long)got : ferror(ctx) ? -EIO : 0;
}
static int file_rewind(void *ctx) { return fseek(ctx, 0, SEEK_SET) ? -errno : 0; }
static struct pe_source source(const char *path) {
    FILE *f = fopen(path, "rb");
    check(f != NULL, path);
    return (struct pe_source){f, file_read, file_rewind};
}
static void done(struct pe_source *s) { if (s->ctx) fclose(s->ctx); }

static void write_file(const char *path, const char *text) {
    FILE *f = fopen(path, "wb");
    check(f && fputs(text, f) >= 0 && fclose(f) == 0, path);
}

static void gzip_file(const char *from, const char *to) {
    FILE *in = fopen(from, "rb");
    gzFile out = gzopen(to, "wb9");
    check(in && out, "gzip");
    char buf[4096];
    for (size_t n; (n = fread(buf, 1, sizeof buf, in));) check(gzwrite(out, buf, (unsigned)n) == (int)n, "gzwrite");
    fclose(in);
    check(gzclose(out) == Z_OK, "gzclose");
}

static double ms_since(const struct timespec *start) {
    struct timespec now;
    clock_gettime(CLOCK_MONOTONIC, &now);
    return (now.tv_sec - start->tv_sec) * 1e3 + (now.tv_nsec - start->tv_nsec) / 1e6;
}

static char store[512], tar_ok[512], tar_bad[512], loader[512], env_gz[512];
static const char *fake_tar, *echo_elf;

static int open_store(const char *rootfs, const char *pi_env, struct pe_open_result *result) {
    struct pe_open_config cfg = {.store = store, .log_fd = 2, .ram_bytes = 64 << 20};
    if (rootfs) {
        cfg.rootfs = source(rootfs);
        cfg.busybox = source(fake_tar);
        cfg.loader = source(loader);
    }
    if (pi_env) cfg.pi_env = source(pi_env);
    int rc = pe_open(&cfg, result);
    done(&cfg.rootfs); done(&cfg.busybox); done(&cfg.loader); done(&cfg.pi_env);
    return rc;
}

struct waiter { uint64_t proc; int rc, status; pthread_t thread; };
static void *wait_thread(void *arg) {
    struct waiter *w = arg;
    w->rc = pe_wait(w->proc, -1, &w->status);
    return NULL;
}

// The installed pi-env is the echo fixture: it reads one byte, echoes it, exits 7.
static void spawn_echo(uint64_t inst, int in[2], int out[2], struct waiter *w) {
    check(pipe(in) == 0 && pipe(out) == 0, "pipe");
    const char *argv[] = {"/usr/local/bin/pi-env", NULL};
    memset(w, 0, sizeof *w);
    check(pe_spawn(inst, argv, NULL, NULL, in[0], out[1], -1, &w->proc) == 0, "spawn pi-env");
    close(in[0]);
    close(out[1]);
    check(pthread_create(&w->thread, NULL, wait_thread, w) == 0, "pthread_create");
    usleep(50000);
}

static void echo_once(uint64_t inst) {
    int in[2], out[2], status;
    struct waiter w;
    spawn_echo(inst, in, out, &w);
    char c = 0;
    check(write(in[1], "X", 1) == 1 && read(out[0], &c, 1) == 1 && c == 'X', "echo through the installed pi-env");
    pthread_join(w.thread, NULL);
    check(w.rc == 0 && w.status == ECHOED, "exit status of the installed pi-env");
    check(pe_wait(w.proc, 0, &status) == 0 && status == ECHOED, "wait again after exit");
    check(pe_release(w.proc) == 0, "release");
    check(pe_wait(w.proc, 0, &status) == -EBADF, "a released process is stale");
    check(pe_release(w.proc) == -EBADF, "release twice");
    close(in[1]);
    close(out[0]);
}

int main(int argc, char **argv) {
    check(argc == 4, "usage: embed-host DIR FAKE_TAR ECHO_ELF");
    alarm(60);
    fake_tar = argv[2];
    echo_elf = argv[3];
    snprintf(store, sizeof store, "%s/store", argv[1]);
    snprintf(tar_ok, sizeof tar_ok, "%s/ok.tar.gz", argv[1]);
    snprintf(tar_bad, sizeof tar_bad, "%s/bad.tar.gz", argv[1]);
    snprintf(loader, sizeof loader, "%s/loader", argv[1]);
    snprintf(env_gz, sizeof env_gz, "%s/pi-env.gz", argv[1]);
    write_file(tar_ok, "ok");
    write_file(tar_bad, "bad");
    write_file(loader, "not a loader");
    gzip_file(echo_elf, env_gz);
    struct pe_open_result r;
    struct stat st;
    char staging[600];
    snprintf(staging, sizeof staging, "%s.install", store);

    // A failed unpack leaves no store, and its message names tar's output.
    check(open_store(tar_bad, env_gz, &r) == -EIO, "failed unpack fails the open");
    check(strstr(pe_last_error(), "fake tar: bad archive") != NULL, "tar's stderr in the message");
    check(stat(store, &st) != 0 && stat(staging, &st) == 0, "no store after a failed install");
    check(open_store(NULL, env_gz, &r) == PL_E_ARG, "no rootfs and no store");

    // First install replaces the interrupted one, then installs nothing again.
    check(open_store(tar_ok, env_gz, &r) == 0, "first install");
    check(r.installed == (PE_INSTALLED_ROOTFS | PE_INSTALLED_PI_ENV) && r.install_ns > 0, "first install report");
    check(stat(staging, &st) != 0, "staging renamed into place");
    echo_once(r.handle);
    check(pe_close(r.handle) == 0, "close");
    check(pe_close(r.handle) == -EBADF, "close twice");
    check(open_store(tar_ok, env_gz, &r) == 0 && r.installed == 0 && r.install_ns == 0, "reopen installs nothing");
    check(pe_close(r.handle) == 0, "close");
    check(open_store(NULL, NULL, &r) == 0 && r.installed == 0, "reopen without sources");
    check(pe_close(r.handle) == 0, "close");

    // A changed pi-env (here the same program, not compressed) is installed once.
    check(open_store(NULL, echo_elf, &r) == 0 && r.installed == PE_INSTALLED_PI_ENV, "pi-env refresh");
    echo_once(r.handle);
    check(pe_close(r.handle) == 0, "close");
    check(open_store(NULL, echo_elf, &r) == 0 && r.installed == 0, "no second refresh");

    // The control path is never behind a pending wait.
    int in[2], out[2], status;
    struct waiter w;
    spawn_echo(r.handle, in, out, &w);
    check(pe_wait(w.proc, 10, &status) == -LINUX_ETIMEDOUT, "wait timeout");
    struct timespec start;
    clock_gettime(CLOCK_MONOTONIC, &start);
    check(pe_kill(w.proc, 9) == 0, "kill during a wait");
    pthread_join(w.thread, NULL);
    check(w.rc == 0 && w.status == KILLED, "the wait sees the kill");
    printf("embed: kill to wait return %.1f ms\n", ms_since(&start));
    check(pe_release(w.proc) == 0, "release");
    close(in[1]); close(out[0]);

    spawn_echo(r.handle, in, out, &w);
    check(pe_release(w.proc) == 0, "release during a wait");
    check(pe_kill(w.proc, 9) == -EBADF, "kill after release");
    char c;
    check(write(in[1], "Y", 1) == 1 && read(out[0], &c, 1) == 1 && c == 'Y', "released process still runs");
    pthread_join(w.thread, NULL);
    check(w.rc == 0 && w.status == ECHOED, "pending wait outlives the release");
    close(in[1]); close(out[0]);

    spawn_echo(r.handle, in, out, &w);
    clock_gettime(CLOCK_MONOTONIC, &start);
    check(pe_close(r.handle) == 0, "close during a wait");
    double closed = ms_since(&start);
    pthread_join(w.thread, NULL);
    check(w.rc == 0 && w.status == KILLED, "close ends the pending wait");
    printf("embed: close with a blocked command %.1f ms, wait returned after %.1f ms\n", closed, ms_since(&start));
    const char *args[] = {"/bin/busybox", NULL};
    uint64_t proc;
    check(pe_spawn(r.handle, args, NULL, NULL, -1, -1, -1, &proc) == -EBADF, "spawn on a closed instance");
    check(pe_kill(w.proc, 9) != 0, "kill after close");
    check(pe_release(w.proc) == 0, "release after close");
    close(in[1]); close(out[0]);

    // A directory that is not an installed store is refused, never reused.
    snprintf(store, sizeof store, "%s/foreign", argv[1]);
    check(mkdir(store, 0700) == 0, "mkdir foreign");
    check(open_store(tar_ok, env_gz, &r) == -EINVAL, "foreign store refused");
    puts("embed: install, marker, pi-env refresh, kill/release/close during a wait");
    return 0;
}
