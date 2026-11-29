# Spike #79: Spotify playback in a hidden WebView2 window

Measured 2026-11-29 on Windows 11, WebView2 158, release build. **Only the parts that need no account are
measured.** Playback on the free account has not been run yet.

## Status

| Question | State |
|---|---|
| Does a hidden window load Spotify's login page and web player? | **Yes** |
| Is Widevine available there? | **Yes** (`com.widevine.alpha`, AAC; asked, no licence requested) |
| Are the player's controls found on the live page? | **Yes, logged out** (see below) |
| Whole track on a free account, quality | Pending the owner run |
| RAM while playing | Pending. Logged out and silent it is already **374 MB** |
| RAM after the window closes | **3.2 MB** (only the spike's own process is left) |
| Ads: when, how they behave | Pending the owner run |
| Start latency, seek | Pending the owner run |
| Licence requests, 429 | Pending the owner run |
| Long daily-use test | Not started |

## Run it

```powershell
pwsh -File spikes/7-spotify-playback/run.ps1
```

The first time it opens a login window: log in with the **separate free account**, never the main one
(email and password; social sign-in popups may not open). The window closes by itself. Then it plays six
tracks from [tracks.txt](tracks.txt) in a hidden window, **out loud**, for about 35 to 45 minutes including
pacing waits and ads. Keep the PC awake and do not use that account elsewhere meanwhile. Numbers land in
`results/` (not committed).

| Option | Effect |
|---|---|
| `-Check` | No account: login page and one track page, nothing played |
| `-Fake` | No account, no network: the whole sequence against [a stand-in player](ui/fake.html) |
| `-Tracks 4` | A shorter run (3 to 6) |
| `-Visible` | Shows the player window, to compare with the hidden one |
| `-ClearStop` | Lifts a saved stop after reading its results (never a running 429 cool-down) |
| `-AllowNoUpgradeButton` | Only if the run says the account does not look free and it certainly is |
| `-Forget` | Deletes the saved login and the WebView2 profiles |

Unit tests: `cargo test` (22), and `cargo test -- --ignored` for the Credential Manager round trip.

## What the run does

1. Refuses to start while an earlier stop is in force, or if the player shows no upgrade button (so a
   Premium account used by mistake plays nothing).
2. Track 1 plays to its natural end: whole-track check, RAM sampled for 60 s, decoded audio bit rate.
3. Track 2: pause, resume, seeks to 50, 10 and 75 %.
4. Track 3: "next".
5. Tracks 4 to 6: plain listening, so ads can come; the last one ends naturally.
6. Closes the window and samples RAM again.

During an ad nothing is pressed: every control checks for an ad both in Rust and in the page script. A
player state that is neither clearly a song nor clearly empty is also left alone.

### How it works

- One window, never visible, on its own profile in `%LOCALAPPDATA%\lumen-spike-79\profile`. It is in no
  Tauri capability, so the page cannot call into Rust.
- [player.js](js/player.js) presses the player's own buttons and reads its text. From the media element it
  reads only `paused`, `currentTime`, the error code and Chromium's decoded-byte counter (the bit rate); it
  wraps `HTMLMediaElement.play` to find that element. No keys, stream addresses or audio data are read.
- Rust asks the page for its state twice a second (more often while timing) and emits `player-state` events.
- Rust sees the status of every Spotify response through WebView2's `WebResourceResponseReceived`. Only the
  kind of endpoint and the status are kept, never a URL.

### Account safety

- Per rolling 30 minutes: at most 7 track starts and no new start after 8 licence requests; at least 90 s
  between starts; the run stops at 10 licence requests. The history is saved, so a restart keeps it.
- Stops at the first 429 (blocks further runs for `Retry-After`, at least an hour), failed licence or
  certificate request, 401 from the token or API endpoints, redirect to the login or a challenge page,
  log-in button or challenge frame. The window is closed at once.
- `sp_dc` is kept in the Credential Manager entry `lumen-spotify-playback`. The WebView2 profile also holds
  the account's cookies, because the web player needs them. The import session is never read.
- All of this is against Spotify's terms. Leaving ads alone lowers one risk and removes none of the others.

## Numbers without an account

RAM is the summed private working set of all processes
([measure-ram.ps1](../../scripts/measure-ram.ps1), sampled for 20 s).

| Moment | Median | Peak | Processes |
|---|---|---|---|
| Hidden window on the login page (2 runs) | 174.3 / 175.9 MB | 190.0 / 192.9 MB | 8 |
| Hidden window on a track page, logged out, silent (1 run) | 374.0 MB | 456.6 MB | 9 |
| After the window closed | 3.2 MB | 3.2 MB | 1 |

At the track page's peak: renderers 251.8 and 70.8 MB, Widevine CDM 57.7 MB, GPU 30.0 MB, browser 29.4 MB,
network 9.1 MB, the Rust process 3.2 MB, storage 2.8 MB, crash handler 1.8 MB. Sampling began about 20 s
after the page was opened, so it may include the end of loading.

- The page reports `document.visibilityState` as `visible` although the window is hidden, so expect no
  background throttling, and no saving from it.
- The response watcher saw 30 and 31 Spotify responses on the login page, none of 400 or higher.
- Found on the live logged-out track page: `action-bar-row`, `play-button`, `now-playing-bar`,
  `control-button-playpause`, `control-button-skip-forward`, `playback-position`, `playback-duration`,
  `playback-progressbar`, `progress-bar`, `login-button`.
- Not shown logged out, so **unconfirmed**: `now-playing-widget`, `context-item-info-title`,
  `upgrade-button`, the range input inside the progress bar, and every ad element.

## Dry run against the stand-in player

Proves the sequence and the script's logic, nothing about Spotify. Two runs passed: six tracks, three
stand-in ads recorded and left alone, pause 206 ms, resume 405 ms, three seeks about 0.2 s each, "next",
silent audio playing in the hidden window without a click, 3.1 MB after closing.

## Recommendation (provisional)

**Leaning no-go on memory; the verdict waits for the owner run.** Lumen plays at 124.0 MB
([Milestone 4](../../docs/ram-baseline.md)). Adding the 374 MB web player gives about **500 MB, with peaks
near 580 MB**, against a hard cap of 200 MB. That is an estimate from a logged-out, silent page; logged in
and playing is likely no smaller. Go only makes sense if the owner accepts that figure while a Spotify track
plays, and the whole-track, ad and licence results are acceptable. YouTube Music matching already plays the
imported library within budget.

### What going live would need (not changed here)

| Rule | Change |
|---|---|
| RAM budget (CLAUDE.md, PROJECT.md 2) | An exception of about 600 MB while the Spotify player is open (to be set from the run); the window is destroyed whenever Spotify is not playing |
| "No HTML `<audio>`. Playback is libmpv only" (CLAUDE.md, PROJECT.md 2) | Spotify tracks play inside the web player, through WebView2 and Widevine; Lumen creates no audio element of its own |
| "Spotify is metadata only" (CLAUDE.md, PROJECT.md 3b, 4, ADR 0002) | Playback allowed on the separate playback account; matching stays as the fallback |
| "One user, one session per service" (PROJECT.md 3c) | Two Spotify sessions: library (forgotten after import) and playback, never mixed |
| "Spotify audio is never played or downloaded" (PROJECT.md 3c, ADR 0002) | "Never downloaded; played only by Spotify's web player, ads included" |
| "Secrets go in Credential Manager" (CLAUDE.md, PROJECT.md 3c) | The playback profile keeps the account's cookies on disk |
| Licence limit (PROJECT.md 3c) | The pacing above becomes part of the safety gate |

A new ADR would record the decision.

## Owner run

Not run yet.

## Long test log

Starts only after a go. Weekly: tracks played, 429s, licence refusals, messages from Spotify, playback
breaking. Stop at the first account warning.

| Week | Tracks | 429 | Licence refusals | Warnings | Breakage |
|---|---|---|---|---|---|
