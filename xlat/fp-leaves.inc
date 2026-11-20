// Scalar FP instructions using S or D registers, no FP16 or extension forms.
F(0xff000000,0x1f000000,0,FP_TYPE), // fused multiply/add/subtract
F(0xff208c00,0x1e200800,0,FP_TYPE), // two-source, op 0..7
F(0xff207c00,0x1e204000,0,FP_ONE),
F(0xff20fc07,0x1e202000,0,FP_ZERO),
F(0xff200c00,0x1e200400,0,FP_TYPE), // FCCMP/E
F(0xff200c00,0x1e200c00,0,FP_TYPE), // FCSEL
F(0xff201fe0,0x1e201000,0,FP_TYPE), // immediate FMOV
F(0xfffffc00,0x1e260000,RD,ANY), F(0xfffffc00,0x1e270000,RN,ANY),
F(0xfffffc00,0x9e660000,RD,ANY), F(0xfffffc00,0x9e670000,RN,ANY),
F(0xfffffc00,0x9eae0000,RD,ANY), F(0xfffffc00,0x9eaf0000,RN,ANY),
F(0x7f3efc00,0x1e220000,RN,FP_TYPE), // SCVTF/UCVTF
F(0x7f3efc00,0x1e200000,RD,FP_TYPE), // FCVTNS/NU
F(0x7f3efc00,0x1e240000,RD,FP_TYPE), // FCVTAS/AU
F(0x7f3efc00,0x1e280000,RD,FP_TYPE), // FCVTPS/PU
F(0x7f3efc00,0x1e300000,RD,FP_TYPE), // FCVTMS/MU
F(0x7f3efc00,0x1e380000,RD,FP_TYPE), // FCVTZS/ZU
F(0x7f3e0000,0x1e020000,RN,FIXED), // fixed-point SCVTF/UCVTF
F(0x7f3e0000,0x1e180000,RD,FIXED), // fixed-point FCVTZS/ZU

// ASIMD copy opcodes with one general-register field.
S(0xbfe0fc00,0x0e000c00,RN,SIMD_COPY), // DUP from GPR
S(0xbfe0fc00,0x0e001c00,RN,SIMD_COPY), // INS from GPR
S(0xbfe0fc00,0x0e003c00,RD,SIMD_COPY), // UMOV
S(0xbfe0fc00,0x0e000400,0,SIMD_COPY), // DUP from element
S(0xffe0fc00,0x5e000400,0,SIMD_DUP_SCALAR), // DUP scalar from element
S(0xffe08400,0x6e000400,0,SIMD_COPY), // INS from element

// Shape-specific vector leaves. The relaxed fields in these masks are either
// vector registers or immediates that do not change the opcode/arrangement.
#define V2(value) S(0xfffffc00,value,0,ANY)
#define V3(value) S(0xffe0fc00,value,0,ANY)
V2(0x5e21d800), V2(0x5e61d800), V2(0x7e61d800), // scalar SCVTF/UCVTF
V2(0x5ee1b800), V2(0x7ee1b800), V2(0x6ee0f800), // scalar FCVTZS/ZU, FNEG .2d
V2(0x0e205800), V2(0x4e205800), V2(0x2e205800), V2(0x6e205800), // CNT, NOT
V2(0x0e31b800), V2(0x4e31b800), // ADDV b
V2(0x2e200800), V2(0x6e200800), V2(0x4ea12800), // REV32, XTN2
V3(0x7e602c00), // UQSUB h
V3(0x0e201c00), V3(0x4e201c00), // AND
V3(0x0ea01c00), V3(0x4ea01c00), // ORR
V3(0x2e201c00), V3(0x6e201c00), // EOR
V3(0x2ee01c00), V3(0x6ee01c00), // BIF
V3(0x0e208400), V3(0x4e208400), V3(0x0e608400), V3(0x4e608400), // ADD .8b/.16b/.4h/.8h
V3(0x0ea08400), V3(0x4ea08400), V3(0x4ee08400), // ADD .2s/.4s/.2d
V3(0x6ee08400), V3(0x6ee04400), // SUB/USHL .2d
V3(0x6ea08c00), V3(0x6ea0a400), // CMEQ, UMAXP .4s
V3(0x0e801800), V3(0x4e801800), V3(0x4ec01800), // UZP1
V3(0x4e003800), V3(0x4e403800), V3(0x4e007800), V3(0x4e407800), // ZIP1/ZIP2
V3(0x4e000000), // TBL (one register)
S(0xffe08400,0x6e000000,0,ANY), // EXT .16b
#undef V2
#undef V3
S(0xffc0fc00,0x7f400400,0,ANY), // USHR scalar .d
S(0xffc0fc00,0x5f405400,0,ANY), // SHL scalar .d
S(0xbf80fc00,0x0f005400,0,SIMD_IMM), // SHL vector
S(0xbf80fc00,0x2f005400,0,SIMD_IMM), // SLI vector
S(0xbf80fc00,0x2f004400,0,SIMD_IMM), // SRI vector
S(0xbf80fc00,0x2f000400,0,SIMD_IMM), // USHR vector
S(0xffc0fc00,0x0f00a400,0,SIMD_IMM), // SSHLL
S(0xffc0fc00,0x2f00a400,0,SIMD_IMM), // USHLL
#define MOVI(value) S(0xfff8fc00,value,0,ANY)
MOVI(0x0f000400), MOVI(0x4f000400), MOVI(0x2f000400), MOVI(0x6f000400),
MOVI(0x0f004400), MOVI(0x4f004400), MOVI(0x2f004400), MOVI(0x6f004400),
MOVI(0x0f002400), MOVI(0x4f002400), MOVI(0x2f002400), MOVI(0x6f002400),
MOVI(0x0f006400), MOVI(0x4f006400), MOVI(0x2f006400), MOVI(0x6f006400),
MOVI(0x0f008400), MOVI(0x4f008400), MOVI(0x2f008400), MOVI(0x6f008400),
MOVI(0x0f00a400), MOVI(0x4f00a400), MOVI(0x2f00a400), MOVI(0x6f00a400),
MOVI(0x0f00c400), MOVI(0x4f00c400), MOVI(0x2f00c400), MOVI(0x6f00c400),
MOVI(0x0f00d400), MOVI(0x4f00d400), MOVI(0x2f00d400), MOVI(0x6f00d400),
MOVI(0x0f00e400), MOVI(0x4f00e400), MOVI(0x2f00e400), MOVI(0x6f00e400),
#undef MOVI
