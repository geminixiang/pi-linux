// Build dynamically with Alpine cc. Compare syscall traces across PL_DISABLE_VDSO.
#define _POSIX_C_SOURCE 200809L
#include <stdio.h>
#include <sys/auxv.h>
#include <time.h>

int main(void) {
    struct timespec prior = {0}, now;
    for (int i = 0; i < 1024; i++) {
        if (clock_gettime(CLOCK_MONOTONIC, &now) || now.tv_sec < prior.tv_sec ||
            (now.tv_sec == prior.tv_sec && now.tv_nsec < prior.tv_nsec)) return 1;
        prior = now;
    }
    printf("musl clock: passed (vDSO %s)\n", getauxval(AT_SYSINFO_EHDR) ? "present" : "absent");
    return 0;
}
