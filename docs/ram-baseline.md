# RAM baseline

Measured with [`scripts/measure-ram.ps1`](../scripts/measure-ram.ps1) (summed `WorkingSetPrivate` across the app and every descendant process). MB means 1,048,576 bytes.

## Milestone 9 end-of-milestone check (#197, 2026-12-01)

Release build of `dev` at `7a95e91`, `scripts/ram-run.ps1` (3 launches, then the Spotify phase with 3 launches, 3
Spotify starts), WebView2 158.0.4370.45. MB means 1,048,576 bytes.

| Scenario | Run 1 | Run 2 | Run 3 | Median | Limit | Verdict |
|---|---|---|---|---|---|---|
| Idle, Home | 105.0 MB | 101.9 MB | 107.1 MB | **105.0 MB** | 200 MB | pass |
| 5,000-row playlist open | 107.4 MB | 101.8 MB | 108.3 MB | **107.4 MB** | 200 MB | pass |
| Search + resolve, sampled peak | 355.2 MB | 382.9 MB | 354.2 MB | **355.2 MB** | transient | accepted exception (#78) |
| Playing, 5,000-row playlist open | 122.6 MB | 125.9 MB | 128.0 MB | **125.9 MB** | 200 MB | pass |
| Playing, sampled peak over 30 s | 124.9 MB | 127.9 MB | 130.8 MB | **127.9 MB** | 200 MB | pass |
| CPU, playing, minimized | 0.2 % | 0.2 % | 0.1 % | **0.2 %** | 2 % | pass |
| Idle after playback ended | 123.4 MB | 87.1 MB | 126.2 MB | **123.4 MB** | 200 MB | pass |
| Spotify: start, sampled peak | 619.1 MB | 548.0 MB | 539.2 MB | **548.0 MB** | 550 MB | median pass, 2.0 MB spare; run 1 was 69.1 MB over |
| Spotify: playing, 5,000-row playlist open | 309.8 MB | 280.4 MB | 281.1 MB | **281.1 MB** | 550 MB | pass |
| Spotify: playing, sampled peak over 30 s | 314.0 MB | 292.0 MB | 291.1 MB | **292.0 MB** | 550 MB | pass |
| Spotify: after the window closed | 109.7 MB | 109.0 MB | 111.1 MB | **109.7 MB** | 200 MB | pass |

The Spotify start peak sits at the cap: the median has 2.0 MB spare and the first launch (a cold window) went over
the cap. The start peak lasts about half a second. The second-song start peak of a reused window (#197 follow-up 1)
was not measured. `scripts/milestone-check.ps1 -Milestone 9` hung twice, right after it reopened the app on the kept
library, and was stopped, so its checks did not run.

## Milestone 9: Spotify playback window (#197)

Measured 2026-11-30 with [`scripts/ram-run.ps1`](../scripts/ram-run.ps1) on release builds, WebView2 158.0.4370.45.
MB means 1,048,576 bytes.

### Verdict

**One launch of the committed code passes the 550 MB cap of
[ADR 0004](adr/0004-spotify-playback-web-player.md); the 3-launch Spotify run is still to be done.**

| Scenario | `a46ebc3` (owner run, 1 launch) | #197 (1 launch) | Limit | Verdict |
|---|---|---|---|---|
| Spotify: start, sampled peak | 721.4 MB | **538.7 MB** | 550 MB | pass, 11.3 MB spare |
| Spotify: playing, 5,000-row playlist open | 526.7 MB | **267.1 MB** | 550 MB | pass |
| Spotify: playing, sampled peak over 30 s | 527.4 MB | **278.5 MB** | 550 MB | pass |
| Spotify: after the window closed | 106.6 MB | **99.6 MB** | 200 MB | pass |

The song started, played on, took a seek to near its end, ended, and the window closed. The start was above 500 MB
for about half a second. Whether playback sounds clean with the low memory target was not checked by ear (runs are
at volume 0).

The change: the player's webview loads unseen (`SetIsVisible(false)`, which hiding the window does not do) with a
low memory usage target level; before the press that starts a song it is made seen at the normal level; once the
song plays the level is set to low again. Both windows of the playback profile run V8 with `--optimize-for-size`.

### Launches with a Spotify song (sampled peak over the 30 s around the press)

| Launch | Build | Song started | Peak |
|---|---|---|---|
| Owner run, launch 1 | `a46ebc3` | yes | 721.4 MB (about 670 MB held) |
| Owner run, launch 2 | `a46ebc3` | no | 650.7 MB |
| Trial 1 | unseen throughout, low target, `--disable-gpu`, spare renderer off | no | 500.1 MB |
| Trial 2 | unseen, low target, image requests blocked, process listing | no: the app crashed in `EmbeddedBrowserWebView.dll` | 504.0 MB until then |
| Trial 3 | unseen throughout, low target, `--optimize-for-size` | no | 472.0 MB |
| Trial run, launch 1 | the same, clean | no; the phase stopped here | 424.6 MB |
| Trial 4 | the same with diagnostics, made seen 8 s after the press | yes, 1 s after it was seen | 530.8 MB |
| #197 | the committed code | yes | 538.7 MB |

The image blocking and the process listing of trial 2 were experiments and are not in the code; which of them
crashed the app was not looked into.

### Why songs did not start

- **An unseen webview starts no song.** In trial 4 the page reported itself hidden, and the press brought no licence
  or audio request for 8 s. Both followed within 1 s of the webview being made seen (and its target set to normal;
  the two were changed together, so which one it takes was not separated).
- **Open:** launch 2 of the owner run failed on the unchanged build, which never made the webview unseen. Nothing
  logged that page, and the cause is not known. The restored last song does not explain it: the passing launches
  started the song the account had played last.

### The 200 MB scenarios (3 launches)

From the trial run above, whose app code differs from the committed one only in when the Spotify window is made
seen; these scenarios open no Spotify window.

| Scenario | Run 1 | Run 2 | Run 3 | Median | Limit | Verdict |
|---|---|---|---|---|---|---|
| Idle, Home | 103.8 MB | 103.1 MB | 106.9 MB | **103.8 MB** | 200 MB | pass |
| 5,000-row playlist open | 103.9 MB | 103.4 MB | 106.4 MB | **103.9 MB** | 200 MB | pass |
| Search + resolve, sampled peak | 363.3 MB | 375.4 MB | 352.6 MB | **363.3 MB** | transient | accepted exception (#78) |
| Playing, 5,000-row playlist open | 124.3 MB | 126.1 MB | 126.4 MB | **126.1 MB** | 200 MB | pass |
| Playing, sampled peak over 30 s | 127.4 MB | 129.5 MB | 128.5 MB | **128.5 MB** | 200 MB | pass |
| CPU, playing, minimized | 0.3 % | 0.2 % | 0.2 % | **0.2 %** | 2 % | pass |
| Idle after playback ended | 122.3 MB | 127.5 MB | 123.4 MB | **123.4 MB** | 200 MB | pass |

## Milestone 7 (SoundCloud sign-in, search, playback, import, fallback for unmatched Spotify songs)

Measured 2026-11-30 on a release build of `dev` at `7635bc2` (all of Milestone 7: #149 to #153, #158, #159, #164,
#167), signed in to YouTube Music and SoundCloud, with [`scripts/ram-run.ps1`](../scripts/ram-run.ps1) (`--list`,
Windows UI Automation, 3 launches; the seek guard of #171 applied). MB means 1,048,576 bytes.

### Summary and verdict

**Every budget scenario passes the 200 MB cap on 3-run medians, and idle and playing stay near the soft
targets (100 / 150 MB).**

| Scenario | Run 1 | Run 2 | Run 3 | Median | Limit | Verdict |
|---|---|---|---|---|---|---|
| Idle, Home | 101.6 MB | 102.5 MB | 104.2 MB | **102.5 MB** | 200 MB | pass |
| 5,000-row playlist open | 101.5 MB | 104.7 MB | 105.9 MB | **104.7 MB** | 200 MB | pass |
| Search + resolve, sampled peak | 359.9 MB | 364.3 MB | 370.2 MB | **364.3 MB** | transient | accepted exception (#78) |
| Playing, 5,000-row playlist open | 118.2 MB | 130.5 MB | 132.0 MB | **130.5 MB** | 200 MB | pass |
| Playing, sampled peak over 30 s | 119.7 MB | 133.2 MB | 134.7 MB | **133.2 MB** | 200 MB | pass |
| CPU, playing, minimized | 0.3 % | 0.3 % | 0.3 % | **0.3 %** | 2 % | pass |
| Idle after playback ended | 115.0 MB | 132.0 MB | 131.1 MB | **131.1 MB** | 200 MB | pass |

Compared with Milestone 5: idle +5.0 MB, 5,000-row list +2.0 MB, playing +8.7 MB, idle after playback +7.7 MB. Each
launch played its song within 12 to 13 s of the pick (UI Automation polling included) and left no process behind.
The run measures YouTube Music playback; the Milestone 7 acceptance script played SoundCloud songs in the same build.

## Milestone 5 (Spotify import, matching on YouTube Music, match review)

Measured 2026-11-29 on a release build of `dev` at `a6dddc3` (all of Milestone 5) plus the `--list` change of
#141, signed in to YouTube Music, with [`scripts/ram-run.ps1`](../scripts/ram-run.ps1) (`--list`, Windows UI
Automation, 3 launches). MB means 1,048,576 bytes.

### Summary and verdict

**Every budget scenario passes the 200 MB cap on 3-run medians, and idle and playing stay near the soft
targets (100 / 150 MB).**

| Scenario | Run 1 | Run 2 | Run 3 | Median | Limit | Verdict |
|---|---|---|---|---|---|---|
| Idle, Home | 97.5 MB | 97.5 MB | 99.0 MB | **97.5 MB** | 200 MB | pass |
| 5,000-row playlist open | 102.7 MB | 101.7 MB | 103.8 MB | **102.7 MB** | 200 MB | pass |
| Search + resolve, sampled peak | 339.5 MB | 360.6 MB | 326.9 MB | **339.5 MB** | transient | accepted exception (#78) |
| Playing, 5,000-row playlist open | 121.8 MB | 122.2 MB | 115.2 MB | **121.8 MB** | 200 MB | pass |
| Playing, sampled peak over 30 s | 124.3 MB | 125.2 MB | 117.9 MB | **124.3 MB** | 200 MB | pass |
| CPU, playing, minimized | 0.3 % | 0.2 % | 0.2 % | **0.2 %** | 2 % | pass |
| Idle after playback ended | 135.6 MB | 123.4 MB | 117.2 MB | **123.4 MB** | 200 MB | pass |

Compared with Milestone 4: idle -3.8 MB, 5,000-row list +2.5 MB, playing -2.2 MB. Each launch played its song
within 12 to 13 s of the pick (UI Automation polling included) and left no process behind.

- The sample songs of a `--list` run are Spotify songs, so until #141 the matching queue searched YouTube Music
  for them one by one during such a run. They are now marked as having no match. The 2.9 % and 3.1 % CPU readings
  taken on the match review branch (#140) came from runs with that background matching; it is the likely cause, but
  the old build was not measured again to prove it.
- These figures therefore do not include a matching queue at work, as happens for a while after a real import.

## Milestone 4 (queue, shuffle and repeat, resolving ahead, media keys and overlay, gapless next song)

Measured 2026-11-29 on a release build of `dev` at `55e5258` (#104 to #108, #110, #117, #78), signed in to
YouTube Music, with [`scripts/ram-run.ps1`](../scripts/ram-run.ps1) (`--list`, Windows UI Automation, 3 launches).
MB means 1,048,576 bytes.

### Summary and verdict

**Every budget scenario passes the 200 MB cap on 3-run medians, and idle and playing stay near the soft
targets (100 / 150 MB).**

| Scenario | Run 1 | Run 2 | Run 3 | Median | Limit | Verdict |
|---|---|---|---|---|---|---|
| Idle, Home | 102.7 MB | 100.6 MB | 101.3 MB | **101.3 MB** | 200 MB | pass |
| 5,000-row playlist open | 102.1 MB | 98.6 MB | 100.2 MB | **100.2 MB** | 200 MB | pass |
| Search + resolve, sampled peak | 365.8 MB | 367.5 MB | 365.7 MB | **365.8 MB** | transient | accepted exception (#78) |
| Playing, 5,000-row playlist open | 124.8 MB | 123.8 MB | 124.0 MB | **124.0 MB** | 200 MB | pass |
| Playing, sampled peak over 30 s | 126.6 MB | 127.3 MB | 126.4 MB | **126.6 MB** | 200 MB | pass |
| CPU, playing, minimized | 0.4 % | 0.2 % | 0.1 % | **0.2 %** | 2 % | pass |
| Idle after playback ended | 123.4 MB | 125.4 MB | 124.3 MB | **124.3 MB** | 200 MB | pass |

Compared with Milestone 3: idle +2.9 MB, playing -2.4 MB, and the search + resolve peak 27.9 MB lower
(393.7 -> 365.8 MB) with the Deno V8 flags from #78. Each launch played its song within 11 to 15 s of the pick
(UI Automation polling included) and left no process behind.

## Resolve peak (#78, Milestone 4)

Measured 2026-11-28 and 29 on two release builds of `e64d17d` (before the gapless change, #117) that differ
only in what yt-dlp's environment gets: nothing (before), or
`DENO_V8_FLAGS=--optimize-for-size,--single-threaded-gc` (after). Not re-measured with the next-song
prefetch from #117.

### Verdict

**The peak is lower, and still far over the 200 MB cap.** 3-run medians of the whole tree:

| Resolve | Song playing | yt-dlp cache | Peak before | Peak after | Change |
|---|---|---|---|---|---|
| Chosen song | no | warm | 405.0 MB | **351.2 MB** | -53.8 MB |
| First resolve ahead | yes | warm | 407.6 MB | **379.3 MB** | -28.3 MB |
| Second resolve ahead | yes | cold | 418.1 MB | **368.2 MB** | -49.9 MB |

The highest resolve ahead read 436.9 MB before and 381.0 MB after.

### Resolves ahead, while a song plays

| | Warm, before | Warm, after | Cold, before | Cold, after |
|---|---|---|---|---|
| Peak, runs 1 to 3 (MB) | 407.6, 401.2, 407.9 | 379.3, 369.3, 379.6 | 436.9, 412.3, 418.1 | 368.2, 357.3, 381.0 |
| Time above 150 MB, median | 6.2 s | 5.6 s | 6.6 s | 6.5 s |
| Time above 200 MB, median | 2.6 s | 2.3 s | 2.6 s | 2.4 s |
| `yt-dlp` seen for, median | 7.1 s | 6.7 s | 7.6 s | 7.6 s |
| `deno.exe` peak, median | 196.3 MB | 168.2 MB | 206.4 MB | 160.4 MB |
| `yt-dlp.exe` peak (both processes), median | 80.8 MB | 78.5 MB | 79.6 MB | 80.5 MB |
| Total just before the run, median | 129.8 MB | 129.8 MB | 130.6 MB | 127.2 MB |

- No resolve got measurably slower.
- In all three launches of the new build, Next started the following song and its position advanced.
- A resolve ahead is above 150 MB for most of its run, because the playing app (about 130 MB) and
  `yt-dlp` alone pass it.

### Deno by itself

The pinned Deno (2.9.8) running the pinned challenge solver (yt-dlp-ejs 0.8.0) on one `tv` player script
(`b485e332`, 2.5 MB), one `n` and one signature challenge. Peak private working set read every 4 ms; the
answers were compared with those of a run without flags.

| V8 flags | Peak, median | Answers |
|---|---|---|
| none | 228.8 to 236.7 MB (3 batches) | correct |
| `--optimize-for-size,--single-threaded-gc` (**used**) | **172.3 to 172.7 MB** (2 batches of 9) | correct |
| `--optimize-for-size` | 184.2 to 185.0 MB | correct |
| `--max-semi-space-size=1` | 190.5 MB | correct |
| `--max-old-space-size=128` | 194.9 MB | correct |
| `--jitless` (also yt-dlp's `youtube-ejs:jitless`) | 224.6 MB, and more than twice as slow | correct |
| `--max-old-space-size=96` or `64` | | **Deno crashes** |

A signed-out resolve by the pinned `yt-dlp` with the flags set also solved its challenges, with no warning.

### Why it does not drop further

- **Deno starts on every resolve.** The `n` challenge differs per stream and yt-dlp keeps its answer only
  inside one process. Only the signature order is cached on disk. yt-dlp can keep a preprocessed player script,
  but that cache is switched off in its source (`_ENABLE_PREPROCESSED_PLAYER_CACHE = False` in 2026.11.23) with
  no option to turn it on, so the whole player script is parsed each time.
- **A heap limit does not help.** One low enough to matter crashes Deno, and a looser one saved less than the
  flags above. A player script that grows would then break every resolve, so Lumen sets none.
- **Without Deno the cap would still be passed:** the playing app plus `yt-dlp` is about 210 MB.

### Scheduling

One resolve runs at a time through the YouTube gate, at least 5 s apart. A resolve ahead starts only while a
queued song plays, never while one is loading, though a run already going can last into the next song. A run
that is given up has its process tree killed before the next may start
(`resolver::tests::never_more_than_one_run_is_alive`).

### Method

- `measure-ram.ps1`'s sampling functions, mean interval 260 to 268 ms (worst 1.7 s), so peaks are lower
  bounds.
- Six launches with `--list`, before and after in turn, the same three searches for both builds, volume 0. Each
  launch: play a search result, add two other results to the queue once it plays, and sample the three
  resolves. The app's `yt-dlp-cache` folder was moved away between the two resolves ahead. The driver was a
  one-off script over Windows UI Automation and is not in the repo.

---

## Milestone 3 (SQLite library, local playlists, resolver trait and stored streams, artwork cache, search types)

Measured 2026-11-28 on release builds of `dev`, signed in to YouTube Music, with
[`scripts/measure-ram.ps1`](../scripts/measure-ram.ps1). MB means 1,048,576 bytes.

### Summary and verdict

**The two budget scenarios pass on 3-run medians, on both builds measured.**

`dev` at `5963fa9` (#86 to #77), measured by [`scripts/ram-run.ps1`](../scripts/ram-run.ps1) (`--list`, Windows UI Automation):

| Scenario | Run 1 | Run 2 | Run 3 | Median | Limit | Verdict |
|---|---|---|---|---|---|---|
| Idle, Home | 98.3 MB | 98.4 MB | 100.7 MB | **98.4 MB** | 100 MB | pass (1.6 MB headroom) |
| 5,000-row playlist open | 98.5 MB | 99.8 MB | 101.5 MB | **99.8 MB** | 150 MB | pass |
| Search + resolve, sampled peak | 389.0 MB | 393.7 MB | 394.1 MB | **393.7 MB** | transient | recorded (#78) |
| Playing, 5,000-row playlist open | 125.5 MB | 126.4 MB | 127.8 MB | **126.4 MB** | 150 MB | pass |
| Playing, sampled peak over 30 s | 127.3 MB | 127.9 MB | 129.6 MB | **127.9 MB** | 150 MB | pass |
| CPU, playing, minimized | 0.1 % | 0.2 % | 0.1 % | **0.1 %** | 2 % | pass |
| Idle after playback ended | 121.2 MB | 119.5 MB | 121.5 MB | **121.2 MB** | 100 MB | over, within the Milestone 2 decision (127.9 MB) |

`dev` at `7400b25` (adds #97 virtualized search lists and #98 songs in unfiltered search). The UI Automation
driver could not bring the window to the foreground on a locked desktop, so each launch (`--list`) was driven
over the WebView debug port (`WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=--remote-debugging-port=9222`), which
adds a little memory, and measured with `measure-ram.ps1`:

| Scenario | Run 1 | Run 2 | Run 3 | Median | Limit | Verdict |
|---|---|---|---|---|---|---|
| Idle, Home (30 s) | 96.4 MB | 97.4 MB | 97.0 MB | **97.0 MB** | 100 MB | pass |
| 5,000-row playlist open (10 s) | 96.8 MB | 97.9 MB | 97.4 MB | **97.4 MB** | 150 MB | pass |
| Playing a search result, playlist open (20 s) | 116.4 MB | 114.5 MB | 117.7 MB | **116.4 MB** | 150 MB | pass |

### Other checks

- Playing with 24 search results and their 64 px artwork loaded through `lumen://art`: 120.7 MB (one reading, debug port open).
- Replaying a song after a restart starts no `yt-dlp` process (the stored stream is reused).
- `scripts/ram-run.test.ps1`: 14 passed.

## Milestone 2 (YouTube Music sign-in, search, stream resolving, playback)

Measured 2026-11-27 on the release build of `ab13adf` (`chore/68-m2-ram-baseline`, which adds only the
sampling mode and documents on top of it), signed in to YouTube Music, with
[`scripts/measure-ram.ps1`](../scripts/measure-ram.ps1).

### Summary and verdict

**The two budget scenarios pass on 3-run medians: 97.7 MB idle on Home (budget 100 MB) and 129.5 MB playing
with the 5,000-row playlist open (budget 150 MB).** Resolving a stream is far over budget and is a documented
exception. Idle after playback ended and one login-window return are also over 100 MB, see below.

| Scenario | Run 1 | Run 2 | Run 3 | Median | Limit | Verdict |
|---|---|---|---|---|---|---|
| Idle, Home (30 s after launch) | 98.7 MB | 97.1 MB | 97.7 MB | **97.7 MB** | 100 MB | pass (2.3 MB headroom) |
| 5,000-row playlist, nothing playing (30 s) | 99.5 MB | 99.6 MB | 101.2 MB | **99.6 MB** | 150 MB | pass |
| Steady playback, 5,000-row playlist open (30 s) | 132.0 MB | 127.8 MB | 129.5 MB | **129.5 MB** | 150 MB | pass (20.5 MB headroom) |
| Steady playback, sampled peak over the next 30 s | 134.2 MB | 130.3 MB | 132.7 MB | **132.7 MB** | 150 MB | pass, 0 ms above |
| Idle, Home, after playback ended (30 s) | 109.2 MB | 127.9 MB | 128.3 MB | **127.9 MB** | 100 MB | **over**, see decision 2 |
| Login window open, sampled peak | 146.0 MB | 143.8 MB | 140.3 MB | **143.8 MB** | transient | recorded |
| CPU, playing, minimized, 60 s (share of 12 threads) | 0.264 % | 0.228 % | 0.111 % | **0.228 %** | 1-2 % | pass |
| Resolve peak (5 resolves) | 387.1 to 415.3 MB | | | **397.4 MB** | 150 MB | **over**, documented exception |

### Owner decisions (Amin)

Recorded as given:

> Resolve peak (387-407 MB for ~5.5 s): accepted as a documented exception for M2 — transient, serialized, one
> resolve at a time. Follow-up ticket #78 (Milestone 4) tries to cut it.

> Idle after playback ended (109.2 MB, one reading): accepted by Amin as is.

**Readings taken after those decisions fall outside the figures they name.** Two later launches read 127.9 and
128.3 MB idle after playback ended (median of all three 127.9 MB, not 109.2 MB). A later resolve peaked at
415.3 MB (above the 387-407 MB range). Amin accepted both later figures on 2026-11-27, as given:

> its okay Idle after playback

> the peak let it be okay for now

**"Resolve while another track plays" cannot happen in Milestone 2**: selecting a song stops playback before
the new stream is resolved, so no resolve overlaps audio. The resolves below were sampled with nothing
playing, or selected while a track was playing (which then stopped). Milestone 4 adds pre-resolving and
re-measures this ([#78](https://github.com/Amingamerk/Lumen/issues/78)).

### Resolve peaks

Whole-tree totals, sampled for 35 s around each selection (mean interval 259 to 261 ms, worst 278 ms). A peak
shorter than the interval can be missed, so these are lower bounds. 5 of the 681 samples lacked a
counter for a process that was exiting.

| Resolve | Launch | yt-dlp cache | State at selection | Peak | Time > 150 MB | yt-dlp seen for | Deno seen for | Selection to playing |
|---|---|---|---|---|---|---|---|---|
| R1 | 1 | cold | nothing playing | 387.1 MB | 5.4 s | 6.4 s | 3.1 s | 11.3 s |
| R2 | 1 | warm | a track playing | 397.4 MB | 5.2 s | 5.9 s | 3.1 s | 10.2 s |
| R3 | 1 | cold | a track playing | 406.7 MB | 5.5 s | 6.2 s | 3.4 s | 11.0 s |
| R4 | 2 | warm | nothing playing | 415.3 MB | 5.2 s | 6.8 s | 3.4 s | 11.8 s |
| R5 | 3 | warm | nothing playing | 391.6 MB | 5.2 s | 6.2 s | 3.1 s | 11.3 s |

- Deno started on every resolve, also with a warm cache.
- "Selection to playing" includes UI Automation polling, so it overstates the latency.
- Cold means the app's `yt-dlp-cache` folder was moved away first; it held 2 files again after each resolve.
- Resolves were serialized and spaced by the request gate; no two ran at once.
- Milestone 0 estimated about 298 MB for 1 to 2 s. In the app it is about 400 MB for about 5 s.

Processes at each peak (MB):

| Process | Role | R1 | R2 | R3 | R4 | R5 | Median |
|---|---|---|---|---|---|---|---|
| `deno.exe` | resolver sidecar | 188.6 | 193.5 | 201.5 | 215.4 | 192.1 | 193.5 |
| `yt-dlp.exe` | resolver sidecar (both processes) | 78.3 | 81.3 | 81.4 | 79.2 | 79.4 | 79.4 |
| `msedgewebview2.exe` | gpu-process | 31.1 | 31.8 | 31.2 | 30.7 | 30.8 | 31.1 |
| `msedgewebview2.exe` | renderer | 29.8 | 29.1 | 29.9 | 30.9 | 30.7 | 29.9 |
| `msedgewebview2.exe` | browser | 25.6 | 25.6 | 25.9 | 25.4 | 24.9 | 25.6 |
| `lumen.exe` | app | 22.6 | 24.9 | 25.6 | 22.6 | 22.6 | 22.6 |
| `msedgewebview2.exe` | utility, network service | 6.0 | 5.9 | 5.9 | 5.9 | 6.0 | 5.9 |
| `msedgewebview2.exe` | utility, storage service | 2.7 | 2.7 | 2.7 | 2.7 | 2.7 | 2.7 |
| `msedgewebview2.exe` | crashpad-handler | 1.8 | 1.8 | 1.7 | 1.8 | 1.7 | 1.8 |
| `conhost.exe` | console host of the sidecar | 0.8 | 0.8 | 0.8 | 0.8 | 0.8 | 0.8 |
| **Total** | | **387.1** | **397.4** | **406.7** | **415.3** | **391.6** | **397.4** |

### Idle, Home

| Process | Role | Run 1 | Run 2 | Run 3 | Median |
|---|---|---|---|---|---|
| `msedgewebview2.exe` | gpu-process | 27.0 | 26.1 | 24.5 | 26.1 |
| `msedgewebview2.exe` | browser | 25.9 | 25.3 | 25.2 | 25.3 |
| `msedgewebview2.exe` | renderer | 23.9 | 23.8 | 26.2 | 23.9 |
| `lumen.exe` | app | 10.8 | 10.9 | 10.7 | 10.8 |
| `msedgewebview2.exe` | utility, network service | 6.3 | 6.2 | 6.3 | 6.3 |
| `msedgewebview2.exe` | utility, storage service | 2.7 | 2.7 | 2.7 | 2.7 |
| `msedgewebview2.exe` | crashpad-handler | 2.0 | 2.0 | 2.0 | 2.0 |
| **Total** | | **98.7** | **97.1** | **97.7** | **97.7** |

### 5,000-row playlist, nothing playing

| Process | Role | Run 1 | Run 2 | Run 3 | Median |
|---|---|---|---|---|---|
| `msedgewebview2.exe` | gpu-process | 28.3 | 27.8 | 27.7 | 27.8 |
| `msedgewebview2.exe` | renderer | 24.6 | 25.4 | 27.5 | 25.4 |
| `msedgewebview2.exe` | browser | 25.0 | 24.9 | 24.4 | 24.9 |
| `lumen.exe` | app | 11.0 | 11.0 | 10.9 | 11.0 |
| `msedgewebview2.exe` | utility, network service | 6.1 | 6.1 | 6.2 | 6.1 |
| `msedgewebview2.exe` | utility, storage service | 2.7 | 2.7 | 2.7 | 2.7 |
| `msedgewebview2.exe` | crashpad-handler | 1.8 | 1.8 | 1.7 | 1.8 |
| **Total** | | **99.5** | **99.6** | **101.2** | **99.6** |

### Steady playback with the 5,000-row playlist open

One long YouTube Music track per launch, volume 0, position checked to be advancing. In launch 1 it was the
third selection of the launch, in launches 2 and 3 the only one.

| Process | Role | Run 1 | Run 2 | Run 3 | Median |
|---|---|---|---|---|---|
| `msedgewebview2.exe` | gpu-process | 31.8 | 32.0 | 31.4 | 31.8 |
| `msedgewebview2.exe` | renderer | 31.2 | 29.1 | 32.2 | 31.2 |
| `lumen.exe` | app | 32.2 | 30.8 | 31.0 | 31.0 |
| `msedgewebview2.exe` | browser | 26.5 | 25.4 | 24.7 | 25.4 |
| `msedgewebview2.exe` | utility, network service | 6.0 | 5.9 | 5.9 | 5.9 |
| `msedgewebview2.exe` | utility, storage service | 2.7 | 2.8 | 2.7 | 2.7 |
| `msedgewebview2.exe` | crashpad-handler | 1.7 | 1.7 | 1.7 | 1.7 |
| **Total** | | **132.0** | **127.8** | **129.5** | **129.5** |

### Idle after playback ended

The seek bar was set to 99 %, the track played to its end, then Home was opened and read 30 s later.

| Process | Role | Run 1 | Run 2 | Run 3 | Median |
|---|---|---|---|---|---|
| `msedgewebview2.exe` | renderer | 28.8 | 32.3 | 34.7 | 32.3 |
| `msedgewebview2.exe` | gpu-process | 30.1 | 32.2 | 31.8 | 31.8 |
| `msedgewebview2.exe` | browser | 26.0 | 26.3 | 25.6 | 26.0 |
| `lumen.exe` | app | 15.4 | 26.6 | 25.7 | 25.7 |
| `msedgewebview2.exe` | utility, network service | 5.2 | 6.0 | 5.9 | 5.9 |
| `msedgewebview2.exe` | utility, storage service | 2.5 | 2.9 | 2.7 | 2.7 |
| `msedgewebview2.exe` | crashpad-handler | 1.2 | 1.7 | 1.7 | 1.7 |
| **Total** | | **109.2** | **127.9** | **128.3** | **127.9** |

Against the idle readings of the same launches this is +10.5, +30.8 and +30.6 MB. In launches 2 and 3
`lumen.exe` stayed about 15 MB above its idle size, in launch 1 about 5 MB; the rest is mostly the renderer and
GPU process. The cause of the difference between launches was not investigated.

### CPU while playing, minimized

CPU time (kernel + user) of every process in the tree over 60 s, on a 12-thread i7-8700.

| Launch | CPU seconds | Share of the machine | Share of one core | `lumen.exe` | WebView2 |
|---|---|---|---|---|---|
| 1 | 1.906 | 0.264 % | 3.17 % | 1.516 s | 0.390 s |
| 2 | 1.641 | 0.228 % | 2.73 % | 1.344 s | 0.297 s |
| 3 | 0.797 | 0.111 % | 1.33 % | 0.484 s | 0.313 s |

The 1-2 % target is read as share of the whole machine (what Task Manager shows). Measured against one core,
two of the three launches would be above 2 %.

### Login window

Opened from the connected account with "Sign in again", left for 30 s, then closed with `WM_CLOSE`. The window
showed what Lumen opens first, an InPrivate `music.youtube.com` that is not signed in. **The Google sign-in
form and a completed sign-in were not measured.** The stored session was untouched and the account still showed
as connected afterwards. Three fresh launches, one sampling run each (mean interval 258 to 259 ms, worst
880 ms in launch 1 and at most 314 ms otherwise).

| Reading | Launch 1 | Launch 2 | Launch 3 |
|---|---|---|---|
| Before opening (first sample) | 99.9 MB | 103.0 MB | 100.1 MB |
| Peak while open | 146.0 MB | 143.8 MB | 140.3 MB |
| Last sample while open | 137.8 MB | 137.1 MB | 132.2 MB |
| 20 s after close | 102.8 MB | 100.5 MB | 99.2 MB |
| 60 s after close | 101.3 MB | 98.9 MB | 96.4 MB |
| 120 s after close | 101.0 MB | 98.6 MB | 96.2 MB |
| First reading <= 100 MB after close | **none in 132 s** | 22.9 s | 7.5 s |

Two of three launches were back to 100 MB or less well within the 120 s limit. Launch 1 stayed at 101.0 MB,
1.1 MB above its own first reading. In every launch a short-lived eighth process (not identified) appeared for
under a second about 90 s into the sampling and lifted the total to as much as 112.6 MB.

The readings before opening (96.9 to 105.0 MB across the 8 s before the click) are higher than the idle table.
These launches had already been queried over UI Automation at that point and the idle table had not, which may
be the reason; that was not tested.

Processes at each peak (MB):

| Process | Role | Run 1 | Run 2 | Run 3 | Median |
|---|---|---|---|---|---|
| `msedgewebview2.exe` | renderer | 58.2 | 58.7 | 54.4 | 58.2 |
| `msedgewebview2.exe` | gpu-process | 32.6 | 30.4 | 30.8 | 30.8 |
| `msedgewebview2.exe` | browser | 30.8 | 30.7 | 30.9 | 30.8 |
| `lumen.exe` | app | 11.3 | 11.1 | 11.0 | 11.1 |
| `msedgewebview2.exe` | utility, network service | 8.1 | 8.0 | 8.2 | 8.1 |
| `msedgewebview2.exe` | utility, storage service | 2.9 | 2.9 | 2.9 | 2.9 |
| `msedgewebview2.exe` | crashpad-handler | 2.0 | 2.0 | 2.0 | 2.0 |
| **Total** | | **146.0** | **143.8** | **140.3** | **143.8** |

### Milestone 2 method notes

- Release build (`pnpm tauri build --no-bundle`), no DevTools port. The app was driven over Windows UI
  Automation; search was submitted by posting Enter to the web view, which needs the window in the foreground.
- Single readings use `Win32_PerfFormattedData_PerfProc_Process`. Peaks use the new sampling mode,
  `-SampleSeconds`, which reads `WorkingSetPrivate` from `Win32_PerfRawData_PerfProc_Process` and reports the
  peak total, the processes at the peak, the time above `-ThresholdMB`, the achieved interval and when each
  process was seen. Its tests: `pwsh -File scripts/measure-ram.test.ps1`.
- Order in each launch: idle 30 s, playlist 30 s, volume 0, search, resolve(s), playlist, playing 30 s, sample
  30 s, minimize, 10 s, CPU over 60 s, restore, seek to 99 %, wait for the end, Home, 30 s. Every launch was
  closed and left no `lumen`, `yt-dlp` or `deno` process.
- Launches 1 to 3 are the three that ran the whole order. Earlier launches that stopped at the search step read
  95.1, 94.3 and 95.5 MB idle and 97.5, 97.4 and 99.3 MB with the playlist; they are not in the medians.
- Run command, once the app is open: `pwsh -File scripts/measure-ram.ps1 -ProcessName lumen`, or add
  `-WaitSeconds 0 -SampleSeconds 35` for a peak.
- Since the Milestone 3 check, `pwsh -File scripts/ram-run.ps1` repeats this whole order over three launches and
  prints the table with medians (`-Login` adds the login window). It resolves once per launch instead of three
  times. Tests: `pwsh -File scripts/ram-run.test.ps1`.

### Milestone 2 machine, toolchain and build

Same machine as Milestone 1 (Windows 11 Home 26300, i7-8700, 15.9 GB, RTX 5060 driver 32.0.16.2140, WebView2
158.0.4370.45, Rust 1.100.0, Node 24.14.1, pnpm 12.23.0). Sidecars: yt-dlp 2026.11.23, Deno 2.9.8.
`libmpv-2.dll` 103,013,888 bytes. Executable 7.8 MB (8,153,088 bytes).

---

## Milestone 1 (app shell, static catalog, virtualized playlist, player bar)

Measured 2026-11-27 on the release build of [`src-tauri/target/release/lumen.exe`](../src-tauri/Cargo.toml) (`chore/43-m1-ram-baseline`).

### Summary and verdict

**Pass.** Both Milestone 1 budget targets pass on 3-run medians: **93.1 MB** idle on Home (budget 100 MB, 6.9 MB headroom) and **93.2 MB** with the 5,000-row virtualized playlist open via `--list` (budget 150 MB, 56.8 MB headroom).

| Scenario | Run 1 | Run 2 | Run 3 | Median | Budget | Headroom | Verdict |
|---|---|---|---|---|---|---|---|
| Idle, home screen (30 s, no DevTools) | 93.1 MB | 95.0 MB | 92.7 MB | **93.1 MB** | 100 MB | 6.9 MB | pass |
| 5,000-row virtualized playlist (`--list`, 30 s, no DevTools) | 93.2 MB | 84.6 MB | 93.5 MB | **93.2 MB** | 150 MB | 56.8 MB | pass |
| `--list` scrolled end-to-end (immediate, CDP on) | 99.1 MB | 99.2 MB | 99.3 MB | **99.2 MB** | 150 MB | 50.8 MB | pass |
| `--list` scrolled end-to-end (30 s settle, CDP on) | 96.8 MB | 97.4 MB | 97.2 MB | **97.2 MB** | 150 MB | 52.8 MB | pass |
| Page browsing `Home -> Search -> Library -> Playlist` (immediate, UIA, no DevTools) | 108.7 MB | 108.5 MB | 111.4 MB | **108.7 MB** | 150 MB | 41.3 MB | pass |
| Page browsing `Home -> Search -> Library -> Playlist` (30 s settle, UIA, no DevTools) | 104.5 MB | 104.6 MB | 108.0 MB | **104.6 MB** | 150 MB | 45.4 MB | pass |

Compared to the Milestone 0 spike (72.2 MB idle), Milestone 1 idle uses +20.9 MB (+10.2 MB renderer for bundled fonts, Svelte 5 views, Tailwind CSS, and SVG/Phosphor assets; +5.5 MB GPU process for backdrop gradients and composited surfaces; +4.0 MB `lumen.exe` for the catalog, player state, and bundled icon resources; +1.0 MB browser process). Idle headroom is now **6.9 MB**, so Milestones 2 and 3 (libmpv, SQLite, HTTP client, artwork) must keep idle Home allocations tight.

### Idle, home screen

3 fresh launches, no DevTools port, read 30 s after launch. Private working set in MB.

| Process | Role | Run 1 | Run 2 | Run 3 | Median |
|---|---|---|---|---|---|
| `msedgewebview2.exe` | browser | 25.9 | 26.1 | 26.2 | 26.1 |
| `msedgewebview2.exe` | gpu-process | 24.9 | 24.1 | 24.3 | 24.3 |
| `msedgewebview2.exe` | renderer | 23.1 | 25.5 | 22.8 | 23.1 |
| `lumen.exe` | app (catalog, state, player) | 8.2 | 8.2 | 8.3 | 8.2 |
| `msedgewebview2.exe` | utility, network service | 6.2 | 6.3 | 6.3 | 6.3 |
| `msedgewebview2.exe` | utility, storage service | 2.7 | 2.7 | 2.7 | 2.7 |
| `msedgewebview2.exe` | crashpad-handler | 2.0 | 2.0 | 2.0 | 2.0 |
| **Total (7 processes)** | | **93.1** | **95.0** | **92.7** | **93.1** |

### 5,000-row virtualized playlist (`--list`)

3 fresh launches with `lumen.exe --list`, no DevTools port, read 30 s after launch.

| Process | Role | Run 1 | Run 2 | Run 3 | Median |
|---|---|---|---|---|---|
| `msedgewebview2.exe` | browser | 26.0 | 23.0 | 26.2 | 26.0 |
| `msedgewebview2.exe` | gpu-process | 24.8 | 23.1 | 24.9 | 24.8 |
| `msedgewebview2.exe` | renderer | 23.1 | 21.6 | 23.2 | 23.1 |
| `lumen.exe` | app (holds 5,000 tracks) | 8.3 | 7.3 | 8.2 | 8.2 |
| `msedgewebview2.exe` | utility, network service | 6.3 | 5.5 | 6.3 | 6.3 |
| `msedgewebview2.exe` | utility, storage service | 2.7 | 2.5 | 2.8 | 2.7 |
| `msedgewebview2.exe` | crashpad-handler | 2.0 | 1.6 | 2.0 | 2.0 |
| **Total (7 processes)** | | **93.2** | **84.6** | **93.5** | **93.2** |

### Scrolling the 5,000-row playlist (`--list`)

3 fresh launches with `WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=--remote-debugging-port=9229` and `--list`. After 4 s, `[data-scroller]` was scrolled over CDP from top (`15` DOM rows, `#1` to `#15`) to middle (`scrollTop = 140000`, `29` DOM rows, `#2,487` to `#2,515`) to bottom (`scrollTop = 279692`, `20` DOM rows, `#4,981` to `#5,000`) with `0` console/runtime errors, then measured immediately (`WaitSeconds 0`) and after a 30 s settle (`WaitSeconds 30`).

Per-process breakdown (30 s settle after scrolling):

| Process | Role | Run 1 | Run 2 | Run 3 | Median |
|---|---|---|---|---|---|
| `msedgewebview2.exe` | gpu-process | 27.2 | 26.8 | 27.1 | 27.1 |
| `msedgewebview2.exe` | renderer | 25.5 | 25.5 | 25.4 | 25.5 |
| `msedgewebview2.exe` | browser | 24.9 | 25.8 | 25.4 | 25.4 |
| `lumen.exe` | app | 8.3 | 8.3 | 8.4 | 8.3 |
| `msedgewebview2.exe` | utility, network service | 6.2 | 6.2 | 6.2 | 6.2 |
| `msedgewebview2.exe` | utility, storage service | 2.7 | 2.7 | 2.7 | 2.7 |
| `msedgewebview2.exe` | crashpad-handler | 2.0 | 2.0 | 2.0 | 2.0 |
| **Total (7 processes, 30 s settle)** | | **96.8** | **97.4** | **97.2** | **97.2** |
| **Total (7 processes, immediate)** | | **99.1** | **99.2** | **99.3** | **99.2** |

### Page browsing (`Home -> Search -> Library -> Playlist`) and #46 reading

3 fresh launches on Home with no DevTools port. After 5 s, sidebar links `Search`, `Library`, and `The long haul` (`long-haul`, 5,000 tracks) were invoked in sequence via Windows UI Automation `InvokePattern` (2 s per page), then measured immediately on arrival (`WaitSeconds 0`) and after a 30 s settle (`WaitSeconds 30`).

Per-process breakdown (30 s settle after browsing):

| Process | Role | Run 1 | Run 2 | Run 3 | Median |
|---|---|---|---|---|---|
| `msedgewebview2.exe` | gpu-process | 29.4 | 29.1 | 29.8 | 29.4 |
| `msedgewebview2.exe` | renderer | 28.8 | 29.2 | 31.4 | 29.2 |
| `msedgewebview2.exe` | browser | 26.9 | 27.1 | 27.6 | 27.1 |
| `lumen.exe` | app | 8.4 | 8.3 | 8.4 | 8.4 |
| `msedgewebview2.exe` | utility, network service | 6.2 | 6.2 | 6.2 | 6.2 |
| `msedgewebview2.exe` | utility, storage service | 2.7 | 2.7 | 2.7 | 2.7 |
| `msedgewebview2.exe` | crashpad-handler | 2.0 | 2.0 | 2.0 | 2.0 |
| **Total (7 processes, 30 s settle)** | | **104.5** | **104.6** | **108.0** | **104.6** |
| **Total (7 processes, immediate)** | | **108.7** | **108.5** | **111.4** | **108.7** |

This explains the **116.9 and 120.0 MB** readings noted during #46 (PR #51) while switching pages in an open window: visiting all views warms renderer allocations (23.1 MB idle -> 32.3 to 34.8 MB immediately after navigation, 29.2 MB median settled) and GPU compositor surfaces (24.3 MB -> 29.4 MB median settled). The 100 MB limit applies to **idle on Home** (93.1 MB median, pass), and active browsing + 5,000-row playlist sits well below the 150 MB active limit.

### Milestone 1 method notes

- Clean shutdown between every run posted `WM_CLOSE` (`0x0010`) directly to the `Tauri Window` class HWND (avoiding `Process.CloseMainWindow()`, which can hit `Tao Thread Event Target` as found in spike #4) and waited until both `lumen.exe` and all 6 tracked `msedgewebview2.exe` child PIDs exited before starting the next launch.
- Window: `1200 x 800` client area (`1216 x 839` outer), visible, untouched during settle, 100 % display scaling. 6 unrelated `msedgewebview2.exe` processes were on the machine and excluded by `ParentProcessId` walking.
- To repeat (PowerShell, from the repo root):

```powershell
pnpm install --frozen-lockfile
pnpm tauri build --no-bundle
$app = Start-Process .\src-tauri\target\release\lumen.exe -PassThru   # add -ArgumentList --list for the 5,000-track playlist
pwsh -File scripts/measure-ram.ps1 -ProcessId $app.Id               # waits 30 s, then reports
```

### Milestone 1 machine, toolchain and build

| Item | Value |
|---|---|
| OS | Microsoft Windows 11 Home, build 26300 |
| CPU / RAM | Intel Core i7-8700, 15.9 GB |
| GPU / display | NVIDIA GeForce RTX 5060 (driver 32.0.16.2140), 1920 x 1080 at 100 % |
| WebView2 runtime | 158.0.4370.45 |
| Rust | 1.100.0 (MSVC) |
| Tauri | tauri 2.12.7, wry 0.57.4, tao 0.37.3, CLI 2.12.6 |
| Frontend | Svelte 5.59.2, Vite 8.3.8, Tailwind CSS 4.3.5, TypeScript 6.0.3 |
| Node / pnpm | 24.14.1 / 12.23.0 |
| Build | `pnpm tauri build --no-bundle`; release profile `codegen-units = 1`, `lto = true`, `opt-level = "s"`, `strip = true` |
| Executable size | 6.1 MB (6,362,624 bytes) |

---

## Milestone 0 (spike #3)

Measured 2026-11-26 on the release build of [`spikes/3-tauri-ram`](../spikes/3-tauri-ram) with
[`scripts/measure-ram.ps1`](../scripts/measure-ram.ps1). MB means 1,048,576 bytes.

### Decision

**Keep the budget: at most 100 MB idle, at most 150 MB while playing a large playlist.** It is not relaxed
to 150 / 200 MB.

| Scenario | Result | Budget | Headroom | Verdict |
|---|---|---|---|---|
| Idle, home screen (measured, 3-run median) | 72.2 MB | 100 MB | 27.8 MB | pass |
| 5,000-row virtualized list open (measured, 3-run median) | 74.2 MB | 150 MB | 75.8 MB | pass |
| Playing + 5,000-row list (**estimate**, list + 13.1 MB) | about 87.3 MB | 150 MB | about 62.7 MB | pass |

The spike is minimal. It has no artwork, SQLite, HTTP client, media keys or libmpv, so the headroom is what
those have to fit into. Idle is the tighter limit: watch it when the home screen gets thumbnails.

### Idle, home screen

Each run is a fresh launch, read about 30 s later (31.2 to 33.5 s). Private working set in MB.

| Process | Role | Run 1 | Run 2 | Run 3 | Median |
|---|---|---|---|---|---|
| `msedgewebview2.exe` | browser | 22.3 | 25.1 | 25.4 | 25.1 |
| `msedgewebview2.exe` | gpu-process | 18.8 | 19.0 | 18.8 | 18.8 |
| `msedgewebview2.exe` | renderer | 15.7 | 12.9 | 12.9 | 12.9 |
| `msedgewebview2.exe` | utility, network service | 6.0 | 6.3 | 6.5 | 6.3 |
| `tauri-ram-spike.exe` | app (holds the 5,000 tracks) | 4.2 | 4.2 | 4.3 | 4.2 |
| `msedgewebview2.exe` | utility, storage service | 2.7 | 2.7 | 2.7 | 2.7 |
| `msedgewebview2.exe` | crashpad-handler | 2.0 | 2.0 | 2.0 | 2.0 |
| **Total (7 processes)** | | **71.7** | **72.2** | **72.7** | **72.2** |

### 5,000-row virtualized list (`--list`)

| Process | Role | Run 1 | Run 2 | Run 3 | Median |
|---|---|---|---|---|---|
| `msedgewebview2.exe` | browser | 24.6 | 24.9 | 25.2 | 24.9 |
| `msedgewebview2.exe` | gpu-process | 19.2 | 19.6 | 19.2 | 19.2 |
| `msedgewebview2.exe` | renderer | 14.8 | 14.6 | 14.5 | 14.6 |
| `msedgewebview2.exe` | utility, network service | 6.2 | 6.5 | 6.2 | 6.2 |
| `tauri-ram-spike.exe` | app (holds the 5,000 tracks) | 4.5 | 4.2 | 4.2 | 4.2 |
| `msedgewebview2.exe` | utility, storage service | 2.7 | 2.7 | 2.7 | 2.7 |
| `msedgewebview2.exe` | crashpad-handler | 2.0 | 2.0 | 2.0 | 2.0 |
| **Total (7 processes)** | | **74.1** | **74.5** | **74.2** | **74.2** |

Row medians are taken per row, so they need not add up exactly to the median total.

An earlier list batch (73.6, 76.2, 74.5 MB; median 74.5) was thrown out and repeated because the window was
resized during run 2. It leads to the same decision.

### Playing estimate

The spike #2 numbers in this section come from `spikes/2-audio/FINDINGS.md` on PR #25 (head `d96c532`, not
yet merged to `main`).

Spike #2 measured its release binary plus `libmpv-2.dll` at 13.1 MB while playing (3-run median), up from
6.2 MB before playback.

74.2 MB (list) + 13.1 MB = **about 87.3 MB**. This was not measured in one app. It leans high, because the
13.1 MB includes a host process that Lumen already counts; adding only the 6.9 MB growth would give about
81 MB.

#### Open: resolve peaks

The estimate is steady-state playback. While yt-dlp resolves a stream it adds memory for a moment, and
sidecars count towards the budget.

Spike #2's peaks are whole-tree totals, so each one includes its own host process, `audio-spike.exe`, at
about 6.2 to 6.3 MB. The 87.3 MB estimate already contains that host (inside the 13.1 MB), so adding a whole
peak would count it twice. Only the sidecar memory is added:

- sidecars = spike #2 peak - 6.3 MB host
- estimated total = 87.3 MB + sidecars

| While resolving | Spike #2 peak (whole tree) | Sidecars only | Estimated total | Against 150 MB |
|---|---|---|---|---|
| `default,-tv_samsung` clients, median | 57.2 MB | `yt-dlp` 50.9 MB | about 138 MB | under |
| `default,-tv_samsung` clients, highest run | 65.8 MB | `yt-dlp` 59.5 MB | about 147 MB | just under |
| default clients with a Deno JS challenge, 1 to 2 s | up to 216.8 MB | `yt-dlp` + `deno` up to 210.5 MB | up to about 298 MB | far over |

Relaxing to 200 MB would not cover the Deno case either, so these peaks do not change the decision above.
The budget rule itself is unchanged. Milestone 2 has to measure a resolve inside the app, keep resolves
serialized, and either keep the total within budget or bring the question to the owner.

### Method

- `scripts/measure-ram.ps1` starts at the app's process id and follows `Win32_Process.ParentProcessId` to
  every descendant. It sums `WorkingSetPrivate` from `Win32_PerfFormattedData_PerfProc_Process`, matched by
  `IDProcess`. It does not use `Get-Process`.
- A listed child that is older than its parent is skipped, since Windows reuses process ids.
- Other apps' WebView2 processes are not counted: 6 unrelated `msedgewebview2.exe` processes were running on
  the machine after the runs.
- Window: 1200 x 800 client area (1216 x 839 outer), kept visible and on top, not touched during a run.
- The WebView2 profile already existed from earlier launches. The very first launch was not measured.
- Not covered: scrolling during the reading, a minimized window, display scaling other than 100 %, a second
  machine, and a manual Task Manager cross-check.

Before measuring, the release app was driven once over a local DevTools port (not open during the measured
runs): the list kept at most 25 rows in the DOM at the top, middle and end, reached track 5000, and logged
no console errors.

To repeat (PowerShell, from the repo root):

```powershell
cd spikes/3-tauri-ram
pnpm install
pnpm tauri build --no-bundle
$app = Start-Process .\src-tauri\target\release\tauri-ram-spike.exe -PassThru   # add -ArgumentList --list for the list
pwsh -File ..\..\scripts\measure-ram.ps1 -ProcessId $app.Id                     # waits 30 s, then reports
```

Close the app between runs. The script's own tests: `pwsh -File scripts/measure-ram.test.ps1`.

### Machine, toolchain and build

| Item | Value |
|---|---|
| OS | Windows 11 Home, build 26300 |
| CPU / RAM | Intel Core i7-8700, 15.9 GB |
| GPU / display | NVIDIA GeForce RTX 5060 (driver 32.0.16.2140), 1920 x 1080 at 100 % |
| WebView2 runtime | 158.0.4370.33 |
| Rust | 1.100.0 (MSVC) |
| Tauri | tauri 2.12.7, wry 0.57.4, tao 0.37.3, CLI 2.12.6 |
| Frontend | Svelte 5.59.1, Vite 8.3.8, Tailwind CSS 4.3.5, TypeScript 6.0.3 |
| Node / pnpm | 24.14.1 / 12.23.0 |
| Build | `pnpm tauri build --no-bundle`; release profile `codegen-units = 1`, `lto = true`, `opt-level = "s"`, `panic = "abort"`, `strip = true` |
| Executable size | 3.0 MB |
