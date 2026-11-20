# Decisions by the user

| Date | Decision | Source |
| --- | --- | --- |
| 2026-11-18 | Build our own in-process Linux from the idea, clean room, MIT, only what pi needs (busybox, apk, Python, git, curl). | — |
| 2026-11-19 | A test app may be installed on the S24; build and measure both hostings before choosing. | — |
| 2026-11-20 | Host pi-linux in a separate service process `:linux`: foreground only while a command runs, closed after about five idle minutes, owns each command's output (spool) and exit status, holds its own partial wake lock. | [hosting-recommendation.md](hosting-recommendation.md) §1 |
| 2026-11-20 | Bundle the pinned Alpine archive in the APK; import on the first Bot command. | [hosting-recommendation.md](hosting-recommendation.md) §2 |
| 2026-11-20 | Default `ram_bytes = clamp(MemTotal / 8, 256 MiB, 1 GiB)`. | [hosting-recommendation.md](hosting-recommendation.md) §3 |
| 2026-11-20 | The 60-minute screen-off check of `:linux` (hosting-recommendation §4 row 1) waits until the user is home with the S24 on Wi-Fi. | — |
| 2026-11-20 | Store crash recovery follows ext4 data=ordered: metadata (names, sizes, links, modes, owners) replays exactly; file contents are written in place and may be torn by a kill mid-write; fsync makes data durable before its records; tmp-write + fsync + rename is exact. | step4-results.md, design.md §4 |
| 2026-11-20 | Step 4 closes at 5.57x native on the Mac BusyBox suite (budget 5x). Sharing one TLB check across accesses is not pulled forward; it becomes its own performance step after step 7, designed first, measured on the S24. | step4-results.md |
| 2026-11-20 | Threads share one code arena per mm, run it concurrently, translators take a mutex, published code changes only by one B word or under the mm stop; two views (writable, executable) are the only cache mode, no RW->RX fallback (pi requires Android 16, minSdk 36, and both tested hosts allow it). No instance-wide cap on code memory yet: measure it in step 7 with Python and decide then. | design.md §3 "Code arenas and threads" |
| 2026-11-20 | Anonymous MAP_SHARED is supported (shared object surviving fork; futex key frame+offset); PROT_EXEC on shared mappings is refused with EINVAL. Revisit if a guest JIT dual-maps code through shared memory; none of the goal programs does. | step5-results.md |
| 2026-11-20 | Keep full libc-test results and gate Step 5 on parity except for robust/PI futexes, sockets, SysV IPC, and named semaphores. Fix limits and the other differences in Step 5. Measure lease drain in goal programs in Step 7 before changing revocation. Synchronize dispatcher entry only when publication changes. | Step 5 closeout decision |
| 2026-11-20 | Step 5 libc-test gate excludes only interfaces deferred by design (robust/PI futexes, sockets until step 6, SysV IPC, sem_open); the rest are fixed. Lease-drain redesign waits for step 7 measurements of the goal programs. Entry ISB becomes conditional on a per-arena publication generation. | step5-results.md |
