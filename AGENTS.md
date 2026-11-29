# pi-linux: rules for agents

pi-linux runs unmodified Alpine aarch64 programs inside an Android app: a C translator (`xlat/`) turns guest code into host code with a software MMU, and a Rust kernel (`kernel/`) implements Linux in user space. Read `docs/design.md` for the shape and `docs/decisions.md` for what the user has decided. This file is only what we got wrong before and the discipline that worked; each rule says where it came from.

## Hard rules

- **Clean room.** Permissive projects (FEX-Emu, Box64, dynarmic, gVisor, Starnix) may be read and cited in `docs/references.md`, never copied. GPL projects (QEMU, Linux, iSH, proot): documentation only. Never read Appine or `/tmp/research`. The code stays MIT. (`docs/references.md`, Clean-room rule.)
- **The user decides structure.** A design question, a budget miss or a change of plan is written up with options and stops for an answer; the answer goes into `docs/decisions.md`. Briefs say where to stop; stop there, and write the done file they ask for.
- **Never switch the main tree's branch.** Other agents work in it. Use a worktree under `build/` from `origin/main`, merge fast-forward.

## How we know Linux behaviour

- **Run it, don't recall it.** The reference is the same Alpine binaries in the Linux aarch64 VM on the Mac (`alpine:3.24` container, `strace -f` for syscalls) and natively on the S24. Not kernel source, not memory. gVisor asks the same of its syscall work: black-box tests against real Linux (its `AGENTS.md`, Apache-2.0).
- **Real applications set the priority.** Python, git, curl, apk, Go, Node, Cargo, and now Django (2026-11-27: `pwritev2` was `ENOSYS`, word `0x4e201bff` was a guest `SIGILL`). A decoder or syscall gap found by a real program outranks a synthetic one; most `fix(xlat): decode …` commits came this way. gVisor ranks compatibility work the same way.
- **The CPU is the oracle for single instructions** (T1 in `make check`). A new decoder class or a changed emitter needs T1 cases first.
- **Measure an assumption before building on it.** The dual-mapped code arena was tested on the phone in step 2.0 before anything relied on it; POSIX shared memory on macOS maps `PROT_EXEC` and then faults when executed (`docs/design.md` §3), which no reading would have told us.

## Measuring

- **Measure the share before building the fix.** The Go lock wait was mostly futile wake-ups, not work ([kernel-lock.md](docs/kernel-lock.md) §1); then 64% of what remained was page faults, and a one-commit measurement showed 84–87% of those waited behind other processes before the per-space lock was built ([kernel-lock.md](docs/kernel-lock.md) §2). Counters first, as their own commit, behind a profile flag.
- **Fewer events is not faster.** The shallow indirect probe cut full exits 70% and wall time did not move ([results.md](docs/results.md#translator)); on the Mac a check that is 18% of host instructions took 2% of the time ([translation-cost.md](docs/translation-cost.md)). Report counts and time separately; claim a speedup only from time.
- **A/B means alternating frozen runners** (before-after, after-before, before-after), quiet host, same store clone (`scripts/perf-freeze-runner.sh`, `scripts/step8-pairs.sh`). Profiled runs are not quiet runs.
- **When wall time is noisy, compare profile shares.** On the S24 translated code alone varied 94–150 s between runs as the phone warmed; the lock-wait share halved cleanly while wall medians moved 1–4% ([kernel-lock.md](docs/kernel-lock.md) §2).
- **Emulator and Mac numbers are not phone numbers.** The emulator's 84× `bc` was the emulator; the S24 ran it at 10× ([results.md](docs/results.md#android-hosting-and-s24)). Holds are 4–10× longer on the phone. Shares travel better than seconds.
- **Native baselines come from the same session.** `busybox true` looked 0.85× native on the S24 because native `fork` there cost 6 ms that hour ([results.md](docs/results.md#android-hosting-and-s24)).
- **Estimates say so.** Mark numbers *measured* or *estimate*; when an estimate was wrong, say by how much ([code-invalidation.md](docs/code-invalidation.md) expected "a few percent" repeats and got 65%).

## Performance-sensitive paths

A change here needs counted and sampled runs before and after (`PL_WALL_PROFILE`, `PL_XLAT_PROFILE`, `PL_MEMORY_PROFILE`), on at least one broad workload (cold `go build` at 889 MiB) as well as the targeted one:

- Generated code and its exits: `xlat/emit.c`, `xlat/mem.c`, `xlat/entry.S`, the refill in `xlat/mmu.c`, the lookup in `xlat/table.c` and `run` in `xlat/cache.c`.
- The fault path, the task loop, the kernel lock and the waker (`kernel/src/task/`), pipe I/O, the clock vDSO.
- StoreFs reads, writes, open and close; `execve` and task exit.

## Correctness gates before pushing

- `make check` at every commit (`make lint`: clippy for both hosts and `scripts/check-repo.py`; Rust tests, the decoder sweep against LLVM, T1 on the Mac, xlat tests plain and under ThreadSanitizer, guest fixtures, the Android cross-build).
- Anything touching threads, memory or leases: the ten-minute eight-thread stress and the fault race with `PL_CHECK_POOL=1` (the pool audit).
- Anything guest-visible: parity with the VM, not golden files: BusyBox suite (the same 13 failures), scoped libc-test (12 and 12), the step 7 Python suite and tree hash, `go build`, `go test`, `cargo build` output equal. `scripts/gates.sh` runs the first three and writes one line each to `build/gates-NAME/gates.log`; it also runs the fixtures on native Linux (`fixtures`) and the boundary probes (`boundary`).
- The store: kill tests with `fsck`, and the 100 install/uninstall cycles staying flat.
- Hand back only after reviewing your own diff as an adversary would: what input breaks it, which invariant it leans on.

## The phone (the user's daily S24)

- Wait for quiet (the driver checks that the user is idle); mark and repeat any run the user overlapped. Send no key while the user's app is in front.
- Never `monkey` (it turned auto-rotate on). Change no setting, touch no other package.
- `:linux` holds a partial wake lock while a command runs; without it the phone slept 112 s inside one `bc` run (`628242f`). Record charger, battery and temperature per run.
- The S24's adb host is private and lives outside the repository: `PL_S24_HOST`, or the first line of `~/.config/pi-linux/s24-host` (`scripts/s24-host.sh`). Wireless adb ports change; find the new one. If adb stays lost past the brief's limit, stop and report what is left on the phone.
- Clean up after every session: stop the service, clear the test app's data, remove `/data/local/tmp/pi-linux/s24`, and say what was left installed.
- If a destructive command is refused, stop and ask; do not find another way to run it.

## Mistakes we made, and the rule from each

| What we believed | What was true | Rule |
| --- | --- | --- |
| An idle `:linux` lives five minutes ([results.md](docs/results.md#android-hosting-and-s24)) | Android killed it within seconds of a command (decisions D16) | Hosting assumptions are tested on the real phone with the user's apps open |
| `:linux` lost throughput only behind a visible activity | A quarter of the app process in both states; corrected the same day (`da0af32`) | Report only the comparison that was run; name the one that was not |
| A block that stores into its own page runs its old instructions to the end | The store never completed (code-invalidation.md U4, `1de9df9`) | Statements about behaviour get a fixture |
| `code_shared` clears when the fork child is gone | It stayed set forever, forcing whole flushes (code-invalidation.md §2) | Check that every flag has a way back |
| The CODE bit could be set with a blind store | It raced with the fault path setting W (`941d9a8`) | Shared PTE bits change by compare-and-swap |
| The bytes of unlinked files could wait for the next reopen | A long-lived instance kept every replaced file; now reclaimed after the last reference by ext4's orphan model (`95360ee`, design.md §4) | Take durability semantics from a documented real file system, not from what is convenient |
| The register map from static counts suits all code | Go names x27 and x28 constantly; both are spilled ([translation-cost.md](docs/translation-cost.md)) | Re-check static choices with dynamic counts of the real workload |
| The lock was busy with work | It was busy with futile wake-ups ([kernel-lock.md](docs/kernel-lock.md) §1) | Measure who waits and why before splitting a lock |
