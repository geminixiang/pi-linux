#include "decode.h"
#include <pthread.h>

// These checks reject the unallocated subencodings of otherwise shared masks.
enum Check { ANY, LOGIMM, WIDE, BITFIELD, EXTRACT, EXTEND, SHIFT, LOGSHIFT,
             ONE, FP_TYPE, FP_ONE, FP_ZERO, FIXED, SIMD_COPY, SIMD_IMM, SIMD_DUP_SCALAR, SIMD_NARROW,
             BARRIER, EXCL, MEMFORM, STRUCT, CRC, RMW, CASP, INDEX, SIMD_2D, SIMD_SMALL, SIMD_WIDE, FP_VEC, FP_ELEM, ACROSS, VSHIFT, VFIX, SSHIFT_D, IMMH, SFIX, SIZE_D };
typedef struct { uint32_t mask, value; uint8_t cls, fields, check; } Leaf;
#define I(mask, val, regs, check) {mask, val, XL_INTEGER, regs, check}
#define F(mask, val, regs, check) {mask, val, XL_FP, regs, check}
#define S(mask, val, regs, check) {mask, val, XL_SIMD, regs, check}
#define R(mask, val, cls) {mask, val, cls, 0, ANY}
static const Leaf leaves[] = {
    I(0x3f800000,0x11000000,RD|RN|SP_RD|SP_RN,ANY),
    I(0x3f800000,0x31000000,RD|RN|SP_RN,ANY),
    I(0x7f800000,0x72000000,RD|RN,LOGIMM),
    I(0x1f800000,0x12000000,RD|RN|SP_RD,LOGIMM),
    I(0x7f800000,0x72800000,RD|READ_RD,WIDE),
    I(0x1f800000,0x12800000,RD,WIDE),
    I(0x7f800000,0x33000000,RD|RN|READ_RD,BITFIELD),
    I(0x1f800000,0x13000000,RD|RN,BITFIELD),
    I(0x7fa00000,0x13800000,RD|RN|RM,EXTRACT),
    I(0x3fe00000,0x0b200000,RD|RN|RM|SP_RD|SP_RN,EXTEND),
    I(0x3fe00000,0x2b200000,RD|RN|RM|SP_RN,EXTEND),
    I(0x1f200000,0x0b000000,RD|RN|RM,SHIFT),
    I(0x1f000000,0x0a000000,RD|RN|RM,LOGSHIFT),
    I(0x7fe00000,0x1b000000,RD|RN|RM|RA,ANY),
    I(0xffe00000,0x9b200000,RD|RN|RM|RA,ANY),
    I(0xffe00000,0x9ba00000,RD|RN|RM|RA,ANY),
    I(0xffe0fc00,0x9b407c00,RD|RN|RM,ANY),
    I(0xffe0fc00,0x9bc07c00,RD|RN|RM,ANY),
    I(0x3fe00800,0x1a800000,RD|RN|RM,ANY),
    I(0x7fe0f800,0x1ac00800,RD|RN|RM,ANY),
    I(0x7fe0f000,0x1ac02000,RD|RN|RM,ANY),
    I(0x1fe0fc00,0x1a000000,RD|RN|RM,ANY),
    I(0x3fe00c10,0x3a400000,RN|RM,ANY),
    I(0x3fe00c10,0x3a400800,RN,ANY),
    I(0x7ffffc00,0x5ac00000,RD|RN,ANY),
    I(0x7ffffc00,0x5ac00400,RD|RN,ANY),
    I(0x7ffffc00,0x5ac00800,RD|RN,ANY),
    I(0xfffffc00,0xdac00c00,RD|RN,ANY),
    I(0x7ffff800,0x5ac01000,RD|RN,ANY),
    {0x7fe0e000,0x1ac04000,XL_CRC32,RD|RN|RM,CRC},
    R(0xffffcc00,0x4e284800,XL_AES),
    R(0xbfe0fc00,0x0ee0e000,XL_PMULL),
    R(0xbfe0fc00,0x0e20e000,XL_SIMD), // polynomial bytes, base AdvSIMD
    R(0xffe0cc00,0x5e000000,XL_SHA1),
    R(0xffffec00,0x5e280800,XL_SHA1),
    R(0xffe0fc00,0x5e004000,XL_SHA2), R(0xffe0fc00,0x5e005000,XL_SHA2),
    R(0xffe0fc00,0x5e006000,XL_SHA2), R(0xfffffc00,0x5e282800,XL_SHA2),
    R(0xffe0fc00,0xce608000,XL_SHA512), R(0xffe0fc00,0xce608400,XL_SHA512),
    R(0xffe0fc00,0xce608800,XL_SHA512), R(0xfffffc00,0xcec08000,XL_SHA512),
    // FP/ASIMD leaves are separate so no extension is accepted by prefix alone.
    #include "fp-leaves.inc"

    R(0xff000000,0xd8000000,XL_HINT), // PRFM literal
    {0xffe00c00,0xf8a00800,XL_HINT,0,INDEX}, // PRFM register offset
    R(0xffc00000,0xf9800000,XL_HINT), // PRFM (unsigned immediate): no guest memory access
    R(0xffe00c00,0xf8800000,XL_HINT), // PRFUM (unscaled immediate)
    {0xbf200000,0x0c000000,XL_STRUCT,0,STRUCT}, // AdvSIMD multiple structures
    {0xbf000000,0x0d000000,XL_STRUCT,0,STRUCT}, // lane and replicate
    {0x3a000000,0x28000000,XL_MEM,0,MEMFORM}, // integer or SIMD pairs
    {0x3b000000,0x18000000,XL_MEM,0,MEMFORM}, // literals
    {0x3a000000,0x38000000,XL_MEM,0,MEMFORM}, // scalar load/store
    R(0x1f000000,0x10000000,XL_PC_REL),
    R(0x7c000000,0x14000000,XL_BRANCH),
    R(0xff000010,0x54000000,XL_BRANCH),
    R(0x7e000000,0x34000000,XL_BRANCH),
    R(0x7e000000,0x36000000,XL_BRANCH),
    {0xfffffc1f,0xd61f0000,XL_BRANCH,RN,ONE},
    {0xfffffc1f,0xd63f0000,XL_BRANCH,RN,ONE},
    {0xfffffc1f,0xd65f0000,XL_BRANCH,RN,ONE},
    {0x3f200c00,0x38200000,XL_LSE,0,RMW}, // LDADD ... SWP
    R(0x3fa07c00,0x08a07c00,XL_LSE), // CAS
    {0xbfa07c00,0x08207c00,XL_LSE,0,CASP},
    {0x3fff7c00,0x085f7c00,XL_EXCLUSIVE,0,EXCL},
    {0x3fe07c00,0x08007c00,XL_EXCLUSIVE,0,EXCL},
    R(0x3fbffc00,0x089ffc00,XL_ORDERED),
    R(0xfffff0ff,0xd503305f,XL_HINT), // CLREX
    {0xfffff0ff,0xd50330bf,XL_BARRIER,0,BARRIER}, // DMB
    {0xfffff0ff,0xd503309f,XL_BARRIER,0,BARRIER}, // DSB
    R(0xffffffff,0xd5033fdf,XL_BARRIER), // ISB SY
    R(0xffffff1f,0xd503201f,XL_HINT), // NOP/YIELD/WFE/WFI and inactive hints
    R(0xffffffff,0xd50320ff,XL_HINT), // XPACLRI
    R(0xffffffff,0xd503211f,XL_HINT), R(0xffffffff,0xd503215f,XL_HINT),
    R(0xffffffff,0xd503219f,XL_HINT), R(0xffffffff,0xd50321df,XL_HINT),
    R(0xffffff1f,0xd503231f,XL_HINT), // PAC/AUT using SP or x17/x16
    R(0xffffff3f,0xd503241f,XL_HINT), // BTI
    R(0xfffff01f,0xd503201f,XL_HINT), // every other hint: a NOP where its feature is absent (CHKFEAT, CLRBHB, ...)
    R(0xffffffe0,0xd53bd040,XL_SYSTEM), R(0xffffffe0,0xd51bd040,XL_SYSTEM),
    R(0xffffffe0,0xd53b4200,XL_SYSTEM), R(0xffffffe0,0xd51b4200,XL_SYSTEM),
    R(0xffffffe0,0xd53b4400,XL_SYSTEM), R(0xffffffe0,0xd51b4400,XL_SYSTEM),
    R(0xffffffe0,0xd53b4420,XL_SYSTEM), R(0xffffffe0,0xd51b4420,XL_SYSTEM),
    R(0xffffffe0,0xd53b00e0,XL_SYSTEM), R(0xffffffe0,0xd53b0020,XL_SYSTEM),
    R(0xffffffe0,0xd53be040,XL_SYSTEM), R(0xffffffe0,0xd53be000,XL_SYSTEM),
    R(0xffffffe0,0xd50b7520,XL_HINT), // IC IVAU
    R(0xffffffe0,0xd50b7a20,XL_HINT), R(0xffffffe0,0xd50b7b20,XL_HINT),
    R(0xffffffe0,0xd50b7e20,XL_HINT), R(0xffffffe0,0xd50b7420,XL_ILLEGAL), // DC ZVA
    R(0xffe0001f,0xd4000001,XL_SVC),
    R(0xffe0001f,0xd4200000,XL_BREAK),
    R(0xffff0000,0x00000000,XL_ILLEGAL),
};

static int memory(uint32_t w) {
    unsigned v = bits(w,26,1), scale = w >> 30, opc = bits(w,22,2);
    unsigned rn = bits(w,5,5), rt = w & 31;
    if ((w & 0x3a000000) == 0x28000000) {
        unsigned rt2 = bits(w,10,5), mode = bits(w,23,2), load = opc & 1;
        if (scale == 3 || (!v && scale == 1 && (!load || !mode))) return 0;
        if (load && rt == rt2) return 0;
        return v || !(mode & 1) || rn == 31 || (rn != rt && rn != rt2);
    }
    if ((w & 0x3b000000) == 0x18000000) return scale != 3;
    if (v ? (opc >= 2 && scale != 0) : ((scale == 3 && opc >= 2) || (scale == 2 && opc == 3)))
        return 0;
    if (w & (1u << 24)) return 1;
    unsigned mode = bits(w,10,2);
    if (w & (1u << 21)) return mode == 2 && (bits(w,13,3) & 2);
    if (v && mode == 2) return 0;
    return v || !(mode & 1) || rn == 31 || rn != rt;
}

unsigned xl_struct_bytes(uint32_t w) {
    unsigned q = bits(w,30,1), size = bits(w,10,2), post = bits(w,23,1);
    if (!post && bits(w,16,5)) return 0;
    if (!bits(w,24,1)) {
        unsigned opcode = bits(w,12,4);
        switch (opcode) {
        case 0: case 4: case 8:
            if (!q && size == 3) return 0;
            __attribute__((fallthrough));
        case 2: case 6: case 7: case 10: {
            static const unsigned nregs[] = {4,0,4,0,3,0,3,1,2,0,2};
            return nregs[opcode] * (q ? 16 : 8);
        }
        default: return 0;
        }
    }
    unsigned scale = bits(w,14,2), s = bits(w,12,1);
    unsigned count = (bits(w,13,1) << 1 | bits(w,21,1)) + 1;
    switch (scale) {
    case 0: break;
    case 1: if (size & 1) return 0; break;
    case 2:
        if ((size & 2) || (size == 1 && s)) return 0;
        scale += size;
        break;
    case 3:
        if (!bits(w,22,1) || s) return 0; // only load-replicate
        scale = size;
        break;
    }
    return count << scale;
}

static int valid(const Leaf *l, uint32_t w) {
    unsigned sf = w >> 31, opc = bits(w,29,2), n = bits(w,22,1);
    unsigned imms = bits(w,10,6), immr = bits(w,16,6), type = bits(w,22,2);
    switch (l->check) {
    case ANY: return 1;
    case LOGIMM: {
        unsigned len = (n << 6) | (63 ^ imms);
        if (len < 2 || (!sf && n)) return 0;
        unsigned levels = (1u << (31 - __builtin_clz(len))) - 1;
        return (imms & levels) != levels;
    }
    case WIDE: return opc != 1 && (sf || bits(w,21,2) < 2);
    case BITFIELD: return opc != 3 && n == sf && (sf || !((imms | immr) & 32));
    case EXTRACT: return n == sf && (sf || imms < 32);
    case EXTEND: return bits(w,10,3) <= 4;
    case SHIFT: if (type == 3) return 0; __attribute__((fallthrough));
    case LOGSHIFT: return sf || imms < 32;
    case ONE: return bits(w,5,5) != 31;
    case FP_TYPE: return type < 2;
    case FP_ONE: {
        unsigned op = bits(w,15,6);
        return type < 2 && (op < 4 || op == 4 + (type ^ 1) || op == 7 || (op >= 8 && op <= 15 && op != 13)); // 7: FCVT to half
    }
    case FP_ZERO: return type < 2 && (!(w & 8) || bits(w,16,5) == 0);
    case FIXED: return type < 2 && (sf || imms >= 32);
    case SIMD_COPY: {
        unsigned imm = bits(w,16,5), q = bits(w,30,1), kind = bits(w,11,4);
        if (!imm || !(imm & 15)) return 0;
        unsigned size = __builtin_ctz(imm);
        if (w & (1u << 29)) return 1; // INS (element): index bits below the size are ignored
        if (kind <= 1) return size != 3 || q;
        if (kind == 3) return q;
        if (kind == 5) return size < (q ? 3u : 2u); // SMOV
        return q ? size == 3 : size < 3;
    }
    case SIMD_DUP_SCALAR: return (bits(w, 16, 5) & 15) != 0;
    case SIMD_IMM: {
        unsigned immh = bits(w,19,4);
        return immh && (immh < 8 || ((w & 0x40000000) && bits(w,10,6) != 41));
    }
    case SIMD_NARROW: return bits(w,19,4) > 0 && bits(w,19,4) < 8;
    case BARRIER: return (bits(w,8,4) & 3) != 0;
    case EXCL: {
        unsigned status = bits(w,16,5), rn = bits(w,5,5), rt = w & 31;
        return bits(w,22,1) || (status != rt && (rn == 31 || status != rn));
    }
    case MEMFORM: return memory(w);
    case STRUCT: return xl_struct_bytes(w) != 0;
    case CRC: return sf == (bits(w,10,2) == 3);
    case RMW: return bits(w,12,4) <= 8;
    case CASP: return !(w & ((1u << 16) | 1));
    case INDEX: return bits(w,13,3) & 2;
    case SIMD_2D: return type < 3 || bits(w,30,1);
    case SIMD_SMALL: return type < 3;
    case SIMD_WIDE: return type == 1 || type == 2;
    case VSHIFT: return bits(w,19,4) && (bits(w,22,1) == 0 || bits(w,30,1)); // no .1d
    case VFIX: return bits(w,21,2) && (bits(w,22,1) == 0 || bits(w,30,1)); // 32 or 64 bits, no .1d
    case SSHIFT_D: return bits(w,22,1);
    case SIZE_D: return type == 3;
    case IMMH: return bits(w,19,4) != 0;
    case SFIX: return bits(w,21,2) != 0;
    case ACROSS: return type < 2 || (type == 2 && bits(w,30,1)); // no .2s, no d lanes
    case FP_VEC: return !bits(w,22,1) || bits(w,30,1); // no .1d
    case FP_ELEM: return !bits(w,22,1) || (!bits(w,21,1) && bits(w,30,1)); // d: index 0 or 1 in H only, never .1d
    }
    return 0;
}

// The leaves in table order, split by bits 28..21 of the word: each bucket
// keeps the leaves that can match a word with those bits, in the same order,
// so the first match is the same as a scan of the whole table.
enum { KEY_SHIFT = 21, KEY_BITS = 8, NLEAVES = sizeof leaves / sizeof *leaves };
_Static_assert(NLEAVES < 65536, "bucket entries are 16 bits");
static uint16_t bucket[1u << KEY_BITS][NLEAVES], bucket_size[1u << KEY_BITS];
static pthread_once_t buckets_once = PTHREAD_ONCE_INIT;
static void build_buckets(void) {
    const uint32_t key = ((1u << KEY_BITS) - 1) << KEY_SHIFT;
    for (uint32_t b = 0; b < 1u << KEY_BITS; b++)
        for (size_t i = 0; i < NLEAVES; i++) {
            uint32_t fixed = leaves[i].mask & key;
            if (((b << KEY_SHIFT) & fixed) == (leaves[i].value & fixed)) bucket[b][bucket_size[b]++] = (uint16_t)i;
        }
}

Decode xl_decode(uint32_t w) {
    pthread_once(&buckets_once, build_buckets);
    uint32_t b = (w >> KEY_SHIFT) & ((1u << KEY_BITS) - 1);
    for (unsigned k = 0; k < bucket_size[b]; k++) {
        const Leaf *l = &leaves[bucket[b][k]];
        if ((w & l->mask) != l->value || !valid(l,w)) continue;
        enum XlClass cls = l->cls;
        if (cls == XL_MEM && (w & (1u << 26))) cls = XL_VECMEM;
        return (Decode){cls,l->fields};
    }
    return (Decode){0,0};
}
int xl_classify(uint32_t w) { return xl_decode(w).cls; }
