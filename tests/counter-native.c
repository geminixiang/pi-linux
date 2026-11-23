// Native check of the generic timer registers that the guest vDSO reads.
// A host passes before the loader advertises the vDSO there (docs/perf-results.md).
#ifndef _GNU_SOURCE
#define _GNU_SOURCE
#endif
#include <errno.h>
#include <sched.h>
#include <stdint.h>
#include <stdio.h>
#include <time.h>
#include <unistd.h>

static uint64_t ticks(void) {
    uint64_t now;
    __asm__ volatile("isb\n\tmrs %0, cntvct_el0" : "=r"(now) :: "memory");
    return now;
}

static uint64_t frequency(void) {
    uint64_t hz;
    __asm__ volatile("mrs %0, cntfrq_el0" : "=r"(hz));
    return hz;
}

static int64_t clock_ns(clockid_t id) {
    struct timespec ts;
    if (clock_gettime(id, &ts)) return -1;
    return (int64_t)ts.tv_sec * 1000000000 + ts.tv_nsec;
}

// Three 10 ms sleeps on the current CPU; returns the largest disagreement in ns.
static int64_t sleeps(FILE *out, int cpu, uint64_t hz) {
    int64_t worst = 0;
    for (int i = 0; i < 3; i++) {
        const struct timespec delay = {0, 10000000};
        int64_t t0 = clock_ns(CLOCK_MONOTONIC);
        uint64_t c0 = ticks();
        nanosleep(&delay, NULL);
        uint64_t c1 = ticks();
        int64_t t1 = clock_ns(CLOCK_MONOTONIC);
        // hz is at most 8 GHz and the interval far below a second: no overflow.
        int64_t by_ticks = (int64_t)((c1 - c0) * UINT64_C(1000000000) / hz);
        int64_t diff = by_ticks - (t1 - t0);
        if (diff < 0) diff = -diff;
        if (diff > worst) worst = diff;
        fprintf(out, "counter cpu %d: tick delta=%llu (%lld ns) monotonic delta=%lld ns\n", cpu,
                (unsigned long long)(c1 - c0), (long long)by_ticks, (long long)(t1 - t0));
    }
    return worst;
}

int counter_check(FILE *out) {
    cpu_set_t original;
    if (sched_getaffinity(0, sizeof original, &original)) return -errno;
    long cpus = sysconf(_SC_NPROCESSORS_CONF);
    uint64_t hz = 0, last = 0;
    int pinned = 0, bad = 0;
    for (int cpu = 0; cpu < cpus && cpu < CPU_SETSIZE; cpu++) {
        cpu_set_t one;
        CPU_ZERO(&one);
        CPU_SET(cpu, &one);
        if (sched_setaffinity(0, sizeof one, &one) || sched_getcpu() != cpu) {
            fprintf(out, "counter cpu %d: not pinned (errno %d)\n", cpu, errno);
            continue;
        }
        pinned++;
        uint64_t here = frequency(), now = ticks();
        fprintf(out, "counter cpu %d: CNTFRQ=%llu CNTVCT=%llu\n", cpu,
                (unsigned long long)here, (unsigned long long)now);
        if (here < 1000000 || here > UINT64_C(8000000000)) { bad++; continue; }
        if (!hz) hz = here;
        // One value for every core, and a counter that never steps back
        // when the thread moves: the vvar page holds a single anchor.
        if (here != hz || now < last) bad++;
        last = now;
        if (sleeps(out, cpu, here) > 200000) bad++;
    }
    sched_setaffinity(0, sizeof original, &original);
    fprintf(out, "counter: %s, %d of %ld CPUs pinned, CNTFRQ=%llu\n",
            pinned && !bad ? "passed" : "FAILED", pinned, cpus, (unsigned long long)hz);
    return pinned && !bad ? 0 : 1;
}

#ifndef XL_APP_TEST
int main(void) { return counter_check(stdout); }
#endif
