# Probe 1

只翻譯這次 benchmarks 用到的 AArch64 Linux ELF 整數指令，不是通用 emulator，也不把它當安全沙箱

```sh
make -j6
make check-local                      # Apple Silicon，不用手機
scripts/run-s24.sh | tee build/s24-results.txt
```

預設是 stage 4。手機上可單跑 `./probe --stage=1 --stats ./arith`，`--stage=1..4` 分別是 dispatcher、direct chaining、inline TLB、indirect cache，每一步保留前一步的優化

## 暫存器

| Guest | Host / state |
| --- | --- |
| x0–x14、x21–x24 | 同名 host register |
| x15–x17 | host x25–x27；MMU call 不用另外存 |
| x18–x20、x25–x30 | `Cpu.x[]`；碰到才 load / store |
| SP | x20，只在指令的 register 31 代表 SP 時使用 |
| NZCV | host NZCV；進出 dispatcher 或 call MMU 時保留 |

Host x19 放 `Cpu *`，x28 放 TLB base，x15–x17、x29 是 scratch，x30 是 MMU helper 的 link register
Host x18 不碰，留給 Android
原本不碰 PC、記憶體、system registers 的指令，只改撞到保留位置的 operand，沒撞到就原樣放進 code cache

## 記憶體和 branch

- Guest page 大小是 4 KiB；連續且權限、host addend 相同的 page 共用一筆 page table record。256-entry direct-mapped TLB 用 VPN 的低 8 位 XOR 接下來 8 位作 index，tag 含完整 virtual page 和權限。跨頁的 scalar / pair access 走 bounce buffer，寫入前先檢查兩頁
- Code arena 在 dispatcher 裡切 RW / RX，不會同時 writable + executable。翻譯完 flush I-cache；direct branch 等 target 翻譯出來，再把原本跳 dispatcher 的 branch patch 成 host `B`
- Stage 4 用 64-entry direct-mapped cache 記 indirect target；miss 還是回 dispatcher。`--stats` 額外記 TLB hit/miss 和 exits，不拿這個模式計時
- 只支援 static ELF（沒有重疊的 4 KiB `PT_LOAD` pages、TLS 或 self-modifying code），以及寫 stdout / stderr 的 `write` 和 `exit_group`
