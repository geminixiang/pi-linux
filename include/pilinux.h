#ifndef PILINUX_H
#define PILINUX_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

#define PL_ABI_VERSION 1
#define PL_E_ARG (-4096)
#define PL_E_ABI (-4097)
#define PL_E_FAILED (-4098)
#define PL_MOUNT_RDONLY 1u
#define PL_MOUNT_NOMODE 2u
#define PL_FAULT_GUARD 1u
#define PL_CACHE_DUAL 2u
/* Lay down the distro's on-disk tree before mounting /tmp, /dev, /proc and /run. */
#define PL_STORE_BOOTSTRAP 4u

typedef struct pl_instance pl_instance;
typedef struct pl_proc pl_proc;
typedef struct pl_file pl_file;

struct pl_mount {
    const char *host_dir, *guest_path;
    uint32_t flags;
};
struct pl_config {
    uint32_t abi;
    const char *store_dir;
    uint64_t ram_bytes;
    uint32_t max_tasks, cpus;
    int log_fd;
    const struct pl_mount *mounts;
    size_t nmounts;
    /* Numeric IPv4/IPv6 nameservers (up to 16); requires writable /etc.
       Zero entries leave /etc/resolv.conf unchanged. */
    const char *const *dns;
    size_t ndns;
    uint32_t flags;
};
struct pl_spawn {
    const char *const *argv, *const *envp;
    const char *cwd;
    int stdin_fd, stdout_fd, stderr_fd;
};
struct pl_stat {
    uint64_t ino, size;
    uint32_t mode, uid, gid;
};
typedef int (*pl_dirent_cb)(void *ctx, const char *name, uint64_t ino, uint32_t type);

/* With no mounts, the existing private directory is opened as a writable store.
 * The step-3 read-only HostFs mount at / is still accepted for compatibility.
 * A zero RAM limit selects the default; zero max_tasks selects 512.
 * Files and processes keep references to the instance after pl_close.
 * No call may race destruction of the handle it takes. */
int pl_open(const struct pl_config *, pl_instance **out);
int pl_close(pl_instance *);
/* NULL returns the calling thread's error. Non-NULL prefers the instance's
 * failure message. The returned pointer lasts until this thread's next call. */
const char *pl_last_error(pl_instance *);
/* argv/envp are NULL-terminated; envp may be NULL. cwd is NULL or absolute.
 * Standard stream descriptors are duplicated; -1 selects /dev/null. */
int pl_spawn(pl_instance *, const struct pl_spawn *, pl_proc **out);
/* timeout_ms is -1 for indefinite wait; timeout returns -ETIMEDOUT.
 * status receives the raw Linux wait status on success only. */
int pl_wait(pl_proc *, int64_t timeout_ms, int *status);
int pl_kill(pl_proc *, int signo);
void pl_proc_free(pl_proc *);

/* Guest Linux flags, not the host's <fcntl.h> values. */
#define PL_O_RDONLY 0
#define PL_O_WRONLY 1
#define PL_O_RDWR 2
#define PL_O_CREAT 0100
#define PL_O_EXCL 0200
#define PL_O_TRUNC 01000
#define PL_O_APPEND 02000
int pl_file_open(pl_instance *, const char *path, int flags, int mode, pl_file **out);
long pl_file_read(pl_file *, void *buf, size_t n, int64_t off);
long pl_file_write(pl_file *, const void *buf, size_t n, int64_t off);
int pl_file_close(pl_file *);
int pl_stat(pl_instance *, const char *path, struct pl_stat *out);
/* type is a Linux DT_* value. A nonzero callback result stops iteration. */
int pl_readdir(pl_instance *, const char *path, pl_dirent_cb cb, void *ctx);
int pl_mkdir(pl_instance *, const char *path, int mode);
int pl_remove(pl_instance *, const char *path);
int pl_rename(pl_instance *, const char *from, const char *to);

/* Test-only containment hooks, not used to run ordinary commands. */
#define PL_TEST_PANIC 1
#define PL_TEST_WILD 2
int pl_test_fault(pl_instance *, int kind);
/* Test-only measurement of root guest worker CPU (not child processes).
 * Call pl_test_cpu_ns after successful pl_wait on the timed handle. */
int pl_test_spawn_timed(pl_instance *, const struct pl_spawn *, pl_proc **out);
int pl_test_cpu_ns(pl_proc *, uint64_t *out);
/* Current and high-water frame pool bytes, excluding translator memory. For
 * a quiescent instance without live TmpFs data, audit also checks every ref. */
int pl_test_pool(pl_instance *, int audit, uint64_t out[2]);
/* Standalone fsck. Returns counts of tail bytes, garbage, torn and missing. */
int pl_test_fsck(const char *store_dir, uint64_t out[4]);
/* The library's own copy of this header's numbers: the size and field offsets of
 * pl_mount, pl_config, pl_spawn and pl_stat, then the constants (tests/embed.c has the
 * order). Writes at most n values and returns how many there are. */
int pl_test_abi(uint64_t *out, size_t n);

#ifdef __cplusplus
}
#endif
#endif
