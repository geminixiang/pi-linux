#include "xlat.h"
#include <stdio.h>

int main(void) {
    static const struct { uint32_t word; int cls; } cases[] = {
        {0x7a401804, XL_INTEGER}, // ccmp w0, #0, #4, ne
        {0xdac00c42, XL_INTEGER}, // rev x2, x2
        {0x9bd37ee0, XL_INTEGER}, // umulh x0, x23, x19
        {0x9a000022, XL_INTEGER}, // adc x2, x1, x0
        {0x1e23083c, XL_FP},      // fmul s28, s1, s3
        {0x1e2603e0, XL_FP},      // fmov w0, s31
        {0x4e040c39, XL_SIMD},    // dup v25.4s, w1
        {0x3cc0c03f, XL_VECMEM},  // ldur q31, [x1, #12]
        {0xad007e7f, XL_VECMEM},  // stp q31, q31, [x19]
        {0xc85ffc21, XL_EXCLUSIVE}, {0xc801fc82, XL_EXCLUSIVE},
        {0xc8dffc01, XL_ORDERED}, {0xc89ffc01, XL_ORDERED},
        {0xd53bd057, XL_SYSTEM}, {0xd51bd040, XL_SYSTEM},
        {0xd53b4200, XL_SYSTEM}, {0xd5033bbf, XL_BARRIER},
        {0xd4207d00, XL_BREAK}, {0xd503233f, XL_HINT},
        {0xd503245f, XL_HINT}, {0xd50b7423, XL_ILLEGAL},
        {0xf9800000, XL_HINT}, {0xf9c00000, XL_CLASS_UNKNOWN}, // PRFM immediate, then unallocated
        {0x4cdf7020, XL_STRUCT}, {0x4c9f7020, XL_STRUCT}, {0x4cdd7020, XL_STRUCT},
        {0x4c1f7020, XL_CLASS_UNKNOWN}, {0x0c000c00, XL_CLASS_UNKNOWN},
        {0x0d004400, XL_CLASS_UNKNOWN}, {0x0d00c000, XL_CLASS_UNKNOWN},
        {0x4e284820, XL_AES}, {0x4e288820, XL_CLASS_UNKNOWN},
        {0x0f8090a5, XL_SIMD}, {0x4fe09000, XL_CLASS_UNKNOWN}, {0x0fc09000, XL_CLASS_UNKNOWN}, // FMUL by element; d with L=1 or Q=0 is unallocated
        {0x7f831041, XL_CLASS_UNKNOWN}, // scalar FMLA by element has no U=1 form
        {0x7e30d842, XL_SIMD}, {0x5e30d841, XL_CLASS_UNKNOWN}, {0x7e30e841, XL_CLASS_UNKNOWN}, // FADDP s; the FP16 form and opcode 01110 are not decoded
        {0x4ebe67ff, XL_SIMD}, {0x4efe67ff, XL_CLASS_UNKNOWN}, {0x6e7e9fff, XL_CLASS_UNKNOWN}, // SMAX .4s; SMAX .2d and PMUL .8h are unallocated
        {0x4eb0abff, XL_SIMD}, {0x0eb0abff, XL_CLASS_UNKNOWN}, {0x2e30f841, XL_CLASS_UNKNOWN}, // SMAXV .4s; .2s and FMAXV .2s are unallocated
        {0x6e21d800, XL_SIMD}, {0x2e61d800, XL_CLASS_UNKNOWN}, // UCVTF .4s; .1d is unallocated
        {0x6ea1e800, XL_CLASS_UNKNOWN}, // FRINT32Z: not advertised
        {0x7ee08c20, XL_SIMD}, {0x7ea08c20, XL_CLASS_UNKNOWN}, // scalar CMEQ d; s is unallocated
        {0x6e7fffba, XL_SIMD}, {0x2e7fffba, XL_CLASS_UNKNOWN}, // FDIV .2d; .1d is unallocated
        {0x0e20ec00, XL_CLASS_UNKNOWN}, {0x2ea0fc00, XL_CLASS_UNKNOWN}, // FMLAL (FHM), FSCALE: not advertised
        {0x4e047281, XL_SIMD}, {0x4e447281, XL_CLASS_UNKNOWN}, // TBX; op2=01 is unallocated
        {0x4e201bff, XL_SIMD}, {0x4e601bff, XL_CLASS_UNKNOWN}, // REV16 .16b; size 01 is unallocated
        {0x4e617bbe, XL_SIMD}, {0x2e617bbe, XL_CLASS_UNKNOWN}, // FCVTL2; U=1 is F2CVTL (FEAT_FP8), not advertised
        {0x0e62e020, XL_CLASS_UNKNOWN}, {0x9ac24020, XL_CLASS_UNKNOWN}, {0x1ac24c20, XL_CLASS_UNKNOWN},
        {0x48207d82, XL_LSE}, {0x48217d82, XL_CLASS_UNKNOWN}, {0x48207d83, XL_CLASS_UNKNOWN},
        {0xb8e00181, XL_LSE}, {0xb8e09181, XL_CLASS_UNKNOWN},
        {0xffffffff, XL_CLASS_UNKNOWN}, {0x04000000, XL_CLASS_UNKNOWN},
        {0xd53bd060, XL_CLASS_UNKNOWN}, {0xd65f0bff, XL_CLASS_UNKNOWN},
        {0xa9bf0000, XL_CLASS_UNKNOWN}, // writeback overlaps x0
    };
    for (size_t i = 0; i < sizeof cases / sizeof *cases; ++i) {
        int cls = xl_classify(cases[i].word);
        if (cls != cases[i].cls) {
            fprintf(stderr, "%08x: class %d != %d\n", cases[i].word, cls, cases[i].cls);
            return 1;
        }
    }
    puts("decoder: allocated and rejected encodings pass");
}
