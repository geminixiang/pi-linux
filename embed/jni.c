/* JNI for pi-mobile's :linux service: class dev.geminixiang.pimobile.linux.Native.
 * Every method is safe to call from any thread. waitFor blocks only its caller;
 * kill, release and close never wait for it (embed.h). The Kotlin declarations
 * are in docs/embedding.md. */
#include "embed.h"
#include "pilinux.h"
#include <android/asset_manager.h>
#include <android/asset_manager_jni.h>
#include <errno.h>
#include <jni.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#define JNI_METHOD(name) Java_dev_geminixiang_pimobile_linux_Native_##name
enum { MAX_STRINGS = 256, LINUX_ETIMEDOUT = 110 };

static void throw_io(JNIEnv *env, int rc) {
    char text[1200];
    const char *detail = pe_last_error();
    snprintf(text, sizeof text, "%s (pi-linux %d)", *detail ? detail : "failed", rc);
    jclass cls = (*env)->FindClass(env, "java/io/IOException");
    if (cls) (*env)->ThrowNew(env, cls, text);
}

/* A Java String[] as a NULL-terminated C array. */
struct strings {
    jsize n;
    jstring refs[MAX_STRINGS];
    const char *values[MAX_STRINGS + 1];
};

static int strings_get(JNIEnv *env, jobjectArray array, struct strings *s) {
    memset(s, 0, sizeof *s);
    if (!array) return 0;
    jsize n = (*env)->GetArrayLength(env, array);
    if (n > MAX_STRINGS) return PL_E_ARG;
    for (; s->n < n; s->n++) {
        s->refs[s->n] = (*env)->GetObjectArrayElement(env, array, s->n);
        if (!s->refs[s->n]) return PL_E_ARG;
        if (!(s->values[s->n] = (*env)->GetStringUTFChars(env, s->refs[s->n], NULL))) {
            (*env)->DeleteLocalRef(env, s->refs[s->n]);
            return -ENOMEM;
        }
    }
    return 0;
}

static void strings_release(JNIEnv *env, struct strings *s) {
    for (jsize i = 0; i < s->n; i++) {
        (*env)->ReleaseStringUTFChars(env, s->refs[i], s->values[i]);
        (*env)->DeleteLocalRef(env, s->refs[i]);
    }
}

static long asset_read(void *asset, void *buf, size_t n) {
    int got = AAsset_read(asset, buf, n);
    return got < 0 ? -EIO : got;
}
static int asset_rewind(void *asset) { return AAsset_seek64(asset, 0, SEEK_SET) == 0 ? 0 : -EIO; }

static int open_asset(AAssetManager *assets, const char *dir, const char *name, struct pe_source *out) {
    char path[512];
    if (dir && *dir) snprintf(path, sizeof path, "%s/%s", dir, name);
    else snprintf(path, sizeof path, "%s", name);
    AAsset *a = AAssetManager_open(assets, path, AASSET_MODE_STREAMING);
    *out = (struct pe_source){a, asset_read, asset_rewind};
    return a ? 0 : -ENOENT;
}

static void asset_close(struct pe_source *s) { if (s->ctx) AAsset_close(s->ctx); }

/* open(store, assets, assetDir, piEnvAsset, ramBytes, dns, logFd): LongArray
 * = [instance, installed (1 rootfs, 2 pi-env), installNs, openNs]. */
JNIEXPORT jlongArray JNICALL JNI_METHOD(open)(JNIEnv *env, jclass cls, jstring store, jobject manager,
                                               jstring asset_dir, jstring pi_env, jlong ram,
                                               jobjectArray dns, jint log_fd) {
    (void)cls;
    struct strings servers;
    struct pe_open_config options = {.ram_bytes = ram > 0 ? (uint64_t)ram : 0, .log_fd = log_fd};
    struct pe_open_result result = {0};
    const char *dir = NULL, *env_name = NULL;
    AAssetManager *assets = manager ? AAssetManager_fromJava(env, manager) : NULL;
    int rc = strings_get(env, dns, &servers);
    if (!store || !asset_dir || !assets) rc = PL_E_ARG;
    if (!rc && !(options.store = (*env)->GetStringUTFChars(env, store, NULL))) rc = -ENOMEM;
    if (!rc && !(dir = (*env)->GetStringUTFChars(env, asset_dir, NULL))) rc = -ENOMEM;
    if (!rc && pi_env && !(env_name = (*env)->GetStringUTFChars(env, pi_env, NULL))) rc = -ENOMEM;
    if (!rc) {
        // A missing rootfs asset fails only if the store is not installed yet.
        open_asset(assets, dir, "rootfs.tgz", &options.rootfs);
        open_asset(assets, dir, "busybox", &options.busybox);
        open_asset(assets, dir, "ld-musl-aarch64.so.1", &options.loader);
        if (!options.rootfs.ctx || !options.busybox.ctx || !options.loader.ctx) {
            asset_close(&options.rootfs); asset_close(&options.busybox); asset_close(&options.loader);
            options.rootfs = options.busybox = options.loader = (struct pe_source){0};
        }
        if (env_name && open_asset(assets, NULL, env_name, &options.pi_env)) {
            jclass io = (*env)->FindClass(env, "java/io/IOException");
            if (io) (*env)->ThrowNew(env, io, "pi-env asset not found");
            rc = -ENOENT;
        }
    }
    if (!rc) {
        options.dns = servers.values;
        options.ndns = (size_t)servers.n;
        rc = pe_open(&options, &result);
    }
    asset_close(&options.rootfs); asset_close(&options.busybox); asset_close(&options.loader); asset_close(&options.pi_env);
    if (env_name) (*env)->ReleaseStringUTFChars(env, pi_env, env_name);
    if (dir) (*env)->ReleaseStringUTFChars(env, asset_dir, dir);
    if (options.store) (*env)->ReleaseStringUTFChars(env, store, options.store);
    strings_release(env, &servers);
    if ((*env)->ExceptionCheck(env)) return NULL;
    if (rc) {
        throw_io(env, rc);
        return NULL;
    }
    jlong values[4] = {(jlong)result.handle, result.installed, (jlong)result.install_ns, (jlong)result.open_ns};
    jlongArray out = (*env)->NewLongArray(env, 4);
    if (out) (*env)->SetLongArrayRegion(env, out, 0, 4, values);
    if (!out || (*env)->ExceptionCheck(env)) {
        pe_close(result.handle);
        return NULL;
    }
    return out;
}

/* spawn(instance, argv, env, cwd, stdin, stdout, stderr): Long process. env null
 * is the default environment; cwd null is /; a -1 descriptor is /dev/null. */
JNIEXPORT jlong JNICALL JNI_METHOD(spawn)(JNIEnv *env, jclass cls, jlong instance, jobjectArray argv,
                                          jobjectArray envp, jstring cwd, jint in, jint out, jint err) {
    (void)cls;
    struct strings args, vars;
    const char *dir = NULL;
    uint64_t proc = 0;
    int rc = strings_get(env, argv, &args);
    int env_rc = strings_get(env, envp, &vars);
    if (!rc) rc = env_rc;
    if (!rc && cwd && !(dir = (*env)->GetStringUTFChars(env, cwd, NULL))) rc = -ENOMEM;
    if (!rc && args.n == 0) rc = PL_E_ARG;
    if (!rc) rc = pe_spawn((uint64_t)instance, args.values, envp ? vars.values : NULL, dir, in, out, err, &proc);
    if (dir) (*env)->ReleaseStringUTFChars(env, cwd, dir);
    strings_release(env, &vars);
    strings_release(env, &args);
    if (rc && !(*env)->ExceptionCheck(env)) throw_io(env, rc);
    return (jlong)proc;
}

/* waitFor(process, timeoutMs): the raw Linux wait status, or -1 after timeoutMs
 * (-1 waits until exit). Call it on a thread of its own. */
JNIEXPORT jint JNICALL JNI_METHOD(waitFor)(JNIEnv *env, jclass cls, jlong proc, jlong timeout_ms) {
    (void)cls;
    int status = 0, rc = pe_wait((uint64_t)proc, timeout_ms < 0 ? -1 : timeout_ms, &status);
    if (rc == -LINUX_ETIMEDOUT) return -1;
    if (rc) {
        throw_io(env, rc);
        return -1;
    }
    return status;
}

/* kill(process, signal): 0, or a negative errno when the process is gone. */
JNIEXPORT jint JNICALL JNI_METHOD(kill)(JNIEnv *env, jclass cls, jlong proc, jint signo) {
    (void)env; (void)cls;
    return pe_kill((uint64_t)proc, signo);
}

/* release(process): 0, or -EBADF when already released. */
JNIEXPORT jint JNICALL JNI_METHOD(release)(JNIEnv *env, jclass cls, jlong proc) {
    (void)env; (void)cls;
    return pe_release((uint64_t)proc);
}

/* close(instance): stops the guest; 0, or a negative error. */
JNIEXPORT jint JNICALL JNI_METHOD(close)(JNIEnv *env, jclass cls, jlong instance) {
    (void)env; (void)cls;
    return pe_close((uint64_t)instance);
}

/* lastError(): the calling thread's last failure, for kill/release/close codes. */
JNIEXPORT jstring JNICALL JNI_METHOD(lastError)(JNIEnv *env, jclass cls) {
    (void)cls;
    return (*env)->NewStringUTF(env, pe_last_error());
}
