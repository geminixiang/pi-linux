# Embedding pi-linux

Apps can embed pi-linux through any of these interfaces:

- **Core C ABI** ([`include/pilinux.h`](../include/pilinux.h), built as `libpilinux.so` for Android `arm64-v8a` and `libpilinux.dylib` for macOS `arm64`): `pl_open`, `pl_spawn`, `pl_wait`, `pl_kill`, `pl_file_*`, and `pl_close`. Use this directly from C/C++/Rust or to build your own bindings.
- **Host helper** ([`embed/embed.h`](../embed/embed.h), [`embed/embed.c`](../embed/embed.c)): adds generation-checked handles, `pe_close`/`pe_kill`/`pe_release` that never block behind a pending `pe_wait`, and a staged first-install of the pinned Alpine minirootfs from any byte stream.
- **Android JNI** ([`embed/jni.c`](../embed/jni.c), built as `libpilinux_embed.so`): binds `embed/embed.h` to `dev.geminixiang.pimobile.linux.Native` for pi-mobile's `:linux` service (running `pi-env serve`). Another Android app can either load `libpilinux.so` directly or wrap `embed/embed.h` under its own JNI class name.

The rest of this page describes the prepackaged Android build artifact and the JNI contract.

## The artifact (`PI_LINUX_DIR`)

`scripts/build-embed-artifact.sh [OUT]` builds it (default `build/embed-artifact`):

```text
jniLibs/arm64-v8a/libpilinux.so          the kernel and translator (stripped)
jniLibs/arm64-v8a/libpilinux_embed.so    JNI for dev.geminixiang.pimobile.linux.Native (needs libpilinux.so)
assets/pi-linux/rootfs.tgz               alpine-minirootfs-3.24.4-aarch64.tar.gz, SHA-256 4b14c18f…98a8de
assets/pi-linux/busybox                  that archive's /bin/busybox: unpacks it inside the guest
assets/pi-linux/ld-musl-aarch64.so.1     that archive's musl loader
pi-linux-embed.json                      format, revision, dirty flag, ABI, JNI class, toolchain, and bytes and SHA-256 of every file
```

- The artifact supports only `arm64-v8a`. The `.so` files are 16 KiB-aligned and run from the APK without extraction (`extractNativeLibs=false` works).
- The rootfs is named `.tgz`, not `.tar.gz`, so no build step treats it as a compressed asset and unpacks it.
- pi-env is **not** in the artifact. pi-mobile ships it as `public/pi-env/linux-arm64.bin.gzip`, and `open` reads it from that asset (`piEnvAsset` may be `null` to skip installing pi-env).
- The script downloads the pinned archive once, checks its SHA-256, and installs the assets with the same code on the Mac before writing the manifest. `"dirty": true` means the tree had uncommitted changes when it was built.
- A Gradle build with `PI_LINUX_DIR` set should copy `jniLibs/` and `assets/` and fail when the manifest or any file is missing or its hash differs.

## Releases

A tag `v*` runs `.github/workflows/embed-release.yml`. It builds the artifact with `scripts/build-embed-artifact.sh` on macOS, with rustc 1.98.0 and NDK r30 (30.0.16248370) pinned. It publishes two release assets:

- `pi-linux-embed-<tag>.tar.gz`: the tree above under a `pi-linux-embed-<tag>/` prefix, packed reproducibly by `scripts/pack-embed-artifact.py`.
- `pi-linux-embed-<tag>.json`: a copy of `pi-linux-embed.json` from that build.

For a reproducible build, build the same tag locally with the pinned toolchains. The resulting `.so` bytes should match the release. The script fails if a `.so` contains a host path. A consumer should check the asset's SHA-256 against the manifest and pin both to the tag.

## JNI

The C names follow this Kotlin declaration. The C wrapper accepts methods with or without `@JvmStatic`:

```kotlin
package dev.geminixiang.pimobile.linux

object Native {
    init { System.loadLibrary("pilinux_embed") }
    /** {instance, installed (1 rootfs, 2 pi-env), installNs, openNs}; throws IOException. */
    @JvmStatic external fun open(store: String, assets: AssetManager, assetDir: String, piEnvAsset: String?,
                                 ramBytes: Long, dns: Array<String>, logFd: Int): LongArray
    @JvmStatic external fun spawn(instance: Long, argv: Array<String>, env: Array<String>?, cwd: String?,
                                  stdin: Int, stdout: Int, stderr: Int): Long        // throws IOException
    /** Raw Linux wait status, or -1 after timeoutMs (-1: until exit); throws IOException. */
    @JvmStatic external fun waitFor(process: Long, timeoutMs: Long): Int
    @JvmStatic external fun kill(process: Long, signal: Int): Int   // 0 or negative errno
    @JvmStatic external fun release(process: Long): Int             // 0 or -EBADF
    @JvmStatic external fun close(instance: Long): Int              // 0 or negative error
    @JvmStatic external fun lastError(): String                     // this thread's last failure
}
```

- **`open`.** `store` is for example `filesDir/linux/store`, and its parent must exist. `assetDir` is `"pi-linux"`. `piEnvAsset` is `"public/pi-env/linux-arm64.bin.gzip"`. A `ramBytes` of 0 means `clamp(RAM/8, 256 MiB, 1 GiB)`, as decided on 2026-11-20. `dns` holds the active network's numeric servers, read at each open. An empty array leaves `/etc/resolv.conf` as it is. `logFd` is -1, or a pipe that the caller drains into logcat.
- **First install.** When `store` does not exist, `open` builds the guest in `<store>.install`, renames that directory into place, and fsyncs the parent. It copies BusyBox, the loader and the archive into the guest, unpacks them with `busybox tar` in the guest, and installs pi-env as `/usr/local/bin/pi-env`. Last, it writes `/etc/pi-linux/install`, which records the CRC-32 and size of the rootfs and pi-env sources. An interrupted install leaves only `<store>.install`, and the next `open` deletes and redoes it. A `store` directory without that marker is refused (`-EINVAL`) and never deleted.
- **Later opens.** `open` installs nothing unless the pi-env asset's CRC-32 or size differs from the marker. In that case `open` replaces pi-env through `pi-env.new` and a rename, closes the instance for durability, and reopens. The rootfs is never replaced over an existing store.
- `spawn` duplicates the three descriptors, so the caller closes its own copies afterwards. A -1 descriptor is `/dev/null`. stdout and stderr stay separate. The caller must drain stderr on a thread of its own, because a full stderr pipe stalls pi-env. The default environment is `PATH` (Alpine's), `HOME=/root`, `USER`, `LOGNAME` and `SHELL=/bin/sh`. Run `["/usr/local/bin/pi-env", "serve", "--token", token]`.
- Every method may be called from any thread.
  - `waitFor` blocks only its caller. Give each process its own waiter thread.
  - `kill`, `release` and `close` never wait for a pending `waitFor`. `close` waits only for a `spawn` that is in flight on the same instance.
  - `close` stops every guest process and makes each pending `waitFor` return, with SIGKILL status 9.
  - `release` may run while a `waitFor` is pending. The process is freed when that `waitFor` returns.
  - Handles are generation-checked, so a stale or double `close`, `kill` or `release` returns `-EBADF` instead of touching freed memory.
- A second `open` of the same store fails with `EAGAIN` (Linux 11) while the first is open. With zero grace, the service opens when a session starts and closes when the session's pi-env exits.
- Run `open` and `spawn` on the service's control thread, not the main or Binder thread. A first `open` installs the rootfs.

## Tests

- `make check` runs `build/embed-host` on the Mac. It covers a failed and then a successful first install (a stand-in for BusyBox, so no Alpine archive is needed), the marker, an idempotent reopen, a pi-env refresh, gzip and plain pi-env sources, kill, release and close during a pending wait, stale handles, and a refused foreign store. The same `make check` also builds `libpilinux_embed.so`.
- `build/embed-open STORE ROOTFS BUSYBOX LOADER PI_ENV|- [CMD…]` runs the real install and a command on the Mac.
- `scripts/build-embed-harness.sh ARTIFACT PI_ENV` packages the test APK from the artifact and puts pi-env at pi-mobile's asset path. The test app has a bound `:linux` service and an instrumentation client. It uses only the JNI above.
- `scripts/check-embed-s24.sh SERIAL` runs the test app on the S24. After one first-install run, it runs cold and warm sessions that open the instance, wait for hello, send `exec apk --version`, and close the instance. It then uninstalls the test app.

## S24 results (2026-11-28, run)

We ran three sessions with the test app from this repository on an SM-S9210 with Android 17 (`CP2A.260605.016`). The phone was on AC power, the screen was dozing, and the temperature was 38–40 °C. The main process measured all times with `elapsedRealtimeNanos`.

| | median | range | n |
| --- | --- | --- | --- |
| First open with install (rootfs + pi-env), `Native.open` | 0.90–1.32 s | | 3 |
| First bind + open + hello, install included | 1.03–1.52 s | | 3 |
| **Cold**: `bindService` to hello, fresh `:linux` | **262 ms** | 206–324, one 1,177 | 14 |
| ... of which bind (process start) | 158 ms | 122–186, one 1,100 | 14 |
| ... `Native.open` | 21 ms | 10–40 | 14 |
| ... spawn | 3 ms | 2–14 | 14 |
| ... hello after the open reply | 44 ms | 23–58 | 14 |
| **Warm**: open request to hello, `:linux` bound, no instance | **75 ms** | 45–122; 5 of 182 at 341–1,522 | 182 |
| stdin EOF to the `:linux` instance-closed report | 32 ms | 19–96 | 14 |
| Control `close` during a pending `waitFor` until the instance closes | 7 ms | 3–15 | 14 |

- Every run passed hello (pi-env 1.5.2, `os linux`, `arch aarch64`, pid 2), `exec apk --version` (`apk-tools 3.0.9-r0`), a forced close (wait status 9, stdout at EOF) and a reopen (`cat /etc/alpine-release` gave 3.24.4). Two DNS servers came from the active network.
- The installed store is 11.4 MB on disk (`du -sk`).
- The five warm outliers (341–1,522 ms) all fell in cold runs 7–10 of the first session. The 80 per-phase samples of the second session had none, so their cause is not known. In that session, a warm open split as `Native.open` 6–44 ms, spawn 1–4 ms, and hello 19–63 ms after the open reply. The rest (median 6 ms, 3–10) is the Messenger round trip and the pipe setup.
