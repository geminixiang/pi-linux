# Decisions by the user

| Date | Decision | Source |
| --- | --- | --- |
| 2026-11-18 | Build our own in-process Linux from the idea, clean room, MIT, only what pi needs (busybox, apk, Python, git, curl). | — |
| 2026-11-19 | A test app may be installed on the S24; build and measure both hostings before choosing. | — |
| 2026-11-20 | Host pi-linux in a separate service process `:linux`: foreground only while a command runs, closed after about five idle minutes, owns each command's output (spool) and exit status, holds its own partial wake lock. | [hosting-recommendation.md](hosting-recommendation.md) §1 |
| 2026-11-20 | Bundle the pinned Alpine archive in the APK; import on the first Bot command. | [hosting-recommendation.md](hosting-recommendation.md) §2 |
| 2026-11-20 | Default `ram_bytes = clamp(MemTotal / 8, 256 MiB, 1 GiB)`. | [hosting-recommendation.md](hosting-recommendation.md) §3 |
| 2026-11-20 | The 60-minute screen-off check of `:linux` (hosting-recommendation §4 row 1) waits until the user is home with the S24 on Wi-Fi. | — |
