#include "common.h"

enum { N = 4 * 1024 * 1024 };
static u32 values[N];

__attribute__((noinline)) static void sort(u32 *a, int lo, int hi) {
    if (lo >= hi) return;
    int i = lo, j = hi;
    u32 pivot = a[lo + (hi - lo) / 2];
    do {
        while (a[i] < pivot) i++;
        while (a[j] > pivot) j--;
        if (i <= j) {
            u32 t = a[i];
            a[i++] = a[j];
            a[j--] = t;
        }
    } while (i <= j);
    sort(a, lo, j);
    sort(a, i, hi);
}

u64 bench(void) {
    u32 state = 0x8b31f57d;
    u64 hash = 0;
    for (unsigned round = 0; round < 3; round++) {
        for (unsigned i = 0; i < N; i++) values[i] = random32(&state);
        sort(values, 0, N - 1);
        for (unsigned i = 0; i < N; i++) {
            if (i && values[i - 1] > values[i]) return 0;
            hash = (hash ^ values[i]) * 1099511628211ULL;
        }
    }
    return hash;
}
