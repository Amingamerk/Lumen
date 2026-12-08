# RAM baseline

Measured with [`scripts/ram-run.ps1`](../scripts/ram-run.ps1) and [`scripts/measure-ram.ps1`](../scripts/measure-ram.ps1) (summed `WorkingSetPrivate` across `lumen.exe` and every descendant process). MB means 1,048,576 bytes.

Hard caps: **<= 200 MB** idle and while playing a 5,000-row playlist (soft targets ~100 MB idle, ~150 MB playing; raised from 100 / 150 MB on 2026-11-28), and **<= 550 MB** while the hidden Spotify playback window is open ([ADR 0004](adr/0004-spotify-playback-web-player.md)).

## Trend across milestones (3-launch medians, release builds)

| Milestone | Date | Commit | Idle (Home) | 5,000-row list | Playing (5k list) | Idle after play | Resolve peak (#78) | CPU (min) |
|---|---|---|---|---|---|---|---|---|
| **M0** (spike #3) | 2026-11-26 | spike #3 | 72.2 MB | 74.2 MB | ~87.3 MB est. | - | ~298 MB est. | - |
| **M1** (shell) | 2026-11-27 | `chore/43` | 93.1 MB | 93.2 MB | - | - | - | - |
| **M2** (YTM) | 2026-11-27 | `ab13adf` | 97.7 MB | 99.6 MB | 129.5 MB | 127.9 MB | 397.4 MB | 0.2 % |
| **M3** (library) | 2026-11-28 | `5963fa9` | 98.4 MB | 99.8 MB | 126.4 MB | 121.2 MB | 393.7 MB | 0.1 % |
| **M4** (queue) | 2026-11-29 | `55e5258` | 101.3 MB | 100.2 MB | 124.0 MB | 124.3 MB | 365.8 MB | 0.2 % |
| **M5** (Spotify import) | 2026-11-29 | `a6dddc3` | 97.5 MB | 102.7 MB | 121.8 MB | 123.4 MB | 339.5 MB | 0.2 % |
| **M7** (SoundCloud) | 2026-11-30 | `7635bc2` | 102.5 MB | 104.7 MB | 130.5 MB | 131.1 MB | 364.3 MB | 0.3 % |
| M9 / M6 (`dev`) | 2026-12-01 | `7a95e91` | 105.0 MB | 107.4 MB | 125.9 MB | 123.4 MB | 355.2 MB | 0.2 % |
| M9 / M6 sign-off (`dev` + #283) | 2026-12-04 | `8753585` | 106.7 MB | 108.5 MB | 134.5 MB | 136.4 MB | 361.1 MB | 0.2 % |
| **M8** (polish) | 2026-12-07 | `6dd06b3` | **108.0 MB** | **111.2 MB** | **132.7 MB** | **133.8 MB** | **424.1 MB** | **0.1 %** |
| Redesign (`dev`) | 2026-12-08 | `14497aa` | 110.6 MB | 113.1 MB | 138.4 MB | 141.7 MB | 403.3 MB | 0.2 % |

---

## Redesign check (2026-12-08, #381)

Release build of `dev` at `14497aa` (after the full UI redesign, #370-#380). YouTube scenarios and Spotify run 1 from one 3-launch `scripts/ram-run.ps1` (12:35). Its Spotify run 2 failed (the song did not start within 30 s, the button was found, so no UI Automation name changed), the same stop as in the Milestone 8 check. Spotify runs 2 and 3 come from two separate single launches of the same build (12:55, 13:01); the first of those stopped in its YouTube phase ("playback was not advancing"), the second completed. Their YouTube figures are not part of the medians.

| Scenario | Run 1 | Run 2 | Run 3 | Median | Limit | Verdict |
|---|---|---|---|---|---|---|
| Idle, Home | 112.4 MB | 110.6 MB | 109.6 MB | **110.6 MB** | 200 MB | pass |
| 5,000-row playlist open | 115.9 MB | 113.1 MB | 112.7 MB | **113.1 MB** | 200 MB | pass |
| Search + resolve, sampled peak | 426.6 MB | 403.3 MB | 384.0 MB | **403.3 MB** | transient | accepted exception (#78) |
| Playing, 5,000-row playlist open | 140.1 MB | 138.4 MB | 129.5 MB | **138.4 MB** | 200 MB | pass |
| Playing, sampled peak over 30 s | 141.2 MB | 141.3 MB | 133.9 MB | **141.2 MB** | 200 MB | pass |
| CPU, playing, minimized | 0.1 % | 0.2 % | 0.3 % | **0.2 %** | 2 % | pass |
| Idle after playback ended | 143.9 MB | 141.7 MB | 131.7 MB | **141.7 MB** | 200 MB | pass |
| Spotify: start, sampled peak | 507.4 MB | 525.5 MB | 490.6 MB | **507.4 MB** | 550 MB | pass (every launch) |
| Spotify: playing, 5,000-row playlist open | 314.4 MB | 297.7 MB | 291.4 MB | **297.7 MB** | 550 MB | pass |
| Spotify: playing, sampled peak over 30 s | 319.1 MB | 305.6 MB | 298.1 MB | **305.6 MB** | 550 MB | pass |
| Spotify: after the window closed | 114.6 MB | 118.0 MB | 114.4 MB | **114.6 MB** | 200 MB | pass |

**Notes:**
- Every capped scenario passes. Idle sits 2.6 MB and playing 5.7 MB above Milestone 8; the lowest headroom against the 200 MB cap is 50-59 MB (idle after playback, steady playing peak).
- The Spotify start peak is 507.4 MB median, highest single reading 525.5 MB, 24.5 MB under the 550 MB cap (Milestone 8: 499.3 / 508.7 MB).
- The resolve peak (403.3 MB median) is the accepted `yt-dlp` + Deno exception (#78) and is below Milestone 8 (424.1 MB).

---

## Milestone 8 end-of-milestone check (2026-12-07)

Release build of `dev` at `6dd06b3`. YouTube scenarios from one 3-launch `scripts/ram-run.ps1` (20:16). The Spotify phase of that run stopped after its first launch (run 2: the song did not start, no error in the log, memory stayed at 116 MB), so Spotify runs 2 and 3 come from two separate single launches of the same build (20:44, 20:53), as in the Milestone 9 sign-off. Test launches opened on the secondary monitor (#357).

| Scenario | Run 1 | Run 2 | Run 3 | Median | Limit | Verdict |
|---|---|---|---|---|---|---|
| Idle, Home | 108.0 MB | 106.4 MB | 108.6 MB | **108.0 MB** | 200 MB | pass |
| 5,000-row playlist open | 111.7 MB | 109.0 MB | 111.2 MB | **111.2 MB** | 200 MB | pass |
| Search + resolve, sampled peak | 443.9 MB | 424.1 MB | 395.3 MB | **424.1 MB** | transient | accepted exception (#78) |
| Playing, 5,000-row playlist open | 132.7 MB | 135.5 MB | 131.7 MB | **132.7 MB** | 200 MB | pass |
| Playing, sampled peak over 30 s | 136.1 MB | 138.9 MB | 134.4 MB | **136.1 MB** | 200 MB | pass |
| CPU, playing, minimized | 0.2 % | 0.1 % | 0.1 % | **0.1 %** | 2 % | pass |
| Idle after playback ended | 133.8 MB | 131.8 MB | 139.3 MB | **133.8 MB** | 200 MB | pass |
| Spotify: start, sampled peak | 508.7 MB | 499.3 MB | 478.7 MB | **499.3 MB** | 550 MB | pass (every launch) |
| Spotify: playing, 5,000-row playlist open | 299.5 MB | 286.0 MB | 275.0 MB | **286.0 MB** | 550 MB | pass |
| Spotify: playing, sampled peak over 30 s | 305.0 MB | 293.1 MB | 283.9 MB | **293.1 MB** | 550 MB | pass |
| Spotify: after the window closed | 109.2 MB | 111.8 MB | 109.5 MB | **109.5 MB** | 200 MB | pass |

The two single launches also measured the YouTube scenarios (idle 106.0 / 105.9 MB, playing 129.7 / 134.4 MB, resolve peak 382.5 / 421.2 MB); they are not part of the medians above.

**Notes:**
- Every capped scenario passes with at least 62 MB of headroom; idle and playing sit 1-4 MB above the Milestone 9 sign-off.
- The transient resolve peak rose from 361.1 MB to 424.1 MB (single launches 382.5-443.9 MB). It is still the accepted `yt-dlp` + Deno exception (#78), serialized to one resolve at a time; worth a look if it keeps climbing.
- The Spotify start peak rose from 482.8 MB to 499.3 MB (highest single reading 508.7 MB, 41 MB under the 550 MB cap).

---

## Milestone 9 sign-off runs (#197, 2026-12-04)

Release build of PR #283 head `8753585` (merged as `5e6565f`), which keeps the Spotify playback window at the low WebView2 memory target level also through the start press. YouTube scenarios from one 3-launch `scripts/ram-run.ps1`; the Spotify phase from three separate single launches of the same build (14:57, 15:09, 15:20), because the 14:57 run stopped after its first Spotify launch (see below).

| Scenario | Run 1 | Run 2 | Run 3 | Median | Limit | Verdict |
|---|---|---|---|---|---|---|
| Idle, Home | 107.2 MB | 104.8 MB | 106.7 MB | **106.7 MB** | 200 MB | pass |
| 5,000-row playlist open | 108.5 MB | 107.1 MB | 109.6 MB | **108.5 MB** | 200 MB | pass |
| Search + resolve, sampled peak | 374.3 MB | 357.5 MB | 361.1 MB | **361.1 MB** | transient | accepted exception (#78) |
| Playing, 5,000-row playlist open | 134.5 MB | 134.2 MB | 137.2 MB | **134.5 MB** | 200 MB | pass |
| Playing, sampled peak over 30 s | 136.6 MB | 137.0 MB | 138.6 MB | **137.0 MB** | 200 MB | pass |
| CPU, playing, minimized | 0.2 % | 0.2 % | 0.1 % | **0.2 %** | 2 % | pass |
| Idle after playback ended | 136.8 MB | 130.8 MB | 136.4 MB | **136.4 MB** | 200 MB | pass |
| Spotify: start, sampled peak | 478.3 MB | 482.8 MB | 492.5 MB | **482.8 MB** | 550 MB | pass (every launch) |
| Spotify: playing, 5,000-row playlist open | - | 273.3 MB | 280.1 MB | **276.7 MB** (2 runs) | 550 MB | pass |
| Spotify: playing, sampled peak over 30 s | 278.2 MB | 281.4 MB | 288.7 MB | **281.4 MB** | 550 MB | pass |
| Spotify: after the window closed | did not close | 101.8 MB | 108.3 MB | **105.1 MB** (2 runs) | 200 MB | pass |

**Findings:**
- Earlier the same day, `dev` at `b754ab8` (before #283) peaked at 543.0 / 559.8 / 544.4 MB at the Spotify start press; the peak came about 16.5 s into each start, when the window was raised to the normal memory level for the press (GPU process 82.5 MB at the peak against 7.5 MB playing). Keeping the low level through the press removed it, and the song still starts.
- In the 14:57 launch the window did not close within 240 s after the seek to the song's end. Two traced launches could not reproduce it (seek landed, end event counted, window closed 8.0 s after the seek). No trace of the failed launch survives; watch for it.
- `scripts/milestone-check.ps1 -Milestone 9` on the release build of `937df1f` with #286: checks 1-6 and 8 pass, check 7 is skipped by design (mute state cannot be read from outside the app). Check 1 had failed because Spotify now titles the seeded song "Never Gonna Give You Up - 2022 Remaster"; the app's start rule needs the library title, so #287 accepts Spotify's version suffix.

---

## Milestone 9 end-of-milestone check (#197, 2026-12-01)

Release build of `dev` at `7a95e91`, `scripts/ram-run.ps1` (3 launches, plus 3-launch Spotify phase), WebView2 158.0.4370.45.

| Scenario | Run 1 | Run 2 | Run 3 | Median | Limit | Verdict |
|---|---|---|---|---|---|---|
| Idle, Home | 105.0 MB | 101.9 MB | 107.1 MB | **105.0 MB** | 200 MB | pass |
| 5,000-row playlist open | 107.4 MB | 101.8 MB | 108.3 MB | **107.4 MB** | 200 MB | pass |
| Search + resolve, sampled peak | 355.2 MB | 382.9 MB | 354.2 MB | **355.2 MB** | transient | accepted exception (#78) |
| Playing, 5,000-row playlist open | 122.6 MB | 125.9 MB | 128.0 MB | **125.9 MB** | 200 MB | pass |
| Playing, sampled peak over 30 s | 124.9 MB | 127.9 MB | 130.8 MB | **127.9 MB** | 200 MB | pass |
| CPU, playing, minimized | 0.2 % | 0.2 % | 0.1 % | **0.2 %** | 2 % | pass |
| Idle after playback ended | 123.4 MB | 87.1 MB | 126.2 MB | **123.4 MB** | 200 MB | pass |
| Spotify: start, sampled peak | 619.1 MB | 548.0 MB | 539.2 MB | **548.0 MB** | 550 MB | median pass (2.0 MB spare; run 1 cold peak 69.1 MB over) |
| Spotify: playing, 5,000-row playlist open | 309.8 MB | 280.4 MB | 281.1 MB | **281.1 MB** | 550 MB | pass |
| Spotify: playing, sampled peak over 30 s | 314.0 MB | 292.0 MB | 291.1 MB | **292.0 MB** | 550 MB | pass |
| Spotify: after the window closed | 109.7 MB | 109.0 MB | 111.1 MB | **109.7 MB** | 200 MB | pass |

**Key findings from #197 (2026-11-30 / 2026-12-01):**
- Initial `a46ebc3` Spotify playback peaked at 721.4 MB (526.7 MB playing). Setting the hidden playback webview unseen (`SetIsVisible(false)`) with a low memory target level during load and playback, switching to visible + normal target only during the start press (an unseen webview never starts playback), and passing `--optimize-for-size` cut steady playback to **281.1 MB** and median start peak to **548.0 MB** (~0.5 s spike).
- **Still open in #197:** run 1 (cold window) still spiked to 619.1 MB; reused-window second-song start peak is unmeasured; and `scripts/milestone-check.ps1 -Milestone 9` hung right after reopening the app on the kept `--list` library.

---

## Milestone 7 (SoundCloud, 2026-11-30)

Release build of `dev` at `7635bc2`, 3 launches via `scripts/ram-run.ps1`.

| Scenario | Run 1 | Run 2 | Run 3 | Median | Limit | Verdict |
|---|---|---|---|---|---|---|
| Idle, Home | 101.6 MB | 102.5 MB | 104.2 MB | **102.5 MB** | 200 MB | pass |
| 5,000-row playlist open | 101.5 MB | 104.7 MB | 105.9 MB | **104.7 MB** | 200 MB | pass |
| Search + resolve, sampled peak | 359.9 MB | 364.3 MB | 370.2 MB | **364.3 MB** | transient | accepted exception (#78) |
| Playing, 5,000-row playlist open | 118.2 MB | 130.5 MB | 132.0 MB | **130.5 MB** | 200 MB | pass |
| Playing, sampled peak over 30 s | 119.7 MB | 133.2 MB | 134.7 MB | **133.2 MB** | 200 MB | pass |
| CPU, playing, minimized | 0.3 % | 0.3 % | 0.3 % | **0.3 %** | 2 % | pass |
| Idle after playback ended | 115.0 MB | 132.0 MB | 131.1 MB | **131.1 MB** | 200 MB | pass |

---

## Milestone 5 (Spotify import and matching, 2026-11-29)

Release build of `dev` at `a6dddc3` (+ #141 `--list` no-match flag), 3 launches via `scripts/ram-run.ps1`.

| Scenario | Run 1 | Run 2 | Run 3 | Median | Limit | Verdict |
|---|---|---|---|---|---|---|
| Idle, Home | 97.5 MB | 97.5 MB | 99.0 MB | **97.5 MB** | 200 MB | pass |
| 5,000-row playlist open | 102.7 MB | 101.7 MB | 103.8 MB | **102.7 MB** | 200 MB | pass |
| Search + resolve, sampled peak | 339.5 MB | 360.6 MB | 326.9 MB | **339.5 MB** | transient | accepted exception (#78) |
| Playing, 5,000-row playlist open | 121.8 MB | 122.2 MB | 115.2 MB | **121.8 MB** | 200 MB | pass |
| Playing, sampled peak over 30 s | 124.3 MB | 125.2 MB | 117.9 MB | **124.3 MB** | 200 MB | pass |
| CPU, playing, minimized | 0.3 % | 0.2 % | 0.2 % | **0.2 %** | 2 % | pass |
| Idle after playback ended | 135.6 MB | 123.4 MB | 117.2 MB | **123.4 MB** | 200 MB | pass |

---

## Milestone 4 and resolve-peak study (#78, 2026-11-29)

Release build of `dev` at `55e5258`, 3 launches via `scripts/ram-run.ps1`.

| Scenario | Run 1 | Run 2 | Run 3 | Median | Limit | Verdict |
|---|---|---|---|---|---|---|
| Idle, Home | 102.7 MB | 100.6 MB | 101.3 MB | **101.3 MB** | 200 MB | pass |
| 5,000-row playlist open | 102.1 MB | 98.6 MB | 100.2 MB | **100.2 MB** | 200 MB | pass |
| Search + resolve, sampled peak | 365.8 MB | 367.5 MB | 365.7 MB | **365.8 MB** | transient | accepted exception (#78) |
| Playing, 5,000-row playlist open | 124.8 MB | 123.8 MB | 124.0 MB | **124.0 MB** | 200 MB | pass |
| Playing, sampled peak over 30 s | 126.6 MB | 127.3 MB | 126.4 MB | **126.6 MB** | 200 MB | pass |
| CPU, playing, minimized | 0.4 % | 0.2 % | 0.1 % | **0.2 %** | 2 % | pass |
| Idle after playback ended | 123.4 MB | 125.4 MB | 124.3 MB | **124.3 MB** | 200 MB | pass |

**Resolve-peak findings (#78, accepted exception 2026-11-29):**
- Setting `DENO_V8_FLAGS=--optimize-for-size,--single-threaded-gc` cut pre-resolve peaks while playing from 407.6 / 418.1 MB (warm/cold) to **379.3 / 368.2 MB** (~2.4 s above 200 MB) and idle resolves from 405.0 MB to **351.2 MB**.
- It cannot be brought under 200 MB while `yt-dlp` spawns Deno per resolve (playing app + `yt-dlp` alone is ~210 MB, plus V8 parsing YouTube's player script). Resolves remain strictly serialized, one at a time.

---

## Milestones 0 to 3 (historical baselines)

- **Milestone 3 (2026-11-28, `5963fa9`):** Idle Home **98.4 MB**, 5k list **99.8 MB**, playing **126.4 MB**, steady peak **127.9 MB**, CPU **0.1 %**, idle after **121.2 MB**, resolve peak **393.7 MB**. Replaying a cached stream after restart spawned no `yt-dlp`.
- **Milestone 2 (2026-11-27, `ab13adf`):** Idle Home **97.7 MB**, 5k list **99.6 MB**, playing **129.5 MB**, idle after **127.9 MB**, CPU **0.23 %**, resolve peak **397.4 MB** (387.1-415.3 MB for ~5.5 s), YTM login window peak **143.8 MB** (returned to <= 100 MB within 23 s on 2 of 3 launches; 101.0 MB on 3rd). Owner accepted the transient resolve peak and idle-after readings on 2026-11-27, and raised the hard cap to 200 MB on 2026-11-28.
- **Milestone 1 (2026-11-27, `chore/43`):** Idle Home **93.1 MB**, 5k list **93.2 MB**, end-to-end scroll **99.2 MB** (97.2 MB settled), page browsing **108.7 MB** (104.6 MB settled).
- **Milestone 0 (2026-11-26, spike #3):** Idle Home **72.2 MB** (7 processes: browser 25.1, GPU 18.8, renderer 12.9, network 6.3, app 4.2, storage 2.7, crashpad 2.0 MB), 5,000-row virtualized list **74.2 MB**, playing estimate **~87.3 MB** (+13.1 MB from libmpv spike #2). Login spikes (#4-#6) idled at **72.9-76.6 MB** (one early SoundCloud reading **80.5 MB**; SoundCloud login window peaked at 178.6 MB and returned to 82.4 MB after 120 s; Google sign-in peaked at 203.9 MB with DevTools port on).
