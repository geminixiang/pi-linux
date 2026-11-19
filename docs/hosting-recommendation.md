# Hosting recommendation: how pi mobile should host pi-linux

Written 2026-11-20 by an independent reviewer. Inputs: `docs/design.md` (§7), `docs/design-notes.md`, all of `docs/step3-results.md`, and three read-only files from pi mobile (`docs/architecture.md`, the Android manifest, `AgentService.kt`). To interpret the background runs I also read the step 3 test app's manifest and its two service classes, and I looked at the size of a local pi mobile release APK. No code was changed. Each claim is marked *measured* (from `step3-results.md` unless another source is named), *inferred*, or *judgement*.

## Summary

Host pi-linux in a separate service process (`:linux`) that owns each command from start to exit status, runs as its own foreground service only while a command runs, and is closed after a few idle minutes. The measured price is small for an assistant whose turns take seconds: +10.6 ms per warm command, +67 ms cold, half the stdout throughput (still 256 MB/s) and about 15 MiB. What it buys is that a translator fault, or Android reclaiming up to 1 GiB of guest memory, takes down the guest and not the assistant. The background data does not favour either hosting: both finished 2 of 2 screen-off runs. Bundle the pinned Alpine archive in the APK (+4.96 MB, about a third more than today's 14.1 MB APK) so the first command works offline. Default `ram_bytes` to one eighth of the device's `MemTotal`, at least 256 MiB and at most 1 GiB. The finding most likely to reverse the hosting choice is whether `:linux` keeps foreground priority on its own for runs longer than six minutes; step 3 did not show that, and the existing recheck script with a longer workload would.

## 1. Where the library runs

**Recommendation.** A manifest-declared service with `android:process=":linux"`, as §7 of the design proposes, with two additions the step 3 data argues for: the service owns the command's output, and it is a foreground service only while a command runs.

### What was measured, and what it is worth to pi

| Factor | In-process | `:linux` | Weight for pi (*judgement*) |
| --- | --- | --- | --- |
| Warm `busybox true`, median | 7.5 ms | 18.2 ms | None. A Bot command sits between two model calls. |
| Cold, median | 52.6 ms | 119.9 ms | None. Paid once per burst of commands. |
| 64 MiB over stdout, median | 512 MB/s | 256 MB/s | None. Bot output is kilobytes and then crosses the plugin bridge to the WebView, which was not measured and is surely slower than either. |
| Memory, PSS | baseline | +14.2 MiB idle, +16.4 MiB active | Small: 0.2% of the S24's 6.95 GiB, and only while the process exists. |
| Panic, or wild store with guard on | host survives, instance fails | same | Equal, in a bare test app. |
| Wild store with guard off | main died | `:linux` died, main got a Binder disconnect, next command worked after 122 ms | Decisive. |
| Screen-off run, host-owned | 2 of 2 finished | 2 of 2 finished; in one, main was killed (`LOW_MEMORY`) and `:linux` finished 24 s later | Equal on completion. Shows the two processes fail independently. |

### Why separate (*judgement*, from the measured rows)

- **The failure pi cannot repair is the one only `:linux` contains.** In-process, the unguarded fault killed main. The 44 ms "recovery" in that row excludes the app restart; for pi the restart is the whole app, the WebView and a resumed turn, in front of the user. The translator is at step 3 of 7; threads, network, crypto and Python are still to be written, so new generated-code paths keep arriving.
- **The guard is not a substitute yet.** It passed 5 of 5 in a test app with no WebView. pi's main process also hosts the WebView's browser side and every plugin, and nobody has run the guard there. By the results' own statement it does not cover a store that succeeds at a wrong mapped address; in main that would be silent corruption of the assistant's own state, in `:linux` it is limited to the guest and its store.
- **Memory has a blast radius too.** The guest may touch up to `ram_bytes`. In-process, that memory makes main the large process (*measured*: 226.9 MiB PSS while the guest touched 200 MiB). If Android must reclaim it, I expect it to take the process that holds it; with `:linux` that is the command, and the Bot can tell the user what happened. This is *inferred*, not measured: no system-wide pressure was induced (§4).
- **The cost side is real but small.** Every measured penalty is below what a user can perceive in an agent turn.

Background survival does **not** decide this. In the recheck the foreground service lived in the hosting process, so in the service trials main had nothing keeping it alive and was cached; that is why it could be killed. In pi, main holds `AgentService` (foreground, with a wake lock) during a turn, so main dying mid-turn should be rarer than in trial 2. The trial shows `:linux` *can* outlive main, not that pi will often need it.

### The variant: foreground only while a command runs

- Bind `:linux` on the first command. Start it as a foreground service (`specialUse`, its own subtype text) when a command starts and stop that when the last command exits.
- After about five idle minutes, `pl_close` and unbind, and let Android reclaim the process. The next command pays the cold 120 ms. Process exit is also the one sure way to return the guest's high-water memory (§4).
- `:linux` must hold its own partial wake lock while a command runs. The lock in `AgentService` dies with main. The step 3 app holds none (*checked in its sources*), and two of the four recheck runs lost 9.8 s and 51.6 s to suspend (*measured*).

### Engineering cost in pi

1. **Manifest and process hygiene.** One service entry. pi's manifest declares no custom `Application` class, so `:linux` starts bare; it must never touch WebView or Capacitor (a second process using the same WebView data directory is an error on Android).
2. **Binder interface.** Step 3 used a `Messenger` and passed pipe descriptors; that is enough. Surface: `start(argv, env, cwd) → id`, `attach(id, offset)`, `kill(id)`, `list()`, and the file calls of §7. File contents should travel as descriptors, not as Binder payloads (transactions are limited to about 1 MB).
3. **The service owns the output.** In the first harness main held the pipe read ends and wrote the result, and both service-hosted results were lost when main disappeared (*measured*). So `:linux` must drain stdout and stderr itself into a bounded spool in app-private storage, persist the exit status, and forward to main when main is attached. This is the same shape pi already uses for commands on a computer (`held.go`: the executor holds the session, the phone reattaches and gets the remaining output and the exit code), so the Bot-side semantics exist.
4. **Lifecycle.** Restart and reopen on Binder death; map `PL_E_FAILED` and a dead process to one tool error the model can read; a second ongoing notification unless both services share notification id 1 (to confirm).
5. **Starting a foreground service from the background.** A command that begins minutes into a scheduled, screen-off turn must start the `:linux` foreground service while the app has no visible activity. Whether Android 16 allows that because `AgentService` is already in the foreground was not tested (§4). The fallback is to start both services together when a turn begins for a Bot that has the Linux tools.

### What happens to the agent loop when main dies anyway

The agent loop is JavaScript in the WebView; it dies with main. `:linux` surviving is worth nothing to the user unless three things are built: the spool in point 3; a wake-up, where `:linux`, still in the foreground, starts main when the command ends with no client attached (schedules already wake the app, so I assume a headless path exists; I did not verify it); and a `bash` tool that, on `harness.resume()`, reattaches by session id instead of reporting `Tool bash was interrupted`. Until those exist, a dead main means a lost turn in both hostings, and `:linux` only guarantees that the command itself was not cut in half. I recommend fixing the interface shape (session ids, attach, spool) now, because changing a Binder contract later is the expensive part, and building the wake-up and resume second.

**If the cost is too high for a first release** (*judgement*): in-process with the guard on is defensible only after the guard test in §4 passes inside pi's real main process, and only for commands short enough that the user is watching.

## 2. The rootfs: in the APK

**Recommendation.** Bundle the pinned archive (and the BusyBox and musl needed to unpack it) as APK assets, verify the pinned hash, and import on the first Bot command rather than at app start.

- **Size** (*measured*): +4,964,631 bytes (5,600,130 against 635,499). The local pi mobile store release APK is 14,087,114 bytes, so this is about +35%. Noticeable, not disqualifying. Treat it as the upper bound: it includes standalone BusyBox and musl copies that the step 3 importer did not read.
- **First-run time** (*measured*): import plus store open took a median 270 ms bundled and 259 ms for the pushed archive. Transport is the only difference, and the 1.16 s push is a local ADB copy, not a download. A real download adds a network round trip, a progress state, retry and resume, and a place to host the file. Either way the hash is pinned in the APK.
- **Offline first use** (*judgement*): this decides it. pi's own architecture notes record how often the phone's network is absent or half-working. An assistant whose first shell command fails because a 5 MB file could not be fetched breaks the daily-use goal; 5 MB of APK does not.
- **Google Play policy, as I understand it; I have not re-read the current text and I am not certain.** Play forbids an app from downloading executable code from outside Play, with an exception for code that runs in a virtual machine or interpreter with limited access to Android APIs. Guest binaries are never executed by Android; our translator runs them, which fits the spirit of the exception, but they are ELF files of native instructions and a reviewer could read the rule the other way. Bundling keeps the base system inside the reviewed APK and is the safer reading. It does not settle the question: `apk add python3 git curl` downloads executables by design, so a Play build must face the policy at step 7 regardless. Today's pi mobile is installed directly (its notes say so, and the manifest requests permissions Play would not grant it), so Play is not the binding constraint now.
- **Variant for a Play build**: an install-time asset pack is delivered by Play with the app and is present offline at first launch. Worth it only if base APK size becomes a problem.

What step 3 did not measure here: the import was a HostFs copy using the system `tar`. The step 4 install writes through `pl_file_write` and unpacks with the guest's own `busybox tar` into the journalled store; its time is unknown (§4). Also undecided in both variants: what happens to an existing writable store when an app update carries a newer base.

## 3. The default `ram_bytes`

**Rule.** `ram_bytes = clamp(MemTotal / 8, 256 MiB, 1 GiB)`, with `MemTotal` from `/proc/meminfo`, rounded down to a whole MiB. pi may raise it per Bot later; the default should not be the tested maximum.

| Device | `MemTotal` | Step 3 default | This rule |
| --- | ---: | ---: | ---: |
| S24 | 6.95 GiB | 1 GiB (14% of RAM) | 889 MiB |
| 16 KiB emulator | 2.44 GiB | 1 GiB (41% of RAM) | 312 MiB |
| a phone showing 11 GiB | — | 1 GiB | 1 GiB |

Reasoning:

- **The pool is a cap, not a reservation** (*design*, and consistent with the *measured* 17 MiB idle PSS with a 1 GiB pool). A large default costs nothing until a guest touches the memory. So the only question is how much damage a runaway or simply large guest may do before it is stopped.
- **The cap works** (*measured*): 1,021 MiB passed and 1,022 MiB failed, in both hostings on both devices; the guest got wait status 9 and the host process lived. Hitting the cap is therefore a clean, explainable failure the Bot can report. Exceeding what the phone can spare is not: Android chooses the victim, and it may be the user's other apps, or pi's own WebView renderer, which holds the agent loop.
- **The costs are asymmetric** (*judgement*): too small a cap fails one command with a readable status; too large a cap can kill the assistant. Lean small.
- **1 GiB is too much for a 2.44 GiB device** (*weakly supported*): the emulator's `:linux` process died once between successful allocation samples with no recorded cause, and did not in the final run. One unexplained death at 41% of RAM is a hint, not a result.
- **One eighth is a judgement, not a derived number.** The data cannot tell 889 MiB from 1 GiB on the S24. The design's own estimate for Python plus git is 100–300 MiB (not measured), which fits under 312 MiB on the smallest device tested, with little margin.

Before trusting the rule, measure:

1. **What the target workloads actually need.** Record the pool's high-water mark at `pl_close` for `apk add python3 git curl`, a Python import-heavy script, and a `git clone`. If the peak exceeds about 250 MiB, the floor and the fraction are both too low and must be raised from that number, not from this document.
2. **The cap at sizes other than 1 GiB.** The boundary was verified only for the default pool. Rerun the allocation fixture with 312 MiB and 889 MiB.
3. **Who dies under real pressure** with the guest at its cap, in pi's real set of processes (main, WebView renderer, `:linux`), on the S24 and on a device with 4 GiB or less (§4, row 2).
4. **Whether memory comes back** after the guest exits, on 4 KiB and 16 KiB hosts (§4, row 8).

## 4. What the measurements did not establish

Sample sizes: timings are n=5 on one phone; background survival is two runs per hosting; one Samsung phone and one emulator. Rows are ordered by how likely each is to change a recommendation.

| # | Not established | What it could reverse | Cheapest test |
| --- | --- | --- | --- |
| 1 | That `:linux` keeps foreground priority alone for a long run. The recheck runs lasted 155–370 s. In the first harness `:linux` fell from 200 to 905 and vanished at about 9.5 and 25 min; the test service stops itself after replying, so this may only mean the command ended, but it was not shown. In-process did hold 200 for 29 min. | Hosting, for long commands. | `recheck-step3-background.sh … run` with about 6× the iterations and a 60-minute window, three trials per hosting, sampling `oom_score_adj` for both processes; in one service trial run `am kill` on main at minute 2. |
| 2 | Survival under system-wide memory pressure. Only app-targeted trim requests were sent, and repeats were rejected. | Hosting and `ram_bytes`. | A second debug app that touches native memory in 100 MiB steps until processes are killed, while the fixture holds 200 MiB and then the cap; read `dumpsys activity exit-info` for the order of deaths, both hostings. |
| 3 | The fault guard inside pi's real main process (WebView, Capacitor, ART's handler chain). | Makes in-process defensible if it passes; rules it out if it fails. | Load `libpilinux.so` into a pi debug build, run the two injected faults five times with the guard on, then confirm a deliberate native crash still yields a normal tombstone. |
| 4 | That pi can resume a turn after main restarts and collect a finished command exactly once. | The value of survival in `:linux` (not containment). | A pi contract test with a fake held session: kill main during `bash`, relaunch, assert one tool result with the exit code. |
| 5 | Starting the `:linux` foreground service from a background turn. | The "only while a command runs" variant. | In a schedule-triggered turn with the screen off, start a command two minutes in; look for `ForegroundServiceStartNotAllowedException`. |
| 6 | Step 4 costs: `pl_open` with journal replay, and the first install through the guest's `tar`. | Closing the instance when idle; importing lazily. | After step 4, time a cold `pl_open` on a store holding the Python and git tree, and the first install, on the S24. |
| 7 | Peak guest memory of real workloads. | The `ram_bytes` floor and fraction. | Log the pool high-water mark (§3, item 1). |
| 8 | Whether host memory returns after a command. The tables show idle-after-open and active, never after-exit; the design is unsure for 16 KiB hosts. | How long an idle instance may stay open; in-process would keep the peak in main. | `dumpsys meminfo` before, during and one minute after the 200 MiB fixture, on the S24 and the emulator. |
| 9 | Why the same workload took 155–514 s of wall time and 154–282 s of guest CPU with the screen off. Suspend explains only part. | Whether long commands finish in useful time in either hosting. | Three runs with a partial wake lock held by the hosting process and three without; then with the battery-optimisation exemption on and off. |
| 10 | Any other vendor, Android version or RAM size. | Everything above. | Run the recheck and the allocation fixture on one non-Samsung phone and one with 4 GiB or less. |
| 11 | Play's reading of downloaded guest binaries and of a second `specialUse` service. | Rootfs delivery, for a Play build only. | Read the current policy text; put the store flavour on an internal testing track with the declarations filled in. |
| 12 | End-to-end latency and throughput through pi's plugin bridge into the WebView. | Nothing, if the bridge dominates as expected. | Stream 1 MiB and 64 MiB from `busybox cat` to a JavaScript callback in a pi debug build, both hostings. |

If row 1 shows `:linux` cannot stay in the foreground once main is gone, and the cause is not simply the test service stopping itself, I would reverse to in-process for long commands and keep `:linux` for containment of short ones only. If row 3 passes, in-process becomes a defensible first release for short commands and the separate process a later hardening step. Nothing in the data argues for downloading the rootfs.
