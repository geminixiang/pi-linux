# Completing the baseline SIMD and FP decoder

**Decision of 2026-11-27 (the user):** decode every baseline SIMD and floating-point class the guest's HWCAP covers, class by class, starting with what sharp's libvips needs, until libvips has no undecoded baseline word; then build the blog of [the Astro run](#the-blog-build) end to end. Not SVE, not FP16, dot product, I8MM, RDM, FHM, FCMA, JSCVT or BF16: their HWCAP bits are not advertised, so a program that checks them does not use them, and a word from them stays a guest `SIGILL` (design.md §5).

## Method

- **The oracle for "is this word allocated"** is `llvm-objdump --mcpu=cortex-a53` (LLVM 21, from the NDK): Armv8.0-A with AES, PMULL, SHA-1, SHA-2 and CRC32. The guest also gets LSE and SHA-512; those are decoded elsewhere and left out of the comparison. LLVM is used as a tool that answers yes or no, as the clean-room rule allows for a permissive project; nothing is copied from it.
- **`scripts/simd-sweep.py`** runs the oracle and `xl_classify` over the whole SIMD and floating-point data-processing space (bits 28–25 = x111; bits 10–24 and 28–31 every value, five choices of the register bits 0–9; 2.6 M words). It lists words the oracle accepts and the decoder rejects (*missing*) and words the decoder accepts and the oracle rejects (*extra*), by mnemonic. A class is done when it has neither.
- **`scripts/census-baseline.py`** runs `pilinux census --unknown-words` over the ELF files of the goal workloads and splits the undecoded words: SIMD/FP words the oracle accepts (the work here), other baseline words (system registers, `HLT`, constrained-unpredictable exclusives: rejected by design, design.md §5), and the rest (SVE, FP16 and other unadvertised extensions, and data in `.text`).
- **Per class:** T1 cases first, failing; then the decoder leaves; the sweep clean for the class and with no extra word anywhere; `make check`; one commit. Every class here is copied unchanged: none of them names a general register.

The ELF files: `node` 24.22.3 (Alpine), sharp 0.35.5 and its libvips 8.18.7 (musl), lightningcss 1.33.0, the Astro compiler binding 0.5.2, rolldown 1.3.0, Tailwind's oxide 4.3.5, pagefind 1.6.0, esbuild 0.28.2 (all from the blog's `node_modules`), and Alpine's libpython 3.14, cmath, libsqlite3, libcrypto, libsimdutf and libgcc_s.

## Census

Undecoded words per file; *SIMD/FP baseline* is what this work removes.

| File | Undecoded, start | SIMD/FP baseline, start | Other baseline, start |
| --- | ---: | ---: | ---: |
| libvips-cpp.so | 24,496 | 21,621 | 38 (`PRFUM`) |
| node | 11,719 | 81 | 8 (`HLT`, `MRS`, `MSR`) |
| libgcc_s.so | 190 | 127 (`FCVT` to and from half) | 21 |
| libsimdutf.so | 62 | 62 | 0 |
| rolldown.node | 28 | 24 | 2 |
| pagefind | 25 | 7 | 5 |
| astro-compiler.node | 23 | 19 (`FMOV` immediate) | 2 |
| lightningcss.node | 8 | 8 | 0 |
| libpython3.14.so | 3 | 3 (`FNMUL`) | 0 |
| cmath.so, sharp.node | 1, 1 | 1, 1 | 0, 0 |
| esbuild | 99 | 0 | 11 |
| libcrypto.so | 2,317 | 0 | 7 |
| oxide.node, libsqlite3.so | 1, 0 | 0, 0 | 0, 0 |

The sweep at the start: 83,469 missing words in 127 forms, and 8,165 extra: `TBL`/`TBX` accepted with a nonzero `op2` (bits 23–22), which is unallocated. Fixed first.

## Classes

One commit each, in order. *Sweep missing* is what the whole-space sweep still lists after the commit (83,469 at the start); *libvips* is its undecoded SIMD/FP baseline words after the commit (21,621 at the start).

| Class | Sweep missing after | libvips after |
| --- | ---: | ---: |
| `TBL`/`TBX` with `op2` ≠ 00 rejected (8,165 extra words) | 83,469 | 21,621 |
| Vector and scalar x indexed element, integer: MUL, MLA, MLS, SMLAL, SMLSL, SMULL, SQDMLAL, SQDMLSL, SQDMULL, SQDMULH, SQRDMULH | 48909 | 10060 |
| Three different, vector and scalar: ADDL, ADDW, SUBL, SUBW, ADDHN, RADDHN, ABAL, SUBHN, RSUBHN, ABDL, MLAL, MLSL, MULL, SQDMLAL, SQDMLSL, SQDMULL | 31629 | 7335 |
| Shift by immediate, vector and scalar, with fixed-point SCVTF, UCVTF, FCVTZS, FCVTZU | 10149 | 1146 |
| Two-register miscellaneous, vector integer (SUQADD, USQADD, SQABS, SQNEG, compares with zero, ABS, NEG, ADDLP, ADALP, CLS, CLZ, SQXTN, UQXTN, SQXTUN), FCVTN .4h, FCVTXN, URECPE, URSQRTE, and all the scalar forms | 9404 | 217 |
| Scalar three same: SQADD, UQADD, SQSUB, UQSUB, SQSHL, UQSHL, SQRSHL, UQRSHL, SQDMULH, SQRDMULH, FMULX, FCMEQ, FCMGE, FCMGT, FACGE, FACGT, FRECPS, FRSQRTS | 1244 | 134 |
| The rest: FNMUL, FCVT to and from half, FMOV vector immediate .2s/.4s, INS (element) with its ignored index bits; FCMP/FCMPE with zero and a nonzero should-be-zero Rm stay rejected on purpose (124 words) | 0 | 0 |
| Outside SIMD: every unimplemented hint as a NOP (CHKFEAT and hint #39 in Rust code), PRFUM as a no-op (libvips) | 0 | 0 |
| Not a class: the decoder looks up its leaves by bits 28..21 instead of scanning all of them; classification of 30.9 M words (the text of every file above and 40 MB of random words) is identical, and decoding libpython's text takes 26 ns per word, against 126 after the classes above and 79 before them | 0 | 0 |
