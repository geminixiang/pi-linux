# Where translated code spends its time

**Diagnosis of 2026-11-27, Mac only; no translator behaviour changed.** On the S24 a cold `go build` spends 110–130 s in translated code and `go test` 126–142 s ([kernel-lock.md](kernel-lock.md#2-per-address-space-lock-and-fast-page-faults-option-b-built-2026-11-27)), against 10–20 s natively. On the Mac the same code runs 7.4 host instructions per guest instruction, and **69% of those host instructions are the address check of the software MMU**: 15.7 host words for every guest load or store, of which 13.6 only decide whether the access may go ahead. In the PC samples that check is 39% of Go's translated-code time (52% of `bc`'s); with the TLB refills and atomics it sends to a C helper, it is half of the time. Direct branches and polls account for 12%, full exits to the dispatcher for 9%, indirect branches for 6%, and spills for 4%. The guest's own instructions are about 6%.

**Built on 2026-11-29: 4.1, 4.3 and 4.5(a)** (§7). On the Mac they took the sampled translated code of a cold `go build` from 20.9 to 13.7 s; its quiet wall time fell 9% with 4.1 and another 10% with 4.3 and 4.5 (two A/B sessions). On the S24, 4.3 and 4.5 (v0.1.2 to v0.1.3) took about 10% off a cold `go build` and 58% off a Python loop ([results.md](results.md#larger-tlb-and-probe-chain-on-the-s24-2026-11-29)).

**Recommendation (§5).** Fold the page-crossing and permission tests into the tag comparison first. That should cut the check from 15.7 to about 10.5 words per access. Then make two small commits, one for the larger TLB and one to walk the whole hash chain on an indirect miss without a full exit. Expected together on the S24: about −20 to −31 s of the 110 s of translated code in `go build`. Sharing one check among accesses off the same base (39% of Go's accesses qualify) is the next large step after that and needs its own design, as decided on 2026-11-20.

## 1. How it was measured

The commit `perf(xlat): count and sample translated code by what emitted it` adds the following measurements. They stay off unless the corresponding environment variable enables them:

- **A tag per emitted host word.** Every word the translator emits carries what emitted it: the guest instruction itself (`guest`), a spill load or store (`spill`), the address computation (`mem_addr`), the page-crossing test (`mem_split`), the TLB index, load, permission and tag test (`mem_tlb`), the host access (`mem_access`), writeback (`mem_wb`), direct branches (`branch`), return-address constants (`link`), the safe-point poll (`poll`), the inline indirect lookup (`indirect`), constants for `ADR`/`ADRP`/system registers (`const`), the call sequence of exclusive, ordered and LSE accesses (`atomic`), and the words off the hit path: memory cold paths (`cold`), exit stubs (`stub`) and profiling (`profile`). The tags live in a side array of the arena; the code is the same.
- **Counted runs** (`PL_XLAT_PROFILE` with `PL_XLAT_MIX=1`, `PL_XLAT_PROFILE_BLOCKS=0`): each block also counts its own executions with one `STADD`. Executions × the block's static mix give executed host words per tag, guest instructions per class, spill accesses per register and accesses that follow one with the same unchanged base in their block. The memory helper counts TLB refills, page-crossing accesses, atomics and faults per task. These are exact counts; the counter changes timing, so no time is taken from these runs.
- **PC samples** (`PL_WALL_PROFILE` with `PL_WALL_PCS=1`, macOS): the existing 1 ms wall sampler, for each worker whose phase is translated code, reads that thread's PC with `thread_get_state` and maps it to an arena tag and block, or to a host symbol (`xl_enter`, `xl_mmu_access`, …). A sample whose worker has left translated code by the time its PC is read counts as *moved* and is left out (8.6% of Go's samples, 31% of `bc`'s, which switches between processes constantly).
- `scripts/xlat-cost.py` adds the raw files up.

Mac, Apple M4, frozen runner of this branch (main at `356a5f0` plus the counters), 889 MiB pool for Go, the Step 8 stores cloned. One counted and one sampled run per workload. **Not quiet:** the other agent's Go builds were running in the main tree; the sampled `go build` started at a load of 7, `go test` at 7, `bc` at 3. The shares below are of the sampled translated-code time, which contention stretches but does not redistribute much; no wall time from these runs is compared with anything.

## 2. The breakdown

### What runs

| Counted run | `go build` | `go test` | `bc` pipeline, full bound |
| --- | ---: | ---: | ---: |
| Guest instructions executed | 116.4 G | 154.1 G | 215.1 G |
| Blocks executed (guest instructions per block) | 25.1 G (4.6) | 33.3 G (4.6) | 50.9 G (4.2) |
| **Host words on the hit path per guest instruction** | **7.40** | **7.38** | **6.30** |
| Loads and stores, share of guest instructions | 37.6% | 37.4% | 30.4% |
| … with SP as the base | 50.1% of them | 50.5% | 32.8% |
| … after one with the same unchanged base in their block | 39.0% (30.8% on SP) | — | 29.6% (16.3% on SP) |
| **Host words per load or store** | **15.7** | **15.7** | **15.1** |
| Share of all host words that serve loads and stores | 79.7% | 79.6% | 73.0% |
| TLB refills through the helper (of accesses) | 483 M (1.10%) | 645 M (1.12%) | 0.03 M |
| Exclusive, ordered and LSE accesses through the helper | 267 M | 404 M | 204 M (half `STXR`) |
| Indirect lookups / inline misses / full exits | 2,966 / 307 / 85.3 M | 3,921 / 391 / 106.1 M | 7,916 / 665 / 7.5 M |
| Direct exits / block-table lookups / table misses | 10.4 / 97.8 / 13.8 M | 12.4 / 121.8 / 16.5 M | 0 / 25.8 / 0.01 M |
| Spill loads and stores (largest registers) | 11.2 G (x27 4.1, x13 2.3, x28 1.9, x14 1.8, x26 1.0) | 14.7 G | 5.2 G (x25 2.0) |

The shared-base row is an upper bound. The counter does not compare offsets, so some of those accesses are on another page. `go test` was counted before that counter existed.

Host words per guest instruction in `go build`, executed on the hit path:

| `mem_tlb` | `mem_split` | `mem_access` | `branch` | `mem_addr` | `guest` | `indirect` | `poll` | `spill` | `const` | `link` | `mem_wb` | `atomic` |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 3.38 | 1.36 | 0.75 | 0.48 | 0.38 | 0.37 | 0.28 | 0.12 | 0.10 | 0.07 | 0.06 | 0.03 | 0.02 |

One guest load or store becomes, when the TLB hits ([`xlat/mem.c`](../xlat/mem.c)):

```
add  x12, xN, #off            address                      mem_addr   1
add  x13, x12, #size-1        does it cross a page?        mem_split  4
eor  x13, x13, x12
lsr  x13, x13, #12
cbnz x13, cold
eor  x13, x12, x12, lsr #8    TLB index                    mem_tlb    9
ubfx x13, x13, #12, #8
add  x14, x10, #832
add  x14, x14, x13, lsl #4
ldp  x13, x14, [x14]          tag | permissions, addend
tbz  x13, #R/W, cold          permission
eor  x13, x13, x12            tag
lsr  x13, x13, #12
cbnz x13, cold
add  x14, x12, x14            host address                 mem_access 2
ldr  xT, [x14]                the access itself
```

Example, the hot block at guest `0x1000373904` of the Go compiler (a frame-clearing loop: four `stp xzr, xzr, [x0], #16`, `sub`, `cbnz`): 6 guest instructions, 73 host words on the hit path, 17 per store. The 400 hottest blocks of `go build` hold only 26% of its samples at a time-weighted 8.8 host words per guest instruction: there is no hot loop to special-case; the cost is the per-access sequence everywhere.

**Not costs here.** NZCV is the host's own register inside translated code, so flags cost nothing on the hit path (they are saved only on helper calls and exits). Code-cache misses and invalidation are not in translated code: `go build` had no write to code and 10 full-arena flushes; translation and its mutex are separate buckets (8.8 s and 8.6 s in this loaded profile, 3.5 and 3.1 s in the earlier baseline). Page-crossing accesses are rare (5 M in `go build`), but the test for them runs on every access.

### Where the time goes

The table groups PC samples of translated code. The Mac time in each cell is the share multiplied by the sampled translated-code time of that run (20.2 s `go build`, 27.6 s `go test`, 29.7 s `bc`).

| Group (tags and host symbols) | `go build`: share, Mac | `go test` | `bc` |
| --- | ---: | ---: | ---: |
| **Address check**: `mem_addr`, `mem_split`, `mem_tlb` | **39.0%, 7.9 s** | 39.8%, 11.0 s | 52.4%, 15.6 s |
| The data access itself: `mem_access`, `mem_wb` | 11.2%, 2.3 s | 12.1%, 3.3 s | 10.8%, 3.2 s |
| Direct branches, links, safe-point polls | 12.1%, 2.5 s | 12.2%, 3.4 s | 13.0%, 3.9 s |
| Memory helper: `cold`, `atomic`, `xl_mmu`, `xl_mmu_access` (refills, atomics) | 11.1%, 2.2 s | 9.8%, 2.7 s | 1.8%, 0.5 s |
| Full exits: `xl_enter`, `xl_leave`, exit stubs | 8.9%, 1.8 s | 7.7%, 2.1 s | 1.5%, 0.5 s |
| Indirect branches: inline lookup, `xl_indirect` probe | 5.7%, 1.2 s | 5.6%, 1.5 s | 8.7%, 2.6 s |
| Spills | 3.7%, 0.7 s | 4.0%, 1.1 s | 0.5%, 0.1 s |
| The guest's own instructions: `guest`, `const` | 6.0%, 1.2 s | 6.8%, 1.9 s | 5.5%, 1.6 s |
| Other host code (mostly samples that left between the two reads) | 2.3% | 2.1% | 5.9% |

- **Time follows instructions only loosely on the Mac.** The check is 69% of Go's host words but 39% of its time: the M4 runs the independent split test beside the TLB load (`mem_split` is 18% of words and 2% of samples). The samples mostly fall on the dependent instruction sequence: `eor`, `ubfx`, `add`, `add`, `ldp`, `eor`, `lsr`, `cbnz`, `add`, `ldr`.
- **The memory helper** costs Go 2.2–2.7 s for 750 M–1,050 M calls: every TLB refill and every `LDAR`, `STLR`, `LDADD`, `CAS`, `SWP` saves 18 registers and NZCV, calls C and walks the three-level page table (atomics do not use the TLB at all).
- **Full exits** are mostly indirect-cache misses that the shallow first-slot assembly probe ([results.md](results.md#indirect-target-cache-and-shallow-probe-2026-11-21)) does not resolve: 85 M of them in `go build`, while the C dispatcher behind them misses its table only 13.8 M times. Each one saves and restores all general and 32 vector registers.
- The 2.5 s of branches include skid: a sample on the `B` that ends a block is often waiting for the check before it. Blocks are short (4.6 guest instructions), so every block pays its end branch, and every backward branch two poll words.

## 3. The costs, ranked

On the S24 translated code took 110.8 s of a cold `go build`, 126.0 s of `go test` and 139.9 s of the `bc` pipeline in the hold-timer profiles ([kernel-lock.md](kernel-lock.md#2-per-address-space-lock-and-fast-page-faults-option-b-built-2026-11-27)), 5.5, 4.6 and 4.7 times the Mac's sampled translated code here. The S24 column applies the Mac shares to those totals; it is an estimate, not a measurement.

| # | Cost | Mac `go build` | S24 `go build` / `go test` / `bc`, estimated |
| --- | --- | ---: | ---: |
| 1 | Address check on every load and store | 7.9 s (39%) | 43 / 50 / 73 s |
| 2 | Direct branches, return-address constants, safe-point polls | 2.5 s (12%) | 13 / 15 / 18 s |
| 3 | Memory helper: TLB refills and every atomic | 2.2 s (11%) | 12 / 12 / 3 s |
| 4 | Full exits to the dispatcher (plus 0.4 s of dispatcher C outside translated code) | 1.8 s (9%) | 10 / 10 / 2 s |
| 5 | Indirect branches: inline lookup and the assembly probe | 1.2 s (6%) | 6 / 7 / 12 s |
| 6 | Spills of guest x13, x14, x18, x25–x28 | 0.7 s (4%) | 4 / 5 / 1 s |
| — | The data access and the guest's own instructions (what native code also does) | 3.5 s (17%) | 19 / 24 / 23 s |

**How this should scale to the phone.** Two observations suggest that row 1 underestimates the S24 address-check time:

- The share of time is not the share of instructions: on the Mac the check is 69% of Go's host words and 39% of its time, because a wide core overlaps much of it. `:linux` runs on the S24's cores 0–6 ([results.md](results.md#s24-production-findings-that-revised-hosting-assumptions-2026-11-2327)), Cortex-A720 and A520, not the prime core; narrower cores overlap less, so their time follows the instruction count more closely.
- In the first S24 probe, the memory-heavy `copy` and `sieve` benchmarks ran at 5.1× and 2.3× native on the S24 with this inline check, the arithmetic ones at 1.0× ([results.md](results.md#feasibility-probe-s24-2026-11-18)).

Rows 3–5 involve memory traffic (register saves, page-table walks, hash tables) and likely scale with the phone's memory latency rather than its issue width. The measurements do not separate those effects. Counted runs are host-independent: `PL_XLAT_MIX` on the S24 would give the same counts, and the time shares there need a sampler Android allows (`simpleperf` in a debuggable test app), not `thread_get_state`.

## 4. What to do about each

Every change below keeps the generated code's contract with the rest of the system: a block is entered only at its first word, published code changes only by one `B` word or under the stop, faults stay precise. Expected gains are for translated code, Mac `go build` / S24 `go build`, from the shares above; "proven by" lists the existing gates plus what each needs new.

### 4.1 A cheaper inline check (cost 1)

- Use the existing comparison for the page-crossing and permission checks, and use a register offset for single-register accesses. (a) Compare the TLB tag against the page of the *last* byte (`x12 + size − 1`) instead of testing for a crossing separately: an access that crosses a page then misses the tag and takes the cold path, which already handles crossings. 4 words become 1. (b) Keep a read tag and a write tag per entry (a 32-byte entry, `ldp` at offset 0 or 16 by access kind), so the tag comparison checks permissions without a separate `tbz`. (c) For single-register accesses use the register-offset form `ldr xT, [x12, x14]` and drop the `add`; pairs keep it.
- The estimate is a drop from 15.7 to about 10.5 host words per access (−33%), mostly from the dependent instruction sequence. That would reduce row 1 by 25–40%: **−2.0 to −3.2 s Mac, −11 to −17 s S24 `go build`** (−12 to −20 s `go test`, −18 to −29 s `bc`).
- **Effort, risk.** Two to four days: `memory_insn`, `cold_paths` and the refill in `mmu.c`, the TLB layout and `xl_tlb_flush_range`. Low to medium risk: what can go wrong is a crossing or a permission that is not caught, and both have tests.
- **Proven by.** T1's memory classes (128 memory, 80 vector memory, 152 structure cases) plus a new T1 case for every access size at every offset within 64 bytes of a page end, read and write, with the second page absent and read-only; `tests/check.sh` (`BAD_SPLIT`, `BAD_WRITE`, `TLB_COLLISION`); the BusyBox suite, libc-test, the ten-minute stress, `go build` and `go test` against the VM.
- **Built** (`2361a8c`, §7). The refill never caches a page in its lower neighbour's slot (2 pages in 2^(2 × `TLB_BITS`)), else a crossing access would hit the next page's entry; T1 has a fixture for that pair and the page-end sweep. Measured words per access fell from 15.7 to 11.1, and translated code of the profiled cold `go build` fell from 20.9 to 17.2 s (−3.7 s Mac, above the estimate).
- **Similar.** dynarmic's page-table fast path can route page-crossing accesses to its slow path from the same lookup (`detect_misaligned_access_via_page_table` with `only_detect_misalignment_via_page_table_on_page_boundary`, 0BSD). Tong, Koju, Kawahito and Moshovos measured QEMU's software TLB at 38% of emulation time and gained 24% by shortening lookup and refill (TACO 2015). [References](references.md#translation-cost).

### 4.2 One check for accesses off the same base (cost 1, after 4.1)

- **What.** Within a block, when an access uses a base register that an earlier access in the block used and nothing wrote since, check once for the span of all their offsets and reuse the host addend. 39% of Go's accesses qualify by the counter (31% on SP; an upper bound, offsets not compared); each saves about 8 of 10.5 words after 4.1.
- **Expected.** A further −20 to −30% of row 1: −1.2 to −2.0 s Mac, −7 to −12 s S24 `go build`.
- **Effort, risk.** One to two weeks and a design first, as decided on 2026-11-20. The addend has to live somewhere between the accesses (a slot in `XlCpu`, one load, or a host register freed from the guest map), and a span that misses must fall back to per-access checks so that a fault still names the right instruction with nothing after it committed. Medium risk.
- **Proven by.** All of 4.1, and T2 programs that fault at the second and at the last access of a shared group and check `si_addr`, the pc and every register.
- **Similar.** Zeng, Tan and Morrisett remove sandbox checks that a range analysis proves redundant, including stack accesses through `esp` (CCS 2011).

### 4.3 A larger TLB (cost 3, part)

- **What.** 256 entries cover 1 MiB; Go misses on 1.1% of its accesses, 483 M refills in `go build`. 2,048 entries (32 KiB per task at 16 bytes, 64 KiB after 4.1) is a change of `TLB_BITS` and the index width.
- **Expected.** Refills are 64% of Go's helper calls. If they fall by half to three quarters, and the helper's time follows its calls: **−0.7 to −1.1 s Mac, −4 to −6 s S24.** Nothing for `bc`.
- **Effort, risk.** Hours. Low: flushing a task's TLB clears 8 times more memory, which happens at bind and on revocation (thousands of times per build, not millions); `xl_tlb_flush_range` walks every entry and may want a page-indexed loop.
- **Proven by.** `TLB_COLLISION` and the refill tests rewritten for the new index, T1, the stress with revocations, Go against the VM. Count refills before and after with `PL_XLAT_MIX`.
- **Measured after implementation (§7).** TLB refills fell from 482 M to 72–95 M (−80 to −85%) in `go build` and from 528 M to 0.1 M in the Python loop. The memory helper and its cold paths fell from 1.9 to 0.7 s in the profiled `go build`. The fields that generated code reads from `Cpu` now come before the 64 KiB TLB. Each offset therefore fits in one immediate.

### 4.4 Atomics without the C helper (cost 3, part)

- **What.** `LDAR`, `STLR` and the LSE operations translate the address and run the same host instruction; today each one calls `xl_mmu_access`, which saves 18 registers and walks the page table without using the TLB. Inline: the alignment test, the TLB check of 4.1, the host instruction; the helper only on a miss. `LDAXR`/`STXR` keep their monitor record; `STXR` can be an inline `CASAL` on hosts with LSE (both have it).
- **Expected.** 267 M calls in `go build`, 404 M in `go test`, 204 M in `bc`: **−0.4 to −0.8 s Mac, −2 to −4 s S24 `go build`**; a little for `bc`.
- **Effort, risk.** Two to three days. Medium: memory ordering is unchanged because the same instruction runs, but alignment faults and the exclusive record must stay exact.
- **Proven by.** T1's ordered (32) and LSE (136) classes and new misaligned cases, libc-test, the ten-minute stress (checked increments), `go test` (`TestAsyncPreemption`).

### 4.5 Light exits for lookups (cost 4)

- **What.** (a) `xl_indirect` looks at the first slot of the block table only; a collision falls through to a full exit, which is most of Go's 85 M full exits (the C dispatcher behind them misses its table 13.8 M times). Walk the linear-probe chain in assembly until an empty slot, with the same acquire loads and publication-epoch rule. (b) For what still leaves, the two exit depths of [design.md](design.md#the-boundary): a lookup that hits saves general registers only and stays in general-regs-only C; only translating, faults and syscalls save the 32 vector registers.
- **Expected.** Most of row 4 and of the 0.4 s dispatcher bucket: **−1.0 to −1.5 s Mac, −5 to −8 s S24 `go build`.** Little for `bc` (7.5 M full exits).
- **Effort, risk.** One to three days. Low to medium: the probe reads a table that a translator may grow; the rules for that exist and are tested.
- **Proven by.** The publication pauses and table growth of `xlat-shared`, `xlat-inval` plain and under ThreadSanitizer, the T1 indirect test, the B patch stress, Go against the VM; full exits counted before and after.
- **Only (a) was built** (§7). Full exits of `go build` fell from 91 M to 3.2 M, its dispatcher C from 0.37 to 0.05 s, and the exit code from 1.47 to 0.03 s, while the longer probe rose from 0.33 to 0.62 s. (b) is not worth building now: what still leaves is the 10.4 M direct exits and 13.8 M table misses, which translate, and about 2 M lookups that hit.
- **Similar.** FEX-Emu's dispatcher does its second-level lookup inline in assembly and calls into C only when that misses (`LookupCache.h`, MIT).

### 4.6 Returns predicted (cost 5)

- **What.** A per-task stack of (guest return address, host entry) pushed by `BL`/`BLR` and checked by `RET`; a mismatch takes today's lookup. The host address is a block's first word, so a retired block is still reached through its entry stub (variant B of [code-invalidation.md](code-invalidation.md) needs no new rule); a flush or rebind clears the stack like the indirect cache.
- **Expected.** Half of row 5: −0.3 to −0.6 s Mac, −3 s S24 `go build`, −6 s S24 `bc` (76% of `bc`'s inline misses were returns before the cache was enlarged, [results.md](results.md#indirect-target-cache-and-shallow-probe-2026-11-21)).
- **Effort, risk.** About a week. Medium: a stale or forged guest return must fall back, never jump to a wrong block.
- **Proven by.** T1 call/return cases, a T2 program that returns to a modified, an unmapped and a non-call address, `bc` and Go against the VM.
- **Similar.** Box64's `BOX64_DYNAREC_CALLRET` skips its jump table on suitable returns (MIT); Hiser et al. compare return and indirect-branch mechanisms in software dynamic translators (CGO 2007).

### 4.7 Spills and blocks (costs 6 and 2): not first

- **Register map.** Go frequently uses x27 for its assembler temporary and x28 for its goroutine pointer. musl and BusyBox use x25 instead. A static map cannot suit both; a map per image (chosen at `execve` from the ELF) would, but `xl_enter`, `xl_leave` and `xl_mmu` save fixed register sets today. At most row 6: 0.7 s Mac, 4 s S24.
- **Longer blocks.** Blocks average 4.6 guest instructions; following an unconditional `B` into the same block and laying out the fall-through path would remove some end branches and polls. Part of row 2 is skid from the check, so the gain is unknown until 4.1 is in.

## 5. Recommendation

1. **Build 4.1, the cheaper inline check, first.** It is the largest cost by far, the change stays in `mem.c`, `mmu.c` and the TLB layout, and T1 compares every access form with the CPU. Expected −11 to −17 s of translated code in a cold `go build` on the S24.
2. **Then 4.3 (larger TLB) and 4.5 (light exits) as two small commits**, each measured with the counters of this branch: −9 to −14 s more on the S24.
3. **Design 4.2 next**, the shared check, which decisions.md already made its own performance step; 4.1 lowers its gain per access and should land first. 4.4 and 4.6 after that, in the order the counters then show.

Each step: counted and sampled runs on the Mac before and after, the gates of 4.1, then the S24 (`go build`, `go test`, `bc`, alternating as in [kernel-lock.md](kernel-lock.md#2-per-address-space-lock-and-fast-page-faults-option-b-built-2026-11-27)). Translation and waiting for its mutex (15.3 and 12.9 s of a cold Go build on the S24, [results.md](results.md#android-hosting-and-s24)) are a separate subject ([results.md](results.md#shared-file-mappings-and-caches), per-file reuse).

## 6. Open questions

| | Question | Default |
| --- | --- | --- |
| U1 | Approve 4.1 as the first translator change? | Approved 2026-11-29, built |
| U2 | Then 4.3 and 4.5, or 4.4 first (it helps `bc` too)? | 4.3 and 4.5, built |
| U3 | Run the counted mix once on the S24, to confirm the counts are host-independent and to get a phone baseline? | Yes, in the S24 slot that measures §7 |
| U4 | Build 4.2 (one check per shared base) next, or translation and its mutex first ([§7](#42-or-translation-u4))? | 4.2 not now (2026-11-29); comparison in §7 |

## 7. After 4.1, 4.3 and 4.5(a) (Mac, 2026-11-29)

Mac M4, frozen runners of main plus each step, the Step 8 Go store and the `bc` store cloned, 889 MiB pool. Counted runs are exact; each profiled number is one sampled run, the runs taken in different hours. Evidence in `build/speed/` of the worktree (not in git); timings in [results.md](results.md#cheaper-inline-check-larger-tlb-and-a-chain-walking-indirect-exit-mac-2026-11-29).

| Cold `go build` | Before | 4.1 | + 4.3 | + 4.5(a) |
| --- | ---: | ---: | ---: | ---: |
| Host words per load or store (counted) | 15.7 | 11.1 | 11.1 | 11.1 |
| Host words per guest instruction (counted) | 7.39 | 5.66 | 5.65 | 5.67 |
| TLB refills (counted) | 488 M | 482 M | 72 M | 95 M |
| Full exits (counted) | 86.4 M | 94.9 M | 91.2 M | 3.2 M |
| Translated code, sampled | 20.9 s | 17.2 s | 14.4 s | 13.7 s |
| … address check (`mem_addr`, `mem_split`, `mem_tlb`) | 7.5 s | 5.4 s | 5.1 s | 5.5 s |
| … memory helper and its cold paths | 1.9 s | 1.9 s | 0.7 s | 0.7 s |
| … full exits (`xl_enter`/`xl_leave`) and the assembly probe | 1.9 s | 1.9 s | 1.8 s | 0.7 s |
| Dispatcher C, sampled | 0.40 s | 0.43 s | 0.37 s | 0.05 s |
| Translation and waiting for its mutex, sampled | 8.9 s | 8.8 s | 8.7 s | 8.7 s |

In `go test`, translated-code time fell from 21.9 to 17.1 s, refills from 640 M to 92 M, and full exits from 107 M to 3.8 M. In `bc` only 4.1 matters (down from 6.31 to 5.08 words per guest instruction); its full exits fell from 6.3 M to none.

**What is left.** The check is still 40% of Go's translated code (5.5 of 13.7 s), the share it had before, because the other costs fell as much. The largest cost outside translated code is now translation and its mutex: 8.7 s of the 24.6 s sampled wall of a cold `go build`, more than the check.

**Is 4.2 worth it now?** 39% of Go's accesses follow one with the same unchanged base in their block (an upper bound: offsets are not compared). Sharing a check would save about 8 of their 11.1 words, a quarter of the check's words. If time follows words, that is about −1.0 to −1.5 s of the 13.7 s on the Mac (4–6% of the wall), and about −6 to −9 s on the S24, an estimate that assumes the phone's translated code fell like the Mac's (110.8 × 13.7 / 20.9 ≈ 73 s, of which 40% is the check). It costs one to two weeks and a design (the addend between accesses, the fallback that keeps faults exact).

### 4.2 or translation (U4)

Translation is now the larger cost of a cold build. Counted on the Mac (main at `7475f1f`, `PL_XLAT_PROFILE` with block rows, one cold `go build`): 258 processes translated 13.36 M blocks; **96% of those blocks (97% of the translation time) repeat a block that another process had already translated from the same bytes of the same file**, nearly all of them in the 25 MB `compile` binary (13.09 M blocks); repeats inside one process are 0.3 M. In the profile of the same build, translation is 4.1 s and waiting for a process's translator mutex 4.6 s of the 24.6 s sampled wall. (An earlier measurement put cross-process reuse at an 8.6% translation-only ceiling, [results.md](results.md#memory-and-caches); since then translated code shrank by a third and the mutex wait was not counted.)

| | What it removes | Expected, Mac cold `go build` (24.6 s sampled) | Effort and risk |
| --- | --- | ---: | --- |
| 4.2: one check per shared base | about a quarter of the check's words, in every program | −1.0 to −1.5 s (estimate); S24 −6 to −9 s | one to two weeks and a design; fault precision |
| Translate outside the translator mutex (decode and emit into a private buffer, publish under the mutex) | the 4.6 s of waiting, at most; the 4.1 s of work stays | −2 to −4 s (estimate: how much of the wait is behind another thread's translation is not measured) | about a week; publication and linking rules of `xlat-shared` |
| Reuse translations across processes of one file | up to 97% of the 4.1 s and most of the waiting it causes | up to −8 s (ceiling); nothing for a single long process or a one-shot command | weeks and a design: arenas are per address space, blocks embed guest addresses (the same only for the same load address) and arena-relative links |

Translation costs more than the address checks that 4.2 would remove in cold Go and Cargo builds and tests. Translating outside the mutex would also take less time to implement. For long-running CPU work in Python, `bc`, or servers, prioritise 4.2 because those processes translate once. Measuring how much of the mutex wait is behind another thread's translation would size that step before building it.

## Reproduce

```sh
W=build/xlat   # clones of the Step 8 Go store and the kernel-lock bc store, a frozen runner in $W/runner
PL_XLAT_MIX=1 PL_XLAT_PROFILE_BLOCKS=0 STEP8_RUNNER=$W/runner/run STEP8_MAC_ONLY=1 STEP8_MODE=counts \
  STEP8_MIB=889 STEP8_REPS=1 STEP8_RESULTS=$W/counts bash scripts/step8-pairs.sh $W/step8 go-build go-test
PL_WALL_PCS=1 STEP8_RUNNER=$W/runner/run STEP8_MAC_ONLY=1 STEP8_MODE=profile \
  STEP8_MIB=889 STEP8_REPS=1 STEP8_RESULTS=$W/profile bash scripts/step8-pairs.sh $W/step8 go-build go-test
python3 scripts/xlat-cost.py $W/counts/go-build.1.counts $W/profile/go-build.1.wall
```

The `bc` pipeline runs the same way through `pilinux run --store` with `PL_XLAT_PROFILE`/`PL_XLAT_MIX` or `PL_WALL_PROFILE`/`PL_WALL_PCS` in the environment (the pipeline of [`check-emulator-bc.sh`](../scripts/check-emulator-bc.sh)). Profile mode of `step8-pairs.sh` also writes a `PL_MEMORY_PROFILE` trace of about 1 GiB for a Go build; delete it if it is not needed.
