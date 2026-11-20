# Step 6 — Mac gates passed; S24 deferred (2026-11-20)

The Mac checks cover IPv4/IPv6 UDP and TCP, Unix socket pairs, masked waits, resolver configuration, entropy, and the new translator classes. Android cross-builds passed; the S24 was unavailable. New crypto/LSE HWCAP bits stay off on Android pending its T1 run.

## Exit checks

| Check | Mac guest vs native aarch64 Alpine |
| --- | --- |
| BusyBox HTTP `wget` | 4,029,843 identical bytes |
| `apk update` | Identical stdout and both signed `APKINDEX.*.tar.gz` files |
| `apk add curl` | Identical stdout and installed package versions; the `curl` and `libcrypto.so.3` binaries match byte for byte |
| `curl -fsS` over HTTPS | 4,029,843 identical bytes; also matches the pinned minirootfs SHA-256 |
| T2 OpenSSL SHA-256 of 100 MiB | Identical digest: `3f30a318625261d675e8fd061bc65cb0b36e43f6ced18a1604e0d81197889ddf` |
| Curl ELF census | 28 ELF files, 1,539,335 words, no unexpected unknown instruction in the advertised classes |
| `make check` | Pass: 32 Rust tests, Mac T1, shared cache and C ABI checks, guest network test, and Android cross-build |

The [network fixture](../tests/step6-network.c) also passed natively. It exercises UDP payload and address truncation, zero-byte datagrams, IPv6 loopback, blocking TCP connect and EOF, `pselect6` sets, `EINTR` and mask restoration despite `SA_RESTART`, Unix datagrams and a Unix stream shared through `dup` and `fork`, and `getrandom` argument errors. The C ABI test reopens a store and reads back its DNS configuration. The Mac T1 oracle compared whole register state, flags and memory against native instructions: 152 AdvSIMD structure, 32 AES, 16 PMULL, 48 SHA-1, 32 SHA-256, 32 SHA-512, 64 CRC32 and 136 LSE comparisons.

The [census audit](../scripts/check-step6-census.py) compares `pilinux census --unknown-words` with LLVM disassembly under a matching feature set. It keeps all 2,327 unknown words in the count: 45 inside libcrypto text data objects (identified using the matching build-ID debug file), 401 in unadvertised SHA3, MIDR or random-register paths, and 1,881 not decoded by LLVM under the selected features. This is a package-set check, not a claim that the complete AArch64 FP/AdvSIMD instruction set is implemented.

## Performance budget

Apple M4, Darwin 27.0.0, against the local Linux aarch64 VM (`6.8.0-117-generic`). The same [EVP fixture](../tests/step6-crypto.c) and Alpine `libcrypto.so.3` run on both sides. It warms with 16 MiB, then clocks one operation over 16 KiB updates. Times are the median of three paired runs; final SHA-256 digests and GCM tags match across all runs.

| Workload | Native VM | Mac guest | Guest / native |
| --- | ---: | ---: | ---: |
| SHA-256, 2 GiB | 0.680163 s | 0.682356 s | **1.00×** |
| AES-128-GCM encrypt, 4 GiB | 0.514667 s | 0.616528 s | **1.20×** |

Both meet the 3× budget. `openssl speed -elapsed` itself did not report a valid guest rate: this OpenSSL build called the unimplemented `times(2)` and printed `inf`. The EVP fixture uses `CLOCK_MONOTONIC` and a fixed amount of work instead. A separate CLI run also matched the SHA-256 of 100 MiB of zeros on stdin (`20492a4d0d84f8beb1767f6616229f85d44c2827b64bdbfb260ee12fa1109e0e`).

## Inputs and rerun

- Base: `alpine-minirootfs-3.24.4-aarch64.tar.gz`, SHA-256 `4b14c18f7e90a063b61462ea1462a5732c154bf6adad594974fe6487cd98a8de`. VM image: `alpine@sha256:f59abe656b692d901e184be3445e084786602108599d2a51d229c0f5a48c71bf`.
- HTTP: `http://dl-cdn.alpinelinux.org/alpine/v3.24/releases/aarch64/alpine-minirootfs-3.24.4-aarch64.tar.gz`. HTTPS: `https://dl-cdn.alpinelinux.org/alpine/v3.24/releases/aarch64/alpine-minirootfs-3.24.4-aarch64.tar.gz`.
- Repositories: `https://dl-cdn.alpinelinux.org/alpine/v3.24/main` and `https://dl-cdn.alpinelinux.org/alpine/v3.24/community`. The recorded index revisions were `v3.24.4-139-g73a8bf6f46b` and `v3.24.4-144-gd81b582d9ab`. They are live mirrors: if they move, rerun both sides against the same snapshot; the script fails if required package pins are gone or bytes differ.
- Signed index SHA-256: `APKINDEX.3cace40b.tar.gz` → `25e41df08c61ad62b6ee1f4f47a6e2d4383195daf357d1a39a67d34ecfa14f9f`; `APKINDEX.5773bea6.tar.gz` → `6a987a9931b02b53fae4171ce09d69fb5c0801cbfcf18d92b905d522b50f33a7`.
- Mac guest resolver: `1.1.1.1`; Docker's native VM resolver: `192.168.5.1`. The test compares application outputs, not which CDN address was chosen.

| Package set | Versions |
| --- | --- |
| Pinned explicitly in the curl install | `curl=8.23.0-r0`, `libcrypto3=3.5.9-r1`, `libssl3=3.5.9-r1` |
| Curl and dependencies | `libcurl-8.23.0-r0`, `c-ares-1.34.9-r0`, `brotli-libs-1.2.1-r0`, `libidn2-2.3.8-r0`, `libpsl-0.21.5-r3`, `libunistring-1.4.2-r0`, `nghttp2-libs-1.70.0-r0`, `zlib-1.3.2-r1`, `zstd-libs-1.5.7-r2`, `ca-certificates-bundle-20261020-r0` |
| Base packages | `alpine-release-3.24.4-r0`, `alpine-keys-2.6-r0`, `alpine-baselayout` and `alpine-baselayout-data` `3.7.2-r1`, `apk-tools` and `libapk` `3.0.9-r0`, `busybox`, `busybox-binsh` and `ssl_client` `1.37.0-r31`, `musl` and `musl-utils` `1.2.6-r3`, `scanelf-1.3.9-r1` |
| Fixture build and oracle | Alpine GCC `15.2.0-r5`, `openssl-dev` and `openssl-dbg` `3.5.9-r1`; Apple LLVM `21.0.0` for disassembly |

```sh
make check
scripts/check-step6.sh "$ALPINE_ARCHIVE" 1.1.1.1 build/step6/final
```

Evidence: `build/step6/gate-check.log`, `build/step6/index-final.log`, and `build/step6/final/run.IJolvN/` (raw byte outputs, package list, census and three timing pairs). The extra musl libc-test `socket-static.exe` fixture still fails its `SO_RCVTIMEO` assertion (`ENOPROTOOPT`); that option is outside the Appendix A trace subset. See [compatibility notes](design-notes.md#step-6) for other limits.

## S24 cases left

- Run T1 on the S24 before enabling the new HWCAP bits. Check that `AT_HWCAP` matches the classes that passed and that unavailable classes give guest `SIGILL`, not host `SIGILL`. Repeat the network fixture, 100 MiB hash, and paired native SHA-256/AES-GCM budget on the S24. Carry forward the [Step 5 device cases](step5-results.md#deferred-android-cases).
- Run the T4 commands in the actual app and `:linux` worker, not just the adb shell. The Step 3 test harness still mounts HostFs; the network run needs the writable StoreFs bootstrap, `INTERNET` permission and active-network DNS passed through `pl_config.dns`. Verify TCP/UDP socket creation, app-originated bind and connect, IPv4 and IPv6 on a usable link, local/loopback policy, and how failed routes and refused connections are reported.
- Check direct UDP/53 to the reported DNS servers, A/AAAA replies and truncation-to-TCP retry, numeric IPv6 scope IDs, and changes of the active network. Check what happens on Wi-Fi, mobile data, VPN, and Android Private DNS; forwarding raw guest DNS does not inherit Android's system resolver policy automatically.
- Check Android nonblocking connect and `SO_ERROR`, `getsockname`, the TCP keep-alive options, `TCP_NODELAY`, `TCP_CORK`, and any socket ioctls actually used. Verify wake, timeout and signal interruption on the app's network. The Mac exercises Darwin mappings, not Android's sandbox or bionic.
- Trace `apk` and curl for interface enumeration when running in the app. The Mac and VM workloads did not need AF_NETLINK, so there is no fixed reply today. If a tool does need it on Android, capture the requests and provide only the required answers from a fixed interface list rather than handing a guest the host's netlink socket.
