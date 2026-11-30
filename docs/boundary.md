# Capability boundary

These probes show what works in pi-linux, what fails, and why.
The native reference ran the same Alpine v3.24 binaries in a Linux aarch64 VM
on macOS (`alpine:3.24`, colima, 4 CPUs).

Marks: **run** (measured directly), **read** (from an earlier measured
document), **assumed** (not measured; says why).

The Mac baseline probes were recorded on 2026-11-28. They used `7dc1a5e`,
`4a974fe` for the `apk` rows, and `b41165a` for the later CPython and Go suite
results. Each probe used one pilinux instance and an 889 MiB guest pool, chosen
to match the S24's `MemTotal / 8` pool. Both sides ran identical shell probes.
The tables keep the original results and identify later fixes and reruns
separately. For S24 measurements, see [results.md](results.md#android-hosting-and-s24)
and [embedding.md](embedding.md).

## Workloads (run)

| Probe | Mac guest | VM | Result in the guest | Ratio |
| --- | ---: | ---: | --- | ---: |
| `apk add` 20 common packages (bash, coreutils, git, jq, yq, ripgrep, fd, vim, tmux, htop, …) | 9.7 s | 6.7 s | installed (measured at `4a974fe`; the set-uid exit-1 store error was fixed in `85ea59d`) | 1.4× |
| `apk add` ImageMagick, ffmpeg, poppler, matplotlib, pandas | 14.2 s | 10.0 s | same | 1.4× |
| Python data: numpy 1000² matmul, pandas groupby 1 M rows, matplotlib PNG | 3.4 s | 0.58 s | ok, numbers identical | 5.8× |
| SQLite 100 MB (1 M rows, index, query, integrity check), rollback journal | 24.1 s | 2.5 s | ok, identical | 9.6× |
| SQLite WAL in the store (`/srv`) | fails | ok | `disk I/O error`: see below | — |
| PDF: 50-page PDF, `pdftotext`, `pdfinfo`, `pdftoppm` | 26.0 s | 3.5 s | ok, identical | 7.5× |
| ImageMagick: 4000×3000 plasma, resize to JPEG and WebP | 12.6 s | 2.2 s | ok, identical bytes; CPU time was wrong (`times` returned `ENOSYS`). D22 fixed this on 2026-11-29; see the [ImageMagick rerun](results.md#pipe-copy-cpu-time-and-pidfd_open-2026-11-29) | 5.7× |
| ffmpeg: 30 s 720p x264+AAC, 360p transcode, GIF | 11.8 s | 2.5 s | ok, identical sizes | 4.7× |
| jq on 45 MB JSON (filter, sum) | ok | ok | identical | — |
| yq on the same 45 MB JSON | killed | 2.6 s | pool OOM at 889 MiB: yq itself needs 2.6 GB RSS natively | — |
| `git clone --depth 1` Linux v6.12 (86,680 files) | 160 s | 89 s | ok, same commit and count; `du` 1,721 vs 1,897 MB (store block accounting) | 1.8× |
| ripgrep + fd over that tree | 31.7 s | 0.65 s | ok, identical counts | **49×** |
| curl 100 MB over TLS, wget 10 MB, https status | 18.5 s | 17.7 s | ok, same checksum, 6.2 vs 6.4 MB/s | 1.0× |
| pip install orjson, pydantic, cryptography (musl wheels) in a venv | 20.2 s | 6.4 s | ok, identical | 3.1× |
| npm install better-sqlite3 + sharp (prebuilt musl addons) | 10.4 s | 4.2 s | ok, identical | 2.5× |
| `tmux new-session` | failed | ok | The baseline returned `EAFNOSUPPORT`. `b4087ca` and `6ff4395` added named Unix sockets and `SCM_RIGHTS`. The probe has not been rerun; the guest still lacks `/dev/ptmx`, so pty allocation is expected to fail (**assumed** for this workload). | — |
| Chromium 158 headless (`--dump-dom`, screenshot) | fails | ok (90 s including apk) | `execve` returns `EOVERFLOW` (265 MiB binary exceeds 128 MiB loader cap); see below | — |

### Breaks found, with cause

- **SQLite in WAL mode on a store file (decided boundary).** `mmap(MAP_SHARED, PROT_WRITE)` of the `-shm` file returns `EINVAL` (`kernel/src/fs/open.rs`), by the decision of 2026-11-21 ([decisions.md](decisions.md): writable shared file maps are allowed only on TmpFs). WAL works in `/tmp`, and with `PRAGMA locking_mode=EXCLUSIVE` (no shared map) in the store.
- The 265 MiB Chromium executable exceeds the loader's 128 MiB whole-file read cap (`EOVERFLOW`, `kernel/src/mm/file.rs` `read_all`). In an earlier throwaway build with the cap raised, Chromium next hit Unix socket `setsockopt`, `prctl(PR_SET_NO_NEW_PRIVS)`, and `sendmsg`. pi-linux has since implemented all three (`b4087ca`, `aaa3dd1`, `86457b9`, `6ff4395`). Chromium has not been re-tested past the 128 MiB cap since those fixes.
- The combined ripgrep and fd probe took 49× as long as native at `7dc1a5e`, when 2,184 calls to `sched_yield` returned `ENOSYS`. `sched_yield` now returns 0 (`3f6c3c7`). A separate Mac benchmark on 2026-11-29 measured store reads before and after moving them out of the kernel lock (`b5acba3`). `rg -j8` fell from 5.5 to 3.0 s against 0.25 s native. The two-thread result was the fastest in that test. This [follow-up](results.md#parallel-file-reads-store-reads-without-the-kernel-lock-mac-2026-11-29) timed ripgrep alone and did not rerun the combined probe.
- **Fixes present at or after the baseline.**
  - `statx` and `AT_NO_AUTOMOUNT` in `newfstatat` (`7dc1a5e`): fixed coreutils `ls` failing on every file.
  - Mac `TCP_CORK` emulation (`4a974fe`): fixed `apk add` stalling 5.05 s per package on macOS from Darwin's `TCP_NOPUSH` (Android passes `TCP_CORK` through).
  - `fchmodat2` (`85ea59d`): fixed `apk` failing to set modes on set-uid files (`sudo`, `shadow`, `chromium`), which previously left the package database returning exit 1 on every later `apk add`. `apk fix` clears an affected store; `/proc/self/fd` paths in `chmod`-family calls are still unresolved.
  - `sendmsg` (`86457b9`), named/abstract/autobound `AF_UNIX` sockets (`b4087ca`), `SCM_RIGHTS` descriptor passing (`6ff4395`), and shared-file futexes keyed by `(device, inode, file offset)` (`091b588`): libuv UDP, Node `dgram`, BIND `dig`, redis over a Unix socket, `ssh-agent`, asyncio Unix servers, Go's `net` Unix types and `UnixRights`, Python's `send_fds`, forkserver, `sem_open`, `multiprocessing.Pool`, and `ProcessPoolExecutor` now work (`tests/sendmsg.c`, `tests/unix-socket.c`, `tests/unix-rights.c`, `tests/futex-shared-file.c`). Control data other than `SCM_RIGHTS` on `AF_UNIX` remains unsupported (`SCM_CREDENTIALS` is not delivered; non-empty control data on internet sockets returns `ENOTSUP`).

### Unimplemented calls these workloads made (fallbacks worked)

`pwritev` and `pwritev2` (70/287: SQLite, npm), `mincore` (232), `mbind` and `get_mempolicy` (235/236), `fadvise64` (223), `capget` (90), `io_uring_setup` (425, libuv), and `timer_create` (107) still return `ENOSYS`. The listed workloads had fallbacks for the calls they made.

`prctl` supports getting and setting the name, dumpable state, no-new-privileges state, and keep-caps state. Commit `aaa3dd1` added the last three pairs and fixed `timeout`'s core-dump warning. `sched_yield` now returns 0 (`3f6c3c7`). On 2026-11-29, D22 added `times`, `getrusage`, and `pidfd_open`. It also made `clock_settime` return `EPERM` instead of `ENOSYS`; it does not change the clock (`3c709ee`).

## Syscall and kernel coverage (run)

Two standard-library test suites, the same commands on both sides: CPython
3.14.10's `python3 -m test -j4` over 93 test files chosen because they exercise kernel
interfaces (`os`, `posix`, `shutil`, `tempfile`, `fcntl`, `select`, `selectors`,
`poll`, `epoll`, `socket`, `socketserver`, `subprocess`, `signal`, `threading`,
`time`, `mmap`, `pty`, `termios`, `resource`, `pathlib`, `io`, `asyncio`,
`concurrent.futures`, `sqlite3`, `zipfile`, `tarfile`, `logging`,
`multiprocessing_fork`, `eintr`, `faulthandler`, `sys`, …), and Go 1.26.11's
`go test -short` over 19 packages (`os`, `os/exec`, `os/signal`, `os/user`,
`syscall`, `net`, `time`, `io`, `io/fs`, `path/filepath`, `internal/poll`,
`internal/syscall/unix`, `sync`, `runtime/debug`, `context`, `bufio`,
`archive/tar`, `compress/gzip`, `crypto/tls`). The tested Alpine Go package
omitted `_test.go` files, so the tests came from the matching source release.

| Suite | VM | Mac guest at `7dc1a5e` | Mac guest at `b41165a` |
| --- | --- | --- | --- |
| CPython, 93 files, 10,992 tests | 90 OK, 3 skipped (2 Windows, 1 needs the network resource), 1 min 46 s | 34 files fail, 28 min | 31 of the 34 still fail; 541 failing test cases (4,616 run in those files) |
| Go std, 19 packages | all ok, 30 s | — | 15 ok; `os`, `os/signal`, `syscall`, `net` fail (2 min 53 s) |

Fixed before `b41165a` (each with a VM-checked test): `statx` (`7dc1a5e`),
`sendmsg` (`86457b9`), `SO_DOMAIN`/`SO_PROTOCOL`/`SO_REUSEPORT` (`4ebf2fd`),
`ENOTTY` for unknown ioctls and `EOPNOTSUPP` for `FICLONE` (`eb2cd69`, Python's
`Path.copy`), and `msync` (`b41165a`, Python's `mmap.flush`).

### Fixes and targeted reruns after `b41165a`

The full 93-file CPython and 19-package Go sweep from 2026-11-28 has not been
rerun as one pass. Later fixtures and targeted suites provide the evidence
below; the old totals are not current failure counts.

| Former failure at `b41165a` | Commit | Verified result |
| --- | --- | --- |
| Named and abstract `AF_UNIX` sockets (154 CPython cases; Go `net` unix/unixpacket, `os` `sendfile` to unix) | `b4087ca` | `tests/unix-socket.c`; CPython `test_socket` failures fell from 133 to 73, `test_asyncio.test_unix_events` passed; `sendfile` to `AF_UNIX` supported (`kernel/src/syscall/transfer.rs`) |
| `SCM_RIGHTS` descriptor passing (31 of the 36 CPython ancillary-data cases; Go `syscall` `PassFD`) and `SO_PASSCRED` get/set | `b4087ca`, `6ff4395` | `tests/unix-rights.c`; all 31 CPython `test_socket` `SCM_RIGHTS` failures pass; Python `send_fds` and Go `UnixRights` work |
| Process pools dying and leaking `sem_open` semaphores (136 + 74 + 28 CPython cases) | `091b588` | `tests/futex-shared-file.c`; full CPython `test_multiprocessing_forkserver` passes (445 run, 59 skipped, matching native) with a 4 GiB pool (1 GiB runs out of pool) |
| `rt_sigtimedwait` ENOSYS (4 CPython cases) and `SI_USER` sender PID in `kill(2)` | `07ca8b8` | `tests/sigtimedwait.c` |
| `statfs` fixed 4 GiB `/` and 0-byte `/tmp` (`shutil.disk_usage('/tmp')`, 1 CPython case) | `d2a03c7` | `tests/statfs-space.c`; StoreFs reports host `statvfs` in 4 KiB blocks, TmpFs reports the guest pool |
| Missing `/proc/mounts` (`df`, `findmnt`, `psutil.disk_partitions()`) | `546ba2d` | `tests/proc-mounts.c`; `/proc/mounts` and `/proc/PID/mounts` list all attached mounts |
| Named FIFO opens returned `ENXIO` and could not carry data (2 CPython cases; Go `os` `FifoEOF`) | `d82b849`, 2026-11-29 (D21) | `tests/fifo.c` covers `TmpFs` and `StoreFs`. CPython `test_eintr` and the FIFO tests in `test_asyncio.test_events` match native in the [targeted reruns](results.md#named-fifos-2026-11-29). The old Go entry comes from the sweep, not a new `FifoEOF` run. |
| CPU time and `pidfd_open` were missing | `3c709ee`, 2026-11-29 (D22) | `tests/cpu-times.c` checks CPU clocks and pidfd readiness. The [targeted CPython reruns](results.md#pipe-copy-cpu-time-and-pidfd_open-2026-11-29) matched native for `test_resource`, `test_time`, and `test_asyncio.test_subprocess`, and for the selected `pidfd`, `times`, and `wait` tests. `clone` with `CLONE_PIDFD` still fails. |

### Remaining limits from the suite sweep

The counts are historical results from `b41165a`, not estimates of how many
tests fail today.

| Cause | CPython | Go | Fix size |
| --- | ---: | --- | --- |
| Ancillary data beyond `SCM_RIGHTS`: `SCM_CREDENTIALS` delivery/validation, RFC 3542 IPv6 cmsgs, `IP_PKTINFO` | ~5 | `syscall` `SCMCredentials` | medium |
| `/dev/ptmx` and ptys (`posix_openpt`, `pty.fork`, termios on a pty) | 3 + termios/tty files | `os/signal` `TerminalSignal` | medium (excluded by the 2026-11-20 decision) |
| `clone` rejects `CLONE_PIDFD` with `EINVAL`. The suite entries predate `pidfd_open` support. | in `subprocess`/`os` | `syscall` `PidFD` | small to medium |
| `ptrace` | remote exec (8) | `syscall` `ExecPtrace` | large; not planned |
| `if_nameindex` (netlink route socket `AF_NETLINK` unsupported; musl returns `ENOBUFS`) | 4 | — | medium |
| `readv` on non-sockets returns after the first non-empty iovec (sockets scatter across iovecs) | 1 | — | small |
| `sethostname` and interrupted unbuffered writes (`EINTR` partial write). The old count also includes `pthread_getcpuclockid`, which D22 addressed with per-thread CPU clock IDs (`3c709ee`). | 4 combined | — | small each |

Targeted tests cover named `AF_UNIX` sockets, `SCM_RIGHTS` descriptor passing,
`sem_open`, `multiprocessing`, `rt_sigtimedwait`, `statfs`, `/proc/mounts`,
named FIFOs, and `pidfd_open`. Remaining limits include unsupported ancillary
data, ptys, netlink route queries, `CLONE_PIDFD`, and `ptrace`.

## Concurrency and duration (run, Mac host)

| Probe | Mac guest | VM | Reading |
| --- | ---: | ---: | --- |
| C, CPU-bound threads with a contended mutex: 1 / 4 / 8 / 64 / 256 threads | 0.279 / 0.077 / 0.047 / 0.057 / 0.085 s | 0.279 / 0.077 / 0.077 / 0.082 / 0.087 s | identical checksums; translated compute runs at native speed here and scales with host cores (the Mac has 10, the VM 4); 256 threads fine |
| Go, 64 goroutines hashing, `GOMAXPROCS` 1 / 4 / 8 | 0.86 / 0.36 / 0.46 s | 0.56 / 0.24 / 0.30 s | 1.5× native, same scaling (measured when `sched_yield` was ENOSYS; `3f6c3c7` made `sched_yield` return 0, with a yield-heavy Go run at 0.391 s vs 0.387 s before) |
| ripgrep over 86 k files, `-j1 / -j2 / -j4 / -j8` | 17.0 / 11.9 / 16.6 / 16.0 s on 2026-11-28; 3.56 / 2.51 / 2.54 / 3.00 s after `b5acba3` on 2026-11-29 (warm host cache) | 8.1 (cold) / 1.5 / 0.37 / 0.29 s; 0.65 / 0.42 / 0.24 / 0.25 s | Two threads were fastest in the newer [Mac run](results.md#parallel-file-reads-store-reads-without-the-kernel-lock-mac-2026-11-29). The baseline measured one-thread reads of 20 k files at 2.1 vs 0.23 s (9×) and `find` at 0.21 vs 0.08 s. |
| `make -j1 / -j4 / -j8`, 64 C files, default FIFO jobserver (2026-11-28) | 57.2 s / **failed** / **failed** | 5.7 / 1.5 / 1.7 s | GNU make 4.4 opened the FIFO for writing after a nonblocking read open. The guest returned `ENXIO` ("init jobserver pipe: Bad file descriptor"). D21 fixed the rendezvous on 2026-11-29 (`d82b849`); the [follow-up](results.md#named-fifos-2026-11-29) built Lua 5.4.7 with `make -j8` and the FIFO jobserver. |
| Same 2026-11-28 build with `--jobserver-style=pipe` | 55.8 / 20.1 / 16.4 s | 5.8 / 1.5 / 1.6 s | The workaround sped up the guest build by 3.4× (native 3.8×). It is no longer required because named FIFOs are now supported. |
| Long-lived server: `python3 -m http.server` in the guest for 15 min, `curl` from the Mac every 2 s for a 100 kB file | 438 requests, 0 failed, mean 6.0 ms, max 10.7 ms; `pilinux` host RSS 87 MB at the start, 33 MB at the end | — | no growth and no slowdown over 15 min |

Where a compile goes (10 × `gcc -O2 -c`, `PL_WALL_PROFILE`, 9.1 s): translated
code 7.76 s (85%), translation 0.90 s, dispatcher 0.26 s, store I/O 0.07 s,
`execve` under the kernel lock 46 ms for 20 execs. Translated code itself takes about 8× as long as native `cc1`.
Process creation and the loader account for little of the time on
the Mac.

The CPU-bound thread and goroutine probes scaled similarly to their native
references. In the newer ripgrep test, other file syscalls still took the
kernel lock even though store reads no longer did. The old GNU make failures
predate the FIFO fix; the Lua build used the default jobserver without the
pipe workaround.

## Network (run, Mac host)

| Probe | Mac guest | VM | Reading |
| --- | ---: | ---: | --- |
| 1 GB HTTPS download (OVH) | 7.2 MB/s, 148 s | 7.7 MB/s, 139 s | network-bound; same as native |
| 100 MB HTTPS + wget + `https://www.google.com` status | ok, same checksum | ok | ([Workloads](#workloads-run)) |
| DNS over UDP and TCP (`dig`) | ok after `c8aed06` and `86457b9`; before: `invalid protocol` (UDP) | ok | BIND sets `IP_MTU_DISCOVER`/`IP_RECVERR` and sends with `sendmsg`; both were refused |
| UDP and TCP on `127.0.0.1` and `::1` | ok | ok | |
| UDP `sendmsg` (Python), Node `dgram` | ok after `86457b9`; before: ENOSYS, Node's send never completed | ok | libuv sends every datagram with `sendmsg` |
| Listen in the guest, reach from the host (`python3 -m http.server` on `127.0.0.1:8766`, `curl` on the Mac) | ok, 5 ms | — | guest internet sockets are host sockets |
| 200 / 1,000 concurrent connections to an asyncio server in the guest | 128 ok, rest `ECONNRESET` | all ok, 0.55 / 0.67 s | The guest passes the backlog to the host's `listen`. The Mac in this test had `kern.ipc.somaxconn` set to 128. This was a host-specific comparison, not a guest connection limit. |
| IPv6 to the internet | no result | no result | The test network had no IPv6 route; both probes failed for that reason. |
| QUIC / HTTP/3 | not tested | not tested | The Alpine curl build used for the probe did not support HTTP/3. |

The tested TCP, UDP, TLS, and DNS workloads work. Guest download throughput
was close to the VM's in these runs. Named and abstract `AF_UNIX` sockets
(`b4087ca`) and `SCM_RIGHTS` descriptor passing (`6ff4395`) also work. The
guest still lacks other ancillary data (`SCM_CREDENTIALS`, `IP_PKTINFO`,
and RFC 3542 IPv6 control messages) and netlink route sockets (`if_nameindex`).

## Storage (run, Mac host)

| Probe | Mac guest | VM | Reading |
| --- | ---: | ---: | --- |
| Store size vs guest content | 1,620,876 KiB on the host for 1,570,032 KiB and 24,213 files in the guest | — | +3%: one host object per guest file plus 13 MB of metadata (journal and snapshot) |
| 100 k files of 100 B: create / `find` / `du` / `rm -r` | 19.1 / 0.06 / 0.1 / 5.4 s | 2.6 / 0.03 / 0.12 / 0.62 s | works; create 7×, remove 9×. Each guest file is a host file (APFS rounds to 4 KiB), so 500 k small files cost about 2 GB of Mac disk; not run at 500 k for that reason |
| `du` of those files | 50,404 KiB | 402,004 KiB | the store reports blocks from bytes (`size.div_ceil(512)`), not 4 KiB allocations |
| 1 GiB file: write (`dd` + `sync`) / read + sha256 | 2.15 / 1.01 s | 1.01 / 0.59 s | same hash; 508 MB/s writes |
| 4 GiB sparse file (`truncate`), 1 MiB written at 3.9 GiB | size right; `du` says 4 GiB before and after | `du` 0, then 1 MiB | holes are not reported (`st_blocks` follows the size); free Mac disk did not drop by 4 GiB, so the host object stays sparse |
| `fsync` after each 4 KiB write | 120/s | 2,856/s | The store flushes on the Mac (`F_FULLFSYNC`; the host alone did 263/s). The VM probe did not establish the same durability through its virtio disk. |
| SQLite, 2,000 autocommit inserts, `synchronous=full`, rollback journal | 31/s (63.7 s) | 1,300/s | fsync-bound as above: about 4 durable flushes per commit |
| Crash: `kill -9` of `pilinux` during SQLite commits and file rewrites, then `pilinux fsck` and reopen | fsck `journal_tail=0 garbage=0 torn=0 missing=0`; SQLite `integrity_check` ok, 242 rows (all committed ones); the 50 rewritten files readable | — | durable and consistent on the Mac |

The store passed the process-kill recovery, large-file, and many-file probes.
On this Mac, the write-and-flush probe measured about 120 `fsync` calls per
second and the SQLite probe measured about 30 commits per second. Each guest
file uses a host object. The small-file probe found both disk space overhead
and slower creation and removal; it did not run at 500 k files.

## Instruction coverage (run)

`scripts/boundary-census.py` ran `pilinux census --unknown-words` over every
ELF file in the VM container after all the workload probes' packages were
installed (1,410 files, 1.14 GB: the 20 common packages, Python data stack,
poppler, ImageMagick, ffmpeg and its codecs, Node, build-base, Chromium) and
classed each undecoded word with `llvm-objdump` (the NDK's LLVM, as a yes/no
oracle): first as Armv8.0-A + LSE for `cortex-a53` (the advertised baseline),
then with every optional extension enabled.

1,366 of 1,410 files decode completely. The other 44:

| Class | Words | Files | Where | Run-time behavior and observations |
| --- | ---: | ---: | --- | --- |
| `HLT #0` (Chromium's crash trap) | 233,405 | 1 | chromium | only on a crash; Linux also delivers `SIGILL` for `HLT` at EL0 |
| Other baseline rejected by design (`MRS`/`MSR` of system registers, constrained-unpredictable exclusives, `SMSTART`/`SMSTOP` aliases) | 887 + 165 | 28 | chrome_crashpad_handler, libatomic, libgcc_s, gcc | not reached in any probe |
| SVE / SVE2 (including `movprfx`, `incb`, predicated `ldr`/`str`) | 31,757 | 83 | libaom, chromium, SVT-AV1, libyuv, dav1d, x265 | not advertised (`AT_HWCAP`), so dispatchers do not select them |
| Dot product | 26,294 | 11 | x265, chromium, libaom, SVT-AV1, libvpx | not advertised |
| I8MM | 12,006 | 9 | x265, libaom, chromium, SVT-AV1, libavcodec | not advertised |
| Data or unallocated in `.text` (`cccccccc` padding, jump tables) | 25,294 | 12 | chromium, node, rav1e | never executed |
| SM3/SM4, SHA3 | 606 + 531 | 5 | libcrypto, libdeflate, yq | not advertised; OpenSSL probes them |
| SME | 327 | 21 | libgcc_s (`__arm_sme_state`), gcc | not advertised |
| RDM, RCPC, FCMA, MTE, PAuth | 49 | 5 | glycin, gnutls, chromium | not advertised |

Across the [workload probes](#workloads-run), only `pip` raised `SIGILL`, six
times during feature checks in the `cryptography` wheel (SM4, SHA3, SVE,
`MRS RNDR`). Each hit its instruction once, and the program caught all six. No probe died
on an instruction. The codecs with the most SVE, dot product, and I8MM code
(x265, libaom, SVT-AV1) select their routines from `AT_HWCAP`. The ffmpeg x264
encode completed. A program built with `-march=armv8.2-a+dotprod` or `+sve`
can receive `SIGILL` if it executes an unsupported instruction without a
feature check. No such program was found in the tested Alpine packages
(**assumed** for the rest of Alpine, which builds for `armv8-a`).

None of these workloads failed because of instruction coverage. The static
census still found the baseline encodings the translator rejects by design,
as well as unadvertised extensions. Codecs such as x265 and AV1 can fall
back to NEON. If a program executes an unsupported instruction instead,
pi-linux delivers `SIGILL`.

## Current loader limit

### Program loading reads the whole executable

`Vfs::read_elf` and `FileSource::read_all` (`kernel/src/fs/mod.rs`,
`kernel/src/mm/file.rs`) copy the entire executable ELF, and its interpreter
if present, into host memory. The loader checks the 128 MiB cap separately
for each file and returns `EOVERFLOW` above it. The copy supplies the ELF and
program headers, `PT_INTERP`, and each segment's partial last page. The
loader maps whole pages from each `FileSource`.

Mac measurements recorded on 2026-11-28 (**run**):

- Chromium 158's `chromium` is 265 MiB: `execve` fails `EOVERFLOW` ("Value too
  large for data type").
- `node` (49 MB): ten `node -e 0` take 1.43 s; the ten `execve`s read 52 ms
  from the store and hold the kernel lock 62 ms in all, so about 5 ms of copy
  per start on the Mac (host page cache warm). One `node -e 0` peaks at
  199 MB host RSS, of which the transient copy is 49 MB.
- `gcc -c` (`cc1`, 37 MB): 20 `execve`s held the kernel lock 46 ms of a 9.1 s run.

The copy took little time in these Mac measurements. The cap can block large
executables such as Chromium, Electron-sized binaries, or statically linked
LLVM tools. It does not apply to ordinary file `mmap`. Alpine's 168 MiB
`libLLVM.so` should avoid the loader cap when ld-musl maps it as a shared
library (**assumed** for that library, not separately tested). Each concurrent
`execve` also allocates a temporary host buffer the size of the program.
Four parallel `cc1` starts would use about 150 MB outside the guest pool,
which on a phone counts toward process memory for Android's LMK.

The proposed loader would read only the first page plus the program-header table and
`PT_INTERP` (bounded by `PATH_MAX`), read each segment's partial tail page with
`FileSource::read_at`, and drop `read_all` from `execve`. The change has not been built. Because it touches
the `execve` path, per [AGENTS.md](../AGENTS.md) it needs counted and sampled
runs before and after (`PL_WALL_PROFILE` on cold `go build` at 889 MiB and on a
`node`-heavy run), plus S24 store-read measurements.
