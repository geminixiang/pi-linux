#include "common.h"

enum { N = 1024 * 1024 };
static u8 bytes[N];

u64 bench(void) {
    u32 state = 0x5a7e3b37;
    for (unsigned i = 0; i < N; i++) bytes[i] = (u8)random32(&state);
    u64 hash = 14695981039346656037ULL;
    for (unsigned round = 0; round < 640; round++) {
        for (unsigned i = 0; i < N; i++) hash = (hash ^ bytes[i]) * 1099511628211ULL;
    }
    return hash;
}
