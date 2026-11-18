#include "common.h"

void checksum(u64 value) {
    char line[17];
    for (unsigned i = 0; i < 16; i++) {
        line[15 - i] = "0123456789abcdef"[value & 15];
        value >>= 4;
    }
    line[16] = '\n';
    output(line, sizeof(line));
}
