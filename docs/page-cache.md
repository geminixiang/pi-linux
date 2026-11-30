# Live file pages: shared mappings coherent with `write()`

pi-linux implemented this shared file mapping design on 2026-11-21, the day it was approved. Commit `091b588` updated shared-file futex keying on 2026-11-29. Commit `b41165a` added `msync`. See [references.md](references.md#shared-file-mappings) for the gVisor and Linux comparisons.

## 1. Two caches, never mixed

| Mapping | Backing frames | Follows later `write()` | `PROT_WRITE` | `PROT_EXEC` |
| --- | --- | --- | --- | --- |
| `MAP_PRIVATE` file; all ELF segments | Snapshot cache (`PageKey`: dev, ino, mtime, ctime, size, offset) | No (accepted) | COW | Yes (`CODE` bit) |
| `MAP_SHARED` on `StoreFs` | Live frames in `FramePool.live` (`(dev, ino, page)`) | Yes (write-through) | No (`EINVAL`) | No (`EINVAL`) |
| `MAP_SHARED` on `TmpFs` (`/tmp`, `/dev/shm`, `memfd`) | `TmpObject`'s own pool frames | Yes (same frames) | Yes, from `O_RDWR` (including `mprotect`) | No (`EINVAL`) |
| `MAP_SHARED` on `HostFs` | Lazy snapshot cache | No guest writes (host edit only on untouched fault) | No (`EACCES`/`EINVAL`) | No (`EINVAL`) |
| `MAP_SHARED` anonymous | `Shared` object pool frames | — | Yes | No (`EINVAL`) |

Immutable, revision-keyed snapshots back private and ELF mappings. A descriptor `write()` cannot change the bytes behind translated code, so it does not need to invalidate code in other address spaces. Live frames never get `PROT_EXEC` or `CODE`.

A writable StoreFs mapping would make pool frames newer than the on-disk object. StoreFs would have to track dirty pages and order write-back against the journal. TmpFs already stores file bytes in pool frames, so mapping them writable requires no copy, dirty tracking, or write-back; this unblocked the Go linker's output mapping under `/tmp` (with mode-0 `fallocate` on TmpFs and StoreFs). Because neither backend writes dirty pages back, `msync` validates flags, alignment, and range and returns `0` (`b41165a`).

Once a TmpFs file has a writable shared mapping, new private/ELF snapshots take fresh revision keys rather than reusing snapshots keyed only by timestamp.

## 2. Ownership, faults, and write-through

- **Identity (`kernel/src/mm/live.rs`).** StoreFs and TmpFs cache one `LiveFile` per mapped inode as a `Weak<LiveFile>`. Each `LiveFile` stores `(device, inode)` and an atomic `size`. All shared mappings still use the same frames across `open`, `fork`, `rename`, and `unlink`.
- **Pool accounting (`kernel/src/mm/pt.rs`).** Every live frame is a pool frame (required by P1). `FramePool.refs` counts `1` for the live index (or `TmpObject`) plus `1` per leaf PTE pointing to it; a frame is *mapped* iff `refs > 1`. No per-file mapper list is kept.
- **Eviction (decision D13 / U4).** `reclaim` only evicts unmapped (`refs == 1`) frames, dropping live frames before snapshot frames (unmapped snapshot frames speed up repeated `execve`). Mapped clean pages are never evicted in v1; exhausting the pool kills the faulting process (`SIGKILL`). When the last `Vma` drops its `Arc<LiveFile>`, all StoreFs live frames for that file are removed immediately.
- **Faults.** If `page_index * 4096 >= size`, the fault handler reports `Fault::BeyondEof` as `SIGBUS` (`BUS_ADRERR`), or as `EFAULT` when the kernel itself reads there (`copy_in`, a futex word). Otherwise look up or fill the frame under the pool mutex (StoreFs releases the pool mutex around host `pread`, while the kernel lock serializes fills against writes), retain the frame before allocating page-table levels, and install `frame | SHARED | prot`.
- **Write-through (`StoreFs::write_at`).**
  1. Host `pwrite` on the object (data).
  2. Commit the journal record with the new size and times (metadata); cut the object back on commit failure.
  3. Copy written bytes below the committed table size into any resident live frames using raw pointers (no Rust `&mut` to guest-readable frames), then store the new size into `LiveFile.size`.
  - Journal ordering (`ext4 data=ordered`) is untouched: frames are non-durable mirrors updated last. Every write syscall, `copy_file_range`/`splice`/`sendfile`, `O_TRUNC`, and `pl_file_write` funnels through `StoreFs::{write_at, truncate}`.
  - `TmpObject::write_at` writes the mapped frames in place and updates `LiveFile.size`.

## 3. Shrinking, EOF, and regrowth (decision D13 / U1)

A shrink changes frame contents in place and **never stops another address space or removes foreign PTEs**:

| Address relative to new EOF | Behaviour here | Linux |
| --- | --- | --- |
| Below EOF | File bytes | Same |
| Past EOF inside the straddling page | Zeros immediately | Same |
| Wholly beyond EOF, page **not** touched by this space | `SIGBUS` (`BUS_ADRERR`) | Same |
| Wholly beyond EOF, page **already touched** by this space | **Reads zeros** (writable TmpFs alias cannot grow EOF; regrowth zeroes exposed bytes) | `SIGBUS` (**intentional deviation**) |
| After regrowth | Zeros or newly written bytes | Same |

Removing a still-mapped frame from `FramePool.live` (or `TmpObject`) would leave old PTEs pointing at a detached frame. After regrowth, a later fault would allocate a second frame, and the mappings would no longer share updates. Instead, shrink zeroes mapped beyond-EOF frames in place and drops only unmapped (`refs == 1`) frames. Revisit only if a real program depends on `SIGBUS` after a concurrent shrink.

## 4. Lifetime and orphans

- **`fork`.** `PageTable::fork` copies `SHARED` PTEs unchanged and retains their frames; child `Vma` clones `Arc<LiveFile>`.
- **Direct copy-out safety.** `check_copy_out` requires a private writable frame without `SHARED`, so syscalls copying into a live mapping take the normal path and never COW a writable TmpFs frame.
- **StoreFs orphan pin (`95360ee`).** Both `LiveFile` and a private mapping's `FileSource` retain the StoreFs inode pin used by open descriptions. An unlinked inode's object stays intact until links, open fds, and mapping pins all drop to zero and the unlink is durable. Inode numbers are never reused while an instance is open, so `(device, inode)` in `FramePool.live` never aliases two files.
- **Futexes (`091b588`, decision D20).** Non-private futex words in any `MAP_SHARED` file mapping (TmpFs, StoreFs, or read-only HostFs) are keyed by `(device, inode, file offset)` in `kernel/src/mm/futex.rs`, so processes mapping the same file wake each other. This supports `sem_open` and Python multiprocessing.

## 5. Rejected alternatives

- **Stop every address space on shrink to raise `SIGBUS` on touched pages (U1).** Would require stopping all `Space`s in ascending `SpaceId` order (or maintaining a per-file `MappingSet` like gVisor) to clear foreign PTEs and flush TLBs, adding cross-space stop machinery for a case no workload exercises.
- **Linux-style write-back page cache for StoreFs.** Would spend pool frames on ordinary `read()`, complicate crash-consistency ordering against the journal, and hold dirty data in a process Android may kill at any moment.
- **Host `mmap` of store files (FEX/Box64 style).** Violates P2 (host `SIGBUS` on shrink, host-mapping lifetime against TLBs).
- **Use host object length as EOF.** Unreliable after clean reopen skips object audits, and TmpFs has no host object.
- **Keep unmapped live frames after the last mapping closes.** Would force every StoreFs write to probe the pool index and keep deleted-file frames around until memory pressure.
