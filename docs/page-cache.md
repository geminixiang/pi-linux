# Live file pages: shared mappings that follow `write()`

Written 2026-11-21 for the [step 8 follow-up decision](decisions.md). It is a design; it changes no code. It answers the eight questions asked for this follow-up in order (§1–§8), then lists what was rejected and what I do not know. It was revised the same day for the user's four answers (below) and for the store's coming orphan model (§4). Where it differs from design.md §2 "Files in memory", which planned one page cache with writable shared mappings, this document is the newer one. Statements marked *measured* come from this repository's results or from `build/step8/` on the development Mac; everything else about cost is an estimate and says so.

## Decisions by the user (2026-11-21)

The first version of this document asked four questions. The answers are recorded in [decisions.md](decisions.md) and the rest of the document follows them.

| # | Question | Decision | What follows |
| --- | --- | --- | --- |
| U1 | After a file shrinks, should a page that a process had already touched beyond the new end raise `SIGBUS` (Linux), or keep reading as zeros? | Zeros. Raising `SIGBUS` there needs a stop of every address space, and that is not worth building for a case none of our programs hits. | No operation of this design stops another space. Commit 3 of §8 is not built. The deviation is in the last section. **Revisit when** a goal program relies on `SIGBUS` after a concurrent shrink; the mechanism that was dropped is kept under Rejected. |
| U2 | The request names StoreFs. Do `/tmp`, `/dev/shm` and `memfd` files (TmpFs) get the same mappings? | Yes, as commit 5. | A fresh `go build` compiles each package to `$WORK/bNNN/_pkg_.a` and `$WORK` is under `/tmp`, so the import archives the compiler maps should be TmpFs files. That is read from Go's source; the saved trace has no paths, so the first rerun still confirms it (§7). |
| U3 | A shared read-only mapping of a HostFs file (a host directory pi attached read-only). | Allowed, through the existing snapshot cache, as `MAP_PRIVATE` is. | The guest cannot write HostFs. The cache is lazy, as for HostFs `MAP_PRIVATE`: a host-side edit may show on first touch of a page, but never changes an already resident frame. Must be looked at again if HostFs becomes writable from the guest. |
| U4 | A process that maps and touches more shared file pages than the pool can hold is killed (`SIGKILL`, the existing out-of-memory rule), where Linux would drop clean mapped pages and read them again. | Accept for v1 and measure. | The VM's `go` trace maps 375 files read-only shared, 90.5 MiB of address range in total, largest 12.4 MiB (*measured*, `build/step8/go.vm.strace`); how much of that is touched is not known. The reruns record the peak of live frames (§7). Evicting a mapped page would need its mappers found and stopped; it is not part of v1. |

## Summary

**Decision.** A regular file mapped `MAP_SHARED` on StoreFs or TmpFs gets one *live file* per inode. Its pages are pool frames found by `(device, inode, page index)` and shared by all mappers. StoreFs publishes descriptor writes into its read-only frames. TmpFs already stores the file in pool frames, so it can also map those frames writable without copying or writing anything back. HostFs still uses the read-only lazy snapshot cache.

- **Truth stays where it is.** For StoreFs the object file and the journal are the truth, exactly as today; frames are a copy that can be dropped whenever no page table points at them. `read()` is not changed and does not look at frames.
- **One lock orders everything.** Faults that fill a frame, writes that publish into it and truncates that zero or remove it all run under the kernel lock. Translated code reads frames without a lock, and what it can observe is what a Linux process observes when another process calls `write()` on a file it has mapped.
- **Nothing here stops another address space.** Publishing bytes changes no page-table entry, and a shrink zeroes frames in place instead of unmapping them (U1).
- **The snapshot cache is not touched.** Private mappings and every ELF segment keep using frames keyed by file revision, so a `write()` never changes bytes under translated code.

**Follow-up decision (2026-11-21): writable `MAP_SHARED` on TmpFs only.** The [native Go linker trace](step8-results.md#shared-mapping-results) showed a mode-0 `fallocate`, then a writable shared mapping of the output under `/tmp`. `/tmp`, `/dev/shm` and `memfd` may now be mapped writable from an `O_RDWR` descriptor, including a later `mprotect`. StoreFs and HostFs stay read-only, and `PROT_EXEC` is still refused on all shared mappings.

- TmpFs maps the same object frames for `read`, `write` and mapped stores. A `SHARED` PTE survives fork unchanged; no dirty state, write-back or mapping-specific flush is needed. Mapped stores don't update file times. Once a file has a mapping that can write, new private/ELF snapshots get fresh revision keys rather than reusing data keyed only by timestamp.
- Shrink still follows U1. Touched tail pages are cleared in place and keep their permissions. A later out-of-range store through a retained writable PTE can change what that alias reads, but it cannot grow the file. On growth, zero the newly exposed range before making it visible, except for bytes supplied by an extending descriptor write. A first fault beyond the rounded EOF still gets `SIGBUS`. This does not serialize racing guest stores.
- `fallocate` mode 0 reserves the requested range and grows EOF if needed. TmpFs reserves missing pool frames before publishing a new size; insufficient space returns `ENOSPC` and drops the partial reservation. StoreFs reserves the object range before its usual metadata commit. Android uses `posix_fallocate`; Darwin materializes the requested bytes without changing existing data. The traced Go linker uses mode 0, so `FALLOC_FL_KEEP_SIZE` and other flags remain unsupported.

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
- **Inode numbers.** `Table.next` only grows, so a StoreFs inode number is never given to a second file, and `(device, inode)` names one file for the whole life of an instance. TmpFs numbers are not reused either. Today an unlinked StoreFs inode also stays in the table with its object until the store is opened again; that part is changing (§4).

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
- **Why `size` is in the live file.** The fault path sees an `Mm`, not the file system. It needs the end of file to refuse a first touch beyond it and to know how much of a page to read. Reading the host object's length instead was rejected: after `5edd701` a clean reopen no longer checks object lengths against the table.

**Who owns a frame, and how it is counted.** `FramePool.refs`, as today:

| Holder | References |
| --- | --- |
| the index entry (StoreFs) or the `TmpObject` page (TmpFs) | 1 |
| each page-table entry pointing at the frame, in any space | 1 each |

A frame is *mapped* exactly when its count is above 1. No list of mappers is kept.

**The fault** (read, or write on a writable TmpFs `Vma`; shared `Vma`s never have X, §5):

1. Page index = `(live.offset + address − vma start) / 4096`. If `index × 4096 ≥ size`: fail with a bus error (§3).
2. StoreFs: look `(device, inode, index)` up under the pool mutex. On a miss release the mutex, read `min(4096, size − index × 4096)` bytes from the object into a buffer (a short host read leaves zeros, as `FileSource::load` does), take the mutex again, look again, allocate, copy, insert. TmpFs: take the object's page at that offset; if it is a hole, put a zero page into the object first, so that a later `write()` lands in the frame that is mapped.
3. Retain the frame and install `frame | SHARED` with the VMA’s access bits. The retain comes before the page-table path is allocated, because that allocation can reclaim (the comment in `ensure_file` says why).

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
| The file shrinks | Unmapped frames wholly beyond the new end. Mapped ones are zeroed and stay (§3). |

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
| Append (`O_APPEND`) or a write that ends beyond the end | `pwrite`, then the record with the larger size | all `n` bytes. The old last page had zeros after the old end; the new bytes replace them. A page wholly beyond the old end is either not resident or a zeroed frame kept by an earlier shrink (§3), and gets its bytes like any resident frame. |
| Sparse write, `off` beyond the end | the host leaves a hole | the `n` bytes at `off`. The gap needs nothing: the old last page already ends in zeros, and a page of the gap is either not resident or already zero. |
| `ftruncate` to a larger size | `set_len`, record | only the new size |
| `pwrite` returns an error | nothing changed | nothing |
| The record fails after an overwrite | the bytes are in the object; the call returns the error | the bytes below `old`, because `read()` now returns them too |
| The record fails after an extension | the object is cut back to `old` | the bytes below `old` only; size unchanged |
| The cut-back fails | the store is marked failed, every later write is `EIO` | frames keep following the table's size, as `read()` does |
| The process is killed anywhere | recovery as decided on 2026-11-20 | frames are gone with the process |

**The journal order is untouched.** Data-before-metadata is a statement about the object and the journal: the `pwrite` still comes before the record, a shrink still records before it cuts, and `fsync` still syncs object then journal. Frames are not durable state. They are updated last so that a mapping never shows bytes beyond a size that failed to commit. Recovery cannot see that frames ever existed.

**Why no write-back and no dirty state.** A StoreFs frame is only changed after the object; a TmpFs frame already is the file data. There is nothing to write back at `munmap`, exit, `fsync` or `pl_close`, and the kill test's contract does not change.

**Why copy from the caller's buffer.** The bytes are in hand; reading the pages back from the object would cost a host call per resident page and gain nothing, since the rule above already says exactly which bytes the object took.

**Nothing bypasses it.** Descriptor `write`/`pwrite`/`writev`, the destination of `copy_file_range`/`splice`/`sendfile`, `O_TRUNC` at `open`, `pl_file_*` and the resolver file written at `pl_open` all end in those two StoreFs functions. A future system call that writes files cannot forget to publish.

**Cost when nothing is mapped.** One lookup of the inode in the store's `Weak` map per write: noise beside a `pwrite` and a journal append. With a live file: one range lookup in the pool index and a copy of at most the bytes written (16 MiB cap per call, `WRITE_CAP`), under the kernel lock that the `pwrite` already holds.

**TmpFs.** `TmpObject::write_at` writes the object's pages in place, and those pages are the mapped frames, so there is no step 3. TmpFs only stores the new size into `LiveFile.size` where it updates its table.

**What a running reader sees.** Bytes changing in place while it reads, in the order of a `memcpy`, with no atomicity across the write. Linux promises no more between `write()` and a reader of a mapping. The copy uses raw pointers and never forms a Rust reference to frame memory (design.md §2, "Kernel access to guest memory").

## 3. Shrinking, the end of file, and growing again

**Decision** (U1: zeros). A shrink changes bytes and never a page-table entry.

| Where the address falls | What the mapping shows | Linux |
| --- | --- | --- |
| below the end of file | the file's bytes | the same |
| after the end, inside the page that contains it | zeros, from the moment of the shrink | the same |
| in a page wholly beyond the end that this address space has not touched | `SIGBUS` with `si_code = BUS_ADRERR` and the address; a kernel copy from there returns `EFAULT` | the same |
| in a page wholly beyond the end that this address space touched before the shrink | zeros | `SIGBUS`: **the deviation** |
| any of these pages after the file has grown over it | zeros or the written bytes, without any action by the mapper | the same |

`mmap` longer than the file stays legal; only the first touch of a page beyond the end fails.

**The shrink**, in `StoreFs::truncate` when `len < old`, new step in bold:

1. Commit the record with the smaller size. If it fails, return the error; nothing changed.
2. Cut the object. If that fails the store is marked failed, as today.
3. **Store `len` into `LiveFile.size`. Zero the resident last page from `len` to its end. For each resident frame at or beyond ⌈len / 4096⌉: if it is not mapped (count 1), remove it from the index; if it is mapped, fill it with zeros and keep it.**

- **The invariant** this keeps, for every resident frame: its bytes equal what `read()` returns for its range, and everything after the end of file is zero. A frame wholly beyond the end is therefore all zeros.
- **Why keeping the frame is right and removing it would be wrong.** A mapped frame that left the index would stay in the page tables of the processes that touched it, and the next fault for the same page would create a second frame, the only one later writes reach. The two would then disagree for good. A kept frame stays the one frame of its page: when the file grows again, the zeros are exactly the file's content there, and a later write publishes into it like into any resident frame.
- **When a kept frame goes.** Like any live frame: `reclaim` or a later shrink once nothing maps it, or the last mapping of the file going away.
- **No stop and no restart.** All three steps run under the kernel lock. The zeroing is a store into frames, like a published write. `open(O_TRUNC)` and `truncate(path)` reach the same function.
- **TmpFs.** `TmpObject::truncate` clears the tail of the last page and today drops every page beyond it. It changes to the same rule: a page beyond the new end that is mapped (count above 1) is cleared and kept in the object, the others are dropped. `read()` is clipped by the size, so a kept page is visible only through the mapping, and after the file grows it is the hole's zeros. A kept page costs a pool frame until the object dies or a later truncate finds it unmapped.

**The fault beyond the end.** A fault is taken only for a page the address space has no entry for. If its index is at or beyond the page-rounded size, `Mm::fault` returns an error of its own, distinct from `EFAULT`, whether or not another process still holds a zeroed frame for that page. `translator_exit` turns it into `Event::fault(SIGBUS, 2, address)`. Today `SIGBUS` is raised only for alignment, with code 1. `copy_in` maps the error to `EFAULT` as it does every fault that is not `ENOMEM`.

**Growing.** StoreFs only needs to publish size (and bytes from the descriptor write): its padding and retained tail already contain zeros. For TmpFs, clear newly exposed bytes that an out-of-range mapped store may have changed, as described in the follow-up above. A page that raised `SIGBUS` before can fault in after growth.

**What the decision gives up.** A process that keeps reading a page it had touched, after another process cut the file below it, continues with zeros where Linux stops it. `MADV_DONTNEED` or a new `mmap` gets the Linux behaviour back for that process, because the entry is gone and the next touch faults. The trigger to revisit is in the decision table at the top.

**Private mappings** keep their snapshot across a shrink, which is the deviation design.md §9 already lists. That line stays, now saying "private".

## 4. Lifetime

| Event | What happens | New code |
| --- | --- | --- |
| `fork` | The `Vma` map is cloned, so the child holds the same `LiveFile`. `PageTable::fork` copies an entry with the `SHARED` note unchanged and retains its frame. Parent and child read the same frames; a `write()` by either, or by a third process, shows in both. There is never a copy-on-write, because there is never W. | none |
| thread, `vfork` | Same space, same entries. | none |
| `exec`, exit | The old `Mm` is dropped. `PageTable::drop` releases every leaf frame; the `Vma`s release their `Arc`s. If that was the last mapping of the file, the `LiveFile` drops its StoreFs frames and its handle. | `Drop for LiveFile` |
| `munmap`, `MAP_FIXED` over it, `mremap`, `MADV_DONTNEED` | The existing paths: own-space stop, `change_range` releases the references, `mremap` moves entries. After `MADV_DONTNEED` the next touch maps the same frames, or raises `SIGBUS` if the page is now beyond the end. | `offset` handling for `live`, as for `file` |
| `close` of the descriptor | Nothing. The mapping holds the live file, which reads through its own handle. | none |
| `unlink`, `rename` over the name | The inode becomes an orphan (below). The live file keeps it alive: mappings keep reading, and writes through descriptors that are still open keep publishing. A new file under the old name is a new inode and a different live file; a process that mapped the old one keeps the old one, as on Linux. | the mapping reference, below |
| the same on TmpFs | An orphan is swept when nothing but the table holds its `TmpObject`. The live file holds an `Arc` to it, as a private mapping's reader does today. | none |
| `pl_close`, a failed instance | Spaces drop, frames go. Nothing is flushed because nothing is dirty; the store's checkpoint does not know the cache existed. | `audit_idle` counts `live` and expects it empty when no space is left |
| the host process is killed | Nothing of this design is on disk. Recovery deletes orphans by the store's own list; a mapping that existed before the kill plays no part. | none |

**Orphans in StoreFs.** The first version of this document relied on an unlinked inode staying in the table, with its object, until the store is opened again. That is being replaced by ext4's orphan model (in progress, by another change): a node whose link count reaches 0 goes on a durable orphan list together with the unlink; its bytes are deleted when no link, no open descriptor and no mapping reference remains, and after the unlink is durable; recovery deletes what is on the list. This design adds one rule to that model and depends on one property of it:

- **A live file is a mapping reference.** While a `LiveFile` of an inode exists, the store must not delete the inode's object or drop the inode from its table, even with no link and no open descriptor. The store can see this without a callback: it holds `inode -> Weak<LiveFile>`, and the reference exists exactly as long as that `Weak` can be upgraded. When the last `Vma` goes, the `LiveFile` is dropped (its frames and its read handle with it), and the orphan becomes deletable at the store's next reclamation point, the way TmpFs sweeps an orphan once nothing but the table holds its object. `Drop` runs inside `mm` code that has no store in reach, so it cannot delete anything itself; whether the store notices at the next unlink, close or periodic maintenance is that change's choice.
- **Why a reference, when the live file has its own read handle.** On the host, the handle alone would keep the bytes readable after the object's name is gone, so the reference is not what makes reads work. It is there so that one rule holds: an inode that anything still uses is whole (table entry, object, size), and the store never keeps a `Weak` entry for an inode it has deleted. It also keeps the design from leaning on a host property, reading an unlinked open file, that nothing else in the store relies on.
- **Inode numbers are still never reused.** `Table.next` only grows, with or without orphan reclamation. So after an orphan is deleted, a later file cannot get its number, and `(device, inode)` in `FramePool.live` cannot name two files during one instance. The design depends on this; the orphan change must keep it, also across a checkpoint that forgets a deleted orphan while the instance stays open.
- In the implementation after `95360ee`, `LiveFile` and a private mapping's `FileSource` each retain the same StoreFs inode pin used by open descriptions. The reaper checks that pin, not the `Weak<LiveFile>` index (which is for finding the file on writes). A read handle alone is not used as a lifetime guarantee.

**Futex words in a shared file mapping** (superseded on 2026-11-29: they are now keyed by `(device, inode, offset)`, see decisions.md) keep the private key `(space, address)`. Two processes waiting and waking through read-only mappings of one file do not meet. Linux would pair them; no goal program does this and it is listed under deviations.

## 5. The snapshot cache, translated code, and what stays refused

**Decision.** Two caches with different keys, never mixed.

| Mapping | Frames | Follows a later `write()` | W | X |
| --- | --- | --- | --- | --- |
| `MAP_PRIVATE` of a file; every ELF segment | snapshot cache, keyed by revision | no (accepted on 2026-11-20) | copy on write | yes, with the `CODE` note |
| `MAP_SHARED` on StoreFs | live frames | yes | never | never |
| `MAP_SHARED` on TmpFs | object frames | yes | from `O_RDWR` | never |
| `MAP_SHARED` on HostFs | lazy snapshot | no guest writes | never | never |
| `MAP_SHARED`, anonymous | the `Shared` object | — | yes | never |

- **Why not one cache.** If private executable mappings used live frames, a `write()` would change bytes that blocks were translated from, in every space that mapped the file, and each of those spaces would need a stop and a flush of its arena. That is the problem design.md §9 gives for refusing executable anonymous shared memory. With two caches a live frame never has X, so the translator never reads code from it and never sets `CODE` on it; a snapshot frame never changes, so nothing translated from it goes stale. Writing to a program's file while it runs keeps today's behaviour: running images keep their snapshot, the next `exec` sees a new revision and new frames.
- **Why StoreFs stays read-only.** A writable StoreFs mapping would make its frame newer than the object. That needs dirty tracking and a write-back order against the journal. Writable TmpFs mappings don't have that problem: the frame is the object.

| Request | Result here | Linux |
| --- | --- | --- |
| `mmap(MAP_SHARED)` of a regular file with `PROT_READ` or `PROT_NONE` | accepted: live on StoreFs and TmpFs, snapshot on HostFs (U3) | accepted |
| the same with `PROT_WRITE`, descriptor not open for writing | `EACCES` | `EACCES` |
| the same with `PROT_WRITE`, descriptor open read-write | accepted on TmpFs; `EINVAL` on StoreFs (Go telemetry falls back) | accepted on writable filesystems |
| the same with `PROT_EXEC` | `EINVAL`, as for anonymous shared memory | accepted: deviation by decision |
| `mprotect` adding `PROT_WRITE` to a shared file mapping | accepted on TmpFs if mapped from `O_RDWR`; otherwise `EACCES` | `EACCES` when the file was opened read-only, else accepted |
| `mprotect` adding `PROT_EXEC` to it | `EINVAL`: the existing check on `shared`, extended to `live` | accepted |
| `mprotect` to `PROT_NONE` and back to `PROT_READ` | accepted; entries lose and regain R on the existing paths | accepted |
| a write-only, `O_PATH` or non-regular descriptor | `EACCES`, `EBADF`, `ENOTSUP`: what `OpenNode::map_file` returns today | `EACCES`, `EBADF`, `ENODEV` |

`msync` does not exist yet. The full Node trace (`intl.vm.strace`) does not call it; the Go trace was recorded with only `mmap`, `munmap`, `clone` and signal calls and cannot tell. On a mapping that cannot be written it would return 0; add that only if a rerun shows a caller.

## 6. Concurrency with runners

**Decision** (after U1). Nothing in this design stops a space that the caller is not already stopping for another reason. No operation changes a page-table entry in a foreign space.

| Operation | What it changes | Who is stopped |
| --- | --- | --- |
| read fault that fills or maps a live page | adds one entry | nobody, as for every read fault |
| `write`, `pwrite`, append, sparse write, growing `ftruncate` | bytes in frames, `size` | nobody, in any space, including the writer's own threads |
| shrink | zeros into the tail of the last page and into mapped frames beyond the new end; index entries of unmapped frames; `size` | nobody |
| `reclaim`, the last mapping going away | unmapped frames | nobody |
| `fork` of a process with live mappings | as today: the parent's private entries lose W | the parent's space, as today |
| `munmap`, `mremap`, `MADV_DONTNEED`, `mprotect` removing R, `MAP_FIXED` over a live range | entries of the caller's space | the caller's space, as today |

**Why a write or a shrink needs no stop.** The invariant of design.md §3 is that entries are removed or weakened only while no other lease exists. Publishing and zeroing remove and weaken nothing: every TLB entry still names the same frame with the same permission. The bytes change under a runner the way they change when another thread stores into shared memory. There is no translated code to invalidate either, since a live frame never has X (§5).

**The one thing the kernel lock must order.** A fault that fills a frame reads the object and then inserts the frame; a write changes the object and then the frames. Both hold the kernel lock from start to end, so a fill never inserts bytes that a concurrent write has already replaced. The pool mutex alone would not give this (the fill releases it around the host read), which is why publishing is done by the store under the kernel lock and not by some later, lock-free step.

**The copy-out fast path** of `9dbc7aa` is not affected. `check_copy_out` wants a private entry with W. A live entry has `SHARED`, so a guest buffer inside one takes the stopped path. The stopped path respects the VMA permissions and does not COW a writable TmpFs frame.

**What was not built.** Removing touched pages from every mapping on a shrink, so that they raise `SIGBUS`, is the only operation that would have needed a stop of other spaces. It is described under Rejected so that it can be picked up if the trigger of U1 fires.

## 7. Tests

**Kernel alone (Rust, in `make check`; T3 of design.md §6).**

1. Two `Mm`s on one pool map the same live file: same frame address; a fork keeps it; the count is 1 plus the entries; `munmap` in one leaves the other; after the last `Vma` the index is empty and `audit_idle` passes.
2. Eviction: with the pool full, mapped live frames survive `reclaim`; unmapped live frames go before snapshot frames; `ENOMEM` only when everything left is mapped.
3. A model test over StoreFs, as step 4 did for names and sizes: a random sequence of `write_at` (inside a page, across a boundary, ending beyond the end, sparse) and `truncate` (down and up) with a random subset of pages resident and a random subset of those mapped. After every operation each resident frame equals `read_at` of its range padded with zeros (so a frame wholly beyond the end is all zeros), each page has at most one frame, and no unmapped frame beyond the page-rounded end is resident. The same model over TmpFs.
4. The journal append made to fail after an overwrite and after an extension: the same equality holds and `size` is the old one.
5. A first touch beyond the end returns the bus error, also while another `Mm` holds a zeroed frame for that page; `copy_in` from there returns `EFAULT`.
6. An unlinked inode with a live file: the store reports it as referenced; after the last `Vma` it does not. (Lands with whichever of this work and the orphan change comes second.)

**Guest fixture** `tests/step8-shared-map.c`, the same binary run natively in the VM and compared (T2), once on a StoreFs directory and once under `/tmp`:

| Case | Checks |
| --- | --- |
| a | Map three pages through a read-only descriptor and touch them all. `pwrite` 16 bytes at 4088 through a second descriptor. The mapping, a `pread` through the first descriptor and the buffer agree across the page boundary. |
| b | The same for a page not touched before the write. |
| c | Across `fork`: the parent writes and the child reads through the inherited mapping; then the reverse; then a child that maps the file itself. A pipe orders the steps. |
| d | Append through an `O_APPEND` descriptor into the zero tail of the last page, then onto a page whose first touch raised `SIGBUS` a moment before. |
| e | A sparse `pwrite` far beyond the end: the gap reads as zeros through the mapping and through `read()`. |
| f | `ftruncate` down to the middle of page 1 with page 2 never touched: the tail of page 1 reads zero; the first touch of page 2 delivers `SIGBUS` with `BUS_ADRERR` and the address to a handler. `ftruncate` up: page 2 reads zero. `pwrite`: visible. |
| g | `unlink`, then `pwrite` through the still-open descriptor: visible. Close every descriptor: the mapping still reads. |
| h | `PROT_WRITE` on a read-only descriptor gives `EACCES` from `mmap` and from `mprotect`. |

Asserted in a pi-linux-only mode of the fixture, not compared with Linux, because they are deviations by decision:

| Case | Checks |
| --- | --- |
| x | Touch page 2, then `ftruncate` below it: page 2 reads zeros (Linux: `SIGBUS`). Grow again and `pwrite` into page 2: the bytes show in the mapping that never let go of the page and in a fresh mapping of another process. |
| y | A second process and a thread, which have both touched the last page, spin reading it while the first shrinks it away and grows it back with a pattern 1,000 times: every read is zeros or the pattern, nothing hangs, nobody is signalled. |
| z | `PROT_WRITE` with a read-write descriptor and `PROT_EXEC` are refused with `EINVAL`. |

**Existing tests that must pass unchanged**, because the snapshot cache and code tracking are not touched: `private_file_mapping_shares_clean_frames_and_remaps_without_copying`, the shared-cache fork fixture, the memfd fixture, the BusyBox suite at parity.

**The kill test.** `scripts/check-step4-kill.sh` as it is: 1,000 kills, `fsck` exits 0 each time. Then a second workload for the same driver in which one process holds shared mappings of files that another appends to, overwrites, truncates and unlinks, so that the publishing steps and the mapping reference are in use while the kills land. The classes `fsck` reports must be the ones it reports without mappings.

**Against the VM** (T4), with `scripts/step8-pairs.sh`:

- First a traced `go build` that prints the path behind each shared mapping, to confirm the reason given for U2.
- `npm install`, `go build` plus run, `go test`: same exit status and output as the VM, three quiet pairs each; `npm test` with staged dependencies still passes.
- Recorded beside the wall time: pool peak, peak count of live frames (U4), fills, and bytes published.

## 8. Implementation order

Five commits. The numbers are those of the first version, so that "commit 5" still means TmpFs; number 3 is not built. `make check` passes after each; no guest can reach the new code before commit 4.

| # | Commit | Contents | Tests |
| --- | --- | --- | --- |
| 1 | `feat(mm): share live file frames by identity and page` | `LiveFile`, `FramePool.live`, `Vma.live`, the fault route, its bus error and the `SIGBUS` with `BUS_ADRERR` it becomes, reclaim order, `audit_idle`, `Drop`. Reached only through a test-only `Mm::mmap_live`. | 1, 2, 5 |
| 2 | `feat(store): publish writes and shrinks to live frames` | The `Weak` map in StoreFs; step 3 of §2; step 3 of §3; the mapping reference of §4 if the orphan change has landed, else with it. | 3, 4, 6 |
| ~~3~~ | ~~`feat(task): stop every space to unmap a truncated tail`~~ | Not built (U1). | |
| 4 | `feat(syscall): accept read-only MAP_SHARED of store files` | The gate in `Syscalls::mmap`, the errno table of §5, the `mprotect` rule, HostFs through the snapshot cache (U3). | fixture on StoreFs; `npm install` |
| 5 | `feat(tmpfs): map shared file pages from the object` | Size into `LiveFile`, a zero page for a touched hole, mapped pages kept and cleared by truncate (U2). | fixture under `/tmp`; `go build`, `go test` |
| 6 | `docs(step8): record shared file mapping results` | step8-results.md; design.md §2 "Files in memory" and §9 (the new deviation with its trigger); the kill-test numbers; the live-frame peak for U4. | kill test, pairs |

Commit 2 edits `fs/store/data.rs` and the store's table handling, where the orphan change is working. It should start from that work, not beside it.

## What other designs do

Details and links are in [references.md](references.md#step-8-follow-up-shared-file-mappings). No code was copied.

- **gVisor's tmpfs** is the TmpFs half of this design: a regular file's data lives in the sentry's memory file, and `read`/`write` and mappings translate to the same pages. On a shrink it invalidates the mappings of the pages wholly beyond the new end and only then releases them, and a translation beyond the page-rounded size is a bus error. We take the shared pages and the bus error for a first touch; after U1 we do not invalidate, and keep a mapped page as zeros instead of releasing it.
- **gVisor's gofer**, in the mode where the sentry caches file data itself, is the StoreFs half, with two differences that make ours smaller: it also has writable mappings, so it tracks dirty ranges and writes back; and it keeps, per file, the set of address ranges that map it, so it can invalidate exactly those. We keep no such set because we never invalidate.
- **Linux** is the behaviour being matched, except in the one row of §3: the documented `SIGBUS` beyond the end, the zero tail of the last page, `EACCES` for write access to a read-only file. Its truncation also removes the pages beyond the new size from every mapping; that is the part U1 leaves out.
- **FEX-Emu and Box64** hand a guest `mmap` of a file to the host's `mmap`, so the host's page cache does this job. design.md §2 rejected host mappings of store files for pi-linux (a host `SIGBUS` inside the app's process, and host mappings whose lifetime every TLB entry would have to follow), so they are not a model here.

## Rejected

- **`SIGBUS` for touched pages after a shrink, through a stop of every space** (the first version's default; U1 decided against it). Kept here in enough detail to build later. A handler that would shrink below a mapped frame returns an internal restart code before changing anything, as `RETRY_COPY_OUT` does. The task loop then stops every space in ascending `SpaceId` (new spaces only get larger ids, so a fork during the wait is reached; ascending order keeps two such stoppers from deadlocking; the single-task shortcut of `revoke` holds only for the caller's own space), runs the handler again with the kernel lock held, removes from every live `Vma` the entries at or beyond the page-rounded end of its file, flushes the TLBs of the spaces that lost entries, and resumes. With that sweep, step 3 of §3 removes mapped frames from the index instead of zeroing them. Not built because no goal program shrinks a file under a mapping that is still read, and the stop would be new concurrency machinery for that case alone.
- **Stopping only the spaces that map the file**, with a list of mappers per file. A refinement of the previous point and rejected with it. It is also the first thing an eviction of mapped pages (U4) would need.
- **Make the frames the truth and write them back** (Linux's page cache). `read()` and `write()` would go through frames; the store would be written at sync time. It spends pool frames on every file that is read, moves the data-before-metadata order into a write-back path that the kill test would have to cover again, and holds unsaved data in a process Android may kill. Nothing here needs it while mappings are read-only.
- **Read the affected pages back from the object after each write.** It needs no rule about which bytes to copy, but costs one host call per resident page per write. The rule of §2 is one line and uses bytes that are already in hand.
- **Use the host object's length as the end of file.** No `size` to keep, but it trusts object lengths that a clean reopen no longer checks, and TmpFs has no host object.
- **One cache for private and shared mappings.** §5.
- **Keep unmapped live frames after the last mapping is gone.** The next mapper would skip some reads. It would make every StoreFs write look in the pool index whether or not the file is mapped, and leave frames of deleted files in the pool until pressure removes them, which would distort the pool peaks that the step reports compare. With orphan reclamation it would also leave frames keyed by an inode the store has forgotten.

## Unsure

- How many live frames a **successful** `go build` keeps mapped at its peak (U4). [The reruns](step8-results.md#shared-mapping-results) confirmed TmpFs imports and measured 15,379 live frames in the build that reached the linker, not a completed build.
- Whether any goal program calls `msync`, `mincore` or `MAP_POPULATE` on such a mapping. None is implemented.
- Kernel-lock hold time for publishing a 16 MiB write into a fully resident file. One `memcpy` of at most 16 MiB (a few milliseconds, estimate) on top of the `pwrite` that is already under the lock.

## Deviations from Linux this design adds or keeps

- **After a file shrinks, a page beyond the new end that a process had already touched through a shared mapping reads as zeros instead of raising `SIGBUS`** (U1). A page it had not touched raises `SIGBUS` as on Linux. Revisit when a goal program relies on `SIGBUS` after a concurrent shrink; the mechanism is under Rejected.
- Shared file mappings cannot be executable. Only TmpFs files mapped from `O_RDWR` can be made writable (table in §5). A writable TmpFs alias retained by U1 can still take stores beyond EOF; growth does not promote those bytes into the file.
- A private mapping keeps its snapshot across a later `write()` and across a shrink (kept from step 4).
- A mapped clean page is never evicted; a process that touches more shared file pages than the pool holds is killed (U4).
- Futex words in a shared file mapping are keyed per process (until 2026-11-29; now by file and offset).
- A read-only shared mapping of a HostFs file uses the lazy snapshot cache (U3). Host-side edits may appear on first touch of a page (or on a later fault after its cached frame is reclaimed), never on a resident frame. This can give one mapping a mixed view, like HostFs `MAP_PRIVATE` today; it is not a whole-file snapshot at `mmap` time.
