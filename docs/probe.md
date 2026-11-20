# Probe 1: can in-process translation run integer code within 3–5× native on a phone?

## Why this probe

pi mobile wants a real Linux environment on the phone (busybox, apk, Python, git, curl) that runs inside the app's own process: Android forbids executing downloaded native code directly (Google Play policy), forbids `execve` of files in the app's data directory (targetSdk ≥ 29), and kills child processes (phantom process killer). The approach: translate unmodified Linux aarch64 programs into host aarch64 code at run time, with every guest memory access going through a software address translation, and implement Linux system calls in user space.

The shakiest premise is speed. This probe answers only that, before any kernel work. Everything else (ELF dynamic loading, processes, files, networking, signals) is out of scope.

## Decision rule (fixed before measuring)

Measured on the user's Galaxy S24 (Snapdragon 8 Gen 3, Android 16) through `adb shell`, minimum of 5 runs each:

- geometric mean of translated/native time **≤ 3×**: continue as planned;
- **3–5×**: continue, and write down where the time goes and what to optimise;
- **> 5× after the obvious optimisations** (block chaining, inline TLB check, indirect-branch cache): stop and report; the memory model (software translation of every access) must be reconsidered before going further.

## What to build

A command-line program `probe` (C11 plus aarch64 assembly where needed), built with the Android NDK for `aarch64-linux-android`, run as `probe [--stats] <guest-elf>` from `/data/local/tmp`.

### Guest programs (`bench/`)

Freestanding static aarch64 Linux ELFs: no libc, `_start` in a tiny assembly stub, only the `write` and `exit_group` system calls. Compiled with `-O2 -ffreestanding -nostdlib -static -fno-pic`. Each prints one checksum line, so a translated run is checked against the native run of the same file. The same file runs natively (it is a valid static Linux binary) and under `probe`.

Each should take roughly 0.5–2 s natively on the S24:

1. `arith`: integer arithmetic in a tight loop (mul, add, shifts, conditional selects).
2. `sieve`: sieve of Eratosthenes over a 16 MiB byte array.
3. `copy`: word and byte copies and fills over buffers of a few MiB (memcpy/memset written by hand).
4. `chase`: walk a linked list laid out by a random permutation over 64 MiB (defeats caches and any software TLB).
5. `hash`: FNV-1a or CRC32 (table-driven, not the CRC instruction) over a buffer, many passes.
6. `qsort`: recursive quicksort of 4 M ints (calls, returns, unpredictable branches).

Keep their arrays in `.bss` or a static region, so no `mmap` is needed.

### The translator

- **Guest address space**: load the ELF's `PT_LOAD` segments into host memory and record them in a guest page table (4 KiB pages; permissions R, W, X). Set up a guest stack (a few MiB) with `argc`, `argv`, an empty `envp` and auxv, as the Linux ABI expects.
- **Software MMU**: each guest load or store translates the guest virtual address through a per-thread software TLB (direct-mapped, a power-of-two number of entries, tag compare plus permission check) in the translated code itself; a miss calls a slow path that walks the page table, fills the entry, or reports a fault. Accesses that cross a page boundary must be handled correctly.
- **Translation**: guest basic blocks are translated on first use and cached by guest pc.
  - Same ISA: instructions that neither touch memory nor depend on the pc, flags state beyond NZCV, or system registers are copied as they are.
  - Loads and stores of every addressing mode the benchmarks use (including pairs, pre/post-index, register offsets with extend/shift) are rewritten into address computation + TLB check + host access.
  - PC-relative instructions (`ADR`, `ADRP`, `LDR` literal) are rewritten into constants or translated loads.
  - Direct branches (`B`, `B.cond`, `CBZ/CBNZ`, `TBZ/TBNZ`, `BL`) end the block; indirect ones (`BR`, `BLR`, `RET`) look up their target. `SVC` exits to the runner, which implements `write` and `exit_group`.
  - Anything not handled stops the run with the pc and the instruction word (this is a probe, not an emulator).
- **Registers**: the guest has all 31 general registers. The translator needs a few host registers for itself (CPU state pointer, TLB base, scratch); guest registers that collide with them live in the CPU state and the instructions using them are rewritten. Do not use host `x18`: Android reserves it (shadow call stack). Choose the mapping and explain it in the code's README.
- **Code memory**: keep code pages never writable and executable at the same time (two mappings of one shared memory object, or `mprotect` switching), and flush the instruction cache after writing.
- **Optimisations, in this order, each measured separately**: (1) exit to the dispatcher after every block; (2) chain direct branches straight to the translated target; (3) inline TLB fast path (if (1) used a call); (4) a small cache for indirect branch targets. Report the time after each step.

### Measurement

`scripts/run-s24.sh` pushes `probe` and the benchmarks, then for each benchmark runs it natively and under `probe` 5 times and prints a table: native min, translated min, ratio, plus `--stats` (blocks translated, TLB hit rate, dispatcher exits). Results go to `docs/probe-results.md` with the device, build flags and date.

## Clean-room rule

Updated 2026-11-20 at the user's request: design decisions may refer to how other open-source projects solve the same problem.

- **Permissively licensed projects** (for example FEX-Emu and Box64, MIT; dynarmic, 0BSD; gVisor, Apache-2.0; Fuchsia Starnix, BSD): their documentation, papers and source code may be read to understand an approach. A design decision that draws on one names it in docs/references.md. Code is never copied; we write our own.
- **GPL projects** (for example QEMU, iSH, Valgrind, proot): documentation, design notes and papers only, not their source code.
- **Appine (AGPL)**: not read at all. pi-linux started from its idea, so we keep the distance.
- Not /tmp/research (it holds Appine's source).

The code of pi-linux is MIT-licensed and must stay that way.
