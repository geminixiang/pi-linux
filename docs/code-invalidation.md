# Code invalidation by guest page

Design of page-granular code retirement (built 2026-11-21 under decision D15: `xlat/page.c`, `xlat/cache.c`, `kernel/src/mm/change.rs`, `kernel/src/task/space.rs`). It replaced whole-arena flushes on JIT writes, which cut Mac `npm install` from 8.07 to 2.96 s and whole flushes from 226 to 9. See [references.md](references.md#page-granular-code-invalidation) for QEMU/FEX/Box64/dynarmic comparisons.

## 1. Mechanism (Variant B + U1a + U4)

Every translated block stops at a guest page boundary and is linked into a per-arena page map (a `PageSlot` hash table keyed by guest page address, each slot heading a `Block.page_next` list, `xlat/page.c`).

When a sole address space modifies, unmaps, remaps, or strips `PROT_EXEC` from pages with `CODE` set, `Mm::Change.code` passes up to four guest page ranges (`kernel/src/mm/change.rs`; more than four ranges become a full flush) to `xl_cache_invalidate(cache, start, len)` under the existing mm stop (no task of the arena is inside `xl_run`).

Under the stop, retiring a block does not search incoming edges or per-task indirect caches. It takes four steps:

1. **Clear publication.** Store `0` to `Block.code_plus1`, which returns the record to placeholder state.
2. **Patch the block entry to an exit stub.** Overwrite the block's first host word with `B` to a 4–6 word exit stub (placed in the retired block's body, or at the arena tail if too short) that loads the block's guest PC and leaves to the dispatcher. Synchronize both views and advance `publication` by 2 so every task executes `ISB` on next entry.
3. **Kill the block's own pending outgoing links (U1a).** Each `Block` stores `out[2]`, the indices of its at most two outgoing `B` sites waiting on untranslated targets' `pending` lists (one of them can be its own first word). Retirement marks those links `XL_DEAD_SITE` so later publication of those targets skips them instead of overwriting the retirement jump or stub.
4. **Forward on republication.** `Block.forward` records the list of retired first words for that guest PC (8 B per retirement). When that PC is translated again, publication atomically patches each old first word from `B stub` to `B new_block` (a legal rewrite of one `B` into another under Arm concurrent modification), so no chain of branches forms.
   - Forwarding is linear in retirements of one PC (max observed length 5 in `npm install`, 1 in `node -e`). If a workload ever rewrites one PC thousands of times, one forwarding slot per PC makes it constant.

The invariant: every external entry into a block (direct `B`, linked conditional branch, dispatcher, `xl_indirect`, per-task indirect cache) lands on its first word. Because nobody is inside `xl_run` at the stop (and `xl_run` returns only via `xl_leave` storing guest PC, with no host return stack), no runner can enter or continue executing retired bytes.

### Self-page stores (U4: `xl_cpu_step`)

If a write fault hits a `CODE` page and the faulting store instruction is in that same page, retiring the page and re-entering would retranslate the store, return `XL_CODE_WRITABLE`, strip `W`, and loop forever. Instead, after retiring the page and enabling `W`, the kernel sets the task's single-step flag with `xl_cpu_step` (`xlat/cache.c` `translate_step`, `kernel/src/task/process.rs`). The next `xl_run` translates that single instruction unpublished without marking `CODE`, executes it once, counts its bytes as retired, and subsequent instructions translate from the updated page.

## 2. Retired-code bound and fork-shared arenas

- **Bound on unreclaimed bytes (U2).** Retired host bytes are not reused piecemeal. If `retired > max(live, 1 MiB)` at the end of `xl_cache_invalidate`, it upgrades to a full `xl_cache_flush` in the same stop (at most doubling translation work in a pure code-rewriting loop). No tested workload (`npm install`, `node -e`) has tripped this bound, so hole reuse stays unbuilt.
- **Fork-shared arenas (`code_shared`).** Two spaces sharing one arena after `fork` cannot retire pages independently (a shared `B` word cannot simultaneously link for one space and stub for the other). The first code event in a shared space detaches to a fresh arena (if another owner remains) or flushes in place (if the sibling already exited or called `execve`) and clears `code_shared`, which returns the space to page-granular invalidation (`retire_code` in `kernel/src/mm/mod.rs`, `kernel/src/task/space.rs`).
- Full flushes remain for `XL_CACHE_FULL` (32 MiB arena full), `retired > max(live, 1 MiB)`, allocation failure during invalidation, and leaving `code_shared`.

## 3. Open trade-off: 32 MiB vs 128 MiB arena reservation (U3)

With whole flushes on JIT writes gone, V8 fills the 32 MiB per-arena reservation:

| Mac `npm install` | 32 MiB (current) | 128 MiB (experiment, uncommitted) |
| --- | ---: | ---: |
| Whole-arena flushes (all `arena full`) | 9 | 0 |
| Published blocks / same-process file repeats | 870,365 / 565,766 (65.0%) | 270,748 / 888 (0.3%) |
| Sampled translation / command wall | 0.89 s / 2.89 s | 0.29 s / 2.20 s |
| Peak `node` code / metadata (outside guest pool) | 32.0 / 20.1 MiB | 78.5 / 47.6 MiB |

On the S24, `npm install` similarly took 8 full-arena flushes (0 from code writes). 128 MiB is the ±128 MiB reach of a direct `B` instruction (largest cap without changing chaining). Keeping 32 MiB saves about 74 MiB of host memory per large Node process and costs about 0.7 s on Mac `npm install`; raising it remains open. (Moving the 72 B `--regprof` counters out of the 112 B `Block` record into a profile-only array would also cut metadata by about 60%.)

## 4. Rejected alternatives

- **Variant A (remove every incoming reference).** It records doubly linked incoming `Link` lists per target, emits stubs for every direct edge (+1.6–2.3% code), and keeps an 8-entry ring of invalidated ranges for per-task indirect caches. Rejected for variant B, because any forgotten holder of a host PC in a future optimization would jump into stale or reused bytes instead of reaching the entry stub.
- **Hole reuse of retired extents (U2).** A free-extent allocator would copy emitted blocks and relocate edges. Deferred until the `max(live, 1 MiB)` bound forces flushes costing > 2% of a real workload.
- **Box64-style source-hash validation on re-entry (`BOX64_DYNAREC_DIRTY` or marked blocks).** Reconsider only if profiles show most post-invalidation re-emissions on written JIT pages are byte-identical.
- **Every edge through a jump-table slot (Box64).** Rejected in [design.md](design.md#code-arenas-and-threads) for the extra load and indirect branch on every hot direct edge.
- **Reference counts or a grace period before reuse (FEX, Box64).** Unneeded, because the mm stop guarantees that no task is inside `xl_run`.
