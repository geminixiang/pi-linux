// Drive the writable ABI without using the host tree as guest storage.
#include "pilinux.h"
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

static void verify(int ok, const char *what) {
    if (ok) return;
    fprintf(stderr, "%s: %s\n", what, pl_last_error(NULL));
    exit(1);
}
#define OK(expr) verify((expr) == 0, #expr)

static pl_instance *open_store_mode(const char *dir, uint32_t flags) {
    struct pl_config cfg = { .abi = PL_ABI_VERSION, .store_dir = dir, .log_fd = 2, .flags = flags };
    pl_instance *inst = NULL;
    OK(pl_open(&cfg, &inst));
    return inst;
}

static pl_instance *open_store(const char *dir) { return open_store_mode(dir, 0); }

static pl_file *create(pl_instance *inst, const char *path, int mode) {
    pl_file *f = NULL;
    OK(pl_file_open(inst, path, PL_O_RDWR | PL_O_CREAT | PL_O_EXCL, mode, &f));
    return f;
}

static void copy(pl_instance *inst, const char *guest, const char *host, int mode) {
    FILE *src = fopen(host, "rb");
    verify(src != NULL, host);
    pl_file *dst = create(inst, guest, mode);
    unsigned char buf[65536];
    int64_t off = 0;
    for (size_t n; (n = fread(buf, 1, sizeof buf, src)) != 0;) {
        size_t done = 0;
        while (done < n) {
            long w = pl_file_write(dst, buf + done, n - done, off);
            verify(w > 0, "pl_file_write");
            done += (size_t)w;
            off += w;
        }
    }
    verify(!ferror(src), "read bootstrap file");
    fclose(src);
    OK(pl_file_close(dst));
}

static int guest(pl_instance *inst, const char *cwd, const char *const *argv) {
    const char *env[] = { "PATH=/bin:/usr/sbin:/usr/bin:/sbin", "HOME=/root", "LC_ALL=C", NULL };
    struct pl_spawn args = { .argv = argv, .envp = env, .cwd = cwd, .stdin_fd = -1,
                             .stdout_fd = 1, .stderr_fd = 2 };
    pl_proc *p;
    OK(pl_spawn(inst, &args, &p));
    int status;
    OK(pl_wait(p, -1, &status));
    pl_proc_free(p);
    if (status != 0 && status != (99 << 8)) fprintf(stderr, "guest wait status: %d\n", status);
    return status;
}

static int lookup_entry(void *ctx, const char *name, uint64_t ino, uint32_t ty) {
    if (strcmp(name, "probe") != 0) return 0;
    struct pl_stat st;
    OK(pl_stat(ctx, "/bin/probe", &st)); // callbacks run outside the kernel lock
    verify(st.ino == ino && ty == 8, "readdir type and inode");
    return 1;
}

static int find_proc(void *ctx, const char *name, uint64_t ino, uint32_t ty) {
    (void)ino;
    size_t n = strlen(name);
    if (n == 0 || n >= 12 || strspn(name, "0123456789") != n || strcmp(name, "1") == 0) return 0;
    verify(ty == 4, "numeric proc directory");
    memcpy(ctx, name, n + 1);
    return 1;
}

static void live_proc(pl_instance *inst) {
    int input[2], status;
    char pid[12] = "", path[64];
    OK(pipe(input));
    const char *argv[] = { "/bin/probe", "argument", NULL };
    struct pl_spawn spawn = { .argv = argv, .stdin_fd = input[0], .stdout_fd = -1, .stderr_fd = -1 };
    pl_proc *p;
    OK(pl_spawn(inst, &spawn, &p));
    OK(close(input[0]));
    OK(pl_readdir(inst, "/proc", find_proc, pid));
    verify(pid[0] != '\0', "enumerate live process");
    pl_file *f;
    char got[32];
    const char cmdline[] = "/bin/probe\0argument";
    snprintf(path, sizeof path, "/proc/%s/cmdline", pid);
    OK(pl_file_open(inst, path, PL_O_RDONLY, 0, &f));
    long n = pl_file_read(f, got, sizeof got, 0);
    verify(n == sizeof cmdline && !memcmp(got, cmdline, sizeof cmdline), "read live proc cmdline");
    OK(pl_file_close(f));
    snprintf(path, sizeof path, "/proc/%s/auxv", pid);
    OK(pl_file_open(inst, path, PL_O_RDONLY, 0, &f));
    uint64_t words[64];
    n = pl_file_read(f, words, sizeof words, 0);
    verify(n >= 32 && n % 16 == 0 && words[n/8 - 2] == 0 && words[n/8 - 1] == 0, "auxv terminator");
    int page_size = 0;
    for (long i = 0; i < n/8; i += 2) if (words[i] == 6) page_size = (int)words[i+1];
    verify(page_size == 4096, "auxv guest page size");
    OK(pl_file_close(f));
    struct pl_stat st;
    snprintf(path, sizeof path, "/proc/%s/stat", pid);
    OK(pl_stat(inst, path, &st));
    OK(pl_kill(p, 9));
    OK(pl_wait(p, 5000, &status));
    verify(status == 9, "kill live proc fixture");
    verify(pl_stat(inst, path, &st) == -2, "do not expose reaped processes");
    OK(close(input[1]));
    pl_proc_free(p);
}

static void selftest(const char *dir, const char *elf, const char *memfd) {
    pl_instance *inst = open_store(dir);
    OK(pl_mkdir(inst, "/bin", 0755));
    copy(inst, "/bin/probe", elf, 0755);
    pl_file *script = create(inst, "/bin/script", 0755);
    const char body[] = "#!/bin/probe\n";
    verify(pl_file_write(script, body, sizeof body - 1, 0) == sizeof body - 1, "write script");
    OK(pl_file_close(script));
    OK(pl_readdir(inst, "/bin", lookup_entry, inst));
    const char *args[] = { "./script", NULL };
    verify(guest(inst, "/bin", args) == (99 << 8), "run script from relative cwd");
    copy(inst, "/bin/memfd-test", memfd, 0755);
    const char *memfd_args[] = { "/bin/memfd-test", NULL };
    verify(guest(inst, "/", memfd_args) == (99 << 8), "run a memfd script through /proc/self/fd");
    pl_file *f = create(inst, "/tmpfile", 0644);
    verify(pl_file_write(f, "xyz", 3, 1) == 3, "write at offset");
    OK(pl_rename(inst, "/tmpfile", "/result"));
    OK(pl_remove(inst, "/result"));
    char contents[4];
    verify(pl_file_read(f, contents, sizeof contents, 0) == 4, "open file survives unlink");
    verify(memcmp(contents, "\0xyz", 4) == 0, "read sparse bytes");
    OK(pl_close(inst));
    inst = open_store(dir); // an old file handle must not retain the store lock
    verify(pl_file_read(f, contents, sizeof contents, 0) == PL_E_FAILED, "old file fails after close");
    OK(pl_file_close(f));
    verify(guest(inst, "/bin", args) == (99 << 8), "run after snapshot");
    struct pl_stat st;
    live_proc(inst);
    OK(pl_stat(inst, "/dev/shm/..", &st));
    OK(pl_stat(inst, "/dev/null", &st));
    verify((st.mode & 0170000) == 0020000, "device type");
    pl_file *zero;
    OK(pl_file_open(inst, "/dev/zero", PL_O_RDONLY, 0, &zero));
    verify(pl_file_read(zero, contents, sizeof contents, 0) == 4 && memcmp(contents, "\0\0\0", 4) == 0, "read /dev/zero");
    OK(pl_file_close(zero));
    f = create(inst, "/dev/shm/shmem", 0600);
    verify(pl_file_write(f, "tmp", 3, 0) == 3, "write TmpFs file");
    OK(pl_file_close(f));
    verify(pl_rename(inst, "/dev/shm/shmem", "/shmem") == -18, "cross-device rename");
    OK(pl_close(inst));
    inst = open_store(dir);
    verify(pl_stat(inst, "/dev/shm/shmem", &st) == -2, "TmpFs is not journaled");
    OK(pl_close(inst));
    puts("Writable C ABI: bytes, mounts, reentrant readdir, script exec, orphan and reopen");
}

static void dns_test(const char *dir) {
    pl_instance *inst = open_store(dir);
    OK(pl_mkdir(inst, "/etc", 0755));
    OK(pl_close(inst));
    const char *servers[] = {"127.0.0.1", "fe80::1%4"};
    struct pl_config cfg = { .abi = PL_ABI_VERSION, .store_dir = dir, .log_fd = 2,
                             .dns = servers, .ndns = 2 };
    OK(pl_open(&cfg, &inst));
    OK(pl_close(inst));
    servers[0] = "::1\noptions ignore";
    verify(pl_open(&cfg, &inst) == PL_E_ARG && inst == NULL, "reject DNS directive injection");
    inst = open_store(dir);
    pl_file *f;
    OK(pl_file_open(inst, "/etc/resolv.conf", PL_O_RDONLY, 0, &f));
    char contents[128];
    const char expected[] = "nameserver 127.0.0.1\nnameserver fe80::1%4\n";
    verify(pl_file_read(f, contents, sizeof contents, 0) == sizeof expected - 1 &&
           !memcmp(contents, expected, sizeof expected - 1), "read configured nameservers after reopen");
    OK(pl_file_close(f));
    OK(pl_close(inst));
}

static void install(const char *dir, const char *tar, const char *box, const char *musl) {
    pl_instance *inst = open_store_mode(dir, PL_STORE_BOOTSTRAP);
    OK(pl_mkdir(inst, "/bin", 0755));
    OK(pl_mkdir(inst, "/lib", 0755));
    copy(inst, "/bin/busybox", box, 0755);
    copy(inst, "/lib/ld-musl-aarch64.so.1", musl, 0755);
    copy(inst, "/.bootstrap.tar.gz", tar, 0600);
    const char *args[] = { "/bin/busybox", "tar", "-xzf", "/.bootstrap.tar.gz", NULL };
    verify(guest(inst, "/", args) == 0, "unpack minirootfs");
    OK(pl_remove(inst, "/.bootstrap.tar.gz"));
    OK(pl_close(inst));
}

static int status_exit(int status) { return status & 0x7f ? 128 + (status & 0x7f) : status >> 8; }

int main(int argc, char **argv) {
    if (argc == 5 && strcmp(argv[1], "--selftest") == 0) {
        selftest(argv[2], argv[3], argv[4]);
        dns_test(argv[2]);
    }
    else if (argc == 6 && strcmp(argv[1], "--install") == 0) install(argv[2], argv[3], argv[4], argv[5]);
    else if (argc == 5 && strcmp(argv[1], "--copy") == 0) {
        pl_instance *inst = open_store(argv[2]);
        copy(inst, argv[3], argv[4], 0644);
        OK(pl_close(inst));
    } else if (argc >= 5 && strcmp(argv[1], "--run") == 0) {
        pl_instance *inst = open_store(argv[2]);
        int status = guest(inst, argv[3], (const char *const *)argv + 4);
        OK(pl_close(inst));
        return status_exit(status);
    } else {
        fprintf(stderr, "usage: %s --selftest STORE ELF MEMFD_ELF | --install STORE ARCHIVE BUSYBOX MUSL | --copy STORE GUEST HOST | --run STORE CWD ARGV...\n", argv[0]);
        return 2;
    }
    return 0;
}
