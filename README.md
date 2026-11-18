# pi-linux

在手機 App 自己的程序裡跑真的 Linux（busybox、apk、Python、git、curl），給 pi mobile 的 Bot 用。pi 只透過跑指令、讀寫檔案的介面使用它。

現在只做第一步：驗證速度（[規格](docs/probe.md)、[build 和測試](probe/README.md)、[S24 實測](docs/probe-results.md)）。最後是 1.799× native，達到繼續的門檻。

授權：MIT。乾淨室：不讀、不抄 Appine、iSH、QEMU 等模擬器或轉譯器的原始碼（規則見 docs/probe.md 最後一節）。
