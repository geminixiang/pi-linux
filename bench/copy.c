#include "common.h"

enum { N = (4 * 1024 * 1024) / sizeof(u64) };
static u64 src[N], dst[N];

// Keep all four passes as real scalar memory traffic, not dead stores.
static void barrier(void) { __asm__ volatile("" ::: "memory"); }

u64 bench(void) {
    u64 sum = 0;
    for (unsigned round = 0; round < 320; round++) {
        for (unsigned i = 0; i < N; i++) src[i] = 0x1020304050607080ULL + round;
        barrier();
        for (unsigned i = 0; i < N; i++) dst[i] = src[i];
        barrier();
        sum += dst[(round * 7919u) % N];
        u8 *bytes = (u8 *)src, *to = (u8 *)dst;
        for (unsigned i = 0; i < sizeof(src); i++) bytes[i] = (u8)(i ^ round);
        barrier();
        for (unsigned i = 0; i < sizeof(src); i++) to[i] = bytes[i];
        barrier();
        sum += to[(round * 46337u) % sizeof(dst)];
    }
    return sum;
}
