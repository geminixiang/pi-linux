#include "pilinux.h"
#include <jni.h>
#include <android/log.h>
#include <sys/stat.h>
#include <errno.h>
#include <stdio.h>
#include <string.h>
#include <time.h>

#define JNI_METHOD(name) Java_dev_geminixiang_pilinux_test_Guest_00024Native_##name
#define TAG "pi-linux-test"

static pl_instance *instance(jlong handle) { return (pl_instance *)(intptr_t)handle; }

static void report_errno(const char *op, int rc, pl_instance *handle) {
    if (rc != 0) __android_log_print(ANDROID_LOG_ERROR, TAG, "%s rc=%d %s", op, rc, pl_last_error(handle));
}

JNIEXPORT jint JNICALL JNI_METHOD(open)(JNIEnv *env, jclass cls, jstring root, jstring store,
                                         jlong ram, jboolean dual, jboolean guard,
                                         jboolean writable, jboolean raw, jobjectArray servers, jlongArray out) {
    (void)cls;
    const char *r = (*env)->GetStringUTFChars(env, root, NULL);
    if (!r) return PL_E_ARG;
    const char *s = (*env)->GetStringUTFChars(env, store, NULL);
    enum { MAX_DNS = 16 };
    jstring strings[MAX_DNS] = {0};
    const char *dns[MAX_DNS] = {0};
    jsize n = servers ? (*env)->GetArrayLength(env, servers) : 0, i = 0;
    int rc = PL_E_ARG;
    pl_instance *handle = NULL;
    if (s && n <= MAX_DNS) for (; i < n; i++) {
        strings[i] = (*env)->GetObjectArrayElement(env, servers, i);
        if (!strings[i] || !(dns[i] = (*env)->GetStringUTFChars(env, strings[i], NULL))) break;
    }
    if (s && i == n) {
        if (mkdir(s, 0700) != 0 && errno != EEXIST) {
            rc = -errno;
            __android_log_print(ANDROID_LOG_ERROR, TAG, "mkdir store: %s", strerror(-rc));
        } else {
            const struct pl_mount m = {.host_dir = r, .guest_path = "/", .flags = PL_MOUNT_RDONLY};
            const struct pl_config config = {
                .abi = PL_ABI_VERSION, .store_dir = s, .ram_bytes = (uint64_t)ram,
                .log_fd = -1, .mounts = writable ? NULL : &m, .nmounts = writable ? 0 : 1,
                .dns = dns, .ndns = (size_t)n,
                .flags = (dual ? PL_CACHE_DUAL : 0) | (guard ? PL_FAULT_GUARD : 0) |
                         (raw ? PL_STORE_BOOTSTRAP : 0),
            };
            rc = pl_open(&config, &handle);
            report_errno("pl_open", rc, handle);
        }
    }
    for (jsize j = 0; j < MAX_DNS && strings[j]; j++) {
        if (dns[j]) (*env)->ReleaseStringUTFChars(env, strings[j], dns[j]);
        (*env)->DeleteLocalRef(env, strings[j]);
    }
    if (s) (*env)->ReleaseStringUTFChars(env, store, s);
    (*env)->ReleaseStringUTFChars(env, root, r);
    if (rc == 0) {
        jlong value = (jlong)(intptr_t)handle;
        (*env)->SetLongArrayRegion(env, out, 0, 1, &value);
        if ((*env)->ExceptionCheck(env)) pl_close(handle);
    }
    return rc;
}

JNIEXPORT jint JNICALL JNI_METHOD(close)(JNIEnv *env, jclass cls, jlong handle) {
    (void)env; (void)cls;
    return pl_close(instance(handle));
}

static jlong monotonic_ns(void) {
    struct timespec ts;
    if (clock_gettime(CLOCK_MONOTONIC, &ts)) return 0;
    return (jlong)ts.tv_sec * 1000000000 + ts.tv_nsec;
}

JNIEXPORT jint JNICALL JNI_METHOD(run)(JNIEnv *env, jclass cls, jlong handle, jobjectArray args,
                                       jint in, jint out, jint err, jintArray status, jlongArray cpu,
                                       jlongArray phases) {
    (void)cls;
    enum { MAX_ARGS = 128 };
    jstring values[MAX_ARGS] = {0};
    const char *argv[MAX_ARGS + 1] = {0};
    const char *const envp[] = {"PATH=/bin:/usr/bin:/sbin:/usr/sbin", "HOME=/root", "LC_ALL=C", NULL};
    jsize n = (*env)->GetArrayLength(env, args);
    int rc = PL_E_ARG;
    if (n < 1 || n > MAX_ARGS) return rc;
    jsize i = 0;
    for (; i < n; ++i) {
        values[i] = (*env)->GetObjectArrayElement(env, args, i);
        if (!values[i]) break;
        argv[i] = (*env)->GetStringUTFChars(env, values[i], NULL);
        if (!argv[i]) break;
    }
    if (i == n) {
        const struct pl_spawn spawn = {
            .argv = argv, .envp = envp, .cwd = "/", .stdin_fd = in, .stdout_fd = out, .stderr_fd = err,
        };
        pl_proc *proc = NULL;
        jlong start = monotonic_ns();
        rc = cpu ? pl_test_spawn_timed(instance(handle), &spawn, &proc) : pl_spawn(instance(handle), &spawn, &proc);
        if (rc == 0) {
            jlong spawned = monotonic_ns();
            int raw = 0;
            rc = pl_wait(proc, -1, &raw);
            if (rc == 0) {
                jlong times[] = {spawned - start, monotonic_ns() - spawned};
                (*env)->SetLongArrayRegion(env, phases, 0, 2, times);
                jint value = raw;
                (*env)->SetIntArrayRegion(env, status, 0, 1, &value);
                if (cpu) {
                    uint64_t ns;
                    rc = pl_test_cpu_ns(proc, &ns);
                    if (rc == 0) {
                        jlong measurement = (jlong)ns;
                        (*env)->SetLongArrayRegion(env, cpu, 0, 1, &measurement);
                    }
                }
            }
            pl_proc_free(proc);
        }
        report_errno("spawn/wait", rc, instance(handle));
    }
    for (jsize j = 0; j < n && values[j]; ++j) {
        if (argv[j]) (*env)->ReleaseStringUTFChars(env, values[j], argv[j]);
        (*env)->DeleteLocalRef(env, values[j]);
    }
    return rc;
}

JNIEXPORT jint JNICALL JNI_METHOD(inject)(JNIEnv *env, jclass cls, jlong handle, jboolean wild) {
    (void)env; (void)cls;
    return pl_test_fault(instance(handle), wild ? PL_TEST_WILD : PL_TEST_PANIC);
}

JNIEXPORT jstring JNICALL JNI_METHOD(error)(JNIEnv *env, jclass cls, jlong handle, jint rc) {
    (void)cls;
    const char *text = pl_last_error(instance(handle));
    char fallback[64];
    if (!text || !*text) {
        snprintf(fallback, sizeof fallback, "native error %d", rc);
        text = fallback;
    }
    return (*env)->NewStringUTF(env, text);
}
