# pi-linux

Run unmodified Alpine Linux (`aarch64`) programs inside an Android app's own
process, without root, `proot` or a VM.

pi-linux combines three pieces into one embeddable library:

- The **same-ISA binary translator** (`xlat/`, C11 and AArch64 assembly)
  decodes Armv8.0-A and LSE instructions as they run and sends every memory
  access through a 4 KiB software MMU. Guest memory never relies on host
  `mprotect` or host signals, so 4 KiB guest pages work on 16 KiB Android hosts
  and stay out of ART's signal handlers.
- The **user-space Linux kernel** (`kernel/`, Rust, whose only dependency is
  `libc`) implements Linux syscalls, processes, threads, signals, futexes,
  pipes, sockets, `epoll`, and virtual filesystems (`/proc`, `/dev`, `/tmp`).
- The **crash-consistent file store** (`StoreFs`) keeps guest file contents as
  host files with a journalled metadata table. The guest gets full POSIX
  permissions, ownership, symlinks, hard links, and crash recovery in the style
  of `ext4 data=ordered`, inside a normal app data directory.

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
  (`sem_open`, Python `multiprocessing.Pool` and `ProcessPoolExecutor`), named
  FIFOs on `TmpFs` and `StoreFs`, and crash-tested storage (`kill -9` and `fsck`).
  GNU `make -j` can use its default FIFO jobserver. `pidfd_open` returns a
  descriptor that becomes readable when the process exits.
- **Instruction coverage:** 1,366 of 1,410 installed Alpine ELF binaries
  (1.14 GB) decode completely. Undecoded words include data in `.text`, a
  Chromium crash trap, and unsupported encodings. Codecs use `AT_HWCAP` to
  skip paths that require unadvertised extensions such as SVE, dot product,
  and I8MM.
- **Android startup** (Galaxy S24 / SM-S9210, Android 17;
  [docs/embedding.md](docs/embedding.md)): first-run Alpine install in
  0.90–1.32 s (11.4 MB store on disk); a cold `:linux` service bind, open and
  ready in 262 ms (median); a warm open and ready in 75 ms (median).

## What it cannot do

See [docs/boundary.md](docs/boundary.md) and
[docs/decisions.md](docs/decisions.md) for details:

- **Not a security sandbox.** Guest memory layout is deterministic (no ASLR);
  isolation comes from the Android app sandbox hosting it.
- **`aarch64` Alpine and musl only.** The baseline is Armv8.0-A with LSE.
  Binaries compiled unconditionally for unadvertised extensions (for example
  SVE or dot product without a runtime `AT_HWCAP` check) stop with `SIGILL`.
  There is no glibc rootfs.
- **Unimplemented kernel interfaces:** `tmux` cannot allocate a pty because
  there is no `/dev/ptmx`. `clone` rejects `CLONE_PIDFD` with `EINVAL`.
  `ptrace`, `SCM_CREDENTIALS`, IPv4 and IPv6 ancillary control messages,
  netlink route sockets (`if_nameindex`), and xattrs (`EOPNOTSUPP`) are
  unsupported.
- **Storage and loader limits:** writable `MAP_SHARED` file mappings are
  allowed only on `TmpFs` (`/tmp`, `/dev/shm`, `memfd`), not `StoreFs` (SQLite
  WAL works in `/tmp` or with `PRAGMA locking_mode=EXCLUSIVE` in the store);
  `execve` currently caps single executables at 128 MiB (`EOVERFLOW`, blocking
  Chromium's 265 MiB binary). In the macOS measurements, ripgrep was fastest
  with two threads, and SQLite with durable `fsync` ran at about 30 autocommit
  transactions per second.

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
make build/pilinux-mac                          # macOS CLI and libpilinux.dylib
make build/libpilinux.so build/libpilinux_embed.so  # Android arm64-v8a libraries
make check                                      # Rust tests, translator T1/TSan, guest fixtures, Android cross-build
scripts/build-embed-artifact.sh                 # Android jniLibs, Alpine assets and SHA-256 manifest
```

## Embedding

The [minimal Android app](examples/android-minimal/README.md) boots Alpine, runs a command, and keeps a file across app restarts using the public release.

See [docs/embedding.md](docs/embedding.md) for:

- The core C ABI ([`include/pilinux.h`](include/pilinux.h)) and host helper
  ([`embed/embed.h`](embed/embed.h)) for embedding in any C/C++/Rust/JNI app.
- The Android JNI contract (`libpilinux_embed.so`) and `PI_LINUX_DIR` layout.
- Reproducible release artifacts (`pi-linux-embed-<tag>.tar.gz` and
  `pi-linux-embed-<tag>.json`) published by
  [`.github/workflows/embed-release.yml`](.github/workflows/embed-release.yml)
  on `v*` tags.

## Further reading

- [docs/quickstart.md](docs/quickstart.md) shows how to run Alpine on macOS with the CLI (`--root` and `--store`).
- [docs/boundary.md](docs/boundary.md) maps the measured capabilities, the syscall coverage and the known limits.
- [docs/embedding.md](docs/embedding.md) covers the C ABI, the Android JNI, the artifact layout and the S24 startup timings.
- [docs/design.md](docs/design.md) describes the translator, the software MMU, the kernel and the store.
- [docs/decisions.md](docs/decisions.md) records the design decisions.
- [docs/references.md](docs/references.md) cites approaches from permissively licensed projects.

## License

[MIT](LICENSE).

pi-linux is a clean-room implementation. Permissively licensed projects may be
studied for design ideas and cited in [docs/references.md](docs/references.md),
never copied. For GPL projects, only the documentation may be read. See
[docs/references.md](docs/references.md#clean-room-rule).
