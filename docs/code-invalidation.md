# Code invalidation by guest page

## Open after the build: the 32 MiB reservation

Invalidation by page is built and `npm install` went from 8.07 s to 2.96 s on the Mac. One half of the gate of §6 is not met: same-process file repeats are 65% of the blocks `npm install` publishes, not below 10%. All of them follow the nine flushes of a full arena; with a 128 MiB reservation (an experiment, not in the repository) there is no flush, 0.3% repeats, and the command takes 2.2 s instead of 2.9 s, with 78.5 MiB of code and 47.6 MiB of metadata in the `node` process instead of 32.0 and 20.1. Decision U3 said the limit does not change now.

**Question:** raise the per-arena reservation now (128 MiB is the reach of a direct branch, so the largest without other changes), or keep 32 MiB until the S24 numbers exist? Details in [Built](#built-2026-11-21) and [perf-results.md](perf-results.md#follow-up-code-invalidation-by-guest-page).

Written 2026-11-21 for the npm proposal in [perf-results.md](perf-results.md) ("Baseline proposals"). It was written as a design that changes no code; it has since been built, and [Built](#built-2026-11-21) says where the code differs from the text. It answers the six points of the brief in order (§1–§6), then describes a smaller variant (§7), what was rejected and what I do not know. Two things found while reading are in U4 and §4. It was revised the same day for the user's answers (below); the sections are kept as written, and the table says which parts they replace. The code was read at `209011e`, and `xlat/` again at `d02f736`, which added the table probe on an indirect miss. Statements marked *measured* come from this repository's results; *measured today* is explained in the last section; everything else about cost is an estimate and says so.

## Decisions by the user (2026-11-21)

The first version of this document asked four questions. The answers are recorded in [decisions.md](decisions.md).

| # | Question | Decision | What follows |
| --- | --- | --- | --- |
| U1 | How is a retired block made unreachable: (A) find and remove every incoming reference (direct `B` words, indirect-cache entries, the table entry), as the brief described, or (B) overwrite the block's first word with a `B` to an exit stub and clear only the table entry? | (B), the stub at the first word. | §7 is the mechanism. Of §1, the page lists, `page_next` and `words` are built; the edge lists, the always-emitted stubs and the indirect-cache ring are not. In §2, steps 2, 3 and 5 of "What the translator does" shrink to §7's "Mechanism", and the reference table and the rule for later work are replaced by one invariant: **a block is entered from outside only at its first word.** Commit 1 of §6 is not built. In §5 the audit's first clause becomes "a site goes to its own stub or to the first word of a block, published or retired", and the stale indirect-cache test asserts that the entry reaches the new code through the old first word. (A) stays in the document as the design to add if the extra branch or the four bytes per retirement are ever measured to matter. |
| U1a | Asked from the implementation, the same day. `direct` in [`xlat/emit.c`](../xlat/emit.c) can put a `B` word of the block being emitted, including its **first word**, on the `pending` list of a target that is not translated yet. If the block is retired and the target is published afterwards, `translate` patches that word: it overwrites the retirement jump, or a word of the stub written into the body. Reproduced on the Mac with the translator at `e41fdf6`: P is `B Q` with Q unmapped; retire P; publish Q; a stale transfer to P's old entry ran Q. Who cancels those patches? | Keep (B). Each block records its at most two pending-link indices. Retirement, under the stop, marks them dead; publication skips dead links. | §7 "Mechanism". `Link` stays 8 bytes, the lists stay singly linked, and retirement still never searches incoming references; the block record grows by two indices. Regressions: publish Q after retiring P and check that the stale entry still reaches the dispatcher for P; the same with P's second outgoing link pending inside the overwritten body. |
| U2 | The bound on retired code that is not reused, and whether hole reuse is built now. | Per arena, a full flush when retired bytes exceed `max(live bytes, 1 MiB)`. Hole reuse is not built until the counters of commit 3 show that this bound forces flushes costing more than 2% of a goal workload. | §3 "The bound" as written. §3 "How" and commit 5 wait for that measurement. |
| U3 | Arenas will fill: whole flushes kept them at 7.0 MiB on average and 22.9 MiB at most in `npm install` (*measured today*); with invalidation by page a Node process keeps its code up to the 32 MiB reservation, with roughly 20 MiB of records and tables. Accept, or lower the per-arena limit? | Accept. Commit 3 reports peak code and metadata per process. The S24 numbers decide any lower limit. | No limit changes now. Moving the profiling fields out of the block record (§1) stays an optional commit. |
| U4 | A store into the page that holds the storing instruction never completes today (*measured today*). Fix it, or record it as a deviation? | Fix it, as its own commit. | Commit 4 of §6: `xl_run_step`, as in §2 "The writer inside its own page". That commit also corrects the sentence in design.md §2 that says such a block keeps running its old instructions. |
| — | `code_shared` stays set in a parent after its fork child is gone (§4), so a process that ever forked would never invalidate by page. | Fixed first. | Commit 0 of §6, before anything else. |

**Order that follows:** 0 (flush causes counted; `code_shared` cleared after a flush in place), 2 (page lists, `xl_cache_invalidate` with the entry stub and forwarding, the bound, the audit; not yet called), 3 (the kernel passes ranges; the gate and the reruns), 4 (the self-page store). Commits 0 and 4 do not depend on the others.

## Built (2026-11-21)

Commits 0, 2, 3 and 4 of §6 are in, each with `make check` passing. Commit 1 belongs to variant A and commit 5 (hole reuse) is not built: no run reached the bound of U2.

| Commit | What it is | Where |
| --- | --- | --- |
| 0 | A flush in place of an arena the space alone owns clears `code_shared`. Each whole flush is recorded with its cause. | [`mm/mod.rs`](../kernel/src/mm/mod.rs) `retire_code`, [`task/space.rs`](../kernel/src/task/space.rs) |
| 2 | The page map, `xl_cache_invalidate`, the entry stub and forwarding, dead links (U1a), retired bytes and the bound, the audit. | [`xlat/page.c`](../xlat/page.c), `translate` in [`xlat/cache.c`](../xlat/cache.c), [`tests/xlat-inval.c`](../tests/xlat-inval.c) |
| 3 | `Change.code` is nothing, up to four page ranges, or everything; `Space::flush` passes ranges to the translator in a sole space. | [`mm/change.rs`](../kernel/src/mm/change.rs), [`task/space.rs`](../kernel/src/task/space.rs), [`tests/code-pages.c`](../tests/code-pages.c) |
| 4 | U4: `xl_cpu_step`. | `translate_step` in [`xlat/cache.c`](../xlat/cache.c), `translator_exit` in [`task/process.rs`](../kernel/src/task/process.rs) |

**Where the code differs from the text below.**

- **U4 is a flag, not a call.** The design named `xl_run_step`, called by the kernel after it enabled the write. The kernel decides under its lock, and guest code runs under the task's lease, outside the lock. So the kernel sets a flag on the task's CPU (`xl_cpu_step`), and the task's next entry into `xl_run` translates and enters that one instruction. A step that cannot start (full arena) stays pending; a step whose instruction faults is used up, and the kernel asks again if the conditions still hold.
- **More than four separate ranges in one change become "everything".** No system call produces more than three (`mremap`: the destination, the moved pages, the source). A copy that runs across pages is one range.
- **A range is the range of the call, not the pages that had CODE.** `munmap`, `MADV_DONTNEED` and `mprotect` name their whole range when any entry in it had CODE. Every block in that range is from a page that lost its entry or its `PROT_EXEC`, so nothing valid is retired; the translator walks its page map instead of the range when the range is larger than the map.
- **The block record is 112 bytes,** not 104: U1a's two indices and the head of the list of old first words (§1's table is corrected).
- **Forwarding is linear in the retirements of one pc.** Each publication patches every old first word of its pc and synchronises each. In `npm install` that was 5,571 patches in 4,631 republications, the longest list 5; in `node -e` 62 and 1 (*measured*, one run with a counter that is not in the repository). The fixture that rewrites one entry 2,000 times pays for it: 0.38 s against 0.09 s with whole flushes. If a guest ever does that for long, one forwarding slot per pc (old first words branch to the slot, publication patches only the slot) makes it constant and costs stale references a second branch. Not built.

**What was measured** is in [perf-results.md](perf-results.md#follow-up-code-invalidation-by-guest-page). In short, on the Mac:

- `npm install`: 8.07 → 2.96 s (quiet medians; 22× → 8.3× the VM). Whole flushes 226 → 9, all nine from a full arena; 253 invalidations retired 5,971 blocks and 2.31 MB. Published blocks 5.13M → 0.87M. Sampled translation 4.85 → 0.89 s, waiting for the translator 1.97 → 0.30 s. §6 expected 4.9–5.5 s.
- `node -e`: 0.31 → 0.24 s, 35 ms of it in the command. Whole flushes 2 → 0; three invalidations retired 219 blocks and 91 KB. Published blocks 105,377 → 77,456, none of them a repeat.
- No flush by the bound in either. Hole reuse (U2) stays unbuilt.

**The gate of §6 is met in its first half and not in its second.**

- The write/remap fixture passes on pi-linux and on the Alpine VM, and `make check` asserts from `PL_XLAT_PROFILE` that no block of its image is published twice (81 blocks, none again; with whole flushes 28,275 of 28,357 publications were repeats).
- Same-process byte-identical file repeats are **65% of published blocks** in `npm install` (565,766 of 870,365), not below 10%. In absolute terms they fell from 4.56M to 0.57M. **Why:** every remaining repeat follows one of the nine flushes of a full arena. The run translates 234,801 distinct file offsets, about 69 MB of host code at 293 bytes per block, plus its JIT code, into a 32 MiB arena; each time the arena fills, the code still in use is emitted again. `node -e`, whose code fits, has no repeat at all. §6 expected three or four such flushes and "a few percent"; that estimate was wrong, because most of an arena is still in use when it fills.
- Checked with a build that is not in the repository: with the reservation at 128 MiB the same run has no flush, 888 repeats in 270,748 published blocks (0.3%), and its command phase takes 2.2 s instead of 2.9 s. Its `node` process then holds 78.5 MiB of code and 47.6 MiB of metadata instead of 32.0 and 20.1.
- This is U3's subject, and U3 said: no limit changes now. So the commit is kept with the gate's second half open, and the question goes back to the user: **raise the reservation (up to 128 MiB, the reach of a direct branch), or keep 32 MiB until the S24 is measured?**

## Summary

**Decision.** Every block is recorded under the one guest page it was translated from. When a page stops being valid code (a write, an unmap, a remap, losing `PROT_EXEC`), the kernel names that page instead of saying "flush"; under the stop it already holds, the translator retires the blocks of that page and leaves the rest of the arena published. A retired block goes back to the state "not translated yet", which the dispatcher, the edges and the other tasks already handle.

- **The stop does the hard part.** When the stop is complete, no task of the mm is inside `xl_run`, and a task outside `xl_run` holds a host code address in exactly one place: its indirect cache. That is why no reference counts, no grace period and no deferred free are needed, where FEX-Emu and Box64 need them ([references](references.md#page-granular-code-invalidation)).
- **Published code still changes only by one `B` word, or under the stop** (design.md §3). Retiring is "under the stop". Linking an edge to the replacement block later is the existing `B` patch.
- **A full flush stays** for a full arena, for the bound on retired code, for any failure while invalidating, and as the way out of an arena shared with a fork sibling.
- **Expected** (estimate, Mac): `npm install` 8.76 s → 4.9–5.5 s; `node -e` saves about 25 ms of 240–300 ms (§6).

### Terms

- **Space**: one address space with its tasks, arena and leases (`Space` in [`task/space.rs`](../kernel/src/task/space.rs)); design.md calls it an mm.
- **Block**: the host code translated from one run of guest instructions, and its record (`Block` in [`xlat/emit.h`](../xlat/emit.h)). **Published**: its record has a code position (`code_plus1 != 0`). **Placeholder**: a record without a position, made for a branch target that is not translated yet.
- **Edge**: a direct guest branch from one block to another. Its host form is a `B` word (the **site**) that goes either to the target block or to the edge's own **stub**: the six words after the site, which load the guest target and leave to the dispatcher.
- **Retire**: make a published block unreachable and turn its record back into a placeholder. **Retired bytes**: host code of retired blocks that nothing has reused. **Live bytes**: host code of published blocks.
- **Sole / shared**: whether the space is the only one bound to its arena (`code_shared` in [`mm/mod.rs`](../kernel/src/mm/mod.rs) is clear / set).

## What exists today

- **One block, one guest page.** `translate` in [`xlat/cache.c`](../xlat/cache.c) stops a block at the end of the page its first instruction is on. Nothing else from guest memory is baked into a block: `ADR`/`ADRP` become constants computed from the pc, literal loads go through the software MMU when they run ([`xlat/mem.c`](../xlat/mem.c)).
- **The table.** [`xlat/table.c`](../xlat/table.c) hashes the guest pc to a stable `Block` record. The dispatcher reads `code_plus1`; zero is a miss. Nothing is ever removed between flushes.
- **Edges.** `direct` in [`xlat/emit.c`](../xlat/emit.c) emits the site. If the target is already published the site goes straight there, with no stub and no record. Otherwise it emits the stub and puts a `Link {site, next}` on the target's `pending` list; publication patches the list and then forgets it. A conditional branch whose target is published and in range is linked directly, without a `B` in between. So today a linked edge cannot be found from its target, and 13–20% of edges have no stub to go back to (*measured today*).
- **Indirect branches.** Each task has 512 entries of `{guest pc, host code}` in its `Cpu` ([`xlat/cpu.h`](../xlat/cpu.h)). Generated code reads them. On a miss, `xl_indirect` in [`xlat/entry.S`](../xlat/entry.S) probes the table without leaving generated code, fills the entry and enters the block; if the probe fails the dispatcher does the same in C. They are cleared as a whole when the task next enters `xl_run` and finds `cache->generation` changed.
- **The flush.** `xl_cache_flush` advances the generation, resets the end of the arena to zero and clears the table. `Space::flush` in the kernel either detaches (the arena has another owner) or flushes in place, then clears every CODE mark of the mm (`retire_code`).
- **What the kernel knows.** `Change { flush_tlb, flush_code }` ([`mm/mod.rs`](../kernel/src/mm/mod.rs)) is two booleans. `flush_code` is set where a PTE with CODE is written (`enable_write`: write faults and `copy_out`), removed (`remove_ptes`: `munmap`, `MAP_FIXED` over a mapping, `MADV_DONTNEED`), moved (`mremap`) or loses `PROT_EXEC` (`mprotect`), and, while `code_shared` is set, on any write fault or mapping change in an executable mapping. Each of the first group already knows the page or the range.
- **Host code addresses that outlive `xl_run`.** Only the indirect-cache entries. `xl_run` returns through `xl_leave`, which stores the guest pc. The guest's link register and stack hold guest addresses; a guest `RET` is an indirect branch by guest pc. The MMU helper keeps a continuation address only while it runs, inside `xl_run`. A fault resumes by guest pc. There is no shadow return stack.

## 1. The index, and what it costs

All of this is metadata of the arena, written under the translator mutex or under the stop, never read by generated code or by the lock-free lookup.

**Blocks by page.** A hash map from guest page number to the first block of a list; each block record gets `page_next` and `words` (the length of its host code, which is not stored today), behind the two fields whose offsets `xl_indirect` now fixes. A block is added when it is published and belongs to the page of its pc. The one-page rule above becomes a rule of `xlat/`, checked by an assertion in `translate`; if blocks ever cross a page they need one list link per page, as FEX-Emu registers an entry under every page it read.

**Table entries by page.** Nothing to add: the page list leads to the records, and retiring is one store of zero to `code_plus1`. The record stays in the table as a placeholder, which is the state §3 of design.md already defines ("a key without a position is a miss").

**Edges by target and by source** (variant A only).

- Every edge to another block always has its `B` site, its stub and its `Link`, whether or not the target is already published. A conditional branch that is linked straight to another block gets the same `B` and stub reserved behind it, and its `Link` remembers the conditional word. Branches to the start of the block's own code stay as they are; they die with the block.
- A `Link` stays on its target's list after it is patched. The list becomes doubly linked and the record names its target, so an edge can be taken off in constant time when its *source* is retired. Each block record gets `out[2]`, the at most two edges it owns. `Link` grows from 8 to 16 bytes: site, two list links and the target's index; the conditional word is at most eight words before its site and fits beside it.
- "Incoming edges of page P" is then: for each block of P, its list.

**Indirect-cache entries by page.** No index. The arena keeps a sequence number and a ring of the last eight invalidated ranges. A task entering `xl_run` that finds the number changed scans its 512 entries once and drops those whose tag lies in a range it missed; if it missed more than eight it clears all of them. This sits next to the existing generation check and needs no list of tasks. It is exact for the same reason the generation check is: a task cannot reach generated code without passing it, and it cannot be inside `xl_run` while the number changes.

**Memory** (per published block, using the ratios of `npm install`, *measured today*: 1.28 table slots and 1.40 edges per block, 293 bytes of host code per block):

| | Today | Variant A | Variant B (§7) |
| --- | ---: | ---: | ---: |
| Block record, per slot | 96 B | 112 B | 112 B (built: `page_next`, `words`, the two link indices of U1a, the list of old first words) |
| Block records per block | 123 B | 143 B | 143 B |
| Links per block | 9.7 B (8 B × 1.21 edges that have a stub) | 22.4 B (16 B × 1.40) | 9.7 B, plus 8 B per retirement |
| Page map | — | 16 B per code page; under 2 B per block if a page has eight blocks (estimate) | same |
| Stubs added to emitted code | — | 4.6 B (+1.56%); `node -e` 6.9 B (+2.33%) | none |
| **Added per block** | | **about 40 B (14% of its host code)** | **about 22 B** |

For an arena filled to its 32 MiB reservation (about 112,000 blocks) variant A adds about 4.3 MiB, on top of roughly 18 MiB of records, links and hash tables that such an arena has today (estimate from the same ratios). 72 of the 96 bytes of a block record are the counters of `--regprof`; keeping them in a side array that exists only when profiling is on would save 92 bytes per block. That is a separate, optional commit.

## 2. Retiring the blocks of a page under the stop

### What the kernel says

`Change.flush_code` becomes a value with three cases: nothing, a list of page ranges, everything.

| Event (all exist today) | Today | New, in a sole space |
| --- | --- | --- |
| write fault or `copy_out` on a PTE with CODE (`enable_write`) | flush | that page |
| `munmap`, `MAP_FIXED` over a mapping, `MADV_DONTNEED` (`remove_ptes`), if any PTE had CODE | flush | the range |
| `mprotect` that removes `PROT_EXEC` from a PTE with CODE | flush | the range |
| `mremap` that moves a PTE with CODE | flush | the old range |
| `XL_CACHE_FULL` | flush | everything |
| anything while `code_shared` is set | flush or detach | everything, as today (§4) |

Each of these already clears CODE or removes the entry for exactly the pages it names, so the whole-table `retire_code` scan is needed only for "everything". The invariant, per page instead of per arena: **in a sole space, a page with a published block has a present PTE with CODE set and W clear.** CODE without blocks is allowed (a translation that failed, a page validated for image reuse) and costs one empty lookup.

`Space::flush` passes ranges to `xl_cache_invalidate(cache, start, len)` at the point where it calls `xl_cache_flush` today: step 3 of "Run leases", after the leases have drained, or directly under the kernel lock when the space has one task. The call has the contract of `xl_cache_flush` (no task of any space bound to the arena is inside `xl_run`) and returns whether it flushed everything instead; if it did, the kernel runs `retire_code` as today. The arena adds no line to the protocol and no lock to the order.

### What the translator does (variant A)

1. Take the translator mutex. It is free, because its holders are inside `xl_run`; taking it keeps one rule for the metadata.
2. For every block on the lists of the pages in the range: store zero to `code_plus1`, and take the block's own edges (`out[2]`) off their targets' lists.
3. For every block of step 2: for each `Link` still on its list, write the site back to `B` to its own stub, and if the edge remembers a conditional word, point that word at the site. Synchronise each rewritten word in both views.
4. Count the blocks' words as retired, empty the page lists. In test builds, fill the retired words with `BRK`.
5. Put the range in the ring and advance the sequence number. Advance `publication` by two, so that every task executes `ISB` when it next enters the arena.
6. If retired bytes now exceed the bound of §3, or any allocation failed on the way, call `xl_cache_flush` and report it.

Step 2 runs over all blocks before step 3 starts, so an edge between two retiring blocks is dropped, not rewritten. Afterwards the lists of the retired blocks hold only edges whose sources are published, all pointing at their stubs. That is exactly a placeholder with waiting edges. The table of design.md §3 "Why a runner needs no lock" gains one movement upwards, from "the edge patched" and "published" back to "not published" and "the stub", and it happens only when no runner exists. The next task that needs the pc misses, takes the mutex, translates the bytes that are there now, publishes, and patches the waiting `B` words: the existing path, unchanged.

Conditional words are written here although they are not `B`. That is allowed because it is under the stop; a conditional word is never written again afterwards (the edge is relinked by its `B`).

### Why no runner can enter a retired block

Every reference to the host code of a block, and what removes it:

| Reference | Removed by |
| --- | --- |
| the table position | step 2 |
| a `B` site in another block | step 3 if the source is published; if the source is retired too, its code is unreachable by this same table |
| a conditional word in another block linked straight to it | step 3 |
| branches inside the block, to its own start or to its cold paths | they are the block |
| an indirect-cache entry of a task | the scan when that task next enters `xl_run`, before it can execute anything in the arena |
| the dispatcher's local pointer between lookup and entry, and the same in the assembly probe of an indirect miss | exists only inside `xl_run`; the stop waited for it |
| the continuation address of the MMU helper | same |
| a guest return address, a saved pc, a signal frame | these are guest addresses: they reach host code only through the table or the indirect cache |

The list is complete for the code at `d02f736` because control reaches a host address in the arena in only four ways: a relative branch emitted by `xlat/emit.c` or `xlat/mem.c`, a load from the indirect cache, the entry from `xl_enter`, and the branch at the end of `xl_indirect`. The last two take the address from `code_plus1`. **Rule for later work:** anything new that keeps a host code address across a block boundary (a second-level indirect cache, a return-address cache, a block template that is attached later) must either be covered by the sequence-number scan or be on a list that step 3 walks. Under variant B this rule is not needed (§7).

### Why no runner keeps executing in one after the stop

- **Nobody is inside at the stop.** Draining the leases means every task of the space has returned from `xl_run`, and `xl_run` returns only through `xl_leave`, which has stored the guest state. There is no host pc to resume and no host frame that returns into the arena.
- **Return addresses.** `BL` and `BLR` write a guest address into the guest's x30; the translator keeps no host return address anywhere. A return into the written page looks the guest pc up, misses, and gets a block translated from the new bytes.
- **Blocks spanning two pages** do not exist (§1). A function that crosses from page P into page Q is at least two blocks joined by an ordinary edge at the boundary; writing Q retires the second and puts the first block's edge back on its stub. An instruction cannot straddle a page: pcs are multiples of four.
- **A sibling that was stopped while running a block of the page** was kicked, left at a safe point with a guest pc, and resumes by lookup. It executes what is at that pc now, which is what a core does when another core rewrites the code it is about to run.
- **A task that was parked in the kernel with its pc in the page** (a fault or a system call from a block of that page) is the same case, however many invalidations it slept through.
- **The task that did the write**, when the storing instruction itself is in the written page: see below.
- **Stale instructions in a core.** Every rewritten word is synchronised in both views before the stop ends, and step 5 makes each task's first entry execute `ISB`. This is the argument a flush relies on today when it reuses the arena from address zero ([design notes, step 5](design-notes.md#step-5)).

### The writer inside its own page (U4)

A store that faults has changed nothing; the task resumes at the pc of the store. If that pc is in the page being written, the dispatcher must translate it again, finds the page writable, returns `XL_CODE_WRITABLE`, the kernel removes W and marks CODE, the block is translated, the store faults again. This loop exists today with whole flushes: a 5-instruction fixture in an anonymous RWX page that stores to its own page spins in `Space::flush`; the same fixture storing to the next page exits 0 (*measured today*).

The fix I propose is separate from this design. When a write fault hits a PTE with CODE and the faulting pc is in the same page, the kernel, after enabling the write, asks the translator to run one instruction: `xl_run_step` translates the single instruction at the pc from the writable page without marking CODE, does not publish it and gives its edges plain stubs, enters it once, and counts its bytes as retired. The instruction word is a snapshot; if a sibling changes it at that moment the guest raced itself. The next block is then translated from the new bytes, which is closer to a real CPU than the deviation design.md accepted. Box64 and FEX-Emu each have a mechanism for this case ([references](references.md#step-8-guest-jits-and-go-preemption)); this is the smallest one that fits a software MMU.

### Not changed

- `XL_CODE_WRITABLE`, `protect_code`, and the compare-and-swap between CODE and W.
- The copy-out path that skips the stop: it requires W, and a page with W has no CODE.
- Image reuse: the snapshot walks published blocks only, and validation on reuse still compares whole pages.
- The assumption underneath all of it: the bytes of an executable page change only through a fault or a mapping call in this space. Shared mappings cannot be executable, and descriptor writes do not reach the snapshot frames that private mappings use.

## 3. Reusing retired code space

### When bytes may be reused

**At the end of the stop that retired them.** By §2, when the invalidation returns, no table entry, edge, conditional word or indirect-cache entry that can still be used refers to those bytes, and no task holds a host pc. Edges *out of* the retired blocks were taken off their targets' lists in step 2, so a later publication cannot patch a word inside them. Nothing has to be counted or waited for. This is the difference from the other projects: FEX-Emu does not reuse the space of an invalidated block because another thread may still hold a reference to it, and Box64 counts the threads inside each block and frees it later.

Three conditions, all already true where §2 runs:

1. The space is sole. In a shared arena nothing is retired at all (§4).
2. The rule for later work in §2 holds.
3. New code in reused bytes follows rule 1 of design.md §3: written, synchronised in both views, then published. A core may still have the old instructions of those addresses in its instruction cache; the synchronisation removes them before any path to the address exists again. A flush already reuses every address this way.

### How (not built until U2 says so)

- Free space is a sorted array of extents; neighbours merge. Blocks of one page are mostly translated in a burst, so retiring a page tends to free a run.
- A block's size is not known before it is emitted. The translator emits at the end of the arena as today. If a free extent is large enough, it copies the words there, re-encodes the displacement of the block's own edges to other blocks (at most two `B` sites and one conditional word; everything else in a block is relative to the block or absolute), moves the end back, and only then synchronises and publishes. The end of the arena always keeps room for one block, which is today's `XL_CACHE_FULL` check.
- New rule for `xlat/`: a block's code is position-independent except for its recorded edges. A test translates the same guest block at two positions and compares the words.
- Extents the array has no room for stay retired until the next flush.

### The bound

`retired > max(live, 1 MiB)` at the end of an invalidation turns it into a full flush, in the same stop.

- An arena therefore never holds more than twice its live code plus 1 MiB, and never more than its reservation.
- A flush re-emits at most the live code, and at least that much had been emitted and retired since the last one, so the fallback at most doubles translation work in a process that does nothing but rewrite its code. The 1 MiB floor keeps a small arena from flushing over a handful of pages.
- With reuse built, "retired" counts only what is still free, and the bound is rarely reached.
- `XL_CACHE_FULL` is unchanged and remains the bound on the total.

Whether the bound is reached in `npm install` is not known: the retired bytes are those of JIT pages, and how many of the 335,835 anonymous blocks of that run (*measured*, perf-results.md) were emitted again only because of whole flushes cannot be told from today's counters. Commit 3 reports it.

## 4. Arenas shared after fork

**Decision.** Keep the conservative rule. A space whose arena has another owner retires nothing by page; the first event that would invalidate code makes it detach to a fresh arena, exactly as today.

Page ownership cannot be specified simply while two spaces run in one arena. After A writes page P, the blocks of P are stale for A and valid for B. Hiding them from A alone needs a table per space for those pcs, and it needs every edge *into* P to go to the stub for A and to the block for B. An edge is a word in shared code; it cannot do both. The ways out are a copy of the code per space, which is what the detach makes, or an indirection per edge, which design.md §3 rejected.

What can be specified simply is the way back to a sole arena, and it is required:

- `code_shared` is set in parent and child at every `fork` and cleared only by a detach. A parent whose child has called `execve` or exited is the only owner again, but the flag stays; from then on every write fault in an executable mapping flushes its arena in place, for the rest of its life. This is today's behaviour, read from `Space::flush` and `Mm::fault`; its cost is not measured.
- The flag cannot simply be cleared when the sibling leaves. The arena may hold blocks the sibling translated from pages this space never marked CODE, and the invariant of §2 would not hold.
- **Rule:** a space leaves the shared state by the first code event after the fork: a detach if the arena still has another owner, otherwise a flush in place. Both end with an empty arena that it alone owns and with no CODE marks, so both clear `code_shared`. The second is the missing line. After that the space invalidates by page.
- The cost that remains is one whole flush per `fork` of a process that writes code afterwards. For `npm install` that is at most the number of children it starts; a Node process that forks constantly would pay it each time. A precise way back exists if that is ever measured to matter: when the last sibling leaves, mark CODE (and clear W) in this space for every page in the arena's index and retire the pages it has no entry for. I would not build it before a workload asks.

A `vfork` child and threads are tasks of the same space and are covered by its stop.

## 5. Tests

In the order they are built. Test builds fill retired code with `BRK` and run an **audit** after every invalidation: every recorded site is a `B` to its own stub or to the first word of a published block; every published block lies outside free space; every page list holds only published blocks of that page.

1. **`xlat/` alone, one thread** (Mac; later S24 and the 16 KiB emulator with the other deferred Android cases).
   - Pages P and Q with edges both ways, a conditional edge linked straight into Q, and an indirect-cache entry for Q. Invalidate Q, change its bytes. Lookups of Q miss; the sites in P are back on their stubs; P's blocks keep their host positions and the count of published blocks did not move for them (**an unaffected block is not retranslated**); running through each edge and through `BR` reaches the new code.
   - **Blocks and pages:** a block whose last instruction is the last word of a page; a function that crosses a page with only the second page rewritten; the assertion that no block reads two pages.
   - **Stale indirect cache:** a task fills its entry for Q, sleeps through one invalidation, then through nine (ring overflow), and each time `BR` must reach the new code. A task bound after the invalidation starts clean.
   - **The bound:** invalidate until it trips; the call reports a flush, the table is empty, the next block is emitted at position zero. This is also reuse of reclaimed space in its flush form.
2. **`xlat/` with threads**, under the thread sanitizer for the C code (generated code is not instrumented), with a harness that plays the kernel: runners hold a read lock around `xl_run`, the invalidator kicks them and takes the write lock.
   - Four runners loop through P (never touched) and Q, a fifth keeps translating fresh blocks with edges into Q, while the invalidator alternates Q between two versions that return different values. After each stop every pass must return the new value: **old instructions are never run.** P's blocks are published exactly once in the whole run.
   - **The step 5 patch stress and the six publication pauses run unchanged,** and once more with a third thread that invalidates and republishes the edge's target. Every pass reaches one of the two targets or the stub.
3. **Kernel, scripted** (T3, next to the tests in `task/space.rs`): a write fault on a CODE page in a sole space yields that page only and other CODE marks survive; `munmap`, `mremap`, `mprotect` without exec and `MADV_DONTNEED` yield their ranges; a shared space yields "everything" and detaches; after the sibling is gone the first event flushes in place and clears `code_shared`, the second yields a page; a reported flush runs `retire_code`.
4. **Guest fixtures against the Alpine VM** (T2): `tests/step5-thread-code.S` extended so the writer changes the page many times and unmaps and maps it again at the same address with other code (**the write/remap gate of perf-results.md**), with `PL_XLAT_PROFILE` asserting that the worker's loop outside the page was published once; a call through a register into rewritten code; code written across a page boundary; `fork` with both sides writing; the self-page store of U4 (expected to hang until its commit).
5. **Workloads, parity as in step 8:** V8 optimize/deoptimize (the same two TurboFan compilations with the eager deopt between them), `node -e`, `npm install` (lockfile, file hashes, symlink targets), `npm test`. Then `make check`, the BusyBox suite, the scoped libc-test gate and the ten-minute eight-thread stress with the pool audit, all unchanged in what they assert.
6. **With hole reuse** (if built): the position-independence test of §3; a loop that rewrites and runs one page 100,000 times in an arena small enough to wrap, asserting from the audit that new blocks land inside retired extents and that no flush was needed.

## 6. Expected gain, and the order of commits

All estimates, for the Mac profile of [perf-results.md](perf-results.md). Nothing was run on the S24.

**`npm install`.** The baseline spent 4.42 s of 8.76 s translating, and 89% of that, 3.94 s, emitting file-backed blocks the same process had emitted before (*measured*). Those repeats exist because whole flushes, 213 of them in today's run, threw away 1,495 MiB of the 1,505 MiB of host code the run emitted (*measured today*). With invalidation by page a file-backed block is retired only when its own page is unmapped or written, or by a full flush. Full flushes remain for a full arena: about 65 MiB of distinct file-backed code against a 32 MiB reservation is three or four of them, each followed by re-emitting what is still in use, and the 7 MiB that arenas hold on average at a flush today is an upper guess for that. That leaves a few percent of the repeats.

- Expected: **3.3–3.9 s less, 8.76 s → 4.9–5.5 s.** The low end leaves 15% of the measured ceiling for causes I cannot see from here.
- Not counted: the 1.70 s waiting for the translator mutex, most of which is waiting behind another task's translation; the share of the 4.24M direct fallback exits and 8.86M indirect misses (*measured*) that exists only because a flush emptied the links and the indirect caches; the re-emission of anonymous JIT blocks.
- Added cost: retiring a page is a few list operations and one to three synchronised words per block, under a stop that exists anyway; under 50 ms for the run if a JIT page holds on the order of a hundred blocks (estimate). Variant A's stubs add 1.56% to emitted code.

**`node -e`.** 27,940 of its 105,373 blocks were repeats (*measured*), from two whole flushes (*measured today*). Its distinct code, about 22 MiB, fits the reservation. Expected: about 27% of the 0.105 s translation bucket, minus stubs and bookkeeping on the 77,151 first translations: **about 25 ms of 240–300 ms.** The first translations are the rest of that bucket and are not this design's subject.

**Gate**, from perf-results.md: test 4's write/remap fixture passes on both hosts, proving old instructions are never run and an unaffected hot block is not retranslated. Then the reruns must show same-process byte-identical file repeats below 10% of published blocks for `npm install` (89% in the baseline, *measured*); if they do not, find out why before the commit is kept.

**Commits.** Each passes `make check`.

| # | Commit | Changes behaviour | Gate or measurement |
| --- | --- | --- | --- |
| 0 | Count whole flushes by cause (CODE write; unmap, remap or protect of CODE; shared; arena full). Clear `code_shared` after a flush in place (§4). | the second half | Rerun `npm install` and `node -e`. If most flushes are "shared" or "arena full", stop and plan again. |
| 1 | *Variant A only.* Every edge keeps its stub and its record; lists doubly linked; `words` and `out[2]` in the block record. | no | `bench/` within noise; emitted bytes up by no more than 2.5%. |
| 2 | Page index, `xl_cache_invalidate`, the indirect-cache scan (A) or the entry stub (B), retired-byte accounting and the bound, the audit. Tests 1 and 2. | no: nothing calls it | Thread sanitizer clean. |
| 3 | The kernel passes ranges. Tests 3–5. Counters: invalidations, pages, blocks and bytes retired, flushes by the bound, peak code and metadata per process. | **yes** | The gate above; the numbers go to perf-results.md; the decisions to decisions.md. |
| 4 | *U4.* `xl_run_step` and its fixture. | yes | The fixture exits 0 on both hosts. |
| 5 | *Only if U2's threshold is met.* Hole reuse, test 6. | yes | Flushes by the bound drop to zero in the workload that met the threshold. |

The smallest path to the gain is 0, 2, 3 with variant B and 0, 1, 2, 3 with variant A. Commits 0 and 4 do not depend on the rest. Moving the profiling counters out of the block record (§1) fits anywhere.

## 7. The smaller variant (U1)

**Mechanism.** Retiring a block is: store zero to `code_plus1`, and overwrite the block's first word with `B` to an exit stub that loads the block's guest pc and leaves to the dispatcher. The stub is the four to six words of an edge stub; it goes into the block's own words after the first, or at the end of the arena if the block is too short to hold it (and if there is no room there, the invalidation becomes a flush). Synchronise, advance `publication`. No incoming edge is looked for and no indirect cache is touched.

**The block's own waiting edges (U1a).** A block puts at most two links on other blocks' `pending` lists when it is emitted: the `B` sites of its edges to targets that are not translated yet. Those sites are words of the block, and one of them can be its first word. The block record keeps their two indices; retirement marks both links dead, and the patch loop at publication skips a dead link. Without this, publishing such a target later would rewrite the retirement jump or a word of the stub. The lists are not searched and nothing is unlinked: a dead link stays where it is until the flush that drops all links.

**Why that is enough.** Every transfer into a block from outside it lands on its first word: `xlat/emit.c` computes each `B` site and each directly linked conditional from `code_plus1 - 1`, the dispatcher and `xl_indirect` enter there, and an indirect-cache entry stores that address. So an edge or a cache entry that still points at a retired block arrives at the stub, leaves with the right guest pc, and the dispatcher finds or makes the replacement. The second half of §2 (nobody is inside at the stop) is the same.

**Forwarding.** When the pc is published again, the old first word is patched from `B stub` to `B new block`. Both are `B`, so this is the patch design.md §3 already allows with runners inside. The record keeps a list of its old first words, 8 bytes per retirement, and every publication forwards all of them, so no chain of branches forms.

| | A: remove every reference | B: stub at the entry |
| --- | --- | --- |
| Emitted code | +1.6–2.3% (*measured today*) | unchanged |
| Metadata per block | about 35 B | about 22 B, plus 8 B per retirement |
| Work under the stop, per retired block | its incoming and outgoing edges, one synchronised word each | five to seven words, and two link marks |
| After the page is translated again | edges and cache entries point at the new block | old edges and cache entries take one more unconditional branch |
| Reusable at the end of the stop (§3) | the whole block | all but its first word and an in-place stub; the block's own waiting edges are already dead (U1a) |
| A holder of a host address that the design forgot | jumps into retired bytes, and into someone else's code once they are reused | arrives at the stub |
| Rule for later work (§2) | every new holder must register | none; only "blocks are entered at their first word" |
| Commit 1 | needed | not needed |

design.md §3 calls a rare wrong jump in the host process the worst kind of bug this code can have. B removes the one new way this design could cause it, and what it gives up (four bytes per retirement until the next flush, one predicted branch on old edges) is small next to the bound of §3. A can follow later without undoing B: the page index, the kernel side, the bound and the tests are shared.

## Rejected

- **Every edge through a table slot,** so that invalidation is one store (Box64's jump table). design.md §3 rejected it for the cost on every hot edge; variant B gets the single store at the block's entry instead of at each source.
- **Keep the blocks of a written page and check them on entry** (Box64 marks the block and compares a hash of its source the next time it is entered). It would save re-emitting blocks whose bytes did not change when a JIT appends to a page. It needs a copy or hash of the source per block and a suspended state. Reconsider when commit 3's profile shows that most blocks re-emitted after a page invalidation are byte-identical; the profile already fingerprints guest bytes.
- **Leave JIT pages writable and let each block verify its source when it runs** (the trade-off Box64 documents for `BOX64_DYNAREC_DIRTY`). A cost on every entry of every block of such a page; the software MMU already delivers the write as a fault.
- **Invalidate the exact bytes written** (dynarmic keeps a guest range per block). A write fault enables writes for the whole page, and after that no store to it is seen. The page is the finest unit the software MMU reports.
- **Clear every task's whole indirect cache at each invalidation.** Simplest, and it is the fallback when the ring overflows. As the rule it costs up to 512 misses per task per invalidation, in a workload that already has 8.86M (*measured*).
- **One code region per guest page,** so that retiring frees whole chunks. With chunks large enough to emit into, half a chunk per code page is wasted, which for thousands of pages is more than the arena.
- **Reference counts or a grace period before reuse** (Box64, FEX-Emu). They have no point at which every thread is known to be outside translated code. We do, and its drain summed to 26.5 ms in `npm install` (*measured*).

## Unsure

- How much code a JIT retires. A page that V8 writes, runs, and writes again costs two stops and the re-emission of its hot blocks each time. That is far less than a flush, but I have no count of blocks per JIT page or of rewrites per page. Commit 3 measures it; the bound of U2 and the "check on entry" idea above depend on it.
- The estimate for `npm install` assumes translation time follows the amount of code emitted, and that file-backed pages holding code are not themselves written. If commit 0 shows many flushes caused by `fork` or by a full arena, the estimate is too high.
- The cost of synchronising single words in both views on Android. If it is high, step 3 of §2 can synchronise once over the arena instead of once per word.
- Reusing addresses relies on the same instruction-cache argument as today's flush. If the step 5 stress ever shows a stale instruction, the remedy noted in design.md §3 (`membarrier` with `SYNC_CORE`) applies here as well.
- All numbers are from the Mac. The S24's translation is slower relative to its execution (design.md §3 assumed 2–3×), so the share saved may be larger there; that is a guess.

## Measured today

Mac, Apple M4. A copy of `209011e` in `/tmp/pi-linux-codeinval-work` (not in the repository) with counters added to `direct`, `branch`, `emit` and `xl_cache_flush`, built with the repository's Makefile, run through `tests/step8/run.c` on a clone of the step 8 Node store with a 312 MiB pool. One run each, on a machine that was doing other work, so only counts are reported. The counters cover the whole instance, every guest process. Bytes per block and edges per block divide these counts by the published-block counts of perf-results.md, which is a different run.

| | `node -e` | `npm install` |
| --- | ---: | ---: |
| Host code emitted | 30.0 MiB | 1,505.1 MiB |
| Whole-arena flushes | 2 | 213 |
| Host code discarded by them | 29.0 MiB | 1,495.3 MiB |
| Arena size at a flush, mean / largest | 14.5 / 18.6 MiB | 7.0 / 22.9 MiB |
| Table slots discarded | 131,328 | 6,893,767 |
| Edges emitted with a stub and a record | 120,516 | 6,545,055 |
| Edges linked at emission: `B` without a stub | 27,642 | 876,692 |
| Conditional branches linked straight to another block | 2,504 | 128,075 |
| Branches to the start of their own block | 487 | 23,137 |
| Words variant A would add (a stub per `B`; a `B` and a stub per conditional) | 183,375 (+2.33%) | 6,155,772 (+1.56%) |

**The self-page store.** A static fixture maps one anonymous RWX page, copies five instructions into it (`mov x0, #7`; `str w0, [x1, #256]` with x1 the page; `ret`) and calls them. Under `build/pilinux-mac` it produced no output and was killed after 20 s; a one-second sample of the guest's thread had 700 of 765 samples in `Space::flush`, 580 of them in `xl_cache_flush`. The same fixture with a two-page mapping and the store aimed at the second page exited 0 with 9 blocks. It was not run on the Alpine VM; on Linux the page is simply writable.
