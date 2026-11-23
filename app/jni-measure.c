#include "pilinux.h"
#include <errno.h>
#include <jni.h>
#include <stdio.h>
#include <stdlib.h>

#define JNI_METHOD(name) Java_dev_geminixiang_pilinux_test_Guest_00024Native_##name

JNIEXPORT jint JNICALL JNI_METHOD(pool)(JNIEnv *env, jclass cls, jlong handle,
                                         jboolean audit, jlongArray out) {
    (void)cls;
    uint64_t info[2];
    int rc = pl_test_pool((pl_instance *)(intptr_t)handle, audit, info);
    if (!rc) {
        const jlong values[] = {(jlong)info[0], (jlong)info[1]};
        (*env)->SetLongArrayRegion(env, out, 0, 2, values);
    }
    return rc;
}

// The Rust profilers read these paths synchronously during pl_open. Test
// configure/open/clear calls are serialized on the single JNI worker.
// summary: the memory profile keeps its totals and drops the event stream,
// which a build makes too large to pull from a phone.
JNIEXPORT jint JNICALL JNI_METHOD(profile)(JNIEnv *env, jclass cls, jstring prefix, jboolean summary) {
    (void)cls;
    unsetenv("PL_WALL_PROFILE");
    unsetenv("PL_MEMORY_PROFILE");
    unsetenv("PL_MEMORY_PROFILE_SUMMARY");
    if (!prefix) return 0;
    if (summary && setenv("PL_MEMORY_PROFILE_SUMMARY", "1", 1)) return -errno;
    const char *base = (*env)->GetStringUTFChars(env, prefix, NULL);
    if (!base) return -EINVAL;
    char wall[1024], memory[1024];
    int w = snprintf(wall, sizeof wall, "%s.wall.tsv", base);
    int m = snprintf(memory, sizeof memory, "%s.mem.tsv", base);
    (*env)->ReleaseStringUTFChars(env, prefix, base);
    if (w < 0 || w >= (int)sizeof wall || m < 0 || m >= (int)sizeof memory) return -EINVAL;
    if (setenv("PL_WALL_PROFILE", wall, 1) || setenv("PL_MEMORY_PROFILE", memory, 1)) {
        int saved = errno;
        unsetenv("PL_WALL_PROFILE");
        unsetenv("PL_MEMORY_PROFILE");
        unsetenv("PL_MEMORY_PROFILE_SUMMARY");
        return -saved;
    }
    return 0;
}
