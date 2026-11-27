# Embedding pi-linux in pi-mobile

pi-mobile runs `pi-env serve` inside pi-linux in its `:linux` service. pi-linux supplies the native side: the JNI library, the base rootfs assets, and a manifest. pi-mobile supplies pi-env and all Kotlin code. This page describes the build artifact and the JNI contract.

## The artifact (`PI_LINUX_DIR`)

`scripts/build-embed-artifact.sh [OUT]` builds it (default `build/embed-artifact`):

```text
jniLibs/arm64-v8a/libpilinux.so          the kernel and translator (stripped)
jniLibs/arm64-v8a/libpilinux_embed.so    JNI for dev.geminixiang.pimobile.linux.Native (needs libpilinux.so)
assets/pi-linux/rootfs.tgz               alpine-minirootfs-3.24.4-aarch64.tar.gz, SHA-256 4b14c18f…98a8de
assets/pi-linux/busybox                  that archive's /bin/busybox: unpacks it inside the guest
assets/pi-linux/ld-musl-aarch64.so.1     that archive's musl loader
pi-linux-embed.json                      format, revision, dirty flag, ABI, JNI class, and bytes and SHA-256 of every file
```

- Only arm64-v8a. The `.so` files are 16 KiB-aligned and run from the APK without extraction (`extractNativeLibs=false` works).
- The rootfs is named `.tgz`, not `.tar.gz`, so no build step treats it as a compressed asset and unpacks it.
- pi-env is **not** in the artifact. pi-mobile already ships it as `public/pi-env/linux-arm64.bin.gzip`, and `open` reads it from that asset.
- The script downloads the pinned archive once, checks its SHA-256, and installs the assets with the same code on the Mac before writing the manifest. `"dirty": true` means the tree had uncommitted changes when it was built.
- A Gradle build with `PI_LINUX_DIR` set should copy `jniLibs/` and `assets/` and fail when the manifest or any file is missing or its hash differs.

## JNI

Kotlin declaration (the C names follow it; `@JvmStatic` is optional, the C side accepts either):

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

- **`open`**: `store` is for example `filesDir/linux/store`, and its parent must exist. `assetDir` is `"pi-linux"`. `piEnvAsset` is `"public/pi-env/linux-arm64.bin.gzip"`. A `ramBytes` of 0 means `clamp(RAM/8, 256 MiB, 1 GiB)`, as decided on 2026-11-20. `dns` holds the active network's numeric servers, read at each open. An empty array leaves `/etc/resolv.conf` as it is. `logFd` is -1, or a pipe that the caller drains into logcat.
- **First install**: when `store` does not exist, `open` builds the guest in `<store>.install`, renames that directory into place, and fsyncs the parent. It copies BusyBox, the loader and the archive into the guest, unpacks them with `busybox tar` in the guest, and installs pi-env as `/usr/local/bin/pi-env`. Last, it writes `/etc/pi-linux/install`, which records the CRC-32 and size of the rootfs and pi-env sources. An interrupted install leaves only `<store>.install`, and the next `open` deletes and redoes it. A `store` directory without that marker is refused (`-EINVAL`) and never deleted.
- **Later opens**: install nothing, unless the pi-env asset's CRC-32 or size differs from the marker. In that case `open` replaces pi-env through `pi-env.new` and a rename, closes the instance for durability, and reopens. The rootfs is never replaced over an existing store.
- **`spawn`**: duplicates the three descriptors, so the caller closes its own copies afterwards. A -1 descriptor is `/dev/null`. stdout and stderr stay separate. The caller must drain stderr on a thread of its own, because a full stderr pipe stalls pi-env. The default environment is `PATH` (Alpine's), `HOME=/root`, `USER`, `LOGNAME` and `SHELL=/bin/sh`. Run `["/usr/local/bin/pi-env", "serve", "--token", token]`.
- **Threads**: every method may be called from any thread.
  - `waitFor` blocks only its caller. Give each process its own waiter thread.
  - `kill`, `release` and `close` never wait for a pending `waitFor`. `close` waits only for a `spawn` that is in flight on the same instance.
  - `close` stops every guest process and makes each pending `waitFor` return, with SIGKILL status 9.
  - `release` may run while a `waitFor` is pending. The process is freed when that `waitFor` returns.
  - Handles are generation-checked, so a stale or double `close`, `kill` or `release` returns `-EBADF` instead of touching freed memory.
- **One instance per store**: a second `open` of the same store fails with `EAGAIN` (Linux 11) while the first is open. With zero grace, the service opens when a session starts and closes when the session's pi-env exits.
- **Not on the main or Binder thread**: run `open` and `spawn` on the service's control thread. A first `open` installs the rootfs.

## Tests

- `make check` runs `build/embed-host` on the Mac. It covers a failed and then a successful first install (a stand-in for BusyBox, so no Alpine archive is needed), the marker, an idempotent reopen, a pi-env refresh, gzip and plain pi-env sources, kill, release and close during a pending wait, stale handles, and a refused foreign store. The same `make check` also builds `libpilinux_embed.so`.
- `build/embed-open STORE ROOTFS BUSYBOX LOADER PI_ENV|- [CMD…]` runs the real install and a command on the Mac.
- `scripts/build-embed-harness.sh ARTIFACT PI_ENV` packages the harness APK from the artifact plus pi-env at pi-mobile's asset path. The harness has a bound `:linux` service and an instrumentation client. It uses only the JNI above.
- `scripts/check-embed-s24.sh SERIAL` runs the harness on the S24: one first-install run, then cold and warm runs of open → hello → `exec apk --version` → close. It uninstalls the harness at the end.
