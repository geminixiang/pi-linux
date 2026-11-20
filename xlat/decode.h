#ifndef XL_DECODE_H
#define XL_DECODE_H
#include "include/xlat.h"

// Bit flags correspond to A64 register fields, not opcode-specific names.
// Fields absent from these flags are either SIMD registers or not registers.
enum { RN=1, RM=2, RA=4, READ_RD=8, SP_RD=16, SP_RN=32, RD=64 };
typedef struct { enum XlClass cls; unsigned fields; } Decode;
Decode xl_decode(uint32_t w);
unsigned xl_struct_bytes(uint32_t w);
static inline unsigned bits(uint32_t w, unsigned start, unsigned n) {
    return (w >> start) & ((1u << n) - 1);
}
static inline int sext(unsigned x, unsigned n) {
    unsigned sign = 1u << (n - 1);
    return (int)(x ^ sign) - (int)sign;
}
#endif
