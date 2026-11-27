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
- **Named Unix-domain sockets do not exist:** `socket(AF_UNIX)` for `bind`/`connect` fails `EAFNOSUPPORT`; only `socketpair` works, and `setsockopt` on it is `ENOPROTOOPT`. tmux, ssh-agent, D-Bus, local Postgres/MySQL/Redis sockets, Chromium's crash handler. (pi-linux gap; large.)
- **`sendmsg` is ENOSYS on every socket** (nr 211); no `SCM_RIGHTS` (recvmsg delivers no ancillary data). libuv sends UDP with it, Go's `WriteMsgUDP`, fd passing. (pi-linux gap.)
- **Chromium**, the expected edge, in order: the 265 MiB executable exceeds the loader's 128 MiB whole-file read (`EOVERFLOW`, `mm/file.rs` `read_all`); with that raised in a throwaway build, crashpad's `setsockopt` on a Unix socket fails and Chromium traps; with that accepted too, `prctl(PR_SET_NO_NEW_PRIVS)` is ENOSYS and the zygote cannot talk to the browser (`sendmsg` ENOSYS). Throwaway builds only; nothing committed.
- **A setuid file left the store's package database with an error:** installing Chromium logs `failed to preserve usr/lib/chromium/chrome-sandbox: permission`, after which `apk fix` shows "1 error" and every later `apk add` in that store exits 1 even when it installs what was asked (`apk add -q … && …` chains stop). One package spoils the store for scripted installs. (pi-linux gap: setuid bits are refused.)
- **ripgrep is 49× native** (the largest ratio): many threads that yield (2,184 `sched_yield`, ENOSYS) over 86 k files. Not yet split into store reads vs translation vs lock; a target for the concurrency dimension.

### Unimplemented calls these workloads made (fallbacks worked)

`pwritev`/`pwritev2` (70/287: SQLite, npm), `sched_yield` (124: ripgrep, yq), `times` (153: ImageMagick prints garbage CPU), `getrusage` (165), `mincore` (232), `mbind`/`get_mempolicy` (235/236), `fadvise64` (223), `capget` (90), `io_uring_setup` (425, libuv), `pidfd_open` (434), `timer_create` (107), `prctl` beyond PR_GET/SET_NAME (`timeout` warns "disabling core dumps failed").
