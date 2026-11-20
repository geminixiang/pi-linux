// Run existing native-vs-translated and shared-cache fixtures in the app process.
#include <errno.h>
#include <jni.h>
#include <stdio.h>
#include <unistd.h>

int t1_check(FILE *out);
int shared_check(FILE *out);

JNIEXPORT jint JNICALL Java_dev_geminixiang_pilinux_test_Guest_00024Native_oracle(
        JNIEnv *env, jclass cls, jboolean t1, jint output) {
    (void)env;
    (void)cls;
    int fd = dup(output);
    if (fd < 0) return -errno;
    FILE *log = fdopen(fd, "w");
    if (!log) {
        int error = errno;
        close(fd);
        return -error;
    }
    setvbuf(log, NULL, _IOLBF, 0);
    int result = t1 ? t1_check(log) : shared_check(log);
    return fclose(log) && !result ? -EIO : result;
}
