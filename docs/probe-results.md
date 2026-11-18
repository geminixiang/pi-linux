# Probe 1：Galaxy S24 實測

Stage 4 的 geometric mean 是 **2.613× native**，落在規格的 **≤ 3×，照計畫繼續**

`copy` 還是慢了 **15.69×**，這個是下一個要處理的問題，不是被 geometric mean 平均掉就算了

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

## 下一步

- **先改 TLB index，再單獨量一次。** `llvm-nm` 顯示 `copy` 的 `src` / `dst` 剛好差 `0x400000`（1024 pages），256-entry direct map 用低 8 位 page number，對應的頁會打在同一格。`copy` 實測有約 15.1 億次 miss。我會先把較高的 page bits XOR 進 index，不改 guest ELF，比對 hit rate、`copy` 時間和其他 workloads 有沒有退步
- **`arith` 看 spill。** Chaining 把 3.5 億次 exits 降到 10，最小時間卻還是 2.96×。guest disassembly 的熱迴圈用到 x15–x17，這三個在目前的 register mapping 都要 spill，先換 mapping 做 A/B 比直接改 memory model 有用
- **Indirect cache 消掉 exits，不等於整體有明顯加速。** `qsort` 的 indirect exits 從 11,202,969 掉到 7，min 是 2.16 → 2.06 s；`copy` 的 min 反而從 13.40 到 13.96 s。樣本範圍有重疊，不能把這個差異判成 cache 本身的回歸

一開始校準時 `sieve`、`copy`、`qsort` 的 native 時間偏短，調了 rounds 才正式量。最早的一輪 preflight 因 stack pointer 算式修正後 binary 變了而中止，沒有混進這份結果。正式的 `arith` 第一輪也有明顯離群值，原始 log 有保留，表格照規格取 min，沒有剔除樣本
