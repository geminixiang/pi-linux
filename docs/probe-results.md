# Probe 1：Galaxy S24 實測

Stage 4 第一次量到 **2.613× native**，兩個後續優化做完是 **1.799×**，都落在規格的 **≤ 3×，照計畫繼續**

`copy` 從 **15.69×** 降到 **5.07×**，還是這組最慢的 workload

## 設定

- 2026-11-18，Galaxy S24（Snapdragon 8 Gen 3、Android 16），wireless `adb shell`，測試 commit `4f6e579`
- Android NDK `30.0.16248370`，Clang `21.0.0` (`r574158c`)
- `probe`：`--target=aarch64-linux-android26 -O2 -std=c11 -Wall -Wextra -Werror -D_GNU_SOURCE`
- Guest：`--target=aarch64-linux-gnu -O2 -ffreestanding -nostdlib -static -fuse-ld=lld -fno-pic -mgeneral-regs-only -Wall -Wextra -Werror`
- 用 [scripts/run-s24.sh](../scripts/run-s24.sh)，先比對每個 ELF 的 native / translated checksum，再用手機上的 `time -p` 取 elapsed time。每組 5 次，輪替 5 種模式的執行順序，取各組最小值。沒有固定 CPU core 或頻率；`--stats` 另外跑，不計時

150 筆 timing sample 的 checksum 都有比對，24 筆 `--stats` run 也都跟 native 一致
`make check-local` 在 Apple Silicon 上跑過四個 stages 的 stack、spills、跨頁 access、indirect branches、permission fault 和 unsupported-instruction fixture

[原始樣本、checksum 和 stats](probe-s24-2026-11-18.txt)

## 時間

`秒 / translated ÷ native`。Stage 1 是每個 block 回 dispatcher；stage 2 加 direct chaining；stage 3 加 inline TLB；stage 4 加 indirect target cache

| Benchmark | Native (s) | Stage 1 | Stage 2 | Stage 3 | Stage 4 |
| --- | ---: | ---: | ---: | ---: | ---: |
| arith | 1.08 | 3.51 / 3.25× | 3.20 / 2.96× | 3.24 / 3.00× | 3.20 / 2.96× |
| sieve | 0.55 | 8.64 / 15.71× | 4.64 / 8.44× | 1.40 / 2.55× | 1.37 / 2.49× |
| copy | 0.89 | 35.07 / 39.40× | 19.66 / 22.09× | 13.40 / 15.06× | 13.96 / 15.69× |
| chase | 1.36 | 2.58 / 1.90× | 2.24 / 1.65× | 1.77 / 1.30× | 1.79 / 1.32× |
| hash | 0.81 | 9.13 / 11.27× | 3.29 / 4.06× | 0.82 / 1.01× | 0.83 / 1.02× |
| qsort | 1.01 | 11.24 / 11.13× | 4.78 / 4.73× | 2.16 / 2.14× | 2.06 / 2.04× |
| Geometric mean | — | 8.845× | 5.094× | 2.621× | **2.613×** |

## Stats

同一個 benchmark 的 block 數、TLB hit / miss 數在四個 stages 都一樣。跨頁 access 會查兩次 TLB

| Benchmark | Blocks | TLB hit rate | Stage 1 exits | Stage 2 exits | Stage 3 exits | Stage 4 exits |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| arith | 10 | 94.2857% | 350,000,008 | 10 | 10 | 10 |
| sieve | 23 | 97.4781% | 507,277,800 | 23 | 23 | 23 |
| copy | 18 | 48.5491% | 1,509,949,768 | 18 | 18 | 18 |
| chase | 14 | 62.3559% | 23,068,679 | 14 | 14 | 14 |
| hash | 14 | 99.9998% | 672,137,864 | 14 | 14 | 14 |
| qsort | 42 | 99.9383% | 617,458,585 | 11,203,004 | 11,203,004 | 42 |

## 第一次實測看到的問題

- **先改 TLB index，再單獨量一次。** `llvm-nm` 顯示 `copy` 的 `src` / `dst` 剛好差 `0x400000`（1024 pages），256-entry direct map 用低 8 位 page number，對應的頁會打在同一格。`copy` 實測有約 15.1 億次 miss。後面用同一份 guest ELF 驗證 index 改動
- **`arith` 看 spill。** Chaining 把 3.5 億次 exits 降到 10，最小時間卻還是 2.96×。guest disassembly 的熱迴圈用到 x15–x17，這三個在原本的 register mapping 都要 spill，所以第二步單獨換 mapping
- **Indirect cache 消掉 exits，不等於整體有明顯加速。** `qsort` 的 indirect exits 從 11,202,969 掉到 7，min 是 2.16 → 2.06 s；`copy` 的 min 反而從 13.40 到 13.96 s。樣本範圍有重疊，不能把這個差異判成 cache 本身的回歸

一開始校準時 `sieve`、`copy`、`qsort` 的 native 時間偏短，調了 rounds 才正式量。最早的一輪 preflight 因 stack pointer 算式修正後 binary 變了而中止，沒有混進這份結果。正式的 `arith` 第一輪也有明顯離群值，原始 log 有保留，表格照規格取 min，沒有剔除樣本

## 兩個優化分開量：Stage 4

2026-11-18，在同一台 S24 用 `scripts/run-s24.sh --stage4-only` 跑兩次，NDK 和 build flags 同上
先量 [TLB index XOR](probe-s24-tlb-xor.txt)（`e4f4695`），再加上 [register remapping](probe-s24-hot-regs.txt)（`7e5aa49`）重跑六個 benchmarks
每次都重測 native 和 stage 4，各跑 5 次取 min。每次 preflight、timing 和 `--stats` 的 checksum 都跟 native 一致，六個 benchmark 的 checksum 也跟第一次實測一樣

每格依序是 `native min (s) / stage 4 min (s) / ratio`，ratio 用該次的 native min 算

| Benchmark | 原始 Stage 4 | + TLB index XOR | + Register remapping |
| --- | ---: | ---: | ---: |
| arith | 1.08 / 3.20 / 2.96× | 1.15 / 3.66 / 3.18× | 1.08 / 1.09 / 1.01× |
| sieve | 0.55 / 1.37 / 2.49× | 0.87 / 2.37 / 2.72× | 0.50 / 1.16 / 2.32× |
| copy | 0.89 / 13.96 / 15.69× | 0.88 / 4.53 / 5.15× | 0.67 / 3.40 / 5.07× |
| chase | 1.36 / 1.79 / 1.32× | 1.36 / 1.79 / 1.32× | 1.28 / 1.66 / 1.30× |
| hash | 0.81 / 0.83 / 1.02× | 0.82 / 0.82 / 1.00× | 0.70 / 0.72 / 1.03× |
| qsort | 1.01 / 2.06 / 2.04× | 0.83 / 1.77 / 2.13× | 0.79 / 1.69 / 2.14× |
| Geometric mean | 2.613× | 2.237× | **1.799×** |

- TLB index XOR 把 `copy` 的 hit rate 從 **48.5491% 拉到 99.9330%**，miss 從 1,510,605,942 降到 1,967,924。其他五個 workload 的 hit rate 變動不到 0.002 個百分點
- 把 guest x15–x17 放到 host x25–x27 之後，`arith` 從 **3.18× 降到 1.01×**。這步的六筆 stats 都跟只改 TLB 時一樣，block、exit、TLB hit / miss 數都沒變
- 有幾格 ratio 上升，像只改 TLB 時的 `arith` / `sieve`，以及兩步都做完的 `qsort`。不同批的 native min 也有變動（像 `sieve` 是 0.55 / 0.87 / 0.50 s），不能把所有時間差都歸因到單一改動

`make check-local` 四個 stages 都通過，包含 4 MiB 間隔的 TLB collision fixture、remap 前後受影響的 registers、跨頁 MMU helper 和 dispatcher round trip

Probe 1 到這裡結束，沒有開始 kernel 或 loader 工作
