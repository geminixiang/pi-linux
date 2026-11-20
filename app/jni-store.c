// Writable-store fixtures for the Step 3 test app. No host files become guest mounts.
#include "pilinux.h"
#include <android/asset_manager.h>
#include <android/asset_manager_jni.h>
#include <errno.h>
#include <jni.h>
#include <stdio.h>

#define JNI_METHOD(name) Java_dev_geminixiang_pilinux_test_Guest_00024Native_##name

static int copy_input(pl_instance *inst, const char *path, int mode, AAsset *asset, FILE *file) {
    pl_file *dst;
    int rc = pl_file_open(inst, path, PL_O_WRONLY | PL_O_CREAT | PL_O_TRUNC, mode, &dst);
    if (rc) return rc;
    char buf[65536];
    int64_t off = 0;
    for (;;) {
        int n = asset ? AAsset_read(asset, buf, sizeof buf) : (int)fread(buf, 1, sizeof buf, file);
        if (n <= 0) {
            if (n < 0 || (file && ferror(file))) rc = -EIO;
            break;
        }
        for (int done = 0; done < n;) {
            long wrote = pl_file_write(dst, buf + done, n - done, off);
            if (wrote <= 0) { rc = wrote ? (int)wrote : -EIO; break; }
            done += (int)wrote;
            off += wrote;
        }
        if (rc) break;
    }
    int close_rc = pl_file_close(dst);
    return rc ? rc : close_rc;
}

static int bootstrap(pl_instance *inst, AAssetManager *assets, int output, int error) {
    int rc = pl_mkdir(inst, "/bin", 0755);
    if (rc) return rc;
    rc = pl_mkdir(inst, "/lib", 0755);
    if (rc) return rc;
    const char *inputs[] = {"bin/busybox", "lib/ld-musl-aarch64.so.1", "rootfs.tar.gz"};
    const char *paths[] = {"/bin/busybox", "/lib/ld-musl-aarch64.so.1", "/.bootstrap.tar.gz"};
    for (unsigned i = 0; i < 3; i++) {
        AAsset *src = AAssetManager_open(assets, inputs[i], AASSET_MODE_STREAMING);
        if (!src) return -ENOENT;
        rc = copy_input(inst, paths[i], i == 2 ? 0600 : 0755, src, NULL);
        AAsset_close(src);
        if (rc) return rc;
    }
    const char *argv[] = {"/bin/busybox", "tar", "-xzf", paths[2], NULL};
    const struct pl_spawn args = {
        .argv = argv, .cwd = "/", .stdin_fd = -1, .stdout_fd = output, .stderr_fd = error,
    };
    pl_proc *proc;
    rc = pl_spawn(inst, &args, &proc);
    if (rc) return rc;
    int status = -1;
    rc = pl_wait(proc, -1, &status);
    pl_proc_free(proc);
    if (rc) return rc;
    if (status) {
        dprintf(error, "bootstrap tar wait status: %#x\n", status);
        return -EIO;
    }
    return pl_remove(inst, paths[2]);
}

JNIEXPORT jint JNICALL JNI_METHOD(bootstrap)(JNIEnv *env, jclass cls, jlong handle,
                                               jobject manager, jint out, jint err) {
    (void)cls;
    AAssetManager *assets = AAssetManager_fromJava(env, manager);
    if (!assets) return PL_E_ARG;
    return bootstrap((pl_instance *)(intptr_t)handle, assets, out, err);
}

JNIEXPORT jint JNICALL JNI_METHOD(fsck)(JNIEnv *env, jclass cls, jstring directory, jlongArray out) {
    (void)cls;
    const char *path = (*env)->GetStringUTFChars(env, directory, NULL);
    if (!path) return PL_E_ARG;
    uint64_t counts[4];
    int rc = pl_test_fsck(path, counts);
    (*env)->ReleaseStringUTFChars(env, directory, path);
    if (!rc) {
        jlong values[4];
        for (unsigned i = 0; i < 4; i++) values[i] = (jlong)counts[i];
        (*env)->SetLongArrayRegion(env, out, 0, 4, values);
    }
    return rc;
}

JNIEXPORT jint JNICALL JNI_METHOD(stage)(JNIEnv *env, jclass cls, jlong handle,
                                          jstring source, jstring dest, jint mode) {
    (void)cls;
    const char *src = (*env)->GetStringUTFChars(env, source, NULL);
    if (!src) return PL_E_ARG;
    const char *dst = (*env)->GetStringUTFChars(env, dest, NULL);
    int rc = PL_E_ARG;
    if (dst) {
        FILE *file = fopen(src, "rb");
        rc = file ? copy_input((pl_instance *)(intptr_t)handle, dst, mode, NULL, file) : -errno;
        if (file) fclose(file);
        (*env)->ReleaseStringUTFChars(env, dest, dst);
    }
    (*env)->ReleaseStringUTFChars(env, source, src);
    return rc;
}
