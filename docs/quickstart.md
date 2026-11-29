# Quick start (macOS CLI)

You can run Alpine Linux (`aarch64`) programs locally on an Apple Silicon Mac
with the `pilinux` CLI (`cli/main.rs`). macOS runs the same translator and
user-space kernel as Android for development and testing, though Mac timings
and host socket limits (`kern.ipc.somaxconn = 128`) differ from Android
([boundary.md](boundary.md)).

## Prerequisites

- Apple Silicon Mac (`arm64`) with Xcode Command Line Tools (`cc`, `ar`).
- Rust toolchain (edition 2024; CI pins `rustc 1.98.0`) with the
  `aarch64-apple-darwin` target (add `aarch64-linux-android` if you also run
  `make check` or build for Android).
- Android NDK r30 (`30.0.16248370`) — required even for the Mac CLI because
  `Makefile` cross-compiles the embedded guest vDSO (`build/linux-vdso.so.1`)
  for `aarch64-linux-gnu` with the NDK's `clang` and `lld`. Override the
  default path (`$HOME/Library/Android/sdk/ndk/30.0.16248370`) by passing
  `NDK=/path/to/ndk` to `make`.

## 1. Build the CLI and download Alpine minirootfs

```sh
make build/pilinux-mac

curl -fsSL -o /tmp/alpine-minirootfs.tar.gz \
  https://dl-cdn.alpinelinux.org/alpine/v3.24/releases/aarch64/alpine-minirootfs-3.24.4-aarch64.tar.gz
```

The pinned SHA-256 of `alpine-minirootfs-3.24.4-aarch64.tar.gz` (used by
`scripts/build-embed-artifact.sh`) is:

```text
4b14c18f7e90a063b61462ea1462a5732c154bf6adad594974fe6487cd98a8de
```

## 2. Shortest run: read-only root (`--root`)

Unpack the minirootfs into a host directory and run a guest command against it:

```sh
mkdir -p /tmp/alpine-rootfs
tar -xzf /tmp/alpine-minirootfs.tar.gz -C /tmp/alpine-rootfs

./build/pilinux-mac run --root /tmp/alpine-rootfs \
  /bin/busybox sh -c 'uname -a; cat /etc/alpine-release; ls /'
```

Expected output starts with:

```text
Linux pilinux 6.6.0-pilinux #1 aarch64 Linux
3.24.4
```

`--root DIR` exposes a host directory read-only at `/` without virtual mounts
(`/proc`, `/dev`, `/tmp`). It is useful for running standalone binaries or
quick read-only checks.

## 3. Writable persistent Linux (`--store`)

For a full writable filesystem (`StoreFs` at `/`, plus `/tmp`, `/run`,
`/dev/shm`, `/dev`, and `/proc`) that persists files and installed packages
across runs, bootstrap a store once with `build/embed-open` and then reopen it
with `build/pilinux-mac run --store`:

```sh
make build/embed-open

tar -xOzf /tmp/alpine-minirootfs.tar.gz ./bin/busybox > /tmp/busybox
tar -xOzf /tmp/alpine-minirootfs.tar.gz ./lib/ld-musl-aarch64.so.1 > /tmp/ld-musl-aarch64.so.1

# First open stages and installs the minirootfs into /tmp/alpine-store
./build/embed-open /tmp/alpine-store /tmp/alpine-minirootfs.tar.gz \
  /tmp/busybox /tmp/ld-musl-aarch64.so.1 - \
  /bin/sh -c 'echo hello > /root/hi.txt && cat /etc/alpine-release'

# Later runs use pilinux-mac directly; --dns writes /etc/resolv.conf
./build/pilinux-mac run --store /tmp/alpine-store --dns 1.1.1.1 \
  /bin/sh -c 'cat /root/hi.txt; cat /etc/resolv.conf'
```

With `--dns` set, you can install packages inside the store:

```sh
./build/pilinux-mac run --store /tmp/alpine-store /sbin/apk update
./build/pilinux-mac run --store /tmp/alpine-store /sbin/apk add python3
```

## Useful CLI subcommands and flags

- **Syscall trace / log file:** pass `--strace` and/or `--log build/guest.log`
  to `pilinux-mac run`.
- **Store consistency check:** verify a store directory after a crash or kill:
  ```sh
  ./build/pilinux-mac fsck /tmp/alpine-store
  # journal_tail=0 garbage=0 torn=0 missing=0
  ```
- **Instruction coverage check:** scan any AArch64 ELF binary against the
  translator's decoder (`--unknown-words` prints every undecoded word):
  ```sh
  ./build/pilinux-mac census \
    /tmp/alpine-rootfs/bin/busybox \
    /tmp/alpine-rootfs/lib/ld-musl-aarch64.so.1
  ```
