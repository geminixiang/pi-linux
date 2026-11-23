// Run existing native-vs-translated and shared-cache fixtures in the app process.
#include <errno.h>
#include <jni.h>
#include <stdio.h>
#include <unistd.h>

int t1_check(FILE *out);
int shared_check(FILE *out);
int counter_check(FILE *out);

// kind: 0 shared cache, 1 T1 instructions, 2 generic timer counter.
JNIEXPORT jint JNICALL Java_dev_geminixiang_pilinux_test_Guest_00024Native_oracle(
        JNIEnv *env, jclass cls, jint kind, jint output) {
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
    int result = kind == 2 ? counter_check(log) : kind == 1 ? t1_check(log) : shared_check(log);
    return fclose(log) && !result ? -EIO : result;
}
