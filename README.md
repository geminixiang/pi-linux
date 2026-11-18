# pi-linux

在手機 App 自己的程序裡跑真的 Linux（busybox、apk、Python、git、curl），給 pi mobile 的 Bot 用。pi 只透過跑指令、讀寫檔案的介面使用它。

Probe 1 在 S24 上是 1.799× native（[規格](docs/probe.md)、[build 和測試](probe/README.md)、[結果](docs/probe-results.md)）。

Step 2a 跑 `busybox ls /`，step 2b 跑 `busybox sh -c 'echo hi | cat'`，還沒有 App integration。看 [設計](docs/design.md)、[2a 結果](docs/step2a-results.md)、[2b 結果](docs/step2b-results.md) 和 [設計差異](docs/design-notes.md)。

```sh
make check
build/pilinux-mac run --root /path/to/alpine-rootfs --log build/guest.log /bin/busybox ls /
build/pilinux-mac census /path/to/alpine-rootfs/bin/busybox /path/to/alpine-rootfs/lib/ld-musl-aarch64.so.1
```

授權：MIT。乾淨室：不讀、不抄 Appine、iSH、QEMU 等模擬器或轉譯器的原始碼（規則見 docs/probe.md 最後一節）。
