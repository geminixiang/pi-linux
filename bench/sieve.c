#include "common.h"

enum { N = 16 * 1024 * 1024 };
static u8 composite[N];

u64 bench(void) {
    u64 check = 0;
    for (unsigned round = 0; round < 14; round++) {
        for (unsigned n = 0; n < N; n++) composite[n] = 0;
        for (unsigned p = 2; p * p < N; p++) {
            if (composite[p]) continue;
            for (unsigned n = p * p; n < N; n += p) composite[n] = 1;
        }
        u32 count = 0, sum = 0;
        for (unsigned n = 2; n < N; n++) {
            count += !composite[n];
            if (!composite[n]) sum += n;
        }
        check = check * 65537 + ((u64)sum << 32 | count);
    }
    return check;
}
