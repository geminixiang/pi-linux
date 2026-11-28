# Capability boundary

Where pi-linux stops: for each dimension, the last thing that works, the first
thing that does not, and why, measured against the same Alpine v3.24 binaries
natively in the Linux aarch64 VM on the Mac (`alpine:3.24`, colima, 4 CPUs).
Brief of 2026-11-28 ("dig out the capability boundaries").

Marks: **run** (measured here, evidence named), **read** (from an earlier
measured document), **assumed** (not measured; says why).

Setup: Mac guest runner from origin/main (7dc1a5e, then 4a974fe for the apk
rows), one pilinux instance per probe, pool 889 MiB (the S24's MemTotal / 8).
Probes in `/tmp/bnd/probes` are the same shell files on both sides; evidence in
`/tmp/bnd/log/{mac,vm}` (not in the repository). Mac numbers are not phone
numbers (AGENTS.md); the S24 rows come later.

## 2. Workloads a phone Bot would run (run)

| Probe | Mac guest | VM | Result in the guest | Ratio |
| --- | ---: | ---: | --- | ---: |
| `apk add` 20 common packages (bash, coreutils, git, jq, yq, ripgrep, fd, vim, tmux, htop, …) | 9.7 s | 6.7 s | installed; exit 1 from the store error below (apk del, then add; after 4a974fe) | 1.4× |
| `apk add` ImageMagick, ffmpeg, poppler, matplotlib, pandas | 14.2 s | 10.0 s | same | 1.4× |
| Python data: numpy 1000² matmul, pandas groupby 1 M rows, matplotlib PNG | 3.4 s | 0.58 s | ok, numbers identical | 5.8× |
| SQLite 100 MB (1 M rows, index, query, integrity check), rollback journal | 24.1 s | 2.5 s | ok, identical | 9.6× |
| SQLite WAL in the store (`/srv`) | fails | ok | `disk I/O error`: see below | — |
| PDF: 50-page PDF, `pdftotext`, `pdfinfo`, `pdftoppm` | 26.0 s | 3.5 s | ok, identical | 7.5× |
| ImageMagick: 4000×3000 plasma, resize to JPEG and WebP | 12.6 s | 2.2 s | ok, identical bytes; CPU time printed as garbage (`times` ENOSYS) | 5.7× |
| ffmpeg: 30 s 720p x264+AAC, 360p transcode, GIF | 11.8 s | 2.5 s | ok, identical sizes | 4.7× |
| jq on 45 MB JSON (filter, sum) | ok | ok | identical | — |
| yq on the same 45 MB JSON | killed | 2.6 s | pool OOM at 889 MiB: yq itself needs 2.6 GB RSS natively | — |
| `git clone --depth 1` Linux v6.12 (86,680 files) | 160 s | 89 s | ok, same commit and count; `du` 1,721 vs 1,897 MB (store block accounting) | 1.8× |
| ripgrep + fd over that tree | 31.7 s | 0.65 s | ok, identical counts | **49×** |
| curl 100 MB over TLS, wget 10 MB, https status | 18.5 s | 17.7 s | ok, same checksum, 6.2 vs 6.4 MB/s | 1.0× |
| pip install orjson, pydantic, cryptography (musl wheels) in a venv | 20.2 s | 6.4 s | ok, identical | 3.1× |
| npm install better-sqlite3 + sharp (prebuilt musl addons) | 10.4 s | 4.2 s | ok, identical | 2.5× |
| tmux new-session | fails | ok | `Address family not supported`: no named Unix sockets | — |
| Chromium 158 headless (`--dump-dom`, screenshot) | fails | ok (90 s incl. apk) | see below | — |

### Breaks found, with cause

- **coreutils `ls` (and anything using `statx`) failed on every file** before 7dc1a5e: `statx` was ENOSYS and musl's fallback passed `AT_NO_AUTOMOUNT`, which `newfstatat` rejected. Fixed (pi-linux gap).
- **`apk add` took 5.05 s per package on the Mac** (322 s for 20 packages vs 8 s) before 4a974fe: libfetch corks each request and Darwin's `TCP_NOPUSH` held a request on a reused connection about 5 s. Mac host only; Android passes `TCP_CORK` through (the S24's apk step in the tiny-agent run took 104 s, not 455). Fixed (pi-linux gap, Mac host).
- **SQLite in WAL mode on a store file:** `mmap(MAP_SHARED, PROT_WRITE)` of the `-shm` file returns `EINVAL`, by the decision of 2026-11-21 (writable shared file maps only on TmpFs). WAL works in `/tmp`, and with `PRAGMA locking_mode=EXCLUSIVE` (no shared map) in the store. (Decided boundary.)
- **Named Unix-domain sockets do not exist:** `socket(AF_UNIX)` for `bind`/`connect` fails `EAFNOSUPPORT`; only `socketpair` works, and `setsockopt` on it is `ENOPROTOOPT`. tmux, ssh-agent, D-Bus, local Postgres/MySQL/Redis sockets, Chromium's crash handler. (pi-linux gap; large.) **Since 2026-11-28 (U1):** stream, datagram and seqpacket sockets by path, abstract and autobound name work, with listen/accept/connect, names, `SO_PEERCRED` and readiness on listeners (`tests/unix-socket.c`); redis over a Unix socket, ssh-agent, asyncio Unix servers and Go's `net` unix types run. **Since U2:** `SCM_RIGHTS` passes descriptors (with `MSG_CTRUNC` and `MSG_CMSG_CLOEXEC`; `tests/unix-rights.c`); Python's `send_fds`, its forkserver and Go's `UnixRights` work. `multiprocessing.Pool` (even with one worker) and `ProcessPoolExecutor` with more than one worker still hang: their semaphores (`sem_open`, a shared `/dev/shm` mapping) never wake a waiter in another process, because futex words in shared file mappings keep a per-process key (page-cache.md §4).
- **`sendmsg` is ENOSYS on every socket** (nr 211); no `SCM_RIGHTS` (recvmsg delivers no ancillary data). libuv sends UDP with it, Go's `WriteMsgUDP`, fd passing. (pi-linux gap.)
- **Chromium**, the expected edge, in order: the 265 MiB executable exceeds the loader's 128 MiB whole-file read (`EOVERFLOW`, `mm/file.rs` `read_all`); with that raised in a throwaway build, crashpad's `setsockopt` on a Unix socket fails and Chromium traps; with that accepted too, `prctl(PR_SET_NO_NEW_PRIVS)` is ENOSYS and the zygote cannot talk to the browser (`sendmsg` ENOSYS). Throwaway builds only; nothing committed.
- **A set-uid file left the store's package database with an error** before the `fchmodat2` commit: installing Chromium, `sudo` or `shadow` logged `failed to preserve …: permission`, after which `apk fix` showed errors and every later `apk add` in that store exited 1 even when it installed what was asked (`apk add -q … && …` chains stop). Cause: musl's `fchmodat` with flags tries `fchmodat2` (ENOSYS here) and falls back through `/proc/self/fd/N`, which `fchmodat` cannot resolve. Fixed (pi-linux gap); `apk fix` clears an affected store. The `/proc/self/fd` path in `chmod`-family calls is still unresolved.
- **ripgrep is 49× native** (the largest ratio): many threads that yield (2,184 `sched_yield`, ENOSYS) over 86 k files. Not yet split into store reads vs translation vs lock; a target for the concurrency dimension.

### Unimplemented calls these workloads made (fallbacks worked)

`pwritev`/`pwritev2` (70/287: SQLite, npm), `sched_yield` (124: ripgrep, yq), `times` (153: ImageMagick prints garbage CPU), `getrusage` (165), `mincore` (232), `mbind`/`get_mempolicy` (235/236), `fadvise64` (223), `capget` (90), `io_uring_setup` (425, libuv), `pidfd_open` (434), `timer_create` (107), `prctl` beyond PR_GET/SET_NAME (`timeout` warns "disabling core dumps failed").

## 3. Syscall and kernel coverage (run)

Two standard-library test suites, the same commands on both sides
(`/tmp/bnd/suites*`): CPython 3.14.10's `python3 -m test -j4` over 93 test
files chosen for the kernel surface (os, posix, shutil, tempfile, fcntl,
select, selectors, poll, epoll, socket, socketserver, subprocess, signal,
threading, time, mmap, pty, termios, resource, pathlib, io, asyncio,
concurrent.futures, sqlite3, zipfile, tarfile, logging, multiprocessing_fork,
eintr, faulthandler, sys, …), and Go 1.26.11's `go test -short` over 19
packages (os, os/exec, os/signal, os/user, syscall, net, time, io, io/fs,
path/filepath, internal/poll, internal/syscall/unix, sync, runtime/debug,
context, bufio, archive/tar, compress/gzip, crypto/tls; Alpine's go has no
`_test.go`, so they come from the matching source release).

| Suite | VM | Mac guest at 7dc1a5e | Mac guest at b41165a |
| --- | --- | --- | --- |
| CPython, 93 files, 10,992 tests | 90 OK, 3 skipped (2 Windows, 1 needs the network resource), 1 min 46 s | 34 files fail, 28 min | 31 of the 34 still fail; 541 failing test cases (4,616 run in those files) |
| Go std, 19 packages | all ok, 30 s | — | 15 ok; os, os/signal, syscall, net fail (2 min 53 s) |

Fixed along the way, each its own commit with a VM-checked test: `sendmsg`
(86457b9), `SO_DOMAIN`/`SO_PROTOCOL`/`SO_REUSEPORT` (4ebf2fd), `ENOTTY` for
unknown ioctls and `EOPNOTSUPP` for `FICLONE` (Python's `Path.copy`, eb2cd69),
`msync` (Python's `mmap.flush`, b41165a); also `statx` (7dc1a5e).

What still fails, by cause (CPython cases / Go tests):

| Cause | CPython | Go | Fix size |
| --- | ---: | --- | --- |
| Named and abstract Unix sockets (`socket(AF_UNIX)` + bind/connect): multiprocessing queues, managers and the forkserver, logging's syslog/socket handlers, asyncio Unix servers | 154 | net (unix, unixpacket), os `sendfile` to unix | large |
| Process pools whose workers die on the above (EOFError), leaving semaphores behind until musl's 256 per process are used up (EMFILE) and cleanup finds them gone (ENOENT) | 136 + 74 + 28 | — | follows the row above |
| Ancillary data and fd passing (`SCM_RIGHTS`, `SCM_CREDENTIALS`, `SO_PASSCRED`, RFC 3542 IPv6 cmsgs) | 36 | syscall PassFD, SCMCredentials | medium (on top of Unix sockets) |
| Named FIFOs: no open rendezvous or data (`ENXIO`) | 2 | os FifoEOF | medium |
| `/dev/ptmx` and ptys (`posix_openpt`, `pty.fork`, termios on a pty) | 3 + termios/tty files | os/signal TerminalSignal | medium (excluded by the 2026-11-20 decision) |
| `pidfd` (`clone` with `CLONE_PIDFD` is `EINVAL`, `pidfd_open` ENOSYS) | in subprocess/os | syscall PidFD | small to medium |
| `ptrace` | remote exec (8) | syscall ExecPtrace | large; not planned |
| `rt_sigtimedwait` ENOSYS | 4 | — | small |
| `if_nameindex` (netlink route socket, `ENOBUFS`) | 4 | — | medium |
| `readv` returns after the first non-empty iovec (documented subset) | 1 | — | small |
| `statfs`: `/` always reports 4 GiB total and 4 GiB free whatever the store holds or the host has left; `/tmp` reports 0 total (so `shutil.disk_usage('/tmp')` is 0 free); no `/proc/mounts` (`df` warns) | 1 | — | small: the host's `statvfs` of the store directory, the pool for TmpFs, a synthetic `/proc/mounts` |
| `sethostname`, `pthread_getcpuclockid`, interrupted unbuffered write (`EINTR` partial write) | 4 | — | small each |

**Boundary:** the Python and Go standard libraries work except where they
reach for local IPC (Unix sockets, fd passing, FIFOs, ptys) and process
introspection (pidfd, ptrace); everything else in these 112 modules passed or
was fixed here.

## 4. Concurrency and duration (Mac part run; S24 part to come)

| Probe | Mac guest | VM | Reading |
| --- | ---: | ---: | --- |
| C, CPU-bound threads with a contended mutex: 1 / 4 / 8 / 64 / 256 threads | 0.279 / 0.077 / 0.047 / 0.057 / 0.085 s | 0.279 / 0.077 / 0.077 / 0.082 / 0.087 s | identical checksums; translated compute runs at native speed here and scales with host cores (the Mac has 10, the VM 4); 256 threads fine |
| Go, 64 goroutines hashing, GOMAXPROCS 1 / 4 / 8 | 0.86 / 0.36 / 0.46 s | 0.56 / 0.24 / 0.30 s | 1.5× native, same scaling; 8,652 `sched_yield` ENOSYS ignored by the runtime |
| ripgrep over 86 k files, `-j1 / -j2 / -j4 / -j8` | 17.0 / 11.9 / 16.6 / 16.0 s | 8.1 (cold) / 1.5 / 0.37 / 0.29 s | **parallel file reads do not scale** past two threads; one-thread reads of 20 k files 2.1 vs 0.23 s (9×); `find` 0.21 vs 0.08 s |
| `make -j1 / -j4 / -j8`, 64 C files, default (FIFO) jobserver | 57.2 s / **fails** / **fails** | 5.7 / 1.5 / 1.7 s | GNU make 4.4 opens its jobserver FIFO for writing after a nonblocking read open; pi-linux has no named-FIFO rendezvous and returns `ENXIO` ("init jobserver pipe: Bad file descriptor") |
| same with `--jobserver-style=pipe` | 55.8 / 20.1 / 16.4 s | 5.8 / 1.5 / 1.6 s | works; 3.4× from parallelism (native 3.8×) |
| Long-lived server: `python3 -m http.server` in the guest for 15 min, `curl` from the Mac every 2 s for a 100 kB file | 438 requests, 0 failed, mean 6.0 ms, max 10.7 ms; `pilinux` host RSS 87 MB at the start, 33 MB at the end | — | no growth and no slowdown over 15 min |

Where a compile goes (10 × `gcc -O2 -c`, `PL_WALL_PROFILE`, 9.1 s): translated
code 7.76 s (85%), translation 0.90 s, dispatcher 0.26 s, store I/O 0.07 s,
`execve` under the kernel lock 46 ms for 20 execs. So `cc1` is about 8× native
in translated code itself; process creation and the loader are not the cost on
the Mac.

**Boundary:** CPU-bound threads and goroutines scale like native; file-heavy
parallel work (search, indexing) is capped near one thread's throughput, and
make's default parallel mode fails outright.

## 5. Network (Mac part run; adb forward and the S24 backlog to come)

| Probe | Mac guest | VM | Reading |
| --- | --- | --- | --- |
| 1 GB HTTPS download (OVH) | 7.2 MB/s, 148 s | 7.7 MB/s, 139 s | network-bound; same as native |
| 100 MB HTTPS + wget + `https://www.google.com` status | ok, same checksum | ok | (dimension 2) |
| DNS over UDP and TCP (`dig`) | ok after c8aed06 and 86457b9; before: `invalid protocol` (UDP) | ok | BIND sets `IP_MTU_DISCOVER`/`IP_RECVERR` and sends with `sendmsg`; both were refused |
| UDP and TCP on 127.0.0.1 and ::1 | ok | ok | |
| UDP `sendmsg` (Python), Node `dgram` | ok after 86457b9; before: ENOSYS, Node's send never completed | ok | libuv sends every datagram with `sendmsg` |
| Listen in the guest, reach from the Mac (`python3 -m http.server` on 127.0.0.1:8766, `curl` on the host) | ok, 5 ms | — | guest sockets are host sockets; on the phone this is the adb-forward row (to come) |
| 200 / 1,000 concurrent connections to an asyncio server in the guest | 128 ok, rest `ECONNRESET` | all ok, 0.55 / 0.67 s | the listen backlog reaches macOS, whose `kern.ipc.somaxconn` is 128 and which resets the excess; Linux queues SYNs instead. Mac host limit; the S24 row will say if Android differs |
| IPv6 to the internet | not testable | not testable | this network has no IPv6 route (the VM fails the same way) |
| QUIC / HTTP/3 | not testable | not testable | Alpine's curl is built without HTTP/3 |

**Boundary:** after the two fixes, everything a Bot does on the network that
was tested works at native throughput; the open edges are named Unix sockets
(dimension 2), fd passing (`SCM_RIGHTS`, both directions), and on the Mac host
the 128-connection backlog.

## 6. Storage (Mac part run; the S24 crash and fsync rows to come)

| Probe | Mac guest | VM | Reading |
| --- | ---: | ---: | --- |
| Store size vs guest content | 1,620,876 KiB on the host for 1,570,032 KiB and 24,213 files in the guest | — | +3%: one host object per guest file plus 13 MB of metadata (journal and snapshot) |
| 100 k files of 100 B: create / `find` / `du` / `rm -r` | 19.1 / 0.06 / 0.1 / 5.4 s | 2.6 / 0.03 / 0.12 / 0.62 s | works; create 7×, remove 9×. Each guest file is a host file (APFS rounds to 4 KiB), so 500 k small files cost about 2 GB of Mac disk; not run at 500 k for that reason |
| `du` of those files | 50,404 KiB | 402,004 KiB | the store reports blocks from bytes, not 4 KiB allocations |
| 1 GiB file: write (`dd` + `sync`) / read + sha256 | 2.15 / 1.01 s | 1.01 / 0.59 s | same hash; 508 MB/s writes |
| 4 GiB sparse file (`truncate`), 1 MiB written at 3.9 GiB | size right; `du` says 4 GiB before and after | `du` 0, then 1 MiB | holes are not reported (`st_blocks` follows the size); free Mac disk did not drop by 4 GiB, so the host object stays sparse |
| `fsync` after each 4 KiB write | 120/s | 2,856/s | the store flushes for real (`F_FULLFSYNC`, the Mac host itself does 263/s); the VM's virtio disk does not reach the Mac disk, so it is not a durable baseline |
| SQLite, 2,000 autocommit inserts, `synchronous=full`, rollback journal | 31/s (63.7 s) | 1,300/s | fsync-bound as above: about 4 durable flushes per commit |
| Crash: `kill -9` of `pilinux` during SQLite commits and file rewrites, then `pilinux fsck` and reopen | fsck `journal_tail=0 garbage=0 torn=0 missing=0`; SQLite `integrity_check` ok, 242 rows (all committed ones); the 50 rewritten files readable | — | durable and consistent on the Mac; the S24 `:linux` kill is to come |

**Boundary:** correctness holds (crash, big and many files); the costs are a
durable `fsync` at about 120/s on the Mac (an fsync-per-commit database
manages about 30 commits/s) and one host file per guest file, which makes
hundreds of thousands of tiny files expensive in disk, not in time.

## 7. Instruction coverage (run)

`scripts/boundary-census.py` ran `pilinux census --unknown-words` over every
ELF file in the VM container after all the probes' packages were installed
(1,410 files, 1.14 GB: the 20 common packages, Python data stack, poppler,
ImageMagick, ffmpeg and its codecs, Node, build-base, Chromium) and classed each
undecoded word with llvm-objdump (the NDK's LLVM, as a yes/no oracle): first as
Armv8.0-A + LSE for cortex-a53 (the advertised baseline), then with every
optional extension enabled. Evidence: `/tmp/bnd/log/census.json`.

1,366 of 1,410 files decode completely. The other 44:

| Class | Words | Files | Where | At run time on the S24 |
| --- | ---: | ---: | --- | --- |
| `HLT #0` (Chromium's crash trap) | 233,405 | 1 | chromium | only on a crash; Linux also delivers SIGILL for HLT at EL0 |
| Other baseline rejected by design (MRS/MSR of system registers, constrained-unpredictable exclusives, SMSTART/SMSTOP aliases) | 887 + 165 | 28 | chrome_crashpad_handler, libatomic, libgcc_s, gcc | not reached in any probe |
| SVE / SVE2 (incl. `movprfx`, `incb`, predicated `ldr`/`str`) | 31,757 | 83 | libaom, chromium, SVT-AV1, libyuv, dav1d, x265 | not advertised (HWCAP), so dispatchers do not select them |
| Dot product | 26,294 | 11 | x265, chromium, libaom, SVT-AV1, libvpx | not advertised |
| I8MM | 12,006 | 9 | x265, libaom, chromium, SVT-AV1, libavcodec | not advertised |
| Data or unallocated in `.text` (`cccccccc` padding, jump tables) | 25,294 | 12 | chromium, node, rav1e | never executed |
| SM3/SM4, SHA3 | 606 + 531 | 5 | libcrypto, libdeflate, yq | not advertised; OpenSSL probes them |
| SME | 327 | 21 | libgcc_s (`__arm_sme_state`), gcc | not advertised |
| RDM, RCPC, FCMA, MTE, PAuth | 49 | 5 | glycin, gnutls, chromium | not advertised |

**Run-time hits in every probe of dimension 2:** six `SIGILL`s, all in the pip
probe (the `cryptography` wheel's feature probe: SM4, SHA3, SVE, `MRS RNDR`),
each once and caught by the program's handler. No probe died on an instruction.
The codecs with the most SVE/dot-product/I8MM code (x265, libaom, SVT-AV1) select
their kernels from HWCAP; ffmpeg's x264 encode ran clean. A program built with
`-march=armv8.2-a+dotprod` or `+sve` *without* a runtime check would die; none
was found among Alpine's packages here (assumed for the rest of Alpine: Alpine
builds for `armv8-a`).

**Boundary:** the advertised baseline is fully decoded for everything installed
here; the edge is the unadvertised extensions, which cost codec speed (x265,
AV1 encoders fall back to NEON), not correctness.

## Written up, not built

### Program loading reads the whole executable

`Vfs::read_elf` and `FileSource::read_all` (`kernel/src/fs/mod.rs`,
`kernel/src/mm/file.rs`) copy the entire ELF file into a host `Vec` on every
`execve`, capped at 128 MiB (`EOVERFLOW` above it). The loader then uses the
copy only for the ELF and program headers, `PT_INTERP`, and the partial last
page of each segment; whole pages are already mapped from the file through
`FileSource`.

Measured (Mac, run):

- Chromium 158's `chromium` is 265 MiB: `execve` fails `EOVERFLOW` ("Value too
  large for data type"); with the cap raised to 1 GiB in a throwaway build it
  starts and reaches the next gaps (dimension 2).
- `node` (49 MB): ten `node -e 0` take 1.43 s; the ten `execve`s read 52 ms
  from the store and hold the kernel lock 62 ms in all, so about 5 ms of copy
  per start on the Mac (host page cache warm). One `node -e 0` peaks at
  199 MB host RSS, of which the transient copy is 49 MB.
- `gcc -c` (cc1, 37 MB): 20 `execve`s held the kernel lock 46 ms of a 9.1 s run.

So on the Mac the copy costs little time; what it costs is the 128 MiB edge
(Chromium, Electron-sized binaries, statically linked LLVM tools: Alpine's
`libLLVM.so` is 168 MiB but a shared library, which ld-musl maps with `mmap`, assumed not to meet the
cap) and a transient host allocation the size of the program per concurrent
`execve` (four parallel `cc1` starts: about 150 MB outside the guest pool,
which on the phone counts against the LMK, not against the pool).

Change (not built): read only the first page plus the program-header table and
`PT_INTERP` (bounded by `PATH_MAX`), read each segment's partial tail page with
`FileSource::read_at`, drop `read_all` from `execve`. It touches the `execve`
path, so per AGENTS.md it needs counted and sampled runs before and after
(`PL_WALL_PROFILE` on cold `go build` at 889 MiB and on a `node`-heavy run),
and the S24's store reads are the number that decides whether it is also a
speed-up there (estimate: small on the Mac, unknown on the phone).

