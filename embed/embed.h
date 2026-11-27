/* Host side of pi-linux for an embedding app (pi-mobile's :linux service).
 *
 * A thin layer over pilinux.h that the JNI (embed/jni.c) and the Mac test share:
 * - handles are generation-checked table entries, so a stale or doubly closed
 *   handle fails with -EBADF instead of touching freed memory;
 * - pe_wait blocks only its own thread: pe_kill, pe_release and pe_close never
 *   wait for it, and pe_close makes every pending pe_wait return;
 * - pe_open installs the pinned Alpine minirootfs on first use (staged beside the
 *   store, renamed into place when complete, with a marker inside the guest) and
 *   refreshes pi-env when its source changes.
 * Errors are negative Linux errno values or PL_E_*; pe_last_error() describes the
 * calling thread's last failure. */
#ifndef PI_LINUX_EMBED_H
#define PI_LINUX_EMBED_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/* A byte stream: an Android asset or a host file. read returns bytes read, 0 at
 * the end, or a negative errno; rewind restarts it (pi-env is read twice when it
 * changed: once for its identity, once to install it). */
struct pe_source {
    void *ctx;
    long (*read)(void *ctx, void *buf, size_t n);
    int (*rewind)(void *ctx);
};

struct pe_open_config {
    /* Store directory; its parent must exist. "<store>.install" is reserved for
     * the staged first install and removed when a previous one was interrupted. */
    const char *store;
    /* First install only: the pinned minirootfs (gzip tar), and its BusyBox and musl
     * loader, which unpack it inside the guest. */
    struct pe_source rootfs, busybox, loader;
    /* Installed as /usr/local/bin/pi-env, gzip or plain; NULL read skips it. */
    struct pe_source pi_env;
    uint64_t ram_bytes;       /* 0: clamp(physical RAM / 8, 256 MiB, 1 GiB) */
    const char *const *dns;   /* numeric nameservers of the active network */
    size_t ndns;              /* 0 leaves /etc/resolv.conf as it is */
    int log_fd;               /* kernel diagnostics, or -1 */
};

#define PE_INSTALLED_ROOTFS 1u
#define PE_INSTALLED_PI_ENV 2u
struct pe_open_result {
    uint64_t handle;
    uint32_t installed;       /* PE_INSTALLED_* done by this call */
    uint64_t install_ns;      /* time spent installing (0 if nothing was) */
    uint64_t open_ns;         /* the open after any install, with the marker and pi-env checks */
};

int pe_open(const struct pe_open_config *, struct pe_open_result *out);
/* Waits only for calls in flight on this handle (spawn), never for guest work:
 * the guest is stopped, and every pending pe_wait returns. The handle is invalid
 * afterwards. */
int pe_close(uint64_t instance);

/* argv/envp are NULL-terminated; envp NULL gives the default environment
 * (PATH, HOME=/root, ...). cwd NULL is /. A -1 descriptor is /dev/null; the
 * descriptors are duplicated, so the caller closes its own. */
int pe_spawn(uint64_t instance, const char *const *argv, const char *const *envp, const char *cwd,
             int stdin_fd, int stdout_fd, int stderr_fd, uint64_t *proc);
/* timeout_ms -1 waits until exit; a timeout returns -110 (Linux ETIMEDOUT).
 * status is the raw Linux wait status. */
int pe_wait(uint64_t proc, int64_t timeout_ms, int *status);
/* Signals the command's process group. */
int pe_kill(uint64_t proc, int signo);
/* Ends the caller's use of proc; freed once a pending pe_wait returns. */
int pe_release(uint64_t proc);

const char *pe_last_error(void);
uint64_t pe_default_ram(void);

#ifdef __cplusplus
}
#endif
#endif
