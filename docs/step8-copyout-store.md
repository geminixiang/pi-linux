# Step 8 follow-up: copy-out stops and StoreFs reopen

## Copy-out

For ordinary output syscalls the kernel first tries without a stop. Under the kernel lock, every output page must have a writable PTE and an exclusively owned private frame, without CODE. A write into an executable VMA that can still share a fork arena also uses the stopped path. The direct copy changes no PTE, permissions, frame identity or translation. The runner cannot mark the PTE CODE while it has W; a guest racing the copied bytes is still a guest race.

A blocked wait has no output and takes no stop. A slow destination retries under the existing lease stop and uses the old fault/COW/invalidation path. For multi-output operations all destinations are checked before publishing the first piece. A syscall that consumes host data or a connection first checks the bounded maximum span; inherited stdio retains already-read bytes for the retry. This can cause a conservative stop on an unsafe socket buffer even if the read would have been short. Mapping changes, fork, signal-frame handling and `membarrier` retain their existing rules. No shared file page cache was added.

`tests/step8-copyout.S` starts a guest sibling that stays in translated code. It observes a prefaulted private write, runs changed instructions after a CODE-page write, and observes a parent COW write while the fork child retains its old bytes. The VM passed the behavioral fixture. On the Mac the original code recorded three `read` stops; the new gate requires exactly two. Both stopped a live runner in the recorded sample. The separate grouped-output regression proves a deferred copy did not publish an earlier valid buffer.

## StoreFs clean reopen

A clean checkpoint now leaves a durable `meta/clean` marker. Ordinary open with that marker and an empty journal validates the metadata table but does not walk the object directory, open live objects or mark them dirty. Zero-link objects from the checkpoint can be removed by inode without walking live objects. Close syncs newly written objects and their directories before publishing metadata as before. Unchanged clean close can leave the checkpoint in place.

Before creating, writing or truncating an object, the first writer durably removes the marker. This is necessary even if the journal is empty: a kill can land after an object extension or creation but before its metadata append. Unmarked stores (including legacy stores), nonempty journals and explicit `fsck` still replay and audit objects. On the unclean path, the existing conservative scan and sync are retained because the journal alone cannot name all in-flight object writes. A store used with an older binary that does not maintain the marker should be checked with `fsck` before reuse.

The clean-open regression proves that explicit `fsck` still detects and repairs an externally shortened object. A second regression drops both metadata records after a creation and extension, leaving an empty journal, and checks that **ordinary** reopen removes the orphan and trims the extension. The original journal-cut, link/rename and size-repair tests still pass. The Step 4 offline APK fixture passed **300/300 host SIGKILL + fsck** trials from independent clean checkpoints, plus the uninterrupted package-install control. Journal lengths were 371–97,465 bytes; `fsck` reclaimed garbage in 77 trials. This is process-kill recovery, not power-loss testing.

## Measurements

The same staged Alpine 3.24.4 roots and the 312 MiB Mac guest pool from [Step 8](step8-results.md#reference-and-inputs) were used. Profiling and quiet timing are separate. The Go build still fails importing archives through unsupported file-backed `MAP_SHARED`, and npm uses the VM-installed dependencies; neither result changes those compatibility findings.

### Profiled stops

Baseline is the previous additive-VM profile. The final sample includes both changes in this follow-up. Drain is summed across stops and can overlap across guest address spaces.

| Measure | `npm test`, before → after | `go build`, before → after |
| --- | ---: | ---: |
| All mm stops | 925,013 → 15,983 | 465,066 → 2,110 |
| Stops with a runner | 76,204 → 1,208 | 96,245 → 1,345 |
| Aggregate drain | 5.839 → 0.030 s | 9.499 → 0.061 s |
| `epoll_pwait` | 901,566 → 4 | 87,586 → 0 |
| `clock_gettime` | 6,164 → 0 | 116,142 → 0 |
| `wait4` | 2 → 0 | 241,307 → 0 |
| `read` | 306 → 28 | 4,601 → 499 |

The translated sibling fixture also passed 25 consecutive profiled runs with exactly two `read` stops each. `make check` passed, including 41 Rust tests and the Android cross-build. Evidence: `build/step8/followup/{additive,copyout,copyout-clean}/`, `copyout-{red,green}.wall`, `copyout-store-final-check.log` and `clean-store-kills/kills.jsonl`.

### Quiet timing

Three new serial Mac / VM pairs per check. No Android emulator appeared at any timing checkpoint. Staging, cache resets and the first legacy StoreFs recovery are outside the timed commands. Mac wall includes open, command and close; VM time includes `chroot`, not Docker RPC. `npm test` and `cargo test` passed one test each in every pair. The historical comparisons were three `go version` pairs, three cold-target `cargo test` pairs and two staged `npm test` pairs; they are not same-session A/B measurements.

| Check | Previous VM / Mac | Final VM / Mac | Mac improvement |
| --- | ---: | ---: | ---: |
| `go version` | 3.2 / 482.5 ms | 4.8 / 94.5 ms | 5.1× |
| Cold-target `cargo test` | 0.183 / 4.242 s | 0.201 / 2.188 s | 1.9× |
| Staged `npm test` | 0.194 / 16.939 s | 0.170 / 4.715 s | 3.6× |

For `go version`, Mac open / command / close medians moved from **163.2 / 29.9 / 225.1 ms** to **21.5 / 29.7 / 44.6 ms**. Phase medians are independent. The runner still writes one resolver file during open, so the measured close is not an unchanged-store no-op. The complete transcripts and emulator checks are in `build/step8/followup/copyout-clean-quiet/`.
