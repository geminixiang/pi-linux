# Live file pages: read-only shared file mappings that follow `write()`

Written 2026-11-21 for the [step 8 follow-up decision](decisions.md). It is a design; it changes no code. It answers the eight questions asked for this follow-up in order (§1–§8), then lists what was rejected and what I do not know. Where it differs from design.md §2 "Files in memory", which planned one page cache with writable shared mappings, this document is the newer one. Statements marked *measured* come from this repository's results or from `build/step8/` on the development Mac; everything else about cost is an estimate and says so.

## Decisions that are the user's

The design below is complete under the defaults in the third column. Each row changes scope, not the core.

| # | Question | Default taken here | If the answer is the other one |
| --- | --- | --- | --- |
| U1 | After a file shrinks, should a page that a process had already touched beyond the new end raise `SIGBUS` (Linux), or keep reading as zeros? | `SIGBUS`. It needs one new mechanism: a stop of every address space in the instance (§6), used only on this path. | Drop commit 3 of §8. A touched frame beyond the end stays mapped and is zero-filled instead of removed; a page never touched still raises `SIGBUS`. A new deviation is added to design.md §9. Everything else is unchanged. |
| U2 | The request names StoreFs. Do `/tmp`, `/dev/shm` and `memfd` files (TmpFs) get the same mappings? | Yes, as commit 5. A fresh `go build` compiles each package to `$WORK/bNNN/_pkg_.a` and `$WORK` is under `/tmp`, so the import archives the compiler maps are TmpFs files (from Go's source; the saved trace has no paths, so the first rerun must confirm it). | Without TmpFs, `npm install` is fixed and `go build` most likely is not, unless pi sets `GOTMPDIR` to a StoreFs directory. |
| U3 | A shared read-only mapping of a HostFs file (a host directory pi attached read-only). | Allowed, served by the existing snapshot cache, as `MAP_PRIVATE` is. The guest cannot write HostFs, so there is no guest `write()` to follow; a change made on the host side is not seen by an existing mapping. | Return `ENODEV`. One line either way. Must be revisited if HostFs ever becomes writable from the guest. |
| U4 | A process that maps and touches more shared file pages than the pool can hold is killed (`SIGKILL`, the existing out-of-memory rule), where Linux would drop clean mapped pages and read them again. | Accept for v1 and measure. The VM's `go` trace maps 375 files read-only shared, 90.5 MiB of address range in total, largest 12.4 MiB (*measured*, `build/step8/go.vm.strace`); how much of that is touched is not known. | Evicting a mapped page needs the same instance-wide stop as U1 on the allocation path, plus a search for the mappers. It is the upgrade named in §1, not part of v1. |

## Summary

**Decision.** A regular file that is mapped `MAP_SHARED` gets one *live file* object per inode. Its pages are pool frames found by `(device, inode, page index)`. Every shared mapping of the file, in every address space, maps those same frames read-only. The file system that owns the file keeps them equal to the file: StoreFs copies the bytes of each completed write into the frames that are resident, and TmpFs needs no copy because its file contents already are pool frames. Nothing is ever written back from a frame to a file, because no shared file mapping can be written.

- **Truth stays where it is.** For StoreFs the object file and the journal are the truth, exactly as today; frames are a copy that can be dropped whenever no page table points at them. `read()` is not changed and does not look at frames.
- **One lock orders everything.** Faults that fill a frame, writes that publish into it and truncates that remove it all run under the kernel lock. Translated code reads frames without a lock, and what it can observe is what a Linux process observes when another process calls `write()` on a file it has mapped.
- **Plain writes stop nobody.** Publishing bytes changes no page-table entry. The only operation that must stop other address spaces is a shrink that leaves touched pages beyond the new end (U1).
- **The snapshot cache is not touched.** Private mappings and every ELF segment keep using frames keyed by file revision, so a `write()` never changes bytes under translated code.

### Terms

- **Snapshot cache**: the existing `FramePool.file` map, keyed by device, inode, modification and change time, size and offset (`PageKey` in [`mm/file.rs`](../kernel/src/mm/file.rs)). Used by `MAP_PRIVATE` and the loader.
- **Live file**: the new per-inode object. **Live frame**: a pool frame holding one page of a live file. **Resident**: the page has a live frame. **Mapped**: some page-table entry points at the frame.
- **Publish**: copy bytes that a completed write put into the file into the resident live frames that cover them.
- **Space**: one address space with its tasks, arena and leases (`Space` in [`task/space.rs`](../kernel/src/task/space.rs)); design.md calls it an mm.

## What exists today

- **Descriptor I/O.** `OpenNode::{read_at, write_at, truncate}` call the mounted backend. [`StoreFs::write_at`](../kernel/src/fs/store/data.rs) does a host `pwrite` on the object, then commits one journal record with the new size and times; on a failed commit of an extension it cuts the object back. `StoreFs::truncate` commits the smaller size first and then cuts the object. These two functions are the only places that change the bytes or the size of a StoreFs file while an instance runs.
- **Faults.** A file-backed `Vma` holds `Backing { file: Arc<FileSource>, offset }`. [`PageTable::ensure_file`](../kernel/src/mm/pt.rs) looks the `PageKey` up in `FramePool.file`, reads the page through the `FileSource`'s own handle on a miss, and installs the frame without W. The key is taken from the `stat` at `mmap` time, so a mapping made after a write gets new frames and a mapping made before it keeps the old ones.
- **Counting and eviction.** `FramePool.refs` counts one reference for the cache and one per page-table entry. `FramePool::reclaim` runs when an allocation finds the pool empty and drops cache frames whose count is 1.
- **TmpFs.** A file is a `TmpObject`: a map from offset to `OwnedPage`, each a pool frame. `read()` and `write()` use those frames directly. A private mapping still copies them into the snapshot cache.
- **Anonymous shared memory.** `Vma.shared` holds an `Arc` of the object's pages; entries carry the kernel-only `SHARED` note (bit 4), which makes fork copy the entry unchanged and keeps `make_private` from copying the frame.
- **The gate.** `Syscalls::mmap` returns `EINVAL` for every file mapping that is not `MAP_PRIVATE` ([`syscall/mod.rs`](../kernel/src/syscall/mod.rs)).
- **Inode numbers.** `Table.next` only grows, and an unlinked StoreFs inode stays in the table with its object until the store is opened again. So `(device, inode)` names one file for the whole life of an instance. TmpFs numbers are not reused either.

Why the gate cannot simply be opened: a shared mapping made before a `write()` would keep showing the old bytes, and two processes mapping the same file at different times would see different frames.

## 1. The shared backing

**Decision.** One `LiveFile` per mapped inode, created by the file system that owns the inode and held by every shared `Vma` of that file. StoreFs live frames are indexed in the frame pool beside the snapshot cache; TmpFs live frames are the object's own pages.

```rust
// mm/live.rs (new). The shape, not the final code. Everything here is reached under the kernel lock.
pub(crate) struct LiveFile {
    key: (u64, u64),          // device, inode: the file's identity while the instance is open
    size: AtomicU64,          // committed end of file; stored only by the owning file system
    pages: LivePages,
    pool: PoolFrames,         // Drop removes this file's entries from FramePool.live
}
enum LivePages {
    Store(File),              // frames are copies, indexed in FramePool.live; this handle fills a miss
    Tmp(Arc<TmpObject>),      // frames are the object's own pages; nothing is indexed
}
struct Live { file: Arc<LiveFile>, offset: u64 }   // a third Vma backing, beside `file` and `shared`
struct FramePool { /* … */ live: BTreeMap<(u64, u64, u64), u64> }   // device, inode, page index -> frame
```

- **Identity.** `(device, inode)`. Not the path (rename and unlink keep the file), not the open description (two descriptors of one file must meet in the same frames), and not the revision (a write must not change which frame a page is).
- **Creation.** StoreFs and TmpFs each keep `inode -> Weak<LiveFile>`. `mmap` asks the backend for the live file of the descriptor's node and gets the existing one or a new one whose `size` is the table's size. The `Vma` holds the `Arc`; `clip` adjusts `offset` when a `Vma` is split, as it does for the other two backings.
- **Why the index is in the pool.** `reclaim` runs inside `alloc`, under the pool mutex. A page index under any other lock would be taken in the order file then pool by a fault and pool then file by reclaim. The snapshot cache already lives there, and `audit_idle` already counts cache references there.
- **Why `size` is in the live file.** The fault path sees an `Mm`, not the file system. It needs the end of file to refuse a page beyond it, and the sweep of §3 needs it for every mapping of every file. Reading the host object's length instead was rejected: after `5edd701` a clean reopen no longer checks object lengths against the table.

**Who owns a frame, and how it is counted.** `FramePool.refs`, as today:

| Holder | References |
| --- | --- |
| the index entry (StoreFs) or the `TmpObject` page (TmpFs) | 1 |
| each page-table entry pointing at the frame, in any space | 1 each |

A frame is *mapped* exactly when its count is above 1. No list of mappers is kept.

**The fault** (a read; a shared file `Vma` never has W or X, §5):

1. Page index = `(live.offset + address − vma start) / 4096`. If `index × 4096 ≥ size`: fail with a bus error (§3).
2. StoreFs: look `(device, inode, index)` up under the pool mutex. On a miss release the mutex, read `min(4096, size − index × 4096)` bytes from the object into a buffer (a short host read leaves zeros, as `FileSource::load` does), take the mutex again, look again, allocate, copy, insert. TmpFs: take the object's page at that offset; if it is a hole, put a zero page into the object first, so that a later `write()` lands in the frame that is mapped.
3. Retain the frame and install `frame | SHARED | R`. The retain comes before the page-table path is allocated, because that allocation can reclaim (the comment in `ensure_file` says why).

This adds an entry and removes none, so it runs with sibling tasks in translated code, like any read fault today (`fault_needs_stop` is false for reads).

**The pool limit.** Live frames are pool frames. They must be: the TLB refill accepts only addresses inside the pool (design.md §2). So they count against `ram_bytes` like every other frame, and `mmap` reserves nothing; only a touched page costs a frame. There is no separate budget for them: the pool bounds them, and a second number would need a measurement that does not exist yet (U4).

- A page of a StoreFs file that is mapped both shared and private exists twice, once in each cache. Accepted: the two traces show no file mapped both ways (*measured*: `intl.vm.strace` opens and maps the ICU file once, shared; `go.vm.strace` has no private file mapping at all).
- A TmpFs page that is mapped costs nothing extra; it was a pool frame already.
- A miss costs one 4 KiB `pread` from the host's page cache and one copy, the same as a private fault today.
- One host descriptor per live file, not one per mapping as `FileSource` holds today. The Go trace has 375 such mappings and 2 `munmap` calls (*measured*), so a mapping's descriptor would usually stay open until its process exits.

**Eviction.** Never a mapped frame: `reclaim` takes only frames whose count is 1, the rule it already uses, and that rule is what "never a live mapping's frame" means here. Three events remove live frames:

| Event | What goes |
| --- | --- |
| The pool is empty at an allocation | `reclaim` drops unmapped frames: live ones first, then snapshot ones. Live ones first because an unmapped live frame is useful only to another shared mapper of the same file, while snapshot frames save the next `exec` of the same binary. |
| The last `Vma` of the file goes away (`LiveFile` is dropped) | All StoreFs frames of the file, and the read handle. So unmapped live frames exist only while some process still maps the file. TmpFs frames belong to the object and stay. |
| The file shrinks | Frames wholly beyond the new end (§3). |

Dropping an unmapped frame needs no stop: no page table and therefore no TLB refers to it. A dropped page is read again from the object on the next fault; nothing is lost because a frame never holds anything the object lacks.

*Not in v1 (U4):* taking a clean frame away from a mapping under memory pressure. It would need the mappers found and stopped.

## 2. The write path

**Decision.** `StoreFs::write_at` and `StoreFs::truncate` publish. Order inside `write_at`, new steps in bold:

1. `before_object_changes`, host `pwrite` of the caller's bytes; it returns `n`, which may be short. *(data)*
2. Commit the journal record with size `max(old, off + n)` and the times; if that fails and the write extended the file, cut the object back to `old`. *(metadata)*
3. **If the inode has a live file: copy into its resident frames those of the `n` written bytes that lie below the size the table now holds, then store that size into `LiveFile.size`.**
4. Return `n`, or the commit's error.

One rule covers every case:

| Case | Object and journal (as today) | Frames |
| --- | --- | --- |
| Overwrite inside the file | `pwrite`, record with new times | the `n` bytes |
| Across a page boundary | the same | each resident page gets its part; a page that is not resident gets nothing and is read from the object when touched |
| Short write, `n < len` | record for `n` | the `n` bytes; the guest sees `n` and writes the rest in another call |
| Append (`O_APPEND`) or a write that ends beyond the end | `pwrite`, then the record with the larger size | all `n` bytes. The old last page had zeros after the old end; the new bytes replace them. Pages wholly beyond the old end were not resident. |
| Sparse write, `off` beyond the end | the host leaves a hole | the `n` bytes at `off`. The gap needs nothing: the old last page already ends in zeros and no page of the gap is resident. |
| `ftruncate` to a larger size | `set_len`, record | only the new size |
| `pwrite` returns an error | nothing changed | nothing |
| The record fails after an overwrite | the bytes are in the object; the call returns the error | the bytes below `old`, because `read()` now returns them too |
| The record fails after an extension | the object is cut back to `old` | the bytes below `old` only; size unchanged |
| The cut-back fails | the store is marked failed, every later write is `EIO` | frames keep following the table's size, as `read()` does |
| The process is killed anywhere | recovery as decided on 2026-11-20 | frames are gone with the process |

**The journal order is untouched.** Data-before-metadata is a statement about the object and the journal: the `pwrite` still comes before the record, a shrink still records before it cuts, and `fsync` still syncs object then journal. Frames are not durable state. They are updated last so that a mapping never shows bytes beyond a size that failed to commit. Recovery cannot see that frames ever existed.

**Why no write-back and no dirty state.** A frame is only ever changed by step 3, after the object. So there is nothing to flush at `msync`, `munmap`, exit, `fsync` or `pl_close`, and the kill test's contract does not grow a clause. This is what keeping shared file mappings read-only buys, and it is the reason the design can be small.

**Why copy from the caller's buffer.** The bytes are in hand; reading the pages back from the object would cost a host call per resident page and gain nothing, since the rule above already says exactly which bytes the object took.

**Nothing bypasses it.** Descriptor `write`/`pwrite`/`writev`, the destination of `copy_file_range`/`splice`/`sendfile`, `O_TRUNC` at `open`, `pl_file_*` and the resolver file written at `pl_open` all end in those two StoreFs functions. A future system call that writes files cannot forget to publish.

**Cost when nothing is mapped.** One lookup of the inode in the store's `Weak` map per write: noise beside a `pwrite` and a journal append. With a live file: one range lookup in the pool index and a copy of at most the bytes written (16 MiB cap per call, `WRITE_CAP`), under the kernel lock that the `pwrite` already holds.

**TmpFs.** `TmpObject::write_at` writes the object's pages in place, and those pages are the mapped frames, so there is no step 3. TmpFs only stores the new size into `LiveFile.size` where it updates its table.

**What a running reader sees.** Bytes changing in place while it reads, in the order of a `memcpy`, with no atomicity across the write. Linux promises no more between `write()` and a reader of a mapping. The copy uses raw pointers and never forms a Rust reference to frame memory (design.md §2, "Kernel access to guest memory").

## 3. Shrinking, the end of file, and growing again

**Decision** (default of U1). What Linux documents for a shared mapping:

| Where the address falls | What the mapping shows |
| --- | --- |
| below the end of file | the file's bytes |
| after the end, inside the page that contains it | zeros, from the moment of the shrink |
| in a page wholly beyond the end, touched before or not | `SIGBUS` with `si_code = BUS_ADRERR` and the address; a kernel copy from there returns `EFAULT` |
| the same page after the file has grown over it | zeros or the written bytes, without any action by the mapper |

`mmap` longer than the file stays legal; only the touch fails.

**The shrink**, in `StoreFs::truncate` when `len < old`, new steps in bold:

0. **If a frame of this file with page index ≥ ⌈len / 4096⌉ is mapped (count above 1) and the caller has not stopped the instance: return the internal restart code of §6.** Nothing has changed yet.
1. Commit the record with the smaller size. If it fails, return the error; nothing changed.
2. Cut the object. If that fails the store is marked failed, as today.
3. **Store `len` into `LiveFile.size`. Zero the resident last page from `len` to its end. Remove the index entries at or beyond ⌈len / 4096⌉.** Those frames lose the index's reference and live on only through page-table entries.
4. **The caller, with the instance still stopped, sweeps:** in every space, for every live `Vma`, remove the entries of pages at or beyond the page-rounded size of its file; flush the TLBs of each space that lost an entry. The last reference goes and the frames are free.

- The sweep takes no arguments. It restores one invariant, *no entry of a live `Vma` points at or beyond the page-rounded end of its file*, for all files at once, and `change_range` walks only page-table subtrees that exist. That keeps the store ignorant of spaces and the task loop ignorant of which file shrank.
- When step 0 finds no mapped frame beyond the new end, there is no stop. I expect that to be every truncate of the goal programs, but have not shown it: the full Node trace (`intl.vm.strace`) contains no truncate at all, and the Go trace was recorded with only `mmap`, `munmap`, `clone` and signal calls. In that case steps 1–3 run under the kernel lock and step 4 has nothing to do.
- `open(O_TRUNC)` and `truncate(path)` reach the same function. `Vfs::open` truncates before it builds the open description and after the walk, so a restart repeats only the walk.
- TmpFs: `TmpObject::truncate` already clears the tail of the last page and drops the pages beyond. It gets the same step 0 and the same sweep.
- The page that contains the new end stays mapped; only its tail is zeroed. That store of zeros is like a published write and stops nobody.

**The fault beyond the end.** `Mm::fault` returns an error of its own for it, distinct from `EFAULT`; `translator_exit` turns it into `Event::fault(SIGBUS, 2, address)`. Today `SIGBUS` is raised only for alignment, with code 1. `copy_in` maps the error to `EFAULT` as it does every fault that is not `ENOMEM`.

**Growing.** `ftruncate` to a larger size or a write beyond the end stores the new size; nothing else. The old last page already ends in zeros (it was filled that way, or zeroed by the last shrink, and no mapping could write it), and pages beyond it are not resident. A page that raised `SIGBUS` before is filled from the object when it is touched again.

**Private mappings are not swept.** Linux removes private pages beyond the new end as well; here a private mapping keeps its snapshot, which is the deviation design.md §9 already lists. That line stays, now saying "private".

## 4. Lifetime

| Event | What happens | New code |
| --- | --- | --- |
| `fork` | The `Vma` map is cloned, so the child holds the same `LiveFile`. `PageTable::fork` copies an entry with the `SHARED` note unchanged and retains its frame. Parent and child read the same frames; a `write()` by either, or by a third process, shows in both. There is never a copy-on-write, because there is never W. | none |
| thread, `vfork` | Same space, same entries. | none |
| `exec`, exit | The old `Mm` is dropped. `PageTable::drop` releases every leaf frame; the `Vma`s release their `Arc`s. If that was the last mapping of the file, the `LiveFile` drops its StoreFs frames and its handle. | `Drop for LiveFile` |
| `munmap`, `MAP_FIXED` over it, `mremap`, `MADV_DONTNEED` | The existing paths: own-space stop, `change_range` releases the references, `mremap` moves entries. After `MADV_DONTNEED` the next touch maps the same frames. | `offset` handling for `live`, as for `file` |
| `close` of the descriptor | Nothing. The mapping holds the live file, which reads through its own handle. | none |
| `unlink`, `rename` over the name | Nothing. A StoreFs inode and its object stay until the store is opened again (design notes, step 4), so mappings and open descriptors keep working and writes through them keep publishing. A new file under the old name is a new inode and a different live file; a process that mapped the old one keeps the old one, as on Linux. | none |
| the same on TmpFs | An orphan is swept when nothing but the table holds its `TmpObject`. The live file holds an `Arc` to it, as a private mapping's reader does today. | none |
| `pl_close`, a failed instance | Spaces drop, frames go. Nothing is flushed because nothing is dirty; the store's checkpoint does not know the cache existed. | `audit_idle` counts `live` and expects it empty when no space is left |
| the host process is killed | Nothing of this design is on disk. | none |

**Futex words in a shared file mapping** keep the private key `(space, address)`. Two processes waiting and waking through read-only mappings of one file do not meet. Linux would pair them; no goal program does this and it is listed under deviations.

## 5. The snapshot cache, translated code, and what stays refused

**Decision.** Two caches with different keys, never mixed.

| Mapping | Frames | Follows a later `write()` | W | X |
| --- | --- | --- | --- | --- |
| `MAP_PRIVATE` of a file; every ELF segment | snapshot cache, keyed by revision | no (accepted on 2026-11-20) | copy on write | yes, with the `CODE` note |
| `MAP_SHARED` of a file | live frames | yes | never | never |
| `MAP_SHARED`, anonymous | the `Shared` object | — | yes | never |

- **Why not one cache.** If private executable mappings used live frames, a `write()` would change bytes that blocks were translated from, in every space that mapped the file, and each of those spaces would need a stop and a flush of its arena. That is the problem design.md §9 gives for refusing executable anonymous shared memory. With two caches a live frame never has X, so the translator never reads code from it and never sets `CODE` on it; a snapshot frame never changes, so nothing translated from it goes stale. Writing to a program's file while it runs keeps today's behaviour: running images keep their snapshot, the next `exec` sees a new revision and new frames.
- **Why shared mappings stay read-only.** A writable one would make the frame newer than the object. That brings dirty tracking, write-back at `msync`/`munmap`/exit/a timer, and an order for that write-back against the journal. None of it is needed for ICU or the Go toolchain, and the user decided against it for v1.

| Request | Result here | Linux |
| --- | --- | --- |
| `mmap(MAP_SHARED)` of a regular file with `PROT_READ` or `PROT_NONE` | accepted: live on StoreFs and TmpFs, snapshot on HostFs (U3) | accepted |
| the same with `PROT_WRITE`, descriptor not open for writing | `EACCES` | `EACCES` |
| the same with `PROT_WRITE`, descriptor open read-write | `EINVAL`, as today; Go's telemetry falls back on it (*measured*, step 8) | accepted: deviation by decision |
| the same with `PROT_EXEC` | `EINVAL`, as for anonymous shared memory | accepted: deviation by decision |
| `mprotect` adding `PROT_WRITE` to a shared file mapping | `EACCES` | `EACCES` when the file was opened read-only, else accepted |
| `mprotect` adding `PROT_EXEC` to it | `EINVAL`: the existing check on `shared`, extended to `live` | accepted |
| `mprotect` to `PROT_NONE` and back to `PROT_READ` | accepted; entries lose and regain R on the existing paths | accepted |
| a write-only, `O_PATH` or non-regular descriptor | `EACCES`, `EBADF`, `ENOTSUP`: what `OpenNode::map_file` returns today | `EACCES`, `EBADF`, `ENODEV` |

`msync` does not exist yet. The full Node trace does not call it; the Go trace cannot tell (see §3). On a mapping that cannot be written it would return 0; add that only if a rerun shows a caller.

## 6. Concurrency with runners

**Decision.** Publishing never stops anyone. One operation stops every space: a shrink that would leave a mapped page beyond the new end.

| Operation | What it changes | Who is stopped |
| --- | --- | --- |
| read fault that fills or maps a live page | adds one entry | nobody, as for every read fault |
| `write`, `pwrite`, append, sparse write, growing `ftruncate` | bytes in frames, `size` | nobody, in any space, including the writer's own threads |
| shrink: zeroing the tail of the last page | bytes in one frame | nobody |
| shrink with no mapped frame beyond the new end | index entries of unmapped frames | nobody |
| `reclaim`, the last mapping going away | unmapped frames | nobody |
| `fork` of a process with live mappings | as today: the parent's private entries lose W | the parent's space, as today |
| `munmap`, `mremap`, `MADV_DONTNEED`, `mprotect` removing R, `MAP_FIXED` over a live range | entries of the caller's space | the caller's space, as today |
| shrink with a mapped frame beyond the new end | entries in every space that touched those pages | every space |

**Why a plain write needs no stop.** The invariant of design.md §3 is that entries are removed or weakened only while no other lease exists. Publishing removes and weakens nothing: every TLB entry still names the same frame with the same permission. The bytes change under a runner the way they change when another thread stores into shared memory. There is no translated code to invalidate either, since a live frame never has X (§5).

**The copy-out fast path** of `9dbc7aa` is not affected. `check_copy_out` wants a private entry with W; a live entry has `SHARED` and no W, so a guest buffer inside a live mapping takes the stopped path and gets `EFAULT` there, like any read-only page.

**Stopping every space.** Requested by restart, the pattern `RETRY_COPY_OUT` introduced: a handler that cannot finish returns an internal code outside the errno range before it changes anything, and the task loop runs it again under the condition it asked for.

1. Step 0 of §3 returns the code.
2. The task loop goes through the spaces in ascending `SpaceId`, its own included. For each: wait while another task has it stopped, then `leases.stop`, kick the runners, wait until drained. A wait releases the kernel lock, so after each one the loop continues with the smallest id above the last one it stopped.
3. When no larger id is left, the loop holds the kernel lock from the last drain to the end. It sets a flag in the pool that step 0 reads, runs the handler again, runs the sweep of §3, flushes the TLBs of the spaces that lost entries (`Space::flush`, which already asserts drained leases), clears the flag and resumes every space.
4. If the caller is killed while collecting stops, it resumes the ones it holds and leaves. A space whose last task exits while it is stopped is gone at resume and is skipped.

- **Nothing is missed.** `Spaces.next` only grows, so a space created by a fork during a wait has a larger id and is reached. A space that is already stopped cannot gain a mapping or touch a page: its tasks wait in `await_resume` before any system call and before taking a lease.
- **No deadlock.** A task that stops many spaces takes them in ascending order. A task that stops one space (every stop today) waits only for runners. Runners leave at the next safe point and never wait for a stop while they hold a lease. A task inside the kernel holds no lease, so no stop ever waits for it; that includes the stopper itself when another task stops its space.
- **`revoke`'s shortcut** (a space with one task is not stopped) is valid only for the caller's own space; the foreign spaces need the full stop.
- **Cost.** One kick and drain per space that has runners. Step 8 *measured* single code-write stops of up to 0.13 ms in `npm install` and 2.7 ms in `npm test`; with N busy spaces expect N times that (estimate), on a path the goal programs should never take. It gets its own cause in the stop profile so the reruns can show the count.
- **`pl_file_*`** can truncate too and has no task. It uses the same helper with a reserved owner id.

## 7. Tests

**Kernel alone (Rust, in `make check`; T3 of design.md §6).**

1. Two `Mm`s on one pool map the same live file: same frame address; a fork keeps it; the count is 1 plus the entries; `munmap` in one leaves the other; after the last `Vma` the index is empty and `audit_idle` passes.
2. Eviction: with the pool full, mapped live frames survive `reclaim`; unmapped live frames go before snapshot frames; `ENOMEM` only when everything left is mapped.
3. A model test over StoreFs, as step 4 did for names and sizes: a random sequence of `write_at` (inside a page, across a boundary, ending beyond the end, sparse) and `truncate` (down and up) with a random subset of pages resident. After every operation each resident frame equals `read_at` of its range padded with zeros, and no frame at or beyond the page-rounded end is resident. The same model over TmpFs.
4. The journal append made to fail after an overwrite and after an extension: the same equality holds and `size` is the old one.
5. A lease script in the style of `unmap_waits_for_runners_not_the_parked_task`: three spaces, runners in two, one parked task. The all-stop waits for both runners and not for the parked task; a space forked during the wait is stopped before the handler runs; a single-space stop in a higher space finishes first; a killed caller releases what it holds.
6. A touch beyond the end returns the bus error; `copy_in` from there returns `EFAULT`.

**Guest fixture** `tests/step8-shared-map.c`, the same binary run natively in the VM and compared (T2), once on a StoreFs directory and once under `/tmp`:

| Case | Checks |
| --- | --- |
| a | Map three pages through a read-only descriptor and touch them all. `pwrite` 16 bytes at 4088 through a second descriptor. The mapping, a `pread` through the first descriptor and the buffer agree across the page boundary. |
| b | The same for a page not touched before the write. |
| c | Across `fork`: the parent writes and the child reads through the inherited mapping; then the reverse; then a child that maps the file itself. A pipe orders the steps. |
| d | Append through an `O_APPEND` descriptor into the zero tail of the last page, then onto a page that raised `SIGBUS` a moment before. |
| e | A sparse `pwrite` far beyond the end: the gap reads as zeros through the mapping and through `read()`. |
| f | `ftruncate` down to the middle of page 1: its tail reads zero; touching page 2 delivers `SIGBUS` with `BUS_ADRERR` and the address to a handler. `ftruncate` up: page 2 reads zero. `pwrite`: visible. |
| g | A second process and a thread spin reading page 0 and the last page while the first shrinks the last page away and grows it back 1,000 times. The readers take `SIGBUS` or read zeros on the last page and nothing else; page 0 never changes; nothing hangs. This is the all-stop with runners in two spaces. |
| h | `unlink`, then `pwrite` through the still-open descriptor: visible. Close every descriptor: the mapping still reads. |
| i | `PROT_WRITE` on a read-only descriptor gives `EACCES` from `mmap` and from `mprotect`. |

The two deliberate deviations (`PROT_WRITE` with a read-write descriptor, `PROT_EXEC`) are asserted in a pi-linux-only mode of the fixture, not compared with Linux.

**Existing tests that must pass unchanged**, because the snapshot cache and code tracking are not touched: `private_file_mapping_shares_clean_frames_and_remaps_without_copying`, the shared-cache fork fixture, the memfd fixture, the BusyBox suite at parity.

**The kill test.** `scripts/check-step4-kill.sh` as it is: 1,000 kills, `fsck` exits 0 each time. Then a second workload for the same driver in which one process holds shared mappings of files that another appends to, overwrites and truncates, so that the publishing steps run while the kills land. The classes `fsck` reports must be the ones it reports today.

**Against the VM** (T4), with `scripts/step8-pairs.sh`:

- First a traced `go build` that prints the path behind each shared mapping, to settle U2.
- `npm install`, `go build` plus run, `go test`: same exit status and output as the VM, three quiet pairs each; `npm test` with staged dependencies still passes.
- Recorded beside the wall time: pool peak, peak count of live frames, fills, bytes published, and the number of all-stops (expected 0).

## 8. Implementation order

Six commits. `make check` passes after each; no guest can reach the new code before commit 4.

| # | Commit | Contents | Tests |
| --- | --- | --- | --- |
| 1 | `feat(mm): share live file frames by identity and page` | `LiveFile`, `FramePool.live`, `Vma.live`, the fault route, its bus error and the `SIGBUS` with `BUS_ADRERR` it becomes, reclaim order, `audit_idle`, `Drop`. Reached only through a test-only `Mm::mmap_live`. | 1, 2, 6 |
| 2 | `feat(store): publish writes and shrinks to live frames` | The `Weak` map in StoreFs; step 3 of §2; steps 0 and 3 of §3. Step 0 cannot fire yet. | 3, 4 |
| 3 | `feat(task): stop every space to unmap a truncated tail` | The restart code in the task loop, the all-stop helper (also for `pl_file_*`), the sweep, the profile cause. Not built if U1 is answered "zeros". | 5 |
| 4 | `feat(syscall): accept read-only MAP_SHARED of store files` | The gate in `Syscalls::mmap`, the errno table of §5, the `mprotect` rule, HostFs through the snapshot cache. | fixture on StoreFs; `npm install` |
| 5 | `feat(tmpfs): map shared file pages from the object` | Size into `LiveFile`, a zero page for a touched hole, step 0 in TmpFs truncate. | fixture under `/tmp`; `go build`, `go test` |
| 6 | `docs(step8): record shared file mapping results` | step8-results.md; design.md §2 "Files in memory" and §9; decisions.md for U1–U4; the kill-test numbers. | kill test, pairs |

Commits 2 and 3 edit `fs/store/data.rs` and `task.rs`, which another change is working in today (copy-out stops, store open and close). They should start from that work, not beside it.

## What other designs do

Details and links are in [references.md](references.md#step-8-follow-up-shared-file-mappings). No code was copied.

- **gVisor's tmpfs** is the TmpFs half of this design: a regular file's data lives in the sentry's memory file, `read`/`write` and mappings translate to the same pages, a shrink invalidates the mappings of the pages wholly beyond the new end and only then releases them, and a translation beyond the page-rounded size is a bus error.
- **gVisor's gofer**, in the mode where the sentry caches file data itself, is the StoreFs half, with two differences that make ours smaller: it also has writable mappings, so it tracks dirty ranges and writes back; and it keeps, per file, the set of address ranges that map it, so it can invalidate exactly those. We keep no such set because the only invalidation we have is rare enough to stop everyone.
- **Linux** is the behaviour being matched: the documented `SIGBUS` beyond the end, the zero tail of the last page, `EACCES` for write access to a read-only file, and truncation that removes the pages beyond the new size from every mapping while keeping the page that straddles it.
- **FEX-Emu and Box64** hand a guest `mmap` of a file to the host's `mmap`, so the host's page cache does this job. design.md §2 rejected host mappings of store files for pi-linux (a host `SIGBUS` inside the app's process, and host mappings whose lifetime every TLB entry would have to follow), so they are not a model here.

## Rejected

- **Make the frames the truth and write them back** (Linux's page cache). `read()` and `write()` would go through frames; the store would be written at sync time. It spends pool frames on every file that is read, moves the data-before-metadata order into a write-back path that the kill test would have to cover again, and holds unsaved data in a process Android may kill. Nothing here needs it while mappings are read-only.
- **Read the affected pages back from the object after each write.** It needs no rule about which bytes to copy, but costs one host call per resident page per write. The rule of §2 is one line and uses bytes that are already in hand.
- **Use the host object's length as the end of file.** No `size` to keep, but it trusts object lengths that a clean reopen no longer checks, and TmpFs has no host object.
- **One cache for private and shared mappings.** §5.
- **A list of mappers per file, stopping only those spaces.** Fewer tasks disturbed on a shrink. It needs the list kept across `mmap`, `munmap`, `mremap`, fork and exit, or a scan of every `Vma` plus a way to keep a space that is not yet stopped from mapping the tail meanwhile. Not worth it for a path that should not run; it is the first step of the U4 upgrade if that is ever built.
- **Keep unmapped live frames after the last mapping is gone.** The next mapper would skip some reads. It would make every StoreFs write look in the pool index whether or not the file is mapped, and leave frames of deleted files in the pool until pressure removes them, which would distort the pool peaks that the step reports compare.
- **Zeros instead of `SIGBUS`** (the other answer to U1). The smallest design. Rejected as the default because a program that reads zeros where Linux stops it continues with wrong data, and the comparison against the VM is the project's test method.

## Unsure

- Where Go's import archives live in a real run (U2). Read from Go's source, not seen in a trace.
- How many live frames `go build` keeps mapped at its peak (U4). The failing `go build` and `go test` runs peaked at 88 and 107 MiB of pool (*measured*, step 8) with a 312 MiB cap; the smallest default pool is 256 MiB.
- Whether any goal program calls `msync`, `mincore` or `MAP_POPULATE` on such a mapping. None is implemented.
- The all-stop's cost with many spaces. Estimated from single stops; the fixture's case g will measure it.
- Kernel-lock hold time for publishing a 16 MiB write into a fully resident file. One `memcpy` of at most 16 MiB (a few milliseconds, estimate) on top of the `pwrite` that is already under the lock.

## Deviations from Linux this design adds or keeps

- A shared file mapping cannot be made writable or executable; `mmap` and `mprotect` refuse (table in §5).
- A private mapping keeps its snapshot across a later `write()` and across a shrink (kept from step 4).
- A mapped clean page is never evicted; a process that touches more shared file pages than the pool holds is killed (U4).
- Futex words in a shared file mapping are keyed per process.
- A read-only shared mapping of a HostFs file does not see changes made on the host (U3).
