#include "common.h"

u64 bench(void) {
    u64 a = 12345, b = 67890;
    for (u64 i = 0; i < 350000000; i++) {
        a = a * 1664525 + (b >> 3) + i;
        b = (b << 7) ^ (a >> 11);
        a += a < b ? 17 : 53;
    }
    return a ^ b;
}
