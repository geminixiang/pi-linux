// Freestanding Linux/aarch64 guest ABI. No dependencies on guest libc.
#include <stdint.h>

struct time_pair { int64_t sec, fraction; };
struct clocks {
    uint64_t seq, counter, hz;
    uint64_t ns[5];       // realtime, monotonic, boottime, realtime coarse, monotonic coarse
    uint64_t resolution[5];
};

extern const struct clocks clock_page __attribute__((visibility("hidden")));
#define NS UINT64_C(1000000000)
#define LOAD(p) __atomic_load_n((p), __ATOMIC_RELAXED)

static inline int slot(int id) {
    switch (id) {
    case 0: return 0;
    case 1: return 1;
    case 7: return 2;
    case 5: return 3;
    case 6: return 4;
    default: return -1;
    }
}

static inline long svc(unsigned nr, long a, const void *b) {
    register long x0 __asm__("x0") = a;
    register const void *x1 __asm__("x1") = b;
    register unsigned long x8 __asm__("x8") = nr;
    __asm__ volatile("svc #0" : "+r"(x0) : "r"(x1), "r"(x8) : "memory");
    return x0;
}

static inline uint64_t counter(void) {
    uint64_t now;
    __asm__ volatile("isb\n\tmrs %0, cntvct_el0" : "=r"(now) :: "memory");
    return now;
}

static inline int clock_ns(int index, uint64_t *ns) {
    // Try once: a preempted writer or stale calibration must not spin a guest.
    uint64_t seq = __atomic_load_n(&clock_page.seq, __ATOMIC_ACQUIRE);
    if (!seq || (seq & 1)) return 0;
    uint64_t hz = LOAD(&clock_page.hz);
    uint64_t anchor = LOAD(&clock_page.counter);
    uint64_t base = LOAD(&clock_page.ns[index]);
    uint64_t elapsed = counter() - anchor;
    __asm__ volatile("dmb ishld" ::: "memory");
    if (seq != LOAD(&clock_page.seq) || !hz || elapsed > hz / 8) return 0;
    // The host bounds hz, so the product fits even at the staleness limit.
    *ns = base + (index < 3 ? elapsed * NS / hz : 0);
    return 1;
}

int __kernel_clock_gettime(int id, struct time_pair *out) {
    int index = slot(id);
    uint64_t ns;
    if (index < 0 || !out || !clock_ns(index, &ns)) return (int)svc(113, id, out);
    *out = (struct time_pair){ns / NS, ns % NS};
    return 0;
}

int __kernel_gettimeofday(struct time_pair *out, void *tz) {
    uint64_t ns;
    if (tz || !out || !clock_ns(0, &ns)) return (int)svc(169, (long)out, tz);
    *out = (struct time_pair){ns / NS, ns % NS / 1000};
    return 0;
}

int __kernel_clock_getres(int id, struct time_pair *out) {
    int index = slot(id);
    if (index < 0) return (int)svc(114, id, out);
    uint64_t res = LOAD(&clock_page.resolution[index]); // fixed at instance creation
    if (!res) return (int)svc(114, id, out);
    if (out) *out = (struct time_pair){res / NS, res % NS};
    return 0;
}
