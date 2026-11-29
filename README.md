# pi-linux

Run unmodified Alpine Linux (`aarch64`) programs inside an Android app's own
process — no root, no `proot`, and no VM.

pi-linux combines three pieces into a single embeddable library:

- **Same-ISA binary translator (`xlat/`, C11 + AArch64 assembly):** decodes
  Armv8.0-A + LSE instructions on the fly and rewrites memory accesses through
  a 4 KiB software MMU. Guest memory never relies on host `mprotect` or host
  signals, so 4 KiB guest pages work on 16 KiB Android hosts and stay out of
  ART's signal handlers.
- **User-space Linux kernel (`kernel/`, Rust, only dependency `libc`):**
  implements Linux syscalls, processes, threads, signals, futexes, pipes,
  sockets, `epoll`, and virtual filesystems (`/proc`, `/dev`, `/tmp`).
- **Crash-consistent file store (`StoreFs`):** stores guest file contents as
  host files with a journalled metadata table, giving the guest full POSIX
  permissions, ownership, symlinks, hard links, and `ext4 data=ordered`-style
  crash recovery inside a normal app data directory.

## What it can do

Measured against the same Alpine v3.24 binaries natively in a Linux `aarch64`
VM on macOS (889 MiB guest RAM pool; full tables and caveats in
[docs/boundary.md](docs/boundary.md)):

- **Packages, git, and networking:** `apk add` (1.4× VM), `git clone --depth 1`
  of Linux v6.12 (86,680 files, 1.8×), `curl`/`wget` over TLS (1.0×), `pip`
  musl wheels (3.1×), and `npm` prebuilt musl addons (2.5×).
- **Data, media, and CLI tools:** Python with `numpy`/`pandas`/`matplotlib`
  (5.8×), 100 MB SQLite with rollback journal (9.6×), `ffmpeg` 720p x264+AAC
  transcode (4.7×), ImageMagick (5.7×), Poppler PDF tools (7.5×), `jq`, and
  `ripgrep`/`fd`.
- **Concurrency and IPC:** multi-threaded C (tested to 256 threads with
  native CPU-bound scaling), Go goroutines, TCP/UDP/TLS, named and abstract
  `AF_UNIX` sockets, `SCM_RIGHTS` descriptor passing, shared-file futexes
  (`sem_open`, Python `multiprocessing.Pool` and `ProcessPoolExecutor`), and
  crash-tested storage (`kill -9` + `fsck`).
- **Instruction coverage:** 1,366 of 1,410 installed Alpine ELF binaries
  (1.14 GB) decode completely; the remaining words are unadvertised optional
  extensions (SVE, dot-product, I8MM, etc.) that codecs skip via `AT_HWCAP`.
- **Android startup** (Galaxy S24 / SM-S9210, Android 17;
  [docs/embedding.md](docs/embedding.md)): first-run Alpine install in
  0.90–1.32 s (11.4 MB store on disk), cold `:linux` service bind + open +
  ready in 262 ms median, warm open + ready in 75 ms median.

## What it cannot do

See [docs/boundary.md](docs/boundary.md) and
[docs/decisions.md](docs/decisions.md) for details:

- **Not a security sandbox.** Guest memory layout is deterministic (no ASLR);
  isolation comes from the Android app sandbox hosting it.
- **`aarch64` Alpine / musl only.** Baseline is Armv8.0-A + LSE. Binaries
  compiled unconditionally for unadvertised extensions (e.g., SVE or
  dot-product without runtime `AT_HWCAP` checks) trap with `SIGILL`. No glibc
  rootfs.
- **Unimplemented kernel surfaces:** no ptys (`/dev/ptmx`, so `tmux` fails),
  no named-FIFO open rendezvous (`ENXIO`; GNU `make -j` requires
  `--jobserver-style=pipe`), no `ptrace`, no `pidfd`, no `SCM_CREDENTIALS` or
  IPv4/IPv6 ancillary control messages, no netlink route sockets
  (`if_nameindex`), and no xattrs (`EOPNOTSUPP`).
- **Storage and loader limits:** writable `MAP_SHARED` file mappings are
  allowed only on `TmpFs` (`/tmp`, `/dev/shm`, `memfd`), not `StoreFs` (SQLite
  WAL works in `/tmp` or with `PRAGMA locking_mode=EXCLUSIVE` in the store);
  `execve` currently caps single executables at 128 MiB (`EOVERFLOW`, blocking
  Chromium's 265 MiB binary); parallel file reads do not scale past ~2 threads;
  durable `fsync` caps autocommit SQLite around ~30 commits/s on macOS.

## Quick start (macOS)

On an Apple Silicon Mac with Rust (edition 2024; `aarch64-apple-darwin`
target) and Android NDK r30 (`30.0.16248370`, needed to cross-compile the
embedded Linux vDSO):

```sh
make build/pilinux-mac

curl -fsSL -o /tmp/alpine-minirootfs.tar.gz \
  https://dl-cdn.alpinelinux.org/alpine/v3.24/releases/aarch64/alpine-minirootfs-3.24.4-aarch64.tar.gz
mkdir -p /tmp/alpine-rootfs
tar -xzf /tmp/alpine-minirootfs.tar.gz -C /tmp/alpine-rootfs

./build/pilinux-mac run --root /tmp/alpine-rootfs \
  /bin/busybox sh -c 'uname -a; cat /etc/alpine-release; ls /'
```

For a writable persistent store (`--store`, with `/tmp`, `/proc`, `/dev`,
`apk`, and `fsck`) and CLI subcommands (`census`, `fsck`, `--strace`), see
[docs/quickstart.md](docs/quickstart.md).

## Building and testing

Prerequisites: Apple Silicon macOS (host CLI and Android cross-build), Rust
(`aarch64-apple-darwin` and `aarch64-linux-android` targets; CI pins
`rustc 1.98.0`), and Android NDK r30 (`NDK=/path/to/ndk`, default
`$HOME/Library/Android/sdk/ndk/30.0.16248370`).

```sh
make build/pilinux-mac                          # macOS CLI + libpilinux.dylib
make build/libpilinux.so build/libpilinux_embed.so  # Android arm64-v8a libraries
make check                                      # Rust tests, translator T1/TSan, guest fixtures, Android cross-build
scripts/build-embed-artifact.sh                 # Android jniLibs + Alpine assets + SHA-256 manifest
```

## Embedding

See [docs/embedding.md](docs/embedding.md) for:

- The core C ABI ([`include/pilinux.h`](include/pilinux.h)) and host helper
  ([`embed/embed.h`](embed/embed.h)) for embedding in any C/C++/Rust/JNI app.
- The Android JNI contract (`libpilinux_embed.so`) and `PI_LINUX_DIR` layout.
- Reproducible release artifacts (`pi-linux-embed-<tag>.tar.gz` and
  `pi-linux-embed-<tag>.json`) published by
  [`.github/workflows/embed-release.yml`](.github/workflows/embed-release.yml)
  on `v*` tags.

## Further reading

- [docs/quickstart.md](docs/quickstart.md) — running Alpine on macOS with the CLI (`--root` and `--store`)
- [docs/boundary.md](docs/boundary.md) — measured capability map, syscall coverage, and known limits
- [docs/embedding.md](docs/embedding.md) — C ABI, Android JNI, artifact layout, and S24 startup timings
- [docs/design.md](docs/design.md) — architecture of the translator, software MMU, kernel, and store
- [docs/decisions.md](docs/decisions.md) — recorded design decisions
- [docs/references.md](docs/references.md) — cited approaches from permissively licensed projects

## License

[MIT](LICENSE).

pi-linux is a clean-room implementation: permissively licensed projects may be
studied for design ideas and cited in [docs/references.md](docs/references.md),
never copied; GPL projects are documentation-only. See
[docs/probe.md#clean-room-rule](docs/probe.md#clean-room-rule).
