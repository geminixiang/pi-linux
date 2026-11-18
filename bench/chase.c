#include "common.h"

enum { N = (64 * 1024 * 1024) / sizeof(u64) };
static u64 next[N];

u64 bench(void) {
    for (u32 i = 0; i < N; i++) next[i] = i;
    // Sattolo's shuffle: a single cycle, so the walk visits all 64 MiB.
    u32 state = 0x325af163;
    for (u32 i = N - 1; i; i--) {
        u32 j = random32(&state) % i;
        u64 tmp = next[i];
        next[i] = next[j];
        next[j] = tmp;
    }
    u64 p = 0, sum = 0;
    for (u32 i = 0; i < N + N / 4; i++) {
        p = next[p];
        sum += p;
    }
    return sum ^ (p << 40);
}
