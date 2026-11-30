// Host side of pi-linux for an embedding app; see embed.h and docs/embedding.md.
#include "embed.h"
#include "pilinux.h"
#include <errno.h>
#include <fcntl.h>
#include <ftw.h>
#include <limits.h>
#include <pthread.h>
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <time.h>
#include <unistd.h>
#include <zlib.h>

#define ROOTFS_ARCHIVE "/.rootfs.tar.gz"
#define MARKER "/etc/pi-linux/install"
#define MARKER_HEAD "pi-linux install 1\n"
#define PI_ENV "/usr/local/bin/pi-env"
enum { LINUX_EEXIST = 17, LINUX_ENOENT = 2 };

static __thread char message[1024];

const char *pe_last_error(void) { return message; }

__attribute__((format(printf, 2, 3)))
static int fail(int rc, const char *format, ...) {
    va_list args;
    va_start(args, format);
    vsnprintf(message, sizeof message, format, args);
    va_end(args);
    return rc;
}

// A failed pl_* call: its own message (the calling thread's) after our context.
static int report_kernel_error(int rc, const char *what) {
    const char *detail = pl_last_error(NULL);
    return fail(rc, "%s: %s", what, detail && *detail ? detail : "failed");
}

static uint64_t now_ns(void) {
    struct timespec ts;
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return (uint64_t)ts.tv_sec * 1000000000u + (uint64_t)ts.tv_nsec;
}

uint64_t pe_default_ram(void) {
    long pages = sysconf(_SC_PHYS_PAGES), size = sysconf(_SC_PAGESIZE);
    uint64_t ram = pages > 0 && size > 0 ? (uint64_t)pages * (uint64_t)size / 8 : 0;
    const uint64_t low = 256ull << 20, high = 1ull << 30;
    return ram < low ? low : ram > high ? high : ram;
}

/* ---- Handles ----
 * A handle is generation << 32 | kind << 16 | slot. Calls hold a reference to
 * their slot; closing marks it and the last reference frees it. The table lock
 * is held only for bookkeeping, never across a pl_* call. */
enum { SLOTS = 256, INSTANCE = 1, PROCESS = 2 };
struct slot {
    uint32_t generation, references;
    uint8_t kind, closing;
    void *object;
};
static struct slot table[SLOTS];
static pthread_mutex_t table_lock = PTHREAD_MUTEX_INITIALIZER;
static pthread_cond_t table_idle = PTHREAD_COND_INITIALIZER;

static uint64_t slot_handle(unsigned i) {
    return (uint64_t)table[i].generation << 32 | (uint64_t)table[i].kind << 16 | i;
}

static uint64_t slot_allocate(int kind, void *object) {
    uint64_t handle = 0;
    pthread_mutex_lock(&table_lock);
    for (unsigned i = 0; i < SLOTS; i++) {
        if (table[i].kind) continue;
        table[i].generation = (table[i].generation + 1) & 0x7fffffff;
        if (!table[i].generation) table[i].generation = 1;
        table[i].kind = (uint8_t)kind;
        table[i].closing = 0;
        table[i].references = 0;
        table[i].object = object;
        handle = slot_handle(i);
        break;
    }
    pthread_mutex_unlock(&table_lock);
    return handle;
}

static int slot_find(uint64_t handle, int kind) {
    unsigned i = handle & 0xffff;
    if (i >= SLOTS || table[i].kind != kind || table[i].closing || slot_handle(i) != handle) return -1;
    return (int)i;
}

// Takes a reference; returns the slot or -1 for a stale handle.
static int slot_acquire(uint64_t handle, int kind) {
    pthread_mutex_lock(&table_lock);
    int i = slot_find(handle, kind);
    if (i >= 0) table[i].references++;
    pthread_mutex_unlock(&table_lock);
    return i;
}

static void slot_clear(unsigned i) {
    table[i].kind = 0;
    table[i].object = NULL;
    pthread_cond_broadcast(&table_idle);
}

// Drops a reference; a released process is freed by its last user.
static void slot_release(int i) {
    void *dead = NULL;
    pthread_mutex_lock(&table_lock);
    if (--table[i].references == 0 && table[i].closing) {
        if (table[i].kind == PROCESS) {
            dead = table[i].object;
            slot_clear((unsigned)i);
        } else {
            pthread_cond_broadcast(&table_idle);
        }
    }
    pthread_mutex_unlock(&table_lock);
    if (dead) pl_proc_free(dead);
}

/* ---- Processes ---- */
static const char *const default_env[] = {
    "PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin",
    "HOME=/root", "USER=root", "LOGNAME=root", "SHELL=/bin/sh", NULL,
};

int pe_spawn(uint64_t instance, const char *const *argv, const char *const *envp, const char *cwd,
             int stdin_fd, int stdout_fd, int stderr_fd, uint64_t *out) {
    if (!out || !argv || !argv[0]) return fail(PL_E_ARG, "spawn: no command");
    *out = 0;
    int i = slot_acquire(instance, INSTANCE);
    if (i < 0) return fail(-EBADF, "spawn: instance closed");
    const struct pl_spawn args = {
        .argv = argv, .envp = envp ? envp : default_env, .cwd = cwd ? cwd : "/",
        .stdin_fd = stdin_fd, .stdout_fd = stdout_fd, .stderr_fd = stderr_fd,
    };
    pl_proc *proc = NULL;
    int rc = pl_spawn(table[i].object, &args, &proc);
    if (rc) rc = report_kernel_error(rc, argv[0]);
    slot_release(i);
    if (rc) return rc;
    if (!(*out = slot_allocate(PROCESS, proc))) {
        pl_kill(proc, 9);
        int status;
        pl_wait(proc, -1, &status);
        pl_proc_free(proc);
        return fail(-EMFILE, "spawn: too many processes");
    }
    return 0;
}

int pe_wait(uint64_t proc, int64_t timeout_ms, int *status) {
    int i = slot_acquire(proc, PROCESS);
    if (i < 0) return fail(-EBADF, "wait: process released");
    int rc = pl_wait(table[i].object, timeout_ms, status);
    if (rc) rc = report_kernel_error(rc, "wait");
    slot_release(i);
    return rc;
}

int pe_kill(uint64_t proc, int signo) {
    int i = slot_acquire(proc, PROCESS);
    if (i < 0) return fail(-EBADF, "kill: process released");
    int rc = pl_kill(table[i].object, signo);
    if (rc) rc = report_kernel_error(rc, "kill");
    slot_release(i);
    return rc;
}

int pe_release(uint64_t proc) {
    pthread_mutex_lock(&table_lock);
    int i = slot_find(proc, PROCESS);
    if (i >= 0) {
        table[i].closing = 1;
        table[i].references++;
    }
    pthread_mutex_unlock(&table_lock);
    if (i < 0) return fail(-EBADF, "release: process released");
    slot_release(i);
    return 0;
}

int pe_close(uint64_t instance) {
    pthread_mutex_lock(&table_lock);
    int i = slot_find(instance, INSTANCE);
    if (i >= 0) {
        table[i].closing = 1;
        while (table[i].references) pthread_cond_wait(&table_idle, &table_lock);
    }
    pl_instance *inst = i >= 0 ? table[i].object : NULL;
    if (i >= 0) slot_clear((unsigned)i);
    pthread_mutex_unlock(&table_lock);
    if (!inst) return fail(-EBADF, "close: instance closed");
    int rc = pl_close(inst);
    return rc ? report_kernel_error(rc, "close") : 0;
}

/* ---- Install ---- */
struct identity { uint32_t crc; uint64_t size; };

enum { CHUNK = 65536 };

static int source_identity(struct pe_source *src, struct identity *id) {
    unsigned char *buf = malloc(CHUNK);
    if (!buf) return -ENOMEM;
    id->crc = (uint32_t)crc32(0, NULL, 0);
    id->size = 0;
    long n;
    while ((n = src->read(src->ctx, buf, CHUNK)) > 0) {
        id->crc = (uint32_t)crc32(id->crc, buf, (uInt)n);
        id->size += (uint64_t)n;
    }
    free(buf);
    return n < 0 ? (int)n : src->rewind(src->ctx);
}

static int write_all(pl_file *dst, const unsigned char *buf, size_t n, int64_t *off) {
    for (size_t done = 0; done < n;) {
        long wrote = pl_file_write(dst, buf + done, n - done, *off);
        if (wrote <= 0) return wrote ? (int)wrote : -EIO;
        done += (size_t)wrote;
        *off += wrote;
    }
    return 0;
}

/* Copies src to a new guest file, gunzipping a gzip stream, and returns the
 * identity of the source bytes. */
static int copy_source(pl_instance *inst, const char *path, int mode, struct pe_source *src,
                       int gunzip, struct identity *id) {
    pl_file *dst;
    int rc = pl_file_open(inst, path, PL_O_WRONLY | PL_O_CREAT | PL_O_TRUNC, mode, &dst);
    if (rc) return report_kernel_error(rc, path);
    unsigned char *in = malloc(2 * CHUNK), *out = in + CHUNK;
    if (!in) {
        pl_file_close(dst);
        return fail(-ENOMEM, "%s: no memory", path);
    }
    z_stream z;
    memset(&z, 0, sizeof z);
    int inflating = 0, first = 1;
    int64_t off = 0;
    id->crc = (uint32_t)crc32(0, NULL, 0);
    id->size = 0;
    for (;;) {
        long n = src->read(src->ctx, in, CHUNK);
        if (n < 0) { rc = fail((int)n, "%s: read source", path); break; }
        if (n == 0) {
            if (inflating) rc = fail(-EIO, "%s: truncated gzip source", path);
            break;
        }
        id->crc = (uint32_t)crc32(id->crc, in, (uInt)n);
        id->size += (uint64_t)n;
        if (first && gunzip && n >= 2 && in[0] == 0x1f && in[1] == 0x8b) {
            if (inflateInit2(&z, 16 + MAX_WBITS) != Z_OK) { rc = fail(-ENOMEM, "inflateInit2"); break; }
            inflating = 1;
        }
        first = 0;
        if (!inflating) {
            if ((rc = write_all(dst, in, (size_t)n, &off))) { rc = report_kernel_error(rc, path); break; }
            continue;
        }
        z.next_in = in;
        z.avail_in = (uInt)n;
        int z_rc;
        for (;;) {
            z.next_out = out;
            z.avail_out = CHUNK;
            z_rc = inflate(&z, Z_NO_FLUSH);
            if (z_rc == Z_BUF_ERROR) z_rc = Z_OK; // no progress without more input
            else if (z_rc != Z_OK && z_rc != Z_STREAM_END) { rc = fail(-EIO, "%s: bad gzip source", path); break; }
            if ((rc = write_all(dst, out, CHUNK - z.avail_out, &off))) { rc = report_kernel_error(rc, path); break; }
            if (z_rc == Z_STREAM_END || (!z.avail_in && z.avail_out)) break;
        }
        if (rc) break;
        if (z_rc == Z_STREAM_END) {
            inflateEnd(&z);
            inflating = 0;
            // The trailer ends the stream; the identity still covers any remaining bytes.
            for (long more; (more = src->read(src->ctx, in, CHUNK)) > 0;) {
                id->crc = (uint32_t)crc32(id->crc, in, (uInt)more);
                id->size += (uint64_t)more;
            }
            break;
        }
    }
    if (inflating) inflateEnd(&z);
    free(in);
    int close_rc = pl_file_close(dst);
    if (!rc && close_rc) rc = report_kernel_error(close_rc, path);
    return rc;
}

static int mkdir_p(pl_instance *inst, const char *dir) {
    char path[PATH_MAX];
    snprintf(path, sizeof path, "%s", dir);
    for (char *p = path + 1;; p++) {
        if (*p != '/' && *p) continue;
        char end = *p;
        *p = 0;
        int rc = pl_mkdir(inst, path, 0755);
        if (rc && rc != -LINUX_EEXIST) return report_kernel_error(rc, path);
        if (!end) return 0;
        *p = end;
    }
}

// Reads the marker; -ENOENT if the store has none.
static int read_marker(pl_instance *inst, char *buf, size_t size) {
    pl_file *f;
    int rc = pl_file_open(inst, MARKER, PL_O_RDONLY, 0, &f);
    if (rc) return rc == -LINUX_ENOENT ? -ENOENT : report_kernel_error(rc, MARKER);
    long n = pl_file_read(f, buf, size - 1, 0);
    pl_file_close(f);
    if (n < 0) return report_kernel_error((int)n, MARKER);
    buf[n] = 0;
    return 0;
}

static void marker_line(char *buf, size_t size, const char *name, const struct identity *id) {
    if (id) snprintf(buf, size, "%s %08x %llu\n", name, id->crc, (unsigned long long)id->size);
    else snprintf(buf, size, "%s none\n", name);
}

static int write_marker(pl_instance *inst, const char *rootfs_line, const struct identity *pi_env) {
    char text[256], line[96];
    marker_line(line, sizeof line, "pi-env", pi_env);
    snprintf(text, sizeof text, "%s%s%s", MARKER_HEAD, rootfs_line, line);
    int rc = mkdir_p(inst, "/etc/pi-linux");
    if (rc) return rc;
    pl_file *file;
    rc = pl_file_open(inst, MARKER ".new", PL_O_WRONLY | PL_O_CREAT | PL_O_TRUNC, 0644, &file);
    if (rc) return report_kernel_error(rc, MARKER ".new");
    int64_t offset = 0;
    rc = write_all(file, (const unsigned char *)text, strlen(text), &offset);
    if (rc) rc = report_kernel_error(rc, MARKER ".new");
    int close_rc = pl_file_close(file);
    if (rc) return rc;
    if (close_rc) return report_kernel_error(close_rc, MARKER ".new");
    rc = pl_rename(inst, MARKER ".new", MARKER);
    return rc ? report_kernel_error(rc, MARKER) : 0;
}

static int install_pi_env(pl_instance *inst, struct pe_source *src, struct identity *id) {
    int rc = mkdir_p(inst, "/usr/local/bin");
    if (!rc) rc = copy_source(inst, PI_ENV ".new", 0755, src, 1, id);
    if (!rc && (rc = pl_rename(inst, PI_ENV ".new", PI_ENV))) rc = report_kernel_error(rc, PI_ENV);
    return rc;
}

static int extract_rootfs(pl_instance *inst, int log) {
    const char *argv[] = {"/bin/busybox", "tar", "-xzf", ROOTFS_ARCHIVE, NULL};
    const struct pl_spawn args = {
        .argv = argv, .envp = default_env, .cwd = "/", .stdin_fd = -1, .stdout_fd = log, .stderr_fd = log,
    };
    pl_proc *proc;
    int rc = pl_spawn(inst, &args, &proc);
    if (rc) return report_kernel_error(rc, "unpack the rootfs");
    int status = -1;
    rc = pl_wait(proc, -1, &status);
    pl_proc_free(proc);
    if (rc) return report_kernel_error(rc, "unpack the rootfs");
    if (status) {
        char text[512] = "";
        ssize_t n = pread(log, text, sizeof text - 1, 0);
        text[n > 0 ? n : 0] = 0;
        return fail(-EIO, "unpack the rootfs: tar wait status %#x: %s", status, text);
    }
    return 0;
}

static int remove_entry(const char *path, const struct stat *st, int type, struct FTW *ftw) {
    (void)st; (void)type; (void)ftw;
    return remove(path);
}

static int sync_dir(const char *dir) {
    int fd = open(dir, O_RDONLY | O_DIRECTORY | O_CLOEXEC);
    if (fd < 0) return -errno;
    int rc = fsync(fd) ? -errno : 0;
    close(fd);
    return rc;
}

/* First run: build the whole tree in "<store>.install" and rename it into place,
 * so a store either exists complete with its marker or not at all. */
static int install(const struct pe_open_config *options, uint32_t *installed) {
    char staging[PATH_MAX], log_path[PATH_MAX], parent[PATH_MAX];
    if (snprintf(staging, sizeof staging, "%s.install", options->store) >= (int)sizeof staging ||
        snprintf(log_path, sizeof log_path, "%s.install.log", options->store) >= (int)sizeof log_path) {
        return fail(-ENAMETOOLONG, "store path too long");
    }
    if (!options->rootfs.read || !options->busybox.read || !options->loader.read) {
        return fail(PL_E_ARG, "%s is not installed and no rootfs was given", options->store);
    }
    struct stat st;
    if (lstat(staging, &st) == 0 && nftw(staging, remove_entry, 16, FTW_DEPTH | FTW_PHYS)) {
        return fail(-errno, "remove the interrupted install %s: %s", staging, strerror(errno));
    }
    if (mkdir(staging, 0700)) return fail(-errno, "mkdir %s: %s", staging, strerror(errno));
    int log = open(log_path, O_RDWR | O_CREAT | O_TRUNC | O_CLOEXEC, 0600);
    if (log < 0) return fail(-errno, "open %s: %s", log_path, strerror(errno));
    unlink(log_path);

    const struct pl_config config = {
        .abi = PL_ABI_VERSION, .store_dir = staging, .log_fd = options->log_fd, .flags = PL_STORE_BOOTSTRAP,
    };
    pl_instance *inst = NULL;
    int rc = pl_open(&config, &inst);
    if (rc) {
        close(log);
        return report_kernel_error(rc, "open the staged store");
    }
    struct identity rootfs, unused, pi_env;
    struct pe_source busybox = options->busybox, loader = options->loader, archive = options->rootfs, env = options->pi_env;
    char rootfs_line[96];
    if (!(rc = mkdir_p(inst, "/bin")) && !(rc = mkdir_p(inst, "/lib")) &&
        !(rc = copy_source(inst, "/bin/busybox", 0755, &busybox, 0, &unused)) &&
        !(rc = copy_source(inst, "/lib/ld-musl-aarch64.so.1", 0755, &loader, 0, &unused)) &&
        !(rc = copy_source(inst, ROOTFS_ARCHIVE, 0600, &archive, 0, &rootfs)) &&
        !(rc = extract_rootfs(inst, log))) {
        if ((rc = pl_remove(inst, ROOTFS_ARCHIVE))) rc = report_kernel_error(rc, "remove the archive");
        marker_line(rootfs_line, sizeof rootfs_line, "rootfs", &rootfs);
        if (!rc && env.read && !(rc = install_pi_env(inst, &env, &pi_env))) *installed |= PE_INSTALLED_PI_ENV;
        if (!rc) rc = write_marker(inst, rootfs_line, env.read ? &pi_env : NULL);
    }
    close(log);
    int close_rc = pl_close(inst);
    if (!rc && close_rc) rc = report_kernel_error(close_rc, "close the staged store");
    if (rc) return rc;
    if (rename(staging, options->store)) return fail(-errno, "rename %s: %s", staging, strerror(errno));
    snprintf(parent, sizeof parent, "%s", options->store);
    char *slash = strrchr(parent, '/');
    if (slash) *(slash == parent ? slash + 1 : slash) = 0;
    if ((rc = sync_dir(slash ? parent : "."))) return fail(rc, "fsync %s", parent);
    *installed |= PE_INSTALLED_ROOTFS;
    return 0;
}

static int open_store(const struct pe_open_config *options, uint64_t ram, pl_instance **inst) {
    const struct pl_config config = {
        .abi = PL_ABI_VERSION, .store_dir = options->store, .ram_bytes = ram, .log_fd = options->log_fd,
        .dns = options->dns, .ndns = options->ndns,
    };
    int rc = pl_open(&config, inst);
    return rc ? report_kernel_error(rc, options->store) : 0;
}

int pe_open(const struct pe_open_config *options, struct pe_open_result *out) {
    if (!options || !out || !options->store || !*options->store) return fail(PL_E_ARG, "open: no store");
    memset(out, 0, sizeof out[0]);
    uint64_t start = now_ns(), ram = options->ram_bytes ? options->ram_bytes : pe_default_ram();
    struct stat st;
    int rc;
    if (stat(options->store, &st) != 0) {
        if (errno != ENOENT) return fail(-errno, "stat %s: %s", options->store, strerror(errno));
        if ((rc = install(options, &out->installed))) return rc;
    }
    uint64_t opened = now_ns();
    pl_instance *inst = NULL;
    if ((rc = open_store(options, ram, &inst))) return rc;
    char marker[512];
    if ((rc = read_marker(inst, marker, sizeof marker)) || strncmp(marker, MARKER_HEAD, strlen(MARKER_HEAD))) {
        pl_close(inst);
        return rc && rc != -ENOENT ? rc : fail(-EINVAL, "%s has no pi-linux install marker", options->store);
    }
    if (options->pi_env.read) {
        struct pe_source env = options->pi_env;
        struct identity id;
        char want[96];
        if ((rc = source_identity(&env, &id))) {
            pl_close(inst);
            return fail(rc, "read the pi-env source");
        }
        marker_line(want, sizeof want, "pi-env", &id);
        if (!strstr(marker, want)) {
            uint64_t refresh = now_ns();
            char rootfs_line[96] = "rootfs none\n", *line = strstr(marker, "\nrootfs ");
            if (line) {
                size_t n = strcspn(line + 1, "\n") + 1;
                if (n < sizeof rootfs_line) snprintf(rootfs_line, sizeof rootfs_line, "%.*s", (int)n, line + 1);
            }
            if (!(rc = install_pi_env(inst, &env, &id))) rc = write_marker(inst, rootfs_line, &id);
            // Close for durability: the next session must not see a torn binary.
            int close_rc = pl_close(inst);
            if (rc) return rc;
            if (close_rc) return report_kernel_error(close_rc, "close after installing pi-env");
            out->installed |= PE_INSTALLED_PI_ENV;
            out->install_ns += now_ns() - refresh;
            opened = now_ns();
            if ((rc = open_store(options, ram, &inst))) return rc;
        }
    }
    if (out->installed & PE_INSTALLED_ROOTFS) out->install_ns += opened - start;
    out->open_ns = now_ns() - opened;
    if (!(out->handle = slot_allocate(INSTANCE, inst))) {
        pl_close(inst);
        return fail(-EMFILE, "open: too many instances");
    }
    return 0;
}
