/* These templates are assembled A64 instructions. The masks describe only what
   this generator may vary, independently of the translator's operand table. */
G(INTEGER, 0x8b838441, D|N|M), // add x, x, x, asr #33
G(INTEGER, 0x0b434441, D|N|M), // add w, w, w, lsr #17
A(INTEGER, 0xb1059c41, D|N, 0x003ffc00), // adds x, x, #imm12
G(INTEGER, 0xd10043ff, 0),     // sub sp, sp, #16
G(INTEGER, 0x8b23cfe1, D|M),   // add x, sp, w, sxtw #3
G(INTEGER, 0xb2089c41, D|N),   // orr x, x, #0xff00ff00ff00ff00
A(INTEGER, 0x72b7dde1, D, 0x001fffe0), // movk w, #imm16, lsl #16
A(INTEGER, 0x93c34441, D|N|M, 0x0000fc00), // extr x, x, x, #imm6
G(INTEGER, 0x9365c441, D|N),   // sbfx x, x, #37, #13
G(INTEGER, 0xb3742441, D|N),   // bfi x, x, #12, #10
G(INTEGER, 0x2ae33041, D|N|M), // orn w, w, w, ror #12
G(INTEGER, 0x9b031041, D|N|M|A), // madd x, x, x, x
G(INTEGER, 0x9b039041, D|N|M|A), // msub x, x, x, x
G(INTEGER, 0x9b231041, D|N|M|A), // smaddl x, w, w, x
G(INTEGER, 0x9ba39041, D|N|M|A), // umsubl x, w, w, x
G(INTEGER, 0x9bc37c41, D|N|M), // umulh x, x, x
G(INTEGER, 0x9b437c41, D|N|M), // smulh x, x, x
G(INTEGER, 0x9ac30c41, D|N|M), // sdiv x, x, x
G(INTEGER, 0x1ac30841, D|N|M), // udiv w, w, w
G(INTEGER, 0x9ac32c41, D|N|M), // rorv x, x, x
A(INTEGER, 0xba43b048, N|M, 0xf00f), // ccmn x, x, #nzcv, cond
A(INTEGER, 0x7a466845, N, 0x001ff00f), // ccmp w, #imm5, #nzcv, cond
G(INTEGER, 0xba030041, D|N|M), // adcs x, x, x
G(INTEGER, 0x5a030041, D|N|M), // sbc w, w, w
A(INTEGER, 0xda83b441, D|N|M, 0xf000), // csneg x, x, x, cond
G(INTEGER, 0xdac00c41, D|N),   // rev x, x
G(INTEGER, 0x5ac01041, D|N),   // clz w, w
G(INTEGER, 0xdac00041, D|N),   // rbit x, x

T(MEM, 0x39002581, D, D, 1, 9, 0),     // strb w, [x12,#9]
T(MEM, 0x79400d81, D, D, 2, 6, 0),     // ldrh w, [x12,#6]
T(MEM, 0x39801581, D, D, 1, 5, 0),     // ldrsb x, [x12,#5]
T(MEM, 0xf9400581, D, D, 8, 8, 0),     // ldr x, [x12,#8]
T(MEM, 0xf85f8181, D, D, 8, -8, 0),    // ldur x, [x12,#-8]
T(MEM, 0xb84047e1, D, D, 4, 0, 0),     // ldr w, [sp],#4
T(MEM, 0xf8008d81, D, D, 8, 8, 0),     // str x, [x12,#8]!
T(MEM, 0xf86d7981, D, D, 8, 16, 2),    // ldr x, [x12,x13,lsl #3]
T(MEM, 0x78add981, D, D, 2, -4, -2),   // ldrsh x, [x12,w13,sxtw #1]
T(MEM, 0xf85f0981, D, D, 8, -16, 0),   // ldtr x, [x12,#-16]
T(MEM, 0x69418981, D|A, D|A, 8, 12, 0),// ldpsw x,x,[x12,#12]
T(MEM, 0xa9c08981, D|A, D|A, 16, 8, 0),// ldp x,x,[x12,#8]!
T(MEM, 0x28be0be1, D|A, D|A, 8, 0, 0), // stp w,w,[sp],#-16
T(MEM, 0xa8010981, D|A, D|A, 16, 16, 0),// stnp x,x,[x12,#16]
T(VECMEM, 0x3d000581, D, 0, 1, 1, 0),  // str b, [x12,#1]
T(VECMEM, 0x7d000581, D, 0, 2, 2, 0),  // str h, [x12,#2]
T(VECMEM, 0xbd4007e1, D, 0, 4, 4, 0),  // ldr s, [sp,#4]
T(VECMEM, 0xfc6d7981, D, 0, 8, 16, 2), // ldr d, [x12,x13,lsl #3]
T(VECMEM, 0x3cdfb181, D, 0, 16, -5, 0),// ldur q, [x12,#-5]
T(VECMEM, 0x3cc10d81, D, 0, 16, 16, 0),// ldr q, [x12,#16]!
T(VECMEM, 0x3c8107e1, D, 0, 16, 0, 0), // str q, [sp],#16
T(VECMEM, 0xad7f0981, D|A, 0, 32, -32, 0),// ldp q,q,[x12,#-32]
T(VECMEM, 0xad810be1, D|A, 0, 32, 32, 0), // stp q,q,[sp,#32]!
T(STRUCT, 0x4cdf7181, D, 0, 16, 0, 0), // ld1 {v.16b},[x12],#16
T(STRUCT, 0x4c9fa981, D, 0, 32, 0, 0), // st1 {v.4s,v.4s},[x12],#32
T(STRUCT, 0x0c40a181, D, 0, 16, 0, 0), // ld1 {v.8b,v.8b},[x12]
T(STRUCT, 0x4ccd8580, D, 0, 32, 0, -17), // ld2, spilled register writeback
T(STRUCT, 0x4c9f8d9f, 0, 0, 32, 0, 0),  // st2, vector list wraps v31 to v0
T(STRUCT, 0x0c404980, D, 0, 24, 0, 0),   // ld3
T(STRUCT, 0x4c8d4180, D, 0, 48, 0, 23),  // st3
T(STRUCT, 0x4cdf0980, D, 0, 64, 0, 0),   // ld4
T(STRUCT, 0x4c9f0180, D, 0, 64, 0, 0),   // st4
T(STRUCT, 0x0cdf6180, D, 0, 24, 0, 0),   // ld1, three-register list
T(STRUCT, 0x4c002580, D, 0, 64, 0, 0),   // st1, four-register list
T(STRUCT, 0x4d400d80, D, 0, 1, 0, 0),    // ld1 lane
T(STRUCT, 0x4dad4980, D, 0, 4, 0, 5),    // st2 lane
T(STRUCT, 0x4ddfb180, D, 0, 12, 0, 0),   // ld3 lane
T(STRUCT, 0x4dbfa7e0, D, 0, 32, 0, 0),   // st4 lane with SP
T(STRUCT, 0x4ddfcd80, D, 0, 8, 0, 0),    // ld1r
T(STRUCT, 0x0dedc180, D, 0, 2, 0, 3),    // ld2r
T(STRUCT, 0x0d40e580, D, 0, 6, 0, 0),    // ld3r
T(STRUCT, 0x4dffe980, D, 0, 16, 0, 0),   // ld4r
V(AES, 0x4e284820, D|N, 0), V(AES, 0x4e285820, D|N, 0),
V(AES, 0x4e286820, D|N, 0), V(AES, 0x4e287820, D|N, 0),
V(PMULL, 0x0ee2e020, D|N|M, 0), V(PMULL, 0x4ee2e020, D|N|M, 0),
V(SIMD, 0x0e22e020, D|N|M, 0), V(SIMD, 0x4e22e020, D|N|M, 0),
V(SHA1, 0x5e020020, D|N|M, 0), V(SHA1, 0x5e021020, D|N|M, 0),
V(SHA1, 0x5e022020, D|N|M, 0), V(SHA1, 0x5e023020, D|N|M, 0),
V(SHA1, 0x5e280820, D|N, 0), V(SHA1, 0x5e281820, D|N, 0),
V(SHA2, 0x5e024020, D|N|M, 0), V(SHA2, 0x5e025020, D|N|M, 0),
V(SHA2, 0x5e026020, D|N|M, 0), V(SHA2, 0x5e282820, D|N, 0),
V(SHA512, 0xce6680a3, D|N|M, 0), V(SHA512, 0xce608423, D|N|M, 0),
V(SHA512, 0xce678af0, D|N|M, 0), V(SHA512, 0xcec08230, D|N, 0),
G(CRC32, 0x1ac24020, D|N|M), G(CRC32, 0x1ac24420, D|N|M),
G(CRC32, 0x1ac24820, D|N|M), G(CRC32, 0x9ac24c20, D|N|M),
G(CRC32, 0x1ac25020, D|N|M), G(CRC32, 0x1ac25420, D|N|M),
G(CRC32, 0x1ac25820, D|N|M), G(CRC32, 0x9ac25c20, D|N|M),
// Exercise acquire/release encodings, all operations, and byte through xword.
MCASE(LSE, 0xb8200181, 0x00c00000, D|M, D|M, 4), // LDADD
MCASE(LSE, 0xf8201181, 0x00c00000, D|M, D|M, 8), // LDCLR
MCASE(LSE, 0x38202181, 0x00c00000, D|M, D|M, 1), // LDEOR
MCASE(LSE, 0x78203181, 0x00c00000, D|M, D|M, 2), // LDSET
MCASE(LSE, 0xb8204181, 0x00c00000, D|M, D|M, 4), // LDSMAX
MCASE(LSE, 0xf8205181, 0x00c00000, D|M, D|M, 8), // LDSMIN
MCASE(LSE, 0xf8206181, 0x00c00000, D|M, D|M, 8), // LDUMAX
MCASE(LSE, 0x78207181, 0x00c00000, D|M, D|M, 2), // LDUMIN
MCASE(LSE, 0x38208181, 0x00c00000, D|M, D|M, 1), // SWP
T(LSE, 0xb860019f, 0, 0, 4, 0, 0), // STADDL with discarded result
T(LSE, 0xb8a00180, 0, 0, 4, 0, 0), // LDADDA with aliased source/result
MCASE(LSE, 0xc8a07d81, 0x00408000, D|M, D|M, 8), // CAS x
MCASE(LSE, 0x08a07d81, 0x00408000, D|M, D|M, 1), // CAS b
MCASE(LSE, 0x48a07d81, 0x00408000, D|M, D|M, 2), // CAS h
MCASE(LSE, 0x88a07d81, 0x00408000, D|M, D|M, 4), // CAS w
MCASE(LSE, 0x48387d9a, 0x00408000, 0, 0, 16),   // CASP x24,x25,x26,x27,[x12]
MCASE(LSE, 0x08307d9c, 0x00408000, 0, 0, 8),    // CASP w16,w17,w28,w29,[x12]
V(SIMD, 0x4e9b3bde, D|N|M, 0), V(SIMD, 0x4ecd296d, D|N|M, 0), // zip1/trn1
V(SIMD, 0x4ec86928, D|N|M, 0), V(SIMD, 0x4e551ad4, D|N|M, 0), // trn2/uzp1
V(SIMD, 0x6e3086e7, D|N|M, 0), V(SIMD, 0x5eff875a, D|N|M, 0), // vector SUB, scalar ADD
V(SIMD, 0x6e3e8ffe, D|N|M, 0), V(SIMD, 0x4e308c18, D|N|M, 0), // CMEQ/CMTST
V(SIMD, 0x6ebe67ff, D|N|M, 0), V(SIMD, 0x6eb96f17, D|N|M, 0), // UMAX/UMIN
V(SIMD, 0x4eb79fde, D|N|M, 0), V(SIMD, 0x6ebf3fbd, D|N|M, 0), // MUL/CMHS
V(SIMD, 0x6ebb37de, D|N|M, 0), V(SIMD, 0x6ee23420, D|N|M, 0), // CMHI .4s/.2d
V(SIMD, 0x4eba47de, D|N|M, 0), V(SIMD, 0x6eb64400, D|N|M, 0), // SSHL/USHL
V(SIMD, 0x2ebc135a, D|N|M, 0), V(SIMD, 0x6ea520c3, D|N|M, 0), // UADDW/USUBL2
V(SIMD, 0x4ebe33ff, D|N|M, 0), V(SIMD, 0x6ea6c213, D|N|M, 0), // SSUBW2/UMULL2
V(SIMD, 0x6ea081d3, D|N|M, 0), V(SIMD, 0x2f802386, D|N|M, 0), // UMLAL2/by-element
V(SIMD, 0x6f616978, D|N|M, 0), V(SIMD, 0x2f87a9d7, D|N|M, 0), // UMLSL2/UMULL by element
V(SIMD, 0x4e047281, D|N|M, 0), V(SIMD, 0x6e791fdf, D|N|M, 0), // TBX/BSL
V(SIMD, 0x2ebf1c20, D|N|M, 0), V(SIMD, 0x6ea21c20, D|N|M, 0), // BIT .8b/.16b
V(SIMD, 0x0e7c1fbd, D|N|M, 0), V(SIMD, 0x4e621c20, D|N|M, 0), // BIC register .8b/.16b
V(SIMD, 0x4e200a73, D|N, 0), V(SIMD, 0x6e600a73, D|N, 0), // REV64/REV32
V(SIMD, 0x6e605908, D|N, 0), V(SIMD, 0x6ea04bd6, D|N, 0), // RBIT/CLZ
V(SIMD, 0x4ee0b81f, D|N, 0), V(SIMD, 0x2ea0bbf6, D|N, 0), // ABS/NEG
V(SIMD, 0x6eb0abff, D|N, 0), V(SIMD, 0x5ef1b8ff, D|N, 0), // UMAXV/ADDP
V(SIMD, 0x7ee08bff, D|N, 0), V(SIMD, 0x7e21da10, D|N, 0), // CMGE #0/UCVTF
V(SIMD, 0x0e21d820, D|N, 0), V(SIMD, 0x4e21d862, D|N, 0), V(SIMD, 0x4e61dbde, D|N, 0), // SCVTF .2s/.4s/.2d
V(SIMD, 0x0ea12bde, D|N, 0), V(SIMD, 0x0f0c87de, D|N, 0), // XTN/SHRN
V(SIMD, 0x4f210631, D|N, 0), V(SIMD, 0x4f10a7ff, D|N, 0), // SSHR/SSHLL2
V(SIMD, 0x6f08a7de, D|N, 0), V(SIMD, 0x2f07779b, D, 0), // USHLL2/BIC immediate
V(SIMD, 0x4ee09ad9, D|N, 0), V(SIMD, 0x4efc3fff, D|N|M, 0), // CMEQ #0/CMGE
V(SIMD, 0x6e202bff, D|N, 0), V(SIMD, 0x2ea02841, D|N, 0), // UADDLP .16b/.2s
V(SIMD, 0x0ebf13de, D|N|M, 0), V(SIMD, 0x7ee0d7fd, D|N|M, 0), // SADDW, scalar FABD
V(SIMD, 0x0e616bff, D|N, 0), V(SIMD, 0x4e616841, D|N, 0), // FCVTN/FCVTN2
V(SIMD, 0x0e012f80, D|N, D), V(SIMD, 0x4e042c41, D|N, D), // SMOV w from b, x from s
V(SIMD, 0x4ef6bed6, D|N|M, 0), V(SIMD, 0x5ee09bff, D|N, 0), // ADDP, scalar CMEQ
V(SIMD, 0x2e303800, D|N, 0), V(SIMD, 0x6e303800, D|N, 0), // UADDLV .8b/.16b
V(SIMD, 0x0e20a920, D|N, 0), V(SIMD, 0x4ee0a920, D|N, 0), // CMLT #0 .8b/.2d
V(SIMD, 0x6e22a445, D|N|M, 0), V(SIMD, 0x2e62a445, D|N|M, 0), // UMAXP .16b/.4h
V(SIMD, 0x2e208800, D|N, 0), V(SIMD, 0x6ee08840, D|N, 0), // CMGE #0
V(SIMD, 0x2e31a800, D|N, 0), V(SIMD, 0x6eb1a820, D|N, 0), // UMINV
V(SIMD, 0x6e22ac20, D|N|M, 0), V(SIMD, 0x2e62ac20, D|N|M, 0), // UMINP
V(SIMD, 0x4e71ba98, D|N, 0), V(SIMD, 0x0e71ba98, D|N, 0), // ADDV h
V(SIMD, 0x0f015500, D, 0), V(SIMD, 0x4f0757e0, D, 0), // ORR immediate .2s/.4s
V(SIMD, 0x5ea1b800, D|N, 0), V(SIMD, 0x7ea1b820, D|N, 0), // scalar FCVTZS/ZU s
V(SIMD, 0x5f6007ff, D|N, 0), V(SIMD, 0x5f400420, D|N, 0), // scalar SSHR d
V(SIMD, 0x0e243400, D|N|M, 0), V(SIMD, 0x4ee43400, D|N|M, 0), // CMGT vector
V(SIMD, 0x4e7fe7ff, D|N|M, 0), V(SIMD, 0x0e22e420, D|N|M, 0), // FCMEQ vector
V(SIMD, 0x4efe1fff, D|N|M, 0), V(SIMD, 0x0ee21c20, D|N|M, 0), // ORN vector
V(SIMD, 0x2e012021, D|N|M, 0), V(SIMD, 0x2e013820, D|N|M, 0), // EXT .8b
V(SIMD, 0x6e230040, D|N|M, 0), V(SIMD, 0x2ea30040, D|N|M, 0), // UADDL2/UADDL
V(SIMD, 0x4f01b45f, D, 0), V(SIMD, 0x0f0717e0, D, 0), // ORR immediate .8h/.2s
V(SIMD, 0x6e7de7dd, D|N|M, 0), V(SIMD, 0x2e20e420, D|N|M, 0), // FCMGE
V(SIMD, 0x2ea13bfe, D|N, 0), V(SIMD, 0x6e613bfe, D|N, 0), // SHLL/SHLL2
// AdvSIMD three same, floating point (single and double; FP16 not advertised)
V(SIMD, 0x0e23c441, D|N|M, 0), V(SIMD, 0x4e63c441, D|N|M, 0), // FMAXNM .2s/.2d
V(SIMD, 0x4e23cc41, D|N|M, 0), V(SIMD, 0x4e63cc41, D|N|M, 0), // FMLA .4s/.2d
V(SIMD, 0x4e23d441, D|N|M, 0), V(SIMD, 0x4e63d441, D|N|M, 0), // FADD .4s/.2d
V(SIMD, 0x0e23dc41, D|N|M, 0), V(SIMD, 0x4e63dc41, D|N|M, 0), // FMULX .2s/.2d
V(SIMD, 0x4e23e441, D|N|M, 0), V(SIMD, 0x4e63e441, D|N|M, 0), // FCMEQ .4s/.2d
V(SIMD, 0x4e23f441, D|N|M, 0), V(SIMD, 0x4e63f441, D|N|M, 0), // FMAX .4s/.2d
V(SIMD, 0x0e23fc41, D|N|M, 0), V(SIMD, 0x4e63fc41, D|N|M, 0), // FRECPS .2s/.2d
V(SIMD, 0x4ea3c441, D|N|M, 0), V(SIMD, 0x4ee3c441, D|N|M, 0), // FMINNM .4s/.2d
V(SIMD, 0x4ea3cc41, D|N|M, 0), V(SIMD, 0x4ee3cc41, D|N|M, 0), // FMLS .4s/.2d
V(SIMD, 0x0ea3d441, D|N|M, 0), V(SIMD, 0x4ee3d441, D|N|M, 0), // FSUB .2s/.2d
V(SIMD, 0x4ea3f441, D|N|M, 0), V(SIMD, 0x4ee3f441, D|N|M, 0), // FMIN .4s/.2d
V(SIMD, 0x4ea3fc41, D|N|M, 0), V(SIMD, 0x4ee3fc41, D|N|M, 0), // FRSQRTS .4s/.2d
V(SIMD, 0x2e23c441, D|N|M, 0), V(SIMD, 0x6e63c441, D|N|M, 0), // FMAXNMP .2s/.2d
V(SIMD, 0x6e23d441, D|N|M, 0), V(SIMD, 0x6e63d441, D|N|M, 0), // FADDP .4s/.2d
V(SIMD, 0x6e23dc41, D|N|M, 0), V(SIMD, 0x6e63dc41, D|N|M, 0), // FMUL .4s/.2d
V(SIMD, 0x2e23e441, D|N|M, 0), V(SIMD, 0x6e63e441, D|N|M, 0), // FCMGE .2s/.2d
V(SIMD, 0x6e23ec41, D|N|M, 0), V(SIMD, 0x6e63ec41, D|N|M, 0), // FACGE .4s/.2d
V(SIMD, 0x6e23f441, D|N|M, 0), V(SIMD, 0x6e63f441, D|N|M, 0), // FMAXP .4s/.2d
V(SIMD, 0x2e23fc41, D|N|M, 0), V(SIMD, 0x6e63fc41, D|N|M, 0), // FDIV .2s/.2d
V(SIMD, 0x6ea3c441, D|N|M, 0), V(SIMD, 0x6ee3c441, D|N|M, 0), // FMINNMP .4s/.2d
V(SIMD, 0x6ea3d441, D|N|M, 0), V(SIMD, 0x6ee3d441, D|N|M, 0), // FABD .4s/.2d
V(SIMD, 0x2ea3e441, D|N|M, 0), V(SIMD, 0x6ee3e441, D|N|M, 0), // FCMGT .2s/.2d
V(SIMD, 0x6ea3ec41, D|N|M, 0), V(SIMD, 0x6ee3ec41, D|N|M, 0), // FACGT .4s/.2d
V(SIMD, 0x6ea3f441, D|N|M, 0), V(SIMD, 0x6ee3f441, D|N|M, 0), // FMINP .4s/.2d
V(SIMD, 0x6e7fffba, D|N|M, 0), // FDIV v26.2d, v29.2d, v31.2d (node, Astro build)
// AdvSIMD scalar three same, 64-bit integer (V8 emits these in JIT code)
V(SIMD, 0x5ee33441, D|N|M, 0), V(SIMD, 0x5ee33c41, D|N|M, 0), // CMGT/CMGE d
V(SIMD, 0x5ee34441, D|N|M, 0), V(SIMD, 0x5ee35441, D|N|M, 0), // SSHL/SRSHL d
V(SIMD, 0x5ee38c41, D|N|M, 0), V(SIMD, 0x7ee33c41, D|N|M, 0), // CMTST/CMHS d
V(SIMD, 0x7ee34441, D|N|M, 0), V(SIMD, 0x7ee35441, D|N|M, 0), // USHL/URSHL d
V(SIMD, 0x7ee38441, D|N|M, 0), V(SIMD, 0x7ee08c20, D|N|M, 0), // SUB d, CMEQ d0, d1, d0 (V8 JIT, Astro build)
// AdvSIMD two-register miscellaneous, floating point (single and double)
V(SIMD, 0x4e218841, D|N, 0), // FRINTN .4s
V(SIMD, 0x4e619841, D|N, 0), // FRINTM .2d
V(SIMD, 0x4e21a841, D|N, 0), // FCVTNS .4s
V(SIMD, 0x4e61b841, D|N, 0), // FCVTMS .2d
V(SIMD, 0x4e21c841, D|N, 0), // FCVTAS .4s
V(SIMD, 0x4e61d841, D|N, 0), // SCVTF .2d
V(SIMD, 0x4ea0c841, D|N, 0), // FCMGT #0 .4s
V(SIMD, 0x4ee0d841, D|N, 0), // FCMEQ #0 .2d
V(SIMD, 0x4ea0e841, D|N, 0), // FCMLT #0 .4s
V(SIMD, 0x4ee0f841, D|N, 0), // FABS .2d
V(SIMD, 0x4ea18841, D|N, 0), // FRINTP .4s
V(SIMD, 0x4ee19841, D|N, 0), // FRINTZ .2d
V(SIMD, 0x4ea1a841, D|N, 0), // FCVTPS .4s
V(SIMD, 0x4ee1b841, D|N, 0), // FCVTZS .2d
V(SIMD, 0x4ea1d841, D|N, 0), // FRECPE .4s
V(SIMD, 0x6e618841, D|N, 0), // FRINTA .2d
V(SIMD, 0x6e219841, D|N, 0), // FRINTX .4s
V(SIMD, 0x6e61a841, D|N, 0), // FCVTNU .2d
V(SIMD, 0x6e21b841, D|N, 0), // FCVTMU .4s
V(SIMD, 0x6e61c841, D|N, 0), // FCVTAU .2d
V(SIMD, 0x6e21d841, D|N, 0), // UCVTF .4s
V(SIMD, 0x6ee0c841, D|N, 0), // FCMGE #0 .2d
V(SIMD, 0x6ea0d841, D|N, 0), // FCMLE #0 .4s
V(SIMD, 0x6ee0f841, D|N, 0), // FNEG .2d
V(SIMD, 0x6ea19841, D|N, 0), // FRINTI .4s
V(SIMD, 0x6ee1a841, D|N, 0), // FCVTPU .2d
V(SIMD, 0x6ea1b841, D|N, 0), // FCVTZU .4s
V(SIMD, 0x6ee1d841, D|N, 0), // FRSQRTE .2d
V(SIMD, 0x6ea1f841, D|N, 0), // FSQRT .4s
V(SIMD, 0x6e21d800, D|N, 0), // UCVTF v0.4s (V8 JIT, Astro build)
// AdvSIMD floating point by element, vector and scalar
V(SIMD, 0x4f831041, D|N|M, 0), V(SIMD, 0x4fc31041, D|N|M, 0), // FMLA .4s/FMLA .2d by element
V(SIMD, 0x4f835041, D|N|M, 0), V(SIMD, 0x4fc35041, D|N|M, 0), // FMLS .4s/FMLS .2d by element
V(SIMD, 0x4f839041, D|N|M, 0), V(SIMD, 0x4fc39041, D|N|M, 0), // FMUL .4s/FMUL .2d by element
V(SIMD, 0x6f839041, D|N|M, 0), V(SIMD, 0x6fc39041, D|N|M, 0), // FMULX .4s/FMULX .2d by element
V(SIMD, 0x5f831041, D|N|M, 0), V(SIMD, 0x5fc31041, D|N|M, 0), // FMLA s/FMLA d by element
V(SIMD, 0x5f835041, D|N|M, 0), V(SIMD, 0x5fc35041, D|N|M, 0), // FMLS s/FMLS d by element
V(SIMD, 0x5f839041, D|N|M, 0), V(SIMD, 0x5fc39041, D|N|M, 0), // FMUL s/FMUL d by element
V(SIMD, 0x7f839041, D|N|M, 0), V(SIMD, 0x7fc39041, D|N|M, 0), // FMULX s/FMULX d by element
V(SIMD, 0x0f8090a5, D|N|M, 0), // FMUL v5.2s, v5.2s, v0.s[0] (V8 JIT, Astro build)
// AdvSIMD scalar pairwise, floating point, single and double
V(SIMD, 0x7e30c841, D|N, 0), V(SIMD, 0x7e70d841, D|N, 0), // FMAXNMP s, FADDP d
V(SIMD, 0x7e30f841, D|N, 0), V(SIMD, 0x7ef0c841, D|N, 0), // FMAXP s, FMINNMP d
V(SIMD, 0x7eb0f841, D|N, 0), V(SIMD, 0x7e30d842, D|N, 0), // FMINP s, FADDP s2, v2.2s (V8 JIT, Astro build)
// AdvSIMD three same, integer: every operation in one arrangement
V(SIMD, 0x4e230441, D|N|M, 0), V(SIMD, 0x6e640462, D|N|M, 0), // SHADD/UHADD
V(SIMD, 0x4ea50c83, D|N|M, 0), V(SIMD, 0x6ee60ca4, D|N|M, 0), // SQADD/UQADD
V(SIMD, 0x4e6714c5, D|N|M, 0), V(SIMD, 0x6ea314e6, D|N|M, 0), // SRHADD/URHADD
V(SIMD, 0x4e242507, D|N|M, 0), V(SIMD, 0x6e652448, D|N|M, 0), // SHSUB/UHSUB
V(SIMD, 0x4e262c69, D|N|M, 0), V(SIMD, 0x6e672c8a, D|N|M, 0), // SQSUB/UQSUB
V(SIMD, 0x4ea334ab, D|N|M, 0), V(SIMD, 0x6ee434c1, D|N|M, 0), // CMGT/CMHI
V(SIMD, 0x4e253ce2, D|N|M, 0), V(SIMD, 0x6e663d03, D|N|M, 0), // CMGE/CMHS
V(SIMD, 0x4ea74444, D|N|M, 0), V(SIMD, 0x6ee34465, D|N|M, 0), // SSHL/USHL
V(SIMD, 0x4e244c86, D|N|M, 0), V(SIMD, 0x6e654ca7, D|N|M, 0), // SQSHL/UQSHL
V(SIMD, 0x4ea654c8, D|N|M, 0), V(SIMD, 0x6ee754e9, D|N|M, 0), // SRSHL/URSHL
V(SIMD, 0x4e235d0a, D|N|M, 0), V(SIMD, 0x6e645c4b, D|N|M, 0), // SQRSHL/UQRSHL
V(SIMD, 0x4e656461, D|N|M, 0), V(SIMD, 0x6ea66482, D|N|M, 0), // SMAX/UMAX
V(SIMD, 0x4e276ca3, D|N|M, 0), V(SIMD, 0x6e636cc4, D|N|M, 0), // SMIN/UMIN
V(SIMD, 0x4ea474e5, D|N|M, 0), V(SIMD, 0x6e257506, D|N|M, 0), // SABD/UABD
V(SIMD, 0x4e667c47, D|N|M, 0), V(SIMD, 0x6ea77c68, D|N|M, 0), // SABA/UABA
V(SIMD, 0x4ea38489, D|N|M, 0), V(SIMD, 0x6ee484aa, D|N|M, 0), // ADD/SUB
V(SIMD, 0x4e258ccb, D|N|M, 0), V(SIMD, 0x6e668ce1, D|N|M, 0), // CMTST/CMEQ
V(SIMD, 0x4e679502, D|N|M, 0), V(SIMD, 0x6ea39443, D|N|M, 0), // MLA/MLS
V(SIMD, 0x4e249c64, D|N|M, 0), V(SIMD, 0x6e259c85, D|N|M, 0), // MUL/PMUL
V(SIMD, 0x4ea6a4a6, D|N|M, 0), V(SIMD, 0x6e27a4c7, D|N|M, 0), // SMAXP/UMAXP
V(SIMD, 0x4e63ace8, D|N|M, 0), V(SIMD, 0x6ea4ad09, D|N|M, 0), // SMINP/UMINP
V(SIMD, 0x4e65b44a, D|N|M, 0), V(SIMD, 0x6ea6b46b, D|N|M, 0), // SQDMULH/SQRDMULH
V(SIMD, 0x4e27bc81, D|N|M, 0), // ADDP
V(SIMD, 0x4ebe67ff, D|N|M, 0), // SMAX v31.4s (node, Astro build)
// AdvSIMD across lanes, integer and single-precision floating point
V(SIMD, 0x0e303841, D|N, 0), V(SIMD, 0x6eb03841, D|N, 0), // SADDLV h/.8b, UADDLV d/.4s
V(SIMD, 0x4e70a841, D|N, 0), V(SIMD, 0x2e30a841, D|N, 0), // SMAXV h/.8h, UMAXV b/.8b
V(SIMD, 0x0e71a841, D|N, 0), V(SIMD, 0x6eb1a841, D|N, 0), // SMINV h/.4h, UMINV s/.4s
V(SIMD, 0x4eb1b841, D|N, 0), V(SIMD, 0x0e31b841, D|N, 0), // ADDV s/.4s, b/.8b
V(SIMD, 0x6e30c841, D|N, 0), V(SIMD, 0x6eb0c841, D|N, 0), // FMAXNMV, FMINNMV
V(SIMD, 0x6e30f841, D|N, 0), V(SIMD, 0x6eb0f841, D|N, 0), // FMAXV, FMINV
V(SIMD, 0x4eb0abff, D|N, 0), // SMAXV s31, v31.4s (node, Astro build)
// AdvSIMD vector and scalar x indexed element, integer
V(SIMD, 0x0f40c041, D|N|M, 0), V(SIMD, 0x4f80c041, D|N|M, 0), V(SIMD, 0x5fbfc818, D|N|M, 0), // SQDMULH
V(SIMD, 0x0f40d041, D|N|M, 0), V(SIMD, 0x4f80d041, D|N|M, 0), V(SIMD, 0x5fbfd818, D|N|M, 0), // SQRDMULH
V(SIMD, 0x0f403041, D|N|M, 0), V(SIMD, 0x5f403041, D|N|M, 0), V(SIMD, 0x5fbf3818, D|N|M, 0), // SQDMLAL
V(SIMD, 0x0f407041, D|N|M, 0), V(SIMD, 0x5f407041, D|N|M, 0), V(SIMD, 0x5fbf7818, D|N|M, 0), // SQDMLSL
V(SIMD, 0x0f40b041, D|N|M, 0), V(SIMD, 0x5f40b041, D|N|M, 0), V(SIMD, 0x5fbfb818, D|N|M, 0), // SQDMULL
V(SIMD, 0x0f408041, D|N|M, 0), V(SIMD, 0x4f408041, D|N|M, 0), V(SIMD, 0x4fbf8818, D|N|M, 0), // MUL
V(SIMD, 0x2f400041, D|N|M, 0), V(SIMD, 0x6f400041, D|N|M, 0), V(SIMD, 0x6fbf0818, D|N|M, 0), // MLA
V(SIMD, 0x2f404041, D|N|M, 0), V(SIMD, 0x6f404041, D|N|M, 0), V(SIMD, 0x6fbf4818, D|N|M, 0), // MLS
V(SIMD, 0x0f402041, D|N|M, 0), V(SIMD, 0x0f802041, D|N|M, 0), V(SIMD, 0x0fbf2818, D|N|M, 0), // SMLAL
V(SIMD, 0x0f406041, D|N|M, 0), V(SIMD, 0x0f806041, D|N|M, 0), V(SIMD, 0x0fbf6818, D|N|M, 0), // SMLSL
V(SIMD, 0x0f40a041, D|N|M, 0), V(SIMD, 0x0f80a041, D|N|M, 0), V(SIMD, 0x0fbfa818, D|N|M, 0), // SMULL
V(SIMD, 0x4f402041, D|N|M, 0), V(SIMD, 0x4f802041, D|N|M, 0), V(SIMD, 0x4fbf2818, D|N|M, 0), // SMLAL2
V(SIMD, 0x4f406041, D|N|M, 0), V(SIMD, 0x4f806041, D|N|M, 0), V(SIMD, 0x4fbf6818, D|N|M, 0), // SMLSL2
V(SIMD, 0x4f40a041, D|N|M, 0), V(SIMD, 0x4f80a041, D|N|M, 0), V(SIMD, 0x4fbfa818, D|N|M, 0), // SMULL2
V(SIMD, 0x4f403041, D|N|M, 0), V(SIMD, 0x4f803041, D|N|M, 0), V(SIMD, 0x4fbf3818, D|N|M, 0), // SQDMLAL2
V(SIMD, 0x4f407041, D|N|M, 0), V(SIMD, 0x4f807041, D|N|M, 0), V(SIMD, 0x4fbf7818, D|N|M, 0), // SQDMLSL2
V(SIMD, 0x4f40b041, D|N|M, 0), V(SIMD, 0x4f80b041, D|N|M, 0), V(SIMD, 0x4fbfb818, D|N|M, 0), // SQDMULL2
// AdvSIMD three different and scalar three different
V(SIMD, 0x0e609041, D|N|M, 0), V(SIMD, 0x5e609041, D|N|M, 0), V(SIMD, 0x5ebf9018, D|N|M, 0), // SQDMLAL
V(SIMD, 0x0e60b041, D|N|M, 0), V(SIMD, 0x5e60b041, D|N|M, 0), V(SIMD, 0x5ebfb018, D|N|M, 0), // SQDMLSL
V(SIMD, 0x0e60d041, D|N|M, 0), V(SIMD, 0x5e60d041, D|N|M, 0), V(SIMD, 0x5ebfd018, D|N|M, 0), // SQDMULL
V(SIMD, 0x0e200041, D|N|M, 0), V(SIMD, 0x0e700041, D|N|M, 0), V(SIMD, 0x0ebf0018, D|N|M, 0), // SADDL
V(SIMD, 0x0e202041, D|N|M, 0), V(SIMD, 0x0e702041, D|N|M, 0), V(SIMD, 0x0ebf2018, D|N|M, 0), // SSUBL
V(SIMD, 0x0e204041, D|N|M, 0), V(SIMD, 0x0e704041, D|N|M, 0), V(SIMD, 0x0ebf4018, D|N|M, 0), // ADDHN
V(SIMD, 0x0e205041, D|N|M, 0), V(SIMD, 0x0e705041, D|N|M, 0), V(SIMD, 0x0ebf5018, D|N|M, 0), // SABAL
V(SIMD, 0x0e206041, D|N|M, 0), V(SIMD, 0x0e706041, D|N|M, 0), V(SIMD, 0x0ebf6018, D|N|M, 0), // SUBHN
V(SIMD, 0x0e207041, D|N|M, 0), V(SIMD, 0x0e707041, D|N|M, 0), V(SIMD, 0x0ebf7018, D|N|M, 0), // SABDL
V(SIMD, 0x0e208041, D|N|M, 0), V(SIMD, 0x0e708041, D|N|M, 0), V(SIMD, 0x0ebf8018, D|N|M, 0), // SMLAL
V(SIMD, 0x0e20a041, D|N|M, 0), V(SIMD, 0x0e70a041, D|N|M, 0), V(SIMD, 0x0ebfa018, D|N|M, 0), // SMLSL
V(SIMD, 0x0e20c041, D|N|M, 0), V(SIMD, 0x0e70c041, D|N|M, 0), V(SIMD, 0x0ebfc018, D|N|M, 0), // SMULL
V(SIMD, 0x2e203041, D|N|M, 0), V(SIMD, 0x2e703041, D|N|M, 0), V(SIMD, 0x2ebf3018, D|N|M, 0), // USUBW
V(SIMD, 0x2e204041, D|N|M, 0), V(SIMD, 0x2e704041, D|N|M, 0), V(SIMD, 0x2ebf4018, D|N|M, 0), // RADDHN
V(SIMD, 0x2e205041, D|N|M, 0), V(SIMD, 0x2e705041, D|N|M, 0), V(SIMD, 0x2ebf5018, D|N|M, 0), // UABAL
V(SIMD, 0x2e206041, D|N|M, 0), V(SIMD, 0x2e706041, D|N|M, 0), V(SIMD, 0x2ebf6018, D|N|M, 0), // RSUBHN
V(SIMD, 0x2e207041, D|N|M, 0), V(SIMD, 0x2e707041, D|N|M, 0), V(SIMD, 0x2ebf7018, D|N|M, 0), // UABDL
V(SIMD, 0x2e20a041, D|N|M, 0), V(SIMD, 0x2e70a041, D|N|M, 0), V(SIMD, 0x2ebfa018, D|N|M, 0), // UMLSL
V(SIMD, 0x4e200041, D|N|M, 0), V(SIMD, 0x4e700041, D|N|M, 0), V(SIMD, 0x4ebf0018, D|N|M, 0), // SADDL2
V(SIMD, 0x4e202041, D|N|M, 0), V(SIMD, 0x4e702041, D|N|M, 0), V(SIMD, 0x4ebf2018, D|N|M, 0), // SSUBL2
V(SIMD, 0x4e204041, D|N|M, 0), V(SIMD, 0x4e704041, D|N|M, 0), V(SIMD, 0x4ebf4018, D|N|M, 0), // ADDHN2
V(SIMD, 0x4e205041, D|N|M, 0), V(SIMD, 0x4e705041, D|N|M, 0), V(SIMD, 0x4ebf5018, D|N|M, 0), // SABAL2
V(SIMD, 0x4e206041, D|N|M, 0), V(SIMD, 0x4e706041, D|N|M, 0), V(SIMD, 0x4ebf6018, D|N|M, 0), // SUBHN2
V(SIMD, 0x4e207041, D|N|M, 0), V(SIMD, 0x4e707041, D|N|M, 0), V(SIMD, 0x4ebf7018, D|N|M, 0), // SABDL2
V(SIMD, 0x4e208041, D|N|M, 0), V(SIMD, 0x4e708041, D|N|M, 0), V(SIMD, 0x4ebf8018, D|N|M, 0), // SMLAL2
V(SIMD, 0x4e20a041, D|N|M, 0), V(SIMD, 0x4e70a041, D|N|M, 0), V(SIMD, 0x4ebfa018, D|N|M, 0), // SMLSL2
V(SIMD, 0x4e20c041, D|N|M, 0), V(SIMD, 0x4e70c041, D|N|M, 0), V(SIMD, 0x4ebfc018, D|N|M, 0), // SMULL2
V(SIMD, 0x6e203041, D|N|M, 0), V(SIMD, 0x6e703041, D|N|M, 0), V(SIMD, 0x6ebf3018, D|N|M, 0), // USUBW2
V(SIMD, 0x6e204041, D|N|M, 0), V(SIMD, 0x6e704041, D|N|M, 0), V(SIMD, 0x6ebf4018, D|N|M, 0), // RADDHN2
V(SIMD, 0x6e205041, D|N|M, 0), V(SIMD, 0x6e705041, D|N|M, 0), V(SIMD, 0x6ebf5018, D|N|M, 0), // UABAL2
V(SIMD, 0x6e206041, D|N|M, 0), V(SIMD, 0x6e706041, D|N|M, 0), V(SIMD, 0x6ebf6018, D|N|M, 0), // RSUBHN2
V(SIMD, 0x6e207041, D|N|M, 0), V(SIMD, 0x6e707041, D|N|M, 0), V(SIMD, 0x6ebf7018, D|N|M, 0), // UABDL2
V(SIMD, 0x6e20a041, D|N|M, 0), V(SIMD, 0x6e70a041, D|N|M, 0), V(SIMD, 0x6ebfa018, D|N|M, 0), // UMLSL2
V(SIMD, 0x4e609041, D|N|M, 0), V(SIMD, 0x4ea09041, D|N|M, 0), V(SIMD, 0x4ebf9018, D|N|M, 0), // SQDMLAL2
V(SIMD, 0x4e60b041, D|N|M, 0), V(SIMD, 0x4ea0b041, D|N|M, 0), V(SIMD, 0x4ebfb018, D|N|M, 0), // SQDMLSL2
V(SIMD, 0x4e60d041, D|N|M, 0), V(SIMD, 0x4ea0d041, D|N|M, 0), V(SIMD, 0x4ebfd018, D|N|M, 0), // SQDMULL2
// AdvSIMD shift by immediate, vector and scalar, with fixed-point conversions
V(SIMD, 0x0f087441, D|N, 0), V(SIMD, 0x4f647441, D|N, 0), V(SIMD, 0x5f7f7418, D|N, 0), // SQSHL
V(SIMD, 0x2f087441, D|N, 0), V(SIMD, 0x6f647441, D|N, 0), V(SIMD, 0x7f7f7418, D|N, 0), // UQSHL
V(SIMD, 0x2f086441, D|N, 0), V(SIMD, 0x6f646441, D|N, 0), V(SIMD, 0x7f7f6418, D|N, 0), // SQSHLU
V(SIMD, 0x0f081441, D|N, 0), V(SIMD, 0x4f481441, D|N, 0), V(SIMD, 0x5f7f1418, D|N, 0), // SSRA
V(SIMD, 0x0f082441, D|N, 0), V(SIMD, 0x4f482441, D|N, 0), V(SIMD, 0x5f7f2418, D|N, 0), // SRSHR
V(SIMD, 0x0f083441, D|N, 0), V(SIMD, 0x4f483441, D|N, 0), V(SIMD, 0x5f7f3418, D|N, 0), // SRSRA
V(SIMD, 0x2f082441, D|N, 0), V(SIMD, 0x6f482441, D|N, 0), V(SIMD, 0x7f7f2418, D|N, 0), // URSHR
V(SIMD, 0x2f083441, D|N, 0), V(SIMD, 0x6f483441, D|N, 0), V(SIMD, 0x7f7f3418, D|N, 0), // URSRA
V(SIMD, 0x0f20e441, D|N, 0), V(SIMD, 0x4f70e441, D|N, 0), V(SIMD, 0x5f7fe418, D|N, 0), // SCVTF
V(SIMD, 0x0f20fc41, D|N, 0), V(SIMD, 0x4f70fc41, D|N, 0), V(SIMD, 0x5f7ffc18, D|N, 0), // FCVTZS
V(SIMD, 0x2f20e441, D|N, 0), V(SIMD, 0x6f70e441, D|N, 0), V(SIMD, 0x7f7fe418, D|N, 0), // UCVTF
V(SIMD, 0x2f20fc41, D|N, 0), V(SIMD, 0x6f70fc41, D|N, 0), V(SIMD, 0x7f7ffc18, D|N, 0), // FCVTZU
V(SIMD, 0x0f089441, D|N, 0), V(SIMD, 0x5f089441, D|N, 0), V(SIMD, 0x5f3f9418, D|N, 0), // SQSHRN
V(SIMD, 0x0f089c41, D|N, 0), V(SIMD, 0x5f089c41, D|N, 0), V(SIMD, 0x5f3f9c18, D|N, 0), // SQRSHRN
V(SIMD, 0x2f088441, D|N, 0), V(SIMD, 0x7f088441, D|N, 0), V(SIMD, 0x7f3f8418, D|N, 0), // SQSHRUN
V(SIMD, 0x2f088c41, D|N, 0), V(SIMD, 0x7f088c41, D|N, 0), V(SIMD, 0x7f3f8c18, D|N, 0), // SQRSHRUN
V(SIMD, 0x2f089441, D|N, 0), V(SIMD, 0x7f089441, D|N, 0), V(SIMD, 0x7f3f9418, D|N, 0), // UQSHRN
V(SIMD, 0x2f089c41, D|N, 0), V(SIMD, 0x7f089c41, D|N, 0), V(SIMD, 0x7f3f9c18, D|N, 0), // UQRSHRN
V(SIMD, 0x7f401441, D|N, 0), V(SIMD, 0x7f601441, D|N, 0), V(SIMD, 0x7f7f1418, D|N, 0), // USRA
V(SIMD, 0x7f404441, D|N, 0), V(SIMD, 0x7f604441, D|N, 0), V(SIMD, 0x7f7f4418, D|N, 0), // SRI
V(SIMD, 0x7f405441, D|N, 0), V(SIMD, 0x7f605441, D|N, 0), V(SIMD, 0x7f7f5418, D|N, 0), // SLI
V(SIMD, 0x0f088c41, D|N, 0), V(SIMD, 0x0f248c41, D|N, 0), V(SIMD, 0x0f3f8c18, D|N, 0), // RSHRN
V(SIMD, 0x4f088c41, D|N, 0), V(SIMD, 0x4f248c41, D|N, 0), V(SIMD, 0x4f3f8c18, D|N, 0), // RSHRN2
V(SIMD, 0x4f089441, D|N, 0), V(SIMD, 0x4f249441, D|N, 0), V(SIMD, 0x4f3f9418, D|N, 0), // SQSHRN2
V(SIMD, 0x4f089c41, D|N, 0), V(SIMD, 0x4f249c41, D|N, 0), V(SIMD, 0x4f3f9c18, D|N, 0), // SQRSHRN2
V(SIMD, 0x6f088441, D|N, 0), V(SIMD, 0x6f248441, D|N, 0), V(SIMD, 0x6f3f8418, D|N, 0), // SQSHRUN2
V(SIMD, 0x6f088c41, D|N, 0), V(SIMD, 0x6f248c41, D|N, 0), V(SIMD, 0x6f3f8c18, D|N, 0), // SQRSHRUN2
V(SIMD, 0x6f089441, D|N, 0), V(SIMD, 0x6f249441, D|N, 0), V(SIMD, 0x6f3f9418, D|N, 0), // UQSHRN2
V(SIMD, 0x6f089c41, D|N, 0), V(SIMD, 0x6f249c41, D|N, 0), V(SIMD, 0x6f3f9c18, D|N, 0), // UQRSHRN2
// AdvSIMD two-register miscellaneous, vector integer and narrowing FP, and scalar
V(SIMD, 0x5ea0d841, D|N, 0), V(SIMD, 0x5ee0d818, D|N, 0), V(SIMD, 0x5ee0d841, D|N, 0), // FCMEQ
V(SIMD, 0x5ea0c841, D|N, 0), V(SIMD, 0x5ee0c818, D|N, 0), V(SIMD, 0x5ee0c841, D|N, 0), // FCMGT
V(SIMD, 0x7ea0c841, D|N, 0), V(SIMD, 0x7ee0c818, D|N, 0), V(SIMD, 0x7ee0c841, D|N, 0), // FCMGE
V(SIMD, 0x0e203841, D|N, 0), V(SIMD, 0x4ea03808, D|N, 0), V(SIMD, 0x5ee03818, D|N, 0), // SUQADD
V(SIMD, 0x0e207841, D|N, 0), V(SIMD, 0x4ea07808, D|N, 0), V(SIMD, 0x5ee07818, D|N, 0), // SQABS
V(SIMD, 0x2e203841, D|N, 0), V(SIMD, 0x6ea03808, D|N, 0), V(SIMD, 0x7ee03818, D|N, 0), // USQADD
V(SIMD, 0x2e207841, D|N, 0), V(SIMD, 0x6ea07808, D|N, 0), V(SIMD, 0x7ee07818, D|N, 0), // SQNEG
V(SIMD, 0x0e208841, D|N, 0), V(SIMD, 0x4e608841, D|N, 0), V(SIMD, 0x5ee08818, D|N, 0), // CMGT
V(SIMD, 0x2e209841, D|N, 0), V(SIMD, 0x6e609841, D|N, 0), V(SIMD, 0x7ee09818, D|N, 0), // CMLE
V(SIMD, 0x0e202841, D|N, 0), V(SIMD, 0x4e202841, D|N, 0), V(SIMD, 0x4ea02818, D|N, 0), // SADDLP
V(SIMD, 0x0e204841, D|N, 0), V(SIMD, 0x4e204841, D|N, 0), V(SIMD, 0x4ea04818, D|N, 0), // CLS
V(SIMD, 0x0e206841, D|N, 0), V(SIMD, 0x4e206841, D|N, 0), V(SIMD, 0x4ea06818, D|N, 0), // SADALP
V(SIMD, 0x0e214841, D|N, 0), V(SIMD, 0x5e214841, D|N, 0), V(SIMD, 0x5ea14818, D|N, 0), // SQXTN
V(SIMD, 0x2e212841, D|N, 0), V(SIMD, 0x7e212841, D|N, 0), V(SIMD, 0x7ea12818, D|N, 0), // SQXTUN
V(SIMD, 0x2e214841, D|N, 0), V(SIMD, 0x7e214841, D|N, 0), V(SIMD, 0x7ea14818, D|N, 0), // UQXTN
V(SIMD, 0x4e214841, D|N, 0), V(SIMD, 0x4e614808, D|N, 0), V(SIMD, 0x4ea14818, D|N, 0), // SQXTN2
V(SIMD, 0x6e212841, D|N, 0), V(SIMD, 0x6e612808, D|N, 0), V(SIMD, 0x6ea12818, D|N, 0), // SQXTUN2
V(SIMD, 0x6e214841, D|N, 0), V(SIMD, 0x6e614808, D|N, 0), V(SIMD, 0x6ea14818, D|N, 0), // UQXTN2
V(SIMD, 0x0ea1c841, D|N, 0), V(SIMD, 0x4ea1c818, D|N, 0), V(SIMD, 0x4ea1c841, D|N, 0), // URECPE
V(SIMD, 0x2e616841, D|N, 0), V(SIMD, 0x7e616818, D|N, 0), V(SIMD, 0x7e616841, D|N, 0), // FCVTXN
V(SIMD, 0x2ea1c841, D|N, 0), V(SIMD, 0x6ea1c818, D|N, 0), V(SIMD, 0x6ea1c841, D|N, 0), // URSQRTE
V(SIMD, 0x5e21a841, D|N, 0), V(SIMD, 0x5e61a818, D|N, 0), V(SIMD, 0x5e61a841, D|N, 0), // FCVTNS
V(SIMD, 0x5e21b841, D|N, 0), V(SIMD, 0x5e61b818, D|N, 0), V(SIMD, 0x5e61b841, D|N, 0), // FCVTMS
V(SIMD, 0x5e21c841, D|N, 0), V(SIMD, 0x5e61c818, D|N, 0), V(SIMD, 0x5e61c841, D|N, 0), // FCVTAS
V(SIMD, 0x5ea0e841, D|N, 0), V(SIMD, 0x5ee0e818, D|N, 0), V(SIMD, 0x5ee0e841, D|N, 0), // FCMLT
V(SIMD, 0x5ea1a841, D|N, 0), V(SIMD, 0x5ee1a818, D|N, 0), V(SIMD, 0x5ee1a841, D|N, 0), // FCVTPS
V(SIMD, 0x5ea1d841, D|N, 0), V(SIMD, 0x5ee1d818, D|N, 0), V(SIMD, 0x5ee1d841, D|N, 0), // FRECPE
V(SIMD, 0x5ea1f841, D|N, 0), V(SIMD, 0x5ee1f818, D|N, 0), V(SIMD, 0x5ee1f841, D|N, 0), // FRECPX
V(SIMD, 0x7e21a841, D|N, 0), V(SIMD, 0x7e61a818, D|N, 0), V(SIMD, 0x7e61a841, D|N, 0), // FCVTNU
V(SIMD, 0x7e21b841, D|N, 0), V(SIMD, 0x7e61b818, D|N, 0), V(SIMD, 0x7e61b841, D|N, 0), // FCVTMU
V(SIMD, 0x7e21c841, D|N, 0), V(SIMD, 0x7e61c818, D|N, 0), V(SIMD, 0x7e61c841, D|N, 0), // FCVTAU
V(SIMD, 0x7ea0d841, D|N, 0), V(SIMD, 0x7ee0d818, D|N, 0), V(SIMD, 0x7ee0d841, D|N, 0), // FCMLE
V(SIMD, 0x7ea1a841, D|N, 0), V(SIMD, 0x7ee1a818, D|N, 0), V(SIMD, 0x7ee1a841, D|N, 0), // FCVTPU
V(SIMD, 0x7ea1d841, D|N, 0), V(SIMD, 0x7ee1d818, D|N, 0), V(SIMD, 0x7ee1d841, D|N, 0), // FRSQRTE
V(SIMD, 0x0e216808, D|N, 0), V(SIMD, 0x0e216818, D|N, 0), V(SIMD, 0x0e216841, D|N, 0), // FCVTN
V(SIMD, 0x4e216808, D|N, 0), V(SIMD, 0x4e216818, D|N, 0), V(SIMD, 0x4e216841, D|N, 0), // FCVTN2
V(SIMD, 0x5ee0a808, D|N, 0), V(SIMD, 0x5ee0a818, D|N, 0), V(SIMD, 0x5ee0a841, D|N, 0), // CMLT
V(SIMD, 0x5ee0b808, D|N, 0), V(SIMD, 0x5ee0b818, D|N, 0), V(SIMD, 0x5ee0b841, D|N, 0), // ABS
V(SIMD, 0x6e616808, D|N, 0), V(SIMD, 0x6e616818, D|N, 0), V(SIMD, 0x6e616841, D|N, 0), // FCVTXN2
V(SIMD, 0x7ee0b808, D|N, 0), V(SIMD, 0x7ee0b818, D|N, 0), V(SIMD, 0x7ee0b841, D|N, 0), // NEG
// AdvSIMD scalar three same
V(SIMD, 0x5e200c41, D|N|M, 0), V(SIMD, 0x5ea00c41, D|N|M, 0), V(SIMD, 0x5eff0c18, D|N|M, 0), // SQADD
V(SIMD, 0x5e202c41, D|N|M, 0), V(SIMD, 0x5ea02c41, D|N|M, 0), V(SIMD, 0x5eff2c18, D|N|M, 0), // SQSUB
V(SIMD, 0x5e204c41, D|N|M, 0), V(SIMD, 0x5ea04c41, D|N|M, 0), V(SIMD, 0x5eff4c18, D|N|M, 0), // SQSHL
V(SIMD, 0x5e205c41, D|N|M, 0), V(SIMD, 0x5ea05c41, D|N|M, 0), V(SIMD, 0x5eff5c18, D|N|M, 0), // SQRSHL
V(SIMD, 0x7e200c41, D|N|M, 0), V(SIMD, 0x7ea00c41, D|N|M, 0), V(SIMD, 0x7eff0c18, D|N|M, 0), // UQADD
V(SIMD, 0x7e204c41, D|N|M, 0), V(SIMD, 0x7ea04c41, D|N|M, 0), V(SIMD, 0x7eff4c18, D|N|M, 0), // UQSHL
V(SIMD, 0x7e205c41, D|N|M, 0), V(SIMD, 0x7ea05c41, D|N|M, 0), V(SIMD, 0x7eff5c18, D|N|M, 0), // UQRSHL
V(SIMD, 0x7e202c41, D|N|M, 0), V(SIMD, 0x7eb02c41, D|N|M, 0), V(SIMD, 0x7eff2c18, D|N|M, 0), // UQSUB
V(SIMD, 0x5e20dc41, D|N|M, 0), V(SIMD, 0x5e60dc41, D|N|M, 0), V(SIMD, 0x5e7fdc18, D|N|M, 0), // FMULX
V(SIMD, 0x5e20e441, D|N|M, 0), V(SIMD, 0x5e60e441, D|N|M, 0), V(SIMD, 0x5e7fe418, D|N|M, 0), // FCMEQ
V(SIMD, 0x5e20fc41, D|N|M, 0), V(SIMD, 0x5e60fc41, D|N|M, 0), V(SIMD, 0x5e7ffc18, D|N|M, 0), // FRECPS
V(SIMD, 0x5e60b441, D|N|M, 0), V(SIMD, 0x5ea0b441, D|N|M, 0), V(SIMD, 0x5ebfb418, D|N|M, 0), // SQDMULH
V(SIMD, 0x5ea0fc41, D|N|M, 0), V(SIMD, 0x5ee0fc41, D|N|M, 0), V(SIMD, 0x5efffc18, D|N|M, 0), // FRSQRTS
V(SIMD, 0x7e20e441, D|N|M, 0), V(SIMD, 0x7e60e441, D|N|M, 0), V(SIMD, 0x7e7fe418, D|N|M, 0), // FCMGE
V(SIMD, 0x7e20ec41, D|N|M, 0), V(SIMD, 0x7e60ec41, D|N|M, 0), V(SIMD, 0x7e7fec18, D|N|M, 0), // FACGE
V(SIMD, 0x7e60b441, D|N|M, 0), V(SIMD, 0x7ea0b441, D|N|M, 0), V(SIMD, 0x7ebfb418, D|N|M, 0), // SQRDMULH
V(SIMD, 0x7ea0e441, D|N|M, 0), V(SIMD, 0x7ee0e441, D|N|M, 0), V(SIMD, 0x7effe418, D|N|M, 0), // FCMGT
V(SIMD, 0x7ea0ec41, D|N|M, 0), V(SIMD, 0x7ee0ec41, D|N|M, 0), V(SIMD, 0x7effec18, D|N|M, 0), // FACGT
// The remaining baseline forms: FNMUL, FCVT to and from half, FMOV immediate .2s/.4s, INS with ignored index bits
V(FP, 0x1e208841, D|N|M, 0), V(FP, 0x1e608841, D|N|M, 0), // FNMUL s, d
V(FP, 0x1e23c041, D|N, 0), V(FP, 0x1e63c041, D|N, 0), // FCVT h from s, h from d
V(FP, 0x1ee24041, D|N, 0), V(FP, 0x1ee2c041, D|N, 0), // FCVT s from h, d from h
V(SIMD, 0x0f00f441, D, 0), V(SIMD, 0x4f07f7e1, D, 0), // FMOV .2s, .4s immediate
V(SIMD, 0x6e020c41, D|N, 0), V(SIMD, 0x6e0c3441, D|N, 0), V(SIMD, 0x6e147c41, D|N, 0), // INS h, s with low index bits set
// End of the SIMD class blocks.
V(SIMD, 0x0e201841, D|N, 0), V(SIMD, 0x4e201bff, D|N, 0), // REV16 .8b/.16b (Django's SQLite)
V(SIMD, 0x0e617bff, D|N, 0), V(SIMD, 0x4e617bbe, D|N, 0), // FCVTL/FCVTL2 .2d from .2s/.4s
V(SIMD, 0x0e217841, D|N, 0), V(SIMD, 0x4e217841, D|N, 0), // FCVTL/FCVTL2 .4s from .4h/.8h
V(SIMD, 0x7ee23423, D|N|M, 0), // scalar CMHI d
V(SIMD, 0x6f07f61f, D, 0), // FMOV immediate .2d
V(SIMD, 0x6ea06880, D|N, 0), V(SIMD, 0x2e206880, D|N, 0), // UADALP
V(SIMD, 0x4e31ab5a, D|N, 0), V(SIMD, 0x0e71a820, D|N, 0), // SMINV
V(SIMD, 0x6f1e17fe, D|N, 0), V(SIMD, 0x6f401420, D|N, 0), // USRA
V(SIMD, 0x6e262c21, D|N|M, 0), V(SIMD, 0x6ee22c20, D|N|M, 0), // UQSUB
V(HINT, 0xd8002000, 0, 0), V(HINT, 0xf8b168e0, 0, 0), // PRFM literal and register
T(ORDERED, 0xc8dffd81, D, D, 8, 0, 0), // ldar x,[x12]
T(ORDERED, 0x889ffd81, D, D, 4, 0, 0), // stlr w,[x12]
T(ORDERED, 0x08dffd81, D, D, 1, 0, 0), // ldarb w,[x12]
T(ORDERED, 0x489ffd81, D, D, 2, 0, 0), // stlrh w,[x12]
G(MEM, 0x18002001, D),      // ldr w, [pc + 1024]
G(MEM, 0x98002001, D),      // ldrsw x, [pc + 1024]
V(VECMEM, 0x9c002001, D, 0),// ldr q, [pc + 1024]
A(PC_REL, 0x10000261, D, 0x60ffffe0), // adr x, .+imm21
A(PC_REL, 0x90000001, D, 0x60ffffe0), // adrp x, .+imm21*4096

V(FP, 0x1e222020, N|M, 0), // fcmp s, s
V(FP, 0x1e62143b, N|M, 0), // fccmpe d,d,#11,ne
V(FP, 0x1e23bc41, D|N|M, 0), // fcsel s,s,s,lt
V(FP, 0x1f439041, D|N|M|A, 0), // fmsub d,d,d,d
V(FP, 0x1e231841, D|N|M, 0), // fdiv s,s,s
V(FP, 0x1e644041, D|N, 0), // frintn d,d
V(FP, 0x1e21c041, D|N, 0), // fsqrt s,s
V(FP, 0x9e660041, D|N, D), // fmov x,d
V(FP, 0x9e670041, D|N, N), // fmov d,x
V(FP, 0x9eae0041, D|N, D), // fmov x,v.d[1]
V(FP, 0x9eaf0041, D|N, N), // fmov v.d[1],x
V(FP, 0x9e58d041, D|N, D), // fcvtzs x,d,#12
V(FP, 0x9e43cc41, D|N, N), // ucvtf d,x,#13
V(FP, 0x1e2a1001, D, 0),   // fmov s,#0.25
V(SIMD, 0x4e080c41, D|N, N), // dup v.2d,x
V(SIMD, 0x4e141c41, D|N, N), // ins v.s[2],w
V(SIMD, 0x4e183c41, D|N, D), // umov x,v.d[1]
V(SIMD, 0x0e1d3c41, D|N, D), // umov w,v.b[14]
V(SIMD, 0x6e0e7441, D|N, 0), // ins v.h[3],v.h[7]
V(SIMD, 0x4ee38441, D|N|M, 0), // add v.2d,v.2d,v.2d
V(SIMD, 0x4ea38441, D|N|M, 0), // add v.4s,v.4s,v.4s
V(SIMD, 0x6e012004, D|N|M, 0), // ext v.16b,v.16b,v.16b,#4
V(SIMD, 0x5e180473, D|N, 0), // dup d,v.d[1]
V(SIMD, 0x6f395486, D|N, 0), // sli v.4s,v.4s,#25
V(SIMD, 0x6ee31c41, D|N|M, 0), // bif v.16b,v.16b,v.16b
V(SIMD, 0x4e205841, D|N, 0), // cnt v.16b,v.16b
V(SIMD, 0x4e31b841, D|N, 0), // addv b,v.16b
V(SIMD, 0x6f390441, D|N, 0), // ushr v.4s,v.4s,#7
V(SIMD, 0x5f655441, D|N, 0), // shl d,d,#37
V(SIMD, 0x0f13a441, D|N, 0), // sshll v.4s,v.4h,#3
V(SIMD, 0x4f0525a1, D, 0), // movi v.4s,#0xad,lsl #8
V(SIMD, 0x4e030041, D|N|M, 0), // tbl v.16b,{v.16b},v.16b
V(SIMD, 0x4e9e1bff, D|N|M, 0), // uzp1 v.4s,v.4s,v.4s

G(SYSTEM, 0xd53b4201, D), // mrs x,nzcv
G(SYSTEM, 0xd51b4201, D), // msr nzcv,x
G(SYSTEM, 0xd53b4401, D), // mrs x,fpcr
G(SYSTEM, 0xd51b4401, D), // msr fpcr,x
G(SYSTEM, 0xd53b4421, D), // mrs x,fpsr
G(SYSTEM, 0xd51b4421, D), // msr fpsr,x
G(BARRIER, 0xd5033bbf, 0), // dmb ish
G(BARRIER, 0xd5033b9f, 0), // dsb ish
G(BARRIER, 0xd5033fdf, 0), // isb
G(HINT, 0xd503201f, 0), // nop
G(HINT, 0xd503203f, 0), // yield
G(HINT, 0xd50324ff, 0), G(HINT, 0xd503251f, 0), G(HINT, 0xd5032fff, 0), // hints #39, #40 (CHKFEAT), #127: unimplemented hints are NOPs
V(HINT, 0xf881c020, 0, 0), // PRFUM (libvips)
