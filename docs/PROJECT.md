# Lumen - Project Description

> A lightweight desktop music player that combines
> YouTube Music, SoundCloud and Spotify into one library, one queue and one recommendation engine.

Last updated: 2026-12-03 (status, layout, and RAM baselines updated through Milestone 9 / Milestone 6 / Milestone 8 progress).

## 1. Goal

Build a Windows desktop music app that looks and feels like Spotify / YouTube Music desktop,
but uses a fraction of the memory of a browser tab or an Electron app.

- One search across YouTube Music and SoundCloud, and Spotify while the playback account is connected.
- Log in once per service inside the app (no API keys). Import Spotify playlists and liked songs, and play them via YouTube Music.
- One mixed queue: tracks from any source play back-to-back.
- Good "radio" / recommendations based on what I play, not tied to one service.

### Non-goals (for now)
- No playing Spotify audio outside Spotify's own web player (`librespot` breaks their terms and needs Premium).
  Since 2026-11-29 Spotify tracks may play in that web player, hidden in a WebView2 window ([ADR 0004](adr/0004-spotify-playback-web-player.md)).
- No mobile version, no web version, no multi-user accounts, no social features.
- Not a downloader. Caching is only for smooth playback.
- Personal use, not a commercial product, no redistribution of audio. Use own name, colors and logo:
  Spotify-*inspired* layout, not a copy of their branding.
- Do not host a hidden music.youtube.com web player (the Electron-wrapper approach). No control over
  gapless playback or memory.

## 2. Performance budget (the whole point of the project)

| Metric | Target |
|---|---|
| RAM, idle with home screen open | <= 200 MB total (aim for about 100 MB) |
| RAM, playing + 5,000-track playlist open | <= 200 MB (aim for about 150 MB) |
| Cold start to usable UI | <= 1.5 s |
| CPU while playing, window minimized | <= 1-2 % |
| Installer size | <= 20 MB, excluding the mpv DLL (the LGPL `libmpv-2.dll` is about 103 MB on disk, spike #2), yt-dlp and Deno |

**How RAM is measured:** the *summed private working set of all processes* (the app, every
`msedgewebview2` process and any sidecar such as yt-dlp), read from the Task Manager Details tab or with
[`scripts/measure-ram.ps1`](../scripts/measure-ram.ps1). Do not use the grouped Task Manager row, it hides
processes.

**Measured baseline (Milestone 0, 2026-11-26):** a release Tauri 2 + Svelte 5 spike used 72.2 MB idle on the
home screen and 74.2 MB with a 5,000-row virtualized list open (3-run medians, 7 processes). Adding the
13.1 MB that spike #2 measured for libmpv playback gives an estimate of about 87 MB while playing. The login
spikes (#4 to #6) idled between 72.9 and 76.6 MB (3-run medians for YouTube Music and Spotify, a single
73.5 MB reading for SoundCloud, whose earlier launch read 80.5 MB).
**Decision (Milestone 0): the budget stays at 100 MB idle and 150 MB playing.** **Raised on 2026-11-28 by the owner to a hard cap of 200 MB for both;** 100 / 150 MB remain soft targets, and memory above them must buy something the user notices. Full numbers and method:
[ram-baseline.md](ram-baseline.md).

**Transient over-budget peaks seen in Milestone 0** (the budget is not relaxed for them):

| Peak | Measured | Duration | Required handling |
|---|---|---|---|
| `yt-dlp` + Deno JS challenge during a resolve | up to about 217 MB for the spike #2 process tree; about 298 MB estimated on top of the playing app | 1 to 2 s | Keep resolves serialized; measured inside the real app in Milestone 2 (below) |
| Third-party login window open | 178.6 MB (SoundCloud sign-in, an earlier reading 188.3 MB); 203.9 MB (Google sign-in, one reading, DevTools port on) | while open | Destroy the login window as soon as the session is captured; re-measure that the total returns to <= 100 MB |

After closing the SoundCloud login window the total read 157.7 MB at 20 s (earlier build) and 82.4 MB at
120 s. The return was not measured for YouTube Music or Spotify, and the Spotify login window was not
measured while open.

**Measured in the app (Milestone 2, 2026-11-27, release build):** 97.7 MB idle on Home and 129.5 MB playing
with the 5,000-row playlist open (3-run medians): both within budget. CPU while playing minimized: 0.11 to
0.26 % of the machine. Five real resolves peaked at 387.1 to 415.3 MB for 5.2 to 5.5 s, and Deno started on
each. The YouTube Music login window (signed-out page) peaked at 140.3 to 146.0 MB; after closing it, two of
three launches were back to 100 MB within 23 s and one stayed at 101.0 MB past 120 s. Idle after playback
ended read 109.2, 127.9 and 128.3 MB. Full numbers: [ram-baseline.md](ram-baseline.md).

Owner decisions (Amin), recorded as given:

> Resolve peak (387-407 MB for ~5.5 s): accepted as a documented exception for M2 - transient, serialized, one
> resolve at a time. Follow-up ticket #78 (Milestone 4) tries to cut it.

> Idle after playback ended (109.2 MB, one reading): accepted by Amin as is.

The two later idle-after readings (median 127.9 MB) and the 415.3 MB resolve fell outside those figures; Amin
accepted both on 2026-11-27 ("its okay Idle after playback", "the peak let it be okay for now").
"Resolve while another track plays" cannot happen in Milestone 2, because selecting a song stops playback;
Milestone 4 re-measures it ([#78](https://github.com/Amingamerk/Lumen/issues/78)).

**Resolve peak after #78 (Milestone 4, release build):** Lumen runs Deno with
`DENO_V8_FLAGS=--optimize-for-size,--single-threaded-gc`. While a song plays, a resolve ahead peaks at
379.3 MB with a warm yt-dlp cache and 368.2 MB with a cold one (3-run medians; 407.6 and 418.1 MB without the
flags), about 2.4 s of it above the 200 MB cap. A resolve with nothing playing peaks at 351.2 MB (405.0 MB).
**It stays over the cap and cannot be brought under it here:** yt-dlp starts Deno for every resolve, Deno
parses the whole player script each time, and the playing app plus `yt-dlp` alone is about 210 MB. Findings:
[ram-baseline.md](ram-baseline.md). The owner accepted this short peak as a known exception on 2026-11-29
("its allowed").

**Measured across milestones (release builds, 3-run medians, full tables in [ram-baseline.md](ram-baseline.md)):**
- **M3 (2026-11-28):** 98.4 MB idle, 99.8 MB 5k list, 126.4 MB playing, 121.2 MB idle-after.
- **M4 (2026-11-29):** 101.3 MB idle, 100.2 MB 5k list, 124.0 MB playing, 124.3 MB idle-after, 365.8 MB resolve peak.
- **M5 (2026-11-29):** 97.5 MB idle, 102.7 MB 5k list, 121.8 MB playing, 123.4 MB idle-after, 339.5 MB resolve peak.
- **M7 (2026-11-30):** 102.5 MB idle, 104.7 MB 5k list, 130.5 MB playing, 131.1 MB idle-after, 364.3 MB resolve peak.
- **M9 / M6 on `dev` (`7a95e91`, 2026-12-01):** 105.0 MB idle, 107.4 MB 5k list, 125.9 MB playing, 123.4 MB idle-after, 355.2 MB resolve peak; Spotify phase: **281.1 MB** playing, **109.7 MB** after close, **548.0 MB** start peak median (run 1 peaked at 619.1 MB cold; tracked in #197).

**Spotify playback exception (2026-11-29, [ADR 0004](adr/0004-spotify-playback-web-player.md)):** while the hidden Spotify web player window is open the
hard cap is **550 MB** in total. The window opens only for a Spotify track that is playing or next and is destroyed
as soon as there is none; then the 200 MB cap applies again.

Measure at the end of every milestone (3-launch `scripts/ram-run.ps1`; never per ticket). If a feature breaks the budget, fix it before moving on.

### Rules that keep it light
1. **All heavy work lives in Rust**: networking, stream resolving, audio, database, recommendations,
   image resizing. The webview only renders.
2. **Audio plays in Rust (libmpv)**, never via an HTML `<audio>` element of Lumen's own. Only exception: Spotify
   tracks play inside Spotify's web player ([ADR 0004](adr/0004-spotify-playback-web-player.md)).
   **Lumen never plays ads** (hard rule): Spotify ads in the web player are muted at once and skipped.
3. **Lightweight frontend**: Svelte 5, no large component libraries.
4. **Virtualized lists** for anything that can be long (playlists, search results, library). Keep the full
   5,000 rows in Rust and send only the visible slice to a windowed list.
5. **Thumbnails, not full images**: Rust downloads, resizes (e.g. 300 px and 64 px) and caches
   album art on disk; the UI loads them lazily through a custom protocol (`lumen://art/...`).
6. No polling from the UI; Rust pushes state changes as Tauri events.
7. **Lean mpv settings**: `demuxer-max-bytes` about 8 MiB, low `cache-secs`, `vid=no`, `audio-display=no`.

## 3. Tech stack

| Layer | Choice |
|---|---|
| App shell | **Tauri 2** (WebView2 on Windows) |
| Frontend | **Svelte 5 + TypeScript + Vite + Tailwind CSS** |
| Async runtime | `tokio` |
| HTTP | `reqwest` |
| YouTube / YouTube Music stream resolving | **`yt-dlp` sidecar (primary)**, run as `yt-dlp -J`, bundled together with **Deno** (JS runtime yt-dlp needs since 2025.11.12). Pinned version, auto-updated. |
| YouTube Music account, search, library | In-app login; ytmusicapi-style browser auth (the logged-in web cookies + web client headers). The same cookies are passed to yt-dlp. `rustypipe` optional for search and metadata only (see decisions below) |
| SoundCloud | In-app login; the web login's OAuth token (renewed with its rotating refresh token) plus the scraped public `client_id` (same method yt-dlp uses) against the web client's internal API |
| Spotify | In-app login; web player token derived from the login cookie (`sp_dc`), metadata import (playlists, liked songs) via Pathfinder + `spclient`, plus optional web-player playback & live search on a separate free playback account ([ADR 0004](adr/0004-spotify-playback-web-player.md)). Most fragile part: Spotify changed token generation in 2025 (TOTP), expect breakage. No developer app. |
| Audio playback | **libmpv** via the `libmpv2` crate (streaming, buffering, gapless, codecs), plus hidden WebView2 Spotify web player per ADR 0004 |
| Database | SQLite via **`rusqlite`** (lighter and faster to build than `sqlx`) |
| Media keys / Windows media overlay | `souvlaki` |
| Discord status (later) | `discord-rich-presence` |
| Recommendations | YouTube Music radio + SoundCloud related tracks + own history (ListenBrainz optional later). No Last.fm key. |
| Secrets | Session cookies / tokens stored in Windows Credential Manager via `keyring-core` (`windows-native-keyring-store`). Never in plain files (except the ADR 0001 temp cookie jar and ADR 0004 playback profile), never committed. |

### Stack decisions
- **yt-dlp is the primary resolver, not a fallback.** `rustypipe` has had no release since 2025-04-23, needs a
  separate PO-token binary (`rustypipe-botguard`) for the web client, and is GPL-3. Linking it makes the
  whole binary GPL-3, which is acceptable for personal use only. It is not linked and not on the critical path.
- `mpv`'s own `ytdl_hook` was ruled out in Milestone 0 because it does not re-resolve expired URLs; Lumen resolves itself
  and hands mpv a direct URL (`bestaudio`).
- Resolving sits behind a **resolver trait with swappable backends**: yt-dlp first, native Rust second,
  something like Piped third.
- **License:** decide before publishing anything. Personal use means GPL-3 is fine.

## 3b. Accounts and login (no API keys)

Lumen has no developer apps and no API keys. Each service is connected by logging in once inside the app:

1. A separate Tauri window opens the service's normal site (music.youtube.com, soundcloud.com,
   open.spotify.com) in WebView2. I log in there like in a browser, including any 2FA.
2. Lumen reads the session cookies / tokens after login, stores them in Windows Credential Manager
   (`keyring`) and closes the window. It never sees or stores the password.
3. Rust uses the web clients' internal APIs with that session:
   - **YouTube Music:** ytmusicapi-style browser auth (cookies + web client headers). The same cookies are
     handed to yt-dlp for resolving.
   - **SoundCloud:** the OAuth token from the web login, plus the scraped `client_id`. The token lasts about a
     day and is renewed at `secure.soundcloud.com/oauth/token` with the login's `oauth_refresh_token`, which works
     once and is replaced in the same reply. Likes are read from `/users/{id}/track_likes`.
   - **Spotify:** the web player access token obtained from the `sp_dc` cookie (TOTP), plus a `client-token`.
     Library pages come from Pathfinder `fetchLibraryTracks`. Playback (Milestone 9) uses a separate account
     signed in to the hidden web player window; the two sessions are never mixed ([ADR 0004](adr/0004-spotify-playback-web-player.md)).
4. On 401/403 the session is marked expired and the app asks me to log in again. No silent retry loops.

Measured in Milestone 0 (2026-11-26, see [ADR 0002](adr/0002-in-app-login-no-api-keys.md)):

- **YouTube Music:** sign-in in an InPrivate WebView2 window worked with no Google embedded-browser block,
  followed by an authenticated `browse` call and an authenticated yt-dlp resolve (HTTP 206). The fallback
  (import cookies from a browser I am already logged in to) was not needed and was only tested offline.
- **SoundCloud:** email/password sign-in worked and likes were read via `/users/{id}/track_likes`. The Google
  social sign-in popup did not open in the default WebView2 window. Lumen's login window now allows that popup:
  it opens as a real popup that shares the login window's InPrivate session, so the provider's sign-in can post its
  result back and the token-cookie watch completes the login. The popup follows the same HTTPS-only navigation rule,
  opens no window of its own, is at most one and is destroyed whenever the login window closes, completes, times out
  or is cancelled. The login window is InPrivate, so Credential Manager holds the only copy of the session.
- **Spotify:** TOTP version 61 + `client-token` + Pathfinder `fetchLibraryTracks` worked, with ISRC in none of
  the 10 sampled tracks. `spclient` track metadata returned ISRC for 10 of 10. REST `/v1/me/tracks` returned
  HTTP 429 twice and triggered the 36 s cool-down pause.

Remaining risks: Google may start blocking embedded sign-in; Spotify's token flow changed in 2025 (TOTP
secret) and may change again; all three are unofficial and against the services' terms (see 3c and
section 9).

## 3c. Account safety

Goal: my own accounts should not get flagged. Nothing here can guarantee that, but the projects that live
with these services for years (yt-dlp, ytmusicapi, Spotube, spotDL) share the same habit: behave like one
ordinary user's client and stay quiet.

- **One user, one session per service.** One logged-in session each, no parallel logins, no account sharing,
  one device identity. One accepted exception: signed in, `yt-dlp` keeps its default clients, and two of them
  send their own User-Agent while extracting; the stream download uses the login one
  ([ADR 0003](adr/0003-ytdlp-client-set.md)). A second one: Spotify has a library session and, on a separate
  account, a playback session for the web player ([ADR 0004](adr/0004-spotify-playback-web-player.md)). On that
  playback session Rust is a second client beside the web player: it sends the live search.
- **Honest, consistent web-client behavior.** Send the headers a real web client sends (user agent, client
  name/version, language), taken from the same WebView2 build that did the login, and keep them stable.
  Keep yt-dlp updated, since it tracks current client versions.
- **Conservative rate limits** per service, with exponential backoff and jitter. Honor `429` and `Retry-After`
  immediately and pause the affected feature for a cool-down instead of retrying. The wait is at least 1 h when
  `yt-dlp` says the account is "rate-limited by YouTube" (unless a bot check came with that message, which
  pauses until Resume) and after a `429` for the Spotify library account, as for the playback account.
  Otherwise the wait doubles from 60 s to 1 h with each limit. A success does not set it back: the step falls by
  one for each full hour after a cool-down has ended, also across a restart, and never below the number of
  cool-downs since the last success. Each service's gate runs one
  request at a time: 1 s apart, 5 s between `yt-dlp` runs. What the user waits for (a play, a search, a hit page)
  goes ahead of queued background work (matching, imports, refills, resolving ahead); that changes only who is
  next. A `yt-dlp` run the user waits for may start 1 s after a background one, as when a pick ends the resolve
  ahead; the time it saves is added to the wait of the next background run, so there are no more runs over time,
  and two runs the user waits for stay 5 s apart. One pair goes closer: SoundCloud's address request follows the song lookup that named it after 150 ms,
  unless another request came between.
- **Unattended jobs give up.** A Spotify import, a Spotify update and matching go on by themselves after a cool-down,
  and stop at the third one of a run, keeping what they have. For the import and the update a run is one start: at
  launch, after a sign-in, or by a button. It shows as stopped and can be started again by hand. An import, or an
  update stopped while reading its playlists, also goes on at the next launch. An update stopped before that has
  nothing kept to go on from: the next background update starts it again, while the sign-in is kept. Matching shows as
  waiting and goes on with **Resume matching**, a new Spotify import, update or sign-in, or the next launch. Its count
  starts again after a run that got to its end with no SoundCloud cool-down left over, since the end of one starts
  another run, which counts on. A song the user picks still gets its one search.
- **The first minute after a start is left alone.** Matching and an unfinished Spotify import send nothing until a
  minute after the launch, but a song the user picks, an import, update, **Pull new songs**, **Resume** or **Resume
  matching** they press, and a sign-in they make go on at once and leave no second start behind; a cancel or a
  forgotten sign-in starts nothing sooner.
- **Cache everything cacheable:** metadata, search results, artwork, Spotify -> YouTube matches, stream URLs
  with their expiry. Never ask twice for something already known.
- **Resolve only what is needed:** the current track and the next 1-2. No resolving whole playlists up front.
- **A radio is one request per service, on a press.** **Start radio** asks YouTube Music once for the seed's radio, as
  ytmusicapi's watch playlist does (`next`, with `RDAMVM` and the video id), and SoundCloud once for the first page
  of the track's related songs (`tracks/{id}/related`), each only for a seed with a ref of that service and through
  its own gate, and never reads a further page. SoundCloud first looks up the web player's id if it has none, as any
  of its requests does. The answers are kept in the library for 24 hours for that login, so the same seed sends
  nothing, also after a restart; a new login and a disconnect drop that service's. A `429` or `Retry-After` starts
  the cool-down without a retry, a bot check (also a captcha) pauses, and while signed out, cooling down or paused
  nothing is sent. `401`/`403` expires the YouTube Music session; SoundCloud first tries one token refresh and then
  its one re-scrape, each with one retry. A refused refresh (`400`/`401`/`403`) expires the SoundCloud session at once;
  a refresh that fails on `429`, a bot check, `5xx` or the network leaves it. A newer radio or a new list ends a request that still waits. Its songs are resolved only as any queued songs
  are. The song comes first: YouTube Music's request is not sent before the current song's first run for its
  stream has ended, whatever came of it, so the song's `yt-dlp` run takes the gate first, and the 5 s the slower
  service gets do not count meanwhile. A retry of the song is not waited for. A kept answer waits for nothing. SoundCloud's request goes at once; for a song both services know, its songs are queued
  together with YouTube Music's.
- **Refills are paced.** The one thing that asks for a radio by itself is the **refill** (section 4). It asks the
  same one request per service, through the same gates, only for a song with no kept answer, one refill at a time and
  only while a song plays with repeat off. A refill that keeps a Queue going sends requests at most once per 10
  minutes. A song of the user's own with nothing of theirs after it does not wait for that, nor does a running
  radio's new seed (one not asked about yet) once the Queue is about to run out: each may ask each service at most
  once per 60 s after a refill last asked it, and one that comes sooner asks when the minute is over, if it is still
  wanted. Both times are kept in the library, so a restart does not reset them, and every refill's request starts
  both. A seed with a kept answer waits for neither. Skipping quickly sends nothing more. A request that is no longer wanted at its turn (paused, repeat on, a new list, a newer
  song of the user's) is not sent. A `429`, a cool-down, a paused gate or any other failure is not retried and not
  told: autoplay goes on from the library.
- **A hit page is one `browse` request**, sent only when the user opens an album, artist or playlist from a search
  result, through the YouTube Music gate like any other request. It reads the first page of songs only, is cached for
  an hour, and sends nothing for a page that is held, that is no longer wanted at its turn, or while the gate or the
  account lets nothing through. Nothing is retried.
- **Spotify import is paced.** Fetch pages slowly, once, and cache. Re-import only on request.
- **Updating an import asks for less.** For each service an update reads liked songs only down to the known ones and
  only the playlists that are new here (those already imported are never read again by an update, and nothing is ever
  removed), through the same session, gate, pacing and 429 handling as the import. A playlist's own new songs come
  only from the user's **Pull new songs**. An update also runs in the background (Settings switch, on by default),
  one service at a time, never opening a login window and skipping a service that is cooling down, paused, expired
  or busy.
- **The background update waits for use.** A round is due 3 hours plus a random 0-30 minutes after the last one
  started, never sooner, and only if Lumen was used since: a song played, the window came to the front, the user
  did something in it, or it was started. The time of the last round is kept in the library before the round's
  first request, so restarts and crashes do not repeat it. A round comes at least 20 s after the start, or after
  the first use once the wait is over; use in the last 20 s of the wait may bring it sooner. A wake or a long absence
  brings one at most. A clock set back counts the wait anew from then; a clock set forward brings no extra round while
  Lumen runs.
- **YouTube Music import is paced.** It starts only on request and reads one `browse` page at a time through the
  YouTube Music gate, with a further 1-2 s (random) between pages, so a search or a song can go in between. A `429`,
  a refused session or a failed request stops it, and nothing is retried until the user asks.
- **Spotify search is one query per search**, on the playback account only, after whatever of the token flow is
  missing (tokens are reused). It is sent on Enter or a type chip, never retried, cached for an hour, at least 1 s
  after the one before, and after failures later each time (2 s doubling to 60 s). After 3 unexpected answers with
  no search that worked between them, search alone is paused until Lumen is restarted, the Search view says so and
  playback goes on. Nothing is sent while the Spotify safety gate is stopped; a `429`, `401`, `403` or challenge
  stops that gate, so playback stops too. A search under way sends nothing more once the account changes.
- **A changed Spotify web player is not retried.** A TOTP version the token endpoint no longer takes, or a
  persisted query Pathfinder no longer knows, stops the import or lookup at that request and ends search until
  Lumen is restarted, with one notice that Lumen needs an update. The sign-ins are kept.
- **No bulk scraping, no downloading, no mass searching.** Matching 2,000 imported tracks runs as a slow
  background queue, not a burst.
- **Play like a listener:** only the playing track streams, with no audio pre-fetch beyond mpv's small buffer.
  One bounded exception, so that a natural song change has no gap: the start of the **next entry only** may be
  fetched, and only in the **last 15 seconds** of the current queued song. The player hands mpv the already
  resolved stream then; mpv opens it once the current song is all read, and buffers no more of it than its usual
  limit (20 seconds or 8 MiB, section 2). Nothing further ahead is fetched. The handed stream is **dropped on any
  queue change, skip or shuffle toggle**, and also when the repeat mode changes what comes next, a seek leaves
  those last seconds, the stream expires, the account changes or the service is paused. A dropped stream is
  taken out of mpv's playlist and never played. mpv cannot cancel a fetch that has begun: it frees that buffer
  when it next opens a file and fetches no other ahead before then, so a change that late can bring back the
  short gap, never a second pre-fetch.
- **Fail closed:** on repeated errors, captcha or "unusual traffic" responses, pause that service and tell me.

Personal use / terms of service: YouTube, SoundCloud and Spotify all forbid this kind of access. This is a real
risk to my own accounts (warnings, rate blocks, in the worst case a ban). Use accounts I can afford to lose.
Spotify audio is never downloaded or recorded; it plays only inside Spotify's own web player on a
separate account. The Spotify safety gate stops it at the first 429, refused licence, 401, login or challenge
page, whether the web player or the search met it ([ADR 0004](adr/0004-spotify-playback-web-player.md)). It puts no limit of its own on track starts or licence
requests (since 2026-12-01); it keeps those of the last 30 minutes in the library, a load whose page was asked
for and left before it played counting as a start, and the unattended check scripts cap themselves by them. A matched
song plays from its match unless the user asks for Spotify, so the web player is used less. A load that follows the
one before within 0.4 s waits until no other has come for 0.4 s, so skipping past songs does not load a page for each;
the song before stops at once, and the song after one that ended or failed never waits. No page is asked for a song that
was already left when the player window got to it. An ad is muted, gets one press of the player's skip and, if it
stays, ends the Spotify song for its match; the history counts ads without their content.

## 4. Architecture

```
┌─────────────── Svelte UI (WebView2) ───────────────┐
│ Sidebar │ Main view (home / search / playlist)     │
│         │                                          │
│─────────┴──────── Player bar ──────────────────────│
└──────────────▲ Tauri commands  │ events ▼──────────┘
               │                 │
┌──────────────┴─── Rust core ───┴───────────────────┐
│  api/        Tauri commands + event emitters        │
│  player/     mpv wrapper, queue, shuffle/repeat     │
│  sources/    Source trait:                           │
│                youtube.rs  soundcloud.rs  spotify.rs │
│  resolver/   Resolver trait: yt-dlp first, others    │
│  recs/       recommendation engine                   │
│  library/    SQLite (rusqlite): tracks, playlists,   │
│              history, stream/match caches            │
│  art/        thumbnail download/resize/cache         │
│  media/      souvlaki media keys + OS overlay        │
└─────────────────────────────────────────────────────┘
```

### Core data model

```rust
enum SourceKind { YouTube, SoundCloud, Spotify }

struct SourceRef { kind: SourceKind, id: String }

struct Track {
    id: Uuid,                 // our own id
    title: String,
    artists: Vec<String>,
    album: Option<String>,
    duration_ms: u32,
    artwork_url: Option<String>,
    isrc: Option<String>,     // helps match Spotify -> YouTube; Spotify: from spclient track metadata, lazily
    sources: Vec<SourceRef>,  // same song can exist on several services
}
```

Metadata and audio are **separate roles**. Spotify is a metadata source only to `Source` and `Resolver`; its songs
become audio only inside its own web player ([ADR 0004](adr/0004-spotify-playback-web-player.md)), behind the same
`Engine` seam as libmpv: a routing engine sends `Media::Spotify` there and everything else to libmpv.

```rust
trait Source {
    // `wanted` is asked when the search's turn comes; false sends nothing.
    async fn search(&self, q: &str, limit: usize, wanted: impl Fn() -> bool) -> Result<Vec<Track>, SourceError>;
    // A song's radio from the ref's own service; `Unsupported`, with nothing sent, for another's ref.
    async fn related(&self, r: &SourceRef, wanted: impl Fn() -> bool) -> Result<Vec<Track>, SourceError>;
}

trait Resolver {
    // url + expiry + available_at + headers. Spotify refs are `Unsupported`.
    async fn resolve(&self, r: &SourceRef, wanted: impl Fn() -> bool) -> Result<StreamInfo, ResolveError>;
    fn forget(&self, r: &SourceRef);   // drop one stream, as after a failed load
    fn forget_all(&self);              // drop every stream, as after an account change
}
```

Both traits use native `async fn` and are used through generics, so tests swap in `FakeSource` and
`FakeResolver`. `YouTube` is the first `Source`; `YtDlpResolver` is the first `Resolver`.

### Library backups

The one SQLite file (`%LOCALAPPDATA%\dev.lumen.player\library.db`) holds every like, playlist, import, match and
play. Rust copies it with SQLite's online backup API (`rusqlite` `backup`, through a read-only connection of its
own, so playback and writes go on) into `%LOCALAPPDATA%\dev.lumen.player\backups\` as `library-<UTC time>.db`:

- before a migration changes a file that already has data (`library-<time>-before-v<N>.db`, the version it had),
  the only copy start-up waits for;
- once a day, on a background thread about 20 s after start, unless a copy was already made that UTC day;
- on request: Settings -> Library backups -> Back up now. Open backups folder shows the folder in Explorer.

The newest 7 copies stay; older ones, and leftovers of a cut-short copy, are removed. A copy is written under a
`.part` name, checked (`quick_check`) and only then renamed, so a copy in the folder is a whole database. A copy is made one at a time. A failed
copy is logged and shown once as a notice, and never stops start-up. If the copy before a migration fails, the
migration still runs and the user is told once that there is no copy of the old file. A `--list` run (a throwaway
library in the temp folder) is never backed up and never touches the user's backups folder.

Restoring is manual for now: close Lumen, then copy a backup over `library.db` in the folder above `backups`
(and delete `library.db-wal` and `library.db-shm` if they are there).

### Resolving playback
- YouTube / SoundCloud track -> resolver returns a direct stream URL with its **expiry time** -> hand to mpv.
- Wait until the stream's `available_at` time, when yt-dlp reports one, before handing the URL to mpv.
  Resolving ahead keeps the stream without waiting; the wait happens when the song is loaded or handed over.
  The time is kept to the millisecond, rounded up, and waited out on the monotonic clock, so a changed wall clock
  moves nothing. The library keeps whole seconds, also rounded up. While the song waits, the player bar, the mini
  player and the fullscreen controls count the seconds down from the time Rust sends.
- Store each URL's expiry. A YouTube stream is also written to the library (`streams` table), bound to a
  digest of the login's cookies, so a replay after a restart starts no yt-dlp run. It is used again only with at
  least 10 minutes left, only for the same login, and only if it still points at `googlevideo.com`. A new login,
  a disconnect and a failed load clear it. The URL is stored unencrypted and holds no cookie or other header
  of the login; it is never logged or sent to the UI. A library that fails costs the saving, never playback.
- A SoundCloud song is resolved through its web API, without `yt-dlp`: the track's transcodings, then the
  address of one of them (progressive first, else HLS; never DRM or a preview), both through the SoundCloud gate
  and with the token sent to `api-v2.soundcloud.com` only. The audio URL is accepted from `sndcdn.com` and
  `soundcloud.cloud` over HTTPS. It is kept in memory only, for the sign-in that resolved it, and used again with
  at least 1 minute left (these URLs are short-lived); one that names no expiry is trusted for 5 minutes. The
  replies are unofficial: anything unexpected fails with a fixed text and no URL is made up.
- A song both services know plays from YouTube Music. A service that may not be asked (signed out, cooling
  down or paused) stops only its own songs and resolves ahead; the other service carries on.
- Store each URL's expiry. **Pre-resolve the next 1-2 tracks** in the queue before the current one ends so
  there are no gaps. **Re-resolve on HTTP 403 or a stall**, mpv will not do this on its own.
- Recovery of the current track: a load or playback error, 10 s without progress while playing, or an end
  more than 5 s early drops the stream and resolves again through the gate, at least 2 s and then 10 s later.
  After those two attempts it stops with a manual retry and counts one gate failure. A retryable failure that
  arrives while paused after both attempts shows the error on resume instead of skipping; it can be retried. An
  expired URL is replaced before a resume or seek uses it. A debug build started with `--break-url` spoils the
  first stream.
- Pre-resolving: once a queued song has played for 3 s (so quick skips cost no run), the next two entries in
  play order are resolved, one at a time, into the same stream cache; moving on to one of them then starts no run. "Next" follows shuffle and
  repeat all; nothing is resolved ahead while one song repeats. A run is ended when its entry is no longer
  the one to resolve (queue edit, shuffle, skip), or when the current song needs a run of its own; a match
  that arrives meanwhile for a nearer entry does not end it, and that entry is resolved after it. A skip to
  the entry being resolved waits for that run and takes its failure as its own. A failed run is not repeated,
  and no more start until another song is current. None starts while the song is paused or loading, also not
  after waiting out the spacing, or while the gate cools down or is paused. Resolving ahead fetches only stream
  URLs; the one audio pre-fetch is the bounded exception in section 3c.
- Gapless via mpv `prefetch-playlist` and `loadfile … append` (section 3c).
- YouTube needs PO tokens / SABR handling in some clients. Bundle Deno + yt-dlp-ejs, optionally a token
  provider later, and auto-update yt-dlp.
- Spotify track -> match on YouTube Music (see below) -> cache the mapping in SQLite. It plays from that match;
  Spotify's web player takes one with no stream, or one the user picks from Spotify (ADR 0004).

### Spotify -> YouTube Music matching
Follows the spotDL order of operations. The Spotify library response carries no ISRC, so it is looked up from
`spclient` track metadata (`metadata/4/track/{gid}`, about one extra request per track) inside the paced
background matching queue and cached permanently; without it, matching falls back to title/artist/duration
scoring.

1. If the track has an **ISRC** and the provider supports it, search by ISRC. One verified hit wins.
2. Otherwise search `title artists` among YouTube Music **songs** (not plain videos). Return early at
   score >= 80 and verified, otherwise pool the results.
3. Keep the top 8, add a view-count bonus (max 15), cap at 100.
4. Score = average of artist match and title match (slugified, word-sorted, fuzzy ratio), -5 on an explicit
   mismatch.
5. Duration match = `100 * exp(-0.1 * |diff in s|)` (7 s off = 50, 14 s off = 25). Drop below 25, or below 50
   when the average is under 75.
6. Hard cuts: artist score < 70 or title match <= 60. Penalise "live", "remix", "cover", "sped up" (15 each) only
   when absent from the Spotify title; clamp the title score at 0. Prefer Topic / official-audio channels.
7. Weights live in data, not magic numbers. Cache the match together with its scores (the `matches` table: the
   Spotify song, the playable `SourceRef` and the artist, title, duration and overall scores).

As built: one songs search is made per song (after the ISRC search, when that gives no single verified hit), so
step 2 has no further search to skip. A length of 0 is unknown: the duration step is left out and the kept
duration score is 0. Hits of an ISRC search that settled nothing compete with the title search's. "Verified" is
YouTube Music's official-audio video type, which ranks 5 ahead (a weight; not part of the kept score). The
view-count bonus spreads 0-15 from the least to the most played of the eight, and is left out where a row gives
no count Lumen can read (English and Danish are read). The explicit mark comes with the ISRC from track metadata.

**Unmatched or low-confidence tracks:**
- No match on YouTube Music -> try SoundCloud -> if the separate Spotify playback account is connected, play in Spotify's hidden web player ([ADR 0004](adr/0004-spotify-playback-web-player.md)); otherwise grey the track out, skip it during playback and show a toast.
- A match that is more than 3 s off in duration, or below the confidence threshold, goes to the
  **review list** where I can fix it manually. Corrections are cached.

As built: "below the confidence threshold" is a kept overall score under 80 (a weight, as is the 3 s). The review
list also holds the songs nothing matched. A replacement search is one songs search through the YouTube Music
gate, answered from the search cache when it can be. A listed song can also be kept on Spotify: kept as a manual
match of each of its Spotify ids to itself, so it plays only in the web player, counts as unmatched and is never
searched again. While the playback account is connected, its Spotify version can be played by itself from the list.

Coming up first, as built: a song in the next two places of the play queue that the matching queue has yet to settle
is taken before all others, on YouTube Music and then on SoundCloud, with the same pause and the same requests. Only
the order changes: a song the matching queue would not reach (neither liked nor in a playlist) is not added to it.
Once it has a match it is read again, so that it can be resolved ahead.

SoundCloud, as built: when no song waits for YouTube Music (songs coming up excepted), each song it found nothing for (also one given up on
earlier, but not one passed over for failed requests) gets one songs search through the SoundCloud gate, with the
same query, scoring, cuts and review rules; the explicit mark and the view-count bonus do not apply. Blocked,
preview and DRM-only songs are left out. It is skipped without a connected account, while the gate is cooling down
or paused, and starts when the account can be asked. An answered search is never made again. One that gets no usable
reply waits for **Resume matching** and is dropped after three tries. Being offline, timing out, not finding the web
player's client id and not saving the session wait the same way but are not counted. A correction by hand always wins.

### Recommendations ("Radio" and "Home")
Score and mix candidates from several signals:
1. **YouTube Music radio** for the seed track (strong, ready-made).
2. **Own history**: play counts, skips (< 30 s = negative), likes, time of day.
3. **SoundCloud related tracks** when the seed is from SoundCloud.

Rules: de-duplicate across sources, max 2 tracks per artist in a row, never repeat something
played in the last N tracks, down-rank skipped tracks. Home screen = "Because you played X",
"More from artists you like", "Rediscover" (old favorites not played recently).

**Autoplay** (the first part built) uses the own history only. Per song: play count, finished plays, skips (a play
moved on from with under 30 s listened; a replaced, failed, interrupted or app-closed play never is), likes
(Lumen's own and the imported Spotify, SoundCloud and YouTube Music ones), when it was last played and the time of day it is
played. Liked, often-finished and rested songs and those heard at about this time of day rank up, skipped ones
down; the weights are data. Copies of one song (a shared ref or ISRC, or the same title and artist within 3 s)
count and are picked as one. None of the last 50 different songs played repeats, unless nothing else is left (then
oldest first); at most 2 songs by one artist come in a row; a song with nothing to play from is never picked. A
pick sends no request and reads a copy of the library held in memory.

A pick stays close to the session: songs **related** to it come before all others, ranked among themselves as above,
and the rest are picked only when no related song may come next (the two-in-a-row artist limit still holds). Related are songs by an artist of a recently heard song
(one of the last 20 not skipped, or the playing one) and songs a service offered for any seed since the app started.
A song picked from the library alone does not make its artist related; a restored Queue keeps no autoplay mark, so
its entries count as the user's own.

**Radio** (the second part built) starts from any playable song row or the player bar. The seed plays, or goes on if it
is current, and the upcoming entries become the radio. A seed with a YouTube Music ref asks for its YouTube Music
radio, one with a SoundCloud ref (each its own or its Match's) for SoundCloud's related songs, both at once (section
3c); no search is made to find the seed on another service, and blocked, preview and DRM-protected songs are left out.
Once one service has brought songs, the other has 5 s before the radio goes on without it. The two lists and up to 25
songs of the own history (liked or heard, not played lately, and either by an artist of the seed or offered by a
service for this or an earlier seed of the radio) are mixed: each place in a list is worth that list's
weight divided by the place (YouTube Music 2, SoundCloud 1, history 1, as data), a song's shares add up, and the
highest come first. A song found on several services is listed once and keeps all its refs (a Spotify song gains none;
two Tracks the library already holds stay two). The Autoplay rules then apply: each song once and not the seed, none
played lately unless nothing else is left, often-skipped songs further back, at most 2 by one artist in a row. Songs
queued after the press stay ahead of them. Without a song from either service, the radio is up to 25 picks from the
own history, with a Notice naming each service that failed. The queued songs are kept in the library.

**Home rows** (the third part built): up to 8 songs each, under the shelves of recent songs, likes and playlists.
"Because you played X" holds the songs of the kept radio answers (24 h, the signed-in logins; YouTube Music's and
SoundCloud's mixed by their weights) of the song heard latest among the last 50 played that has one. "More from
artists you like" holds library songs by artists with a liked song or 3 finished plays, none played lately unless
nothing else is left. "Rediscover" holds liked songs and songs heard 3 times that were not played for 30 days. All
follow the rules above; no song is in two rows; an empty row is hidden. Rust builds them from the library and the
kept answers when Home is opened and sends no service request; they do not change while Home stays open. Pressing a
card plays its row from that card.

**Refill** (the fourth part built) keeps autoplay going from radio. With repeat off, a playing queued song with at most
5 songs to come asks once for more, and a song of the user's own with nothing of theirs after it asks at once, so
autoplay follows the song that plays (a Search result that plays by itself becomes the Queue's first entry for this).
The seed is the last of the user's own songs in play order; while a radio runs
(its seed has played or plays) it is instead the latest of the radio's songs that was not skipped (finished, or 30 s
listened), else the radio's seed. The songs are built as a radio's are, from kept answers first and otherwise by one
paced request per service (section 3c), and appended as autoplay entries under the same rules, counted over the whole
Queue. They take the place of the waiting picks that came from the library alone or followed another song; a pick
that has played, or that the user moved, stays. Nothing is appended unless a service offers a song that is neither
queued nor played lately; Autoplay's picks from the library cover everything else, so playback never waits for a refill. A new list or a newer radio ends a
refill that waits, which then changes nothing; one that answers while paused or with repeat on appends nothing.
**Clear queue** also ends the running radio.

Note: Spotify's recommendation endpoints are not used; Spotify is only for importing my library.
Last.fm is dropped to avoid needing an API key; it can return later as an optional extra.

## 5. UI layout (Spotify / YouTube Music style)

The 2026-12 redesign is specified in [design/redesign.md](design/redesign.md); where it differs from the list below, it wins.

- **Dark theme**, own accent color, rounded cards and rows, subtle hover states.
- **Shell**: the library panel (left), the main view and a right panel over a full-width player bar, as one
  continuous surface set apart by tone alone. The two side panels are resizable (drag, or the arrow keys on their
  edge); Rust keeps their widths.
- **Top bar** (sticky, in the main view): back and forward through the route history, which Rust keeps; the search
  field, which opens Search as soon as something is typed and submits on Enter; a gear for Settings. It fades in
  as the page scrolls, in the colour of the page's header.
- **Left sidebar**: Home, Discover, Library, New playlist, list of playlists (each with its source and track count). Search
  is the top bar's field. No account controls.
- **Main view**:
  - Home: horizontal rows of song and playlist cards (responsive grid), then the recommendation rows.
  - Search: source chips (All / YouTube / SoundCloud / Spotify) and type chips (All / Songs / Albums / Artists /
    Playlists). With the All type, a Top Result card (the best match and 3 quick-play songs) comes first, then
    shelves of songs, albums, artists and playlists, each row led by its thumbnail. No Shuffle or Mix button on
    the page; each song has **Start radio** on its row. An album, artist or playlist row (and the Top Result card)
    opens its hit page, a list of its songs that play and queue; a hit that cannot open is not pressable.
  - Settings: **Accounts** holds the controls of every service (YouTube Music, SoundCloud, Spotify import,
    Spotify playback); a page that says why a service is not asked, or where to log in, has an **Open Settings**
    button. Then Playback and About.
  - Playlist / album page: header with large artwork and a background gradient tinted with the artwork's dominant color, which Rust takes from the cached thumbnail (a deterministic placeholder tone until the cover has loaded once or when the cover has no clear color), then a virtualized track list.
- **Player bar (bottom)**: artwork + title, like and **Start radio**, controls, seek bar, volume, queue button.
- **Start radio** is a button on every playable song row (search, library, playlists, import lists and the Queue)
  and in the player bar, except on a Search result only Spotify has.
- **Queue panel** (right side, toggle) with drag-to-reorder. **Save as playlist** in its header asks for a name
  and makes a local playlist of the current song and everything after it, autoplay's picks included, in queue
  order; a song queued twice is in it twice. Played songs are not included, and the queue plays on unchanged.
- Small **source badge** (YT / SC / SP) on each track.
- Keyboard: Space play/pause, Ctrl+F search, Ctrl+Left/Right prev/next, Shift+Left/Right seek 5 s back or
  forward, Ctrl+Up/Down volume, Alt+Left/Right (or the mouse's side buttons) back and forward. Media keys work
  globally.
- **Title bar**: the window is borderless. Caption buttons (minimize, maximize/restore, close) sit at its top
  right and the top chrome drags it, a double press maximizing; Rust acts on both, so the webview has no window
  permissions. Close behaves like the system's button, so close-to-tray applies. Windows 11 snap layouts do not
  open from the maximize button; snapping by drag or Win+arrows works.
- **Mini player**: the tray menu's **Mini player** entry shrinks the main window into a small always-on-top
  player without a title bar (cover, title and artists, previous/play/next, seek; a press on its background moves
  it), in the bottom-right corner of the screen. Its **Full window** button (or the tray entry, which then says
  so) restores the normal size, place and maximized state. It is the same window and webview, so it costs no
  memory; it is never remembered across launches, and its place never replaces the saved window geometry.

## 6. Project structure

The layout is summarized in [CLAUDE.md](../CLAUDE.md) under "Repo layout". The repository is a Cargo workspace: `crates/lumen-core` (everything platform-neutral, built and tested on Windows and Linux CI) and `src-tauri` (the Windows desktop app). The module paths below (`library/`, `sources/`, `resolver/` and so on) are in `crates/lumen-core/src/` unless said otherwise; `src-tauri/src/lib.rs` re-exports them, so inside the desktop app they are still `crate::library`, `crate::resolver` and so on. `lumen-core` holds `paths.rs` for the app's folder locations (data, cache, backups, bin), `guard.rs` for keeping long-running loops and ticketed tasks safe across panics, `sync.rs` for poison-tolerant mutex locking, `state/` for navigation/pages/search/catalog state, `secrets.rs` for atomic two-slot secret storage (Credential Manager via `keyring-core` on Windows, an encrypted file on Linux), `release/` for the daily check for a newer Lumen release, `catalog/`, `audio/` (the engine trait and playback state), `queue/`, `sources/`, `resolver/`, `library/`, `matching/`, `recs/`, `art/` and `logging/` (the rotating log file and the secret scrubber). `src-tauri/src/` keeps what only the Windows desktop needs: `main.rs` entrypoint, `lib.rs` Tauri setup and command/protocol registration, `ipc/` (the Tauri commands and events, with the release commands in `ipc/release.rs`), `shell.rs` for safe Windows shell executable paths, `startup.rs` for the message box shown when Lumen cannot start, `logging.rs` (shows the log folder in explorer.exe), `audio/` (libmpv, engine routing and the player), `media/` (media keys and SMTC), `lyrics/`, and `sources/spotify/` (the playback account and the web player in WebView2). The Svelte 5 app lives in `src/` (`routes/`: `Home`, `Discover`, `Search`, `Library`, `Playlist`, `HitPage`, `Settings`; `styles/`: modular stylesheets imported by `app.css`; `lib/icons/`: Phosphor icons with only the weights in use, made by `scripts/generate-icons.mjs`; `lib/ipc/`: domain-split Tauri IPC interfaces and bindings; `lib/stores/`: state mirroring Rust events; `lib/components/`: `Sidebar`, `PlayerBar`, `NowPlayingView`, `MiniPlayer`, `TrackList`, `TrackTable`, `PlaylistCard`, `TrackCard`, `QueuePanel`, `ReviewMatches`, `SearchResults`, `ServiceImport`, `ItemGrid`, `VirtualRows`, `LibraryUpdates`, `WindowControls`, dialogs; `preview/`: the dev-only UI preview on sample data, `pnpm preview:ui`). Spike records live in `docs/spikes/`, developer scripts in `scripts/`, and docs in `docs/` (the redesign spec in `docs/design/`). `catalog/` holds the domain
shapes, the views built from them, search and Track slices; its static fixtures (sample playlists and albums,
and a generated 5,000-Track playlist) are used by tests and, through `--list`, to fill a throwaway library. The
app itself starts with an empty catalog. `library/` keeps Tracks, likes, history (`listening.rs`), Home data (`home.rs`), local playlists
(`playlists.rs`), kept stream URLs (`streams.rs`), match cache (`matches.rs`, `review.rs`), kept radio answers (`radio.rs`), Spotify playback gate (`spotify_gate.rs`), library backups (`backup.rs`, run by `ipc/backups.rs`), and the serialized write handle (`writer.rs`); a playlist page gets only the rows it shows, as slices from SQLite. `ipc/library.rs` and
`ipc/playlists.rs` run every database command on a blocking thread, and `--list` opens its library in the temp
folder, never the user's own. It marks the sample songs as having no match, so the matching queue asks no
service about them; `--list --keep-list` reopens that library as the last run left it.

In `src/`, `lib/components/ui/` holds the shared primitives every screen is built from (`Button`, `IconButton`,
`Chip`, `Card`, `Dialog`, `PageHero`, `Shelf`, `SongShelf`, the track row blocks `TrackIndex`, `TrackTitle`, `PlayingBars` and `RowActions`,
`ContextMenu` with `menu.svelte.ts`, `SecondsLeft`, and `Tooltip`). `AppShell`, `MainFrame` and `TopBar` are the shell; a page
with a tinted header tells the top bar its colour through `lib/pageTint.svelte.ts`. The tokens and the styles of
all of these live in `src/styles/` (imported by `app.css`). `state/history.rs` keeps the back and forward history, and `library/panels.rs`
the panel widths.

`art/` serves artwork. The webview asks for `lumen://art/<64 or 300>/<track id>` (on Windows WebView2 reaches
it as `http://lumen.localhost/art/...`, which the CSP's `img-src` allows) and never sees a remote address: a Track
row only says `hasArt`, a playlist names its `coverTrack`. `ipc/art.rs` looks the picture's URL up (the
results on show, including their albums, artists and playlists, which have ids of their own; the catalog; then the
library) and `art/` does the rest: `host.rs` allows only HTTPS, port 443
and a few named image hosts (`i.ytimg.com`, `lh3.googleusercontent.com`, `yt3.ggpht.com`,
`yt3.googleusercontent.com`, `i1.sndcdn.com`, `i.scdn.co`), redirects included; `fetch.rs` sends no cookies or
credentials and reads at most 2 MiB; `resize.rs` decodes at most 2,048 px a side, cuts a square from the middle
and writes both sizes as JPEG; `disk.rs` keeps them in the `art` folder of the app's cache folder under a 160 MiB
cap, dropping the longest unused first. `ArtCache` makes callers asking for one picture share one fetch, runs
at most three fetches at once, gives a free one to the newest request (`turns.rs`; a picture asked for again
while it waits counts as new), so the rows on screen load before those scrolled past, waits as long as a 429
asks (or 30 s, doubling to 15 min) and leaves a failed picture alone for 10 minutes. The limiter is its own:
the account gate is for the account, and image requests carry no session. Only the main window may ask; paths are parsed strictly and never reach the file system.

`sources/youtube/` holds the YouTube Music session (`account.rs`, `cookies.rs`, `session.rs`), the
account-safety gate (`gate/`: rules, saved state, clock) and the web client (`auth.rs`, `client.rs`,
`transport.rs`, `http.rs`, which follows the Windows system proxy like the login window). `service.rs` owns the
account, the gate and the transport and is the only way a request goes out. Spotify uses the same gate type and
transport, still defined under `sources/youtube/`, with a gate state of its own. `sources/youtube/search/` asks YouTube Music for what a query matches, one request per query and type chip
(`client.rs` holds each chip's ytmusicapi filter), parses the reply (`parse.rs` for songs and the shelf walk,
`hits.rs` for albums, artists, playlists and the Top Result card; rows are told apart by where they lead, never by
their words, and a shelf or row of an unknown shape is skipped) and keeps recent results in memory, one entry per
query and chip.

`sources/youtube/import/` reads the liked songs, the library's list of playlists and then each playlist, one
`browse` page at a time: `requests.rs` asks (in both kinds of continuation YouTube Music uses), `pages.rs` reads the
replies and `mod.rs` runs it. `library/youtube.rs` keeps the imported list, the progress, the playlists still to be
read and the songs of the one being read; its last page writes the local playlist (`library/playlists.rs`) in one
step, in place on a re-import. A reply of an unknown shape is a failure, never an empty list, so it writes nothing.
A list whose way on stops working is read from its first page again, and a playlist that is gone, or stays
unreadable for three tries, is left out; its local copy stays. A sign-in made since goes on only for the same
account. `ipc/youtube_import.rs` owns the commands and the progress event. What both this and the SoundCloud import
tell the UI is `sources/import.rs`.

Each of the three imports has an **update** (`update.rs` in `sources/youtube/import/`, `sources/soundcloud/import/`
and `sources/spotify/service/`). It reads the liked songs from the newest until a page ends in songs the last import
listed, holds them in memory and writes them on top of that service's list in one step (`library/update.rs`). It then
reads the whole list of playlists and puts only the playlists that are not imported yet (and not ignored) in the import's
own queue, so they are read, retried, cancelled and resumed as in an import; for one already imported only a new name
and cover from the list are written. `pull_playlist_updates` (`ipc/playlists.rs`) is the one way an imported
playlist is read again: each service's `pull_playlist` queues just that playlist as a one-playlist update and merges
it through the same additive write (`library/playlists.rs`), so removed entries, a chosen name and hidden stay as they
are. A playlist that could not be read is kept with what its listing then said (`left_out_playlists`) and is asked for
again only once that differs, after 7 days where the listing said nothing, or by a full import. The background update
is `sources/background.rs` (when a round is due, and a round that updates each ready service in turn), wired by
`ipc/auto_update.rs` (the setting `auto_update_library`, and what counts as use). SoundCloud and YouTube Music name
the account, and an update refuses another one before it writes anything. Spotify's replies do not: there the read of
the liked songs has to end in three the last import listed, within five pages; where fewer than three can be read, its
playlists have to tell, and where it left too few of both, the update goes on. The Spotify sign-in is not forgotten
while an update runs.
`sources/import.rs` holds what the three share.

`sources/mod.rs` holds the `Source` trait, `sources/headers.rs` builds consistent web-client headers, and `sources/youtube/source.rs` implements `Source` over the service.

`sources/spotify/` imports the liked songs and the playlists: the captured session (`session.rs`), the web
player's requests and replies (`web.rs`, `totp.rs`, `page.rs`, `playlists.rs`, and `isrc.rs` for a song's track
metadata) and the paced import (`service.rs`, with `service/lookup.rs` for one song's lookup), which reads the
liked songs, then the list of playlists, then each playlist. `library/spotify.rs` keeps the imported list, the
progress and the songs of the playlist being read; its last page writes the local playlist
(`library/playlists.rs`) in one step, in place on a re-import. An imported playlist is the user's to change in Lumen
(rename, add, remove, reorder, hide), and nothing is sent back to the service. A re-import only adds the songs it has
not seen: it never removes or reorders songs, never overwrites a name the user chose, and never un-hides a playlist.
Deleting an imported playlist records it in `ignored_playlists`, so no update brings it back until Settings restores it.
One removed on Spotify stays here. A playlist Spotify will not show (403, gone
or of an unknown kind) is passed over, and one whose page fails three times is too; its local copy stays. A reply
or an item of an unknown shape writes nothing. `ipc/spotify.rs` owns the login window, the commands and the
progress event. The separate playback account (ADR 0004) is `playback.rs`: the free-account check, its own
credential and its own WebView2 profile folder (`spotify-playback-profile` in the app's local data folder);
`ipc/spotify_playback.rs` owns its login window, commands and event. Neither side reads the other's session.
`search.rs` is the live search on the playback account: the token flow of `web.rs`, one persisted query, its cache
and the safety gate it shares with the web player; `ipc/spotify_search.rs` hands it that account's sign-in.

`sources/spotify/web_player/` plays songs on that account: the safety gate (`gate.rs`, kept by
`library/spotify_gate.rs`), what a response or address means for the account (`safety.rs`), everything that depends
on the page's structure (`page.rs` and `player.js`), the rules for one load (`rules.rs`: mute, presses, end and
failure), the `Engine` the player calls (`engine.rs`) and the task that carries a load out on a window behind the
`Page` trait (`driver.rs`). `ipc/spotify_player.rs` is that window: hidden WebView2, muted and watched before it
loads anything. To stay under its memory cap its webview loads unseen with a low memory target and never leaves
that level: before the press that starts a song it is made seen (an unseen page starts none) and set to low anew,
which gives up what the page took while it loaded, and again once the song plays. A window kept for the next song is
trimmed the same way before that song's page loads.

`sources/soundcloud/` holds the SoundCloud account: the captured session (`session.rs`), finding the public
`client_id` in the web player's bundles (`scrape.rs`), the web client's requests and what their replies mean
(`web.rs`), the service that owns the session, the transport and a gate with a state of its own
(`service.rs`), the only way a request goes out, with the search cache, reading a search reply (`search.rs`) and
a song's stream replies (`stream.rs`), and
the `Source` implementation (`source.rs`). The import of the likes and the account's own playlists is
`import.rs`, with its replies in `pages.rs` and its requests in `service/library.rs`; `library/soundcloud.rs`
keeps the songs, the progress and what SoundCloud last said about streaming each song (`soundcloud_playability`;
a playlist's song is asked for unless that said it can be played, or the running import has asked for it already,
`soundcloud_asked`). A stream that resolves and a search that shows a song as playable take its mark off. It starts only when asked, reads one page at a time through the gate, stops on
a 429, an expired session or an unknown reply, and goes on from there when asked again. A next page is followed
only on the web API, for the same list. A song that a reply for songs by id leaves out is gone. An empty reply to
several ids marks nothing: those songs are then asked for one at a time, until one of them is there, which sends
the rest back to being asked together; the third such wrong reply stops the run. A playlist that is gone, or whose
reply stays unreadable for three tries, is left out and its local copy stays. `ipc/soundcloud.rs` owns the login
window, the commands and the status event; `ipc/login_window.rs` holds what reading any login window takes.

`matching/` makes the imported songs playable: `score.rs` holds the weights and judges the candidates that
`sources/youtube/search/songs.rs` finds, and `service.rs` is the background queue. `library/matches.rs` keeps the
matches, the looked-up ISRCs, the tries and the songs given up on; `ipc/matching.rs` owns its commands and
progress event.

`recs/` picks the autoplay songs: `taste.rs` holds the weights and the rules over a copy of the library held in
memory, and `live.rs` keeps that copy on a thread of its own, read through `library/listening.rs`. `radio.rs` fills
a radio, and `home.rs` (with `taste/rows.rs`) builds Home's recommendation rows, which `ipc/home.rs` hands the UI.

`resolver/` holds the `Resolver` trait, the `SoundCloudResolver` (`soundcloud.rs`) and `YtDlpResolver`, which runs the bundled yt-dlp and
Deno for one video at a time through that gate: the arguments (`args.rs`), the temporary cookie jar (`jar.rs`),
the process tree (`process.rs`), reading the answer (`stream.rs`), the in-memory stream cache and the streams kept
in the library (`kept.rs`, over `library/streams.rs`), and the daily yt-dlp update (`update/`: GitHub release check, checksum, safe unzip and folder swap-in, with its record on disk; three resolves in a row that fail because of the updated yt-dlp itself, not the network, a 403 or the session, give the bundled copy back and reject that release). `ipc/` connects these to the UI (`about.rs` reports locally known software versions and opens bundled third-party licences; `account.rs`, `home.rs`, `radio.rs`, `review.rs`, `search.rs`, `playback.rs`, `recovery.rs`, plus service and library modules), `queue/` handles queue state and shuffle/repeat modes (`modes.rs`), `media/` owns global media keys and SMTC identity (`identity.rs`, `smtc.rs`),
and `audio/` holds the engines (libmpv, and `route.rs` over it and the web player) and the player (`player/*`), including pre-resolve (`ahead.rs`), stream
recovery, the fall back from the web player to a song's match (`player/web.rs`) and the user's change of source
(`player/switch.rs`).

## 7. Milestones

0. **Spikes** *(Done)* (before any UI, records in `docs/spikes/`):
   - a. Bare Rust binary: `yt-dlp` (with Deno) resolves one YouTube Music track and libmpv plays it.
   - b. Tauri hello world plus `scripts/measure-ram.ps1` summing private working set of all processes.
   - c. Login spikes: Tauri login windows for YouTube Music, SoundCloud and Spotify with one authenticated call each.
1. **Skeleton** *(Done)* - Tauri 2 + Svelte + Tailwind, dark layout with sidebar, main view and player bar
   (static data). Measured baseline RAM.
2. **YouTube Music playback** *(Done)* - search YouTube Music, click to play through libmpv, play/pause,
   seek, volume, progress events to the UI.
3. **SQLite library + resolver trait** *(Done)* - `rusqlite`: liked songs, local playlists, play history, artwork
   cache, stream-URL expiry and match caches. The `Source` and `Resolver` traits land here, before the queue.
4. **Queue + media keys** *(Done)* - add / play next / reorder / remove, shuffle, repeat, pre-resolve next 1-2
   tracks, re-resolve on 403, media keys + Windows media overlay.
5. **Spotify import** *(Done)* - in-app login (web token), paced import of playlists + liked songs, YouTube matching with cache,
   fallback chain (YTM -> SoundCloud -> grey out + toast) and the "couldn't match" review list.
7. **SoundCloud** *(Done)* - search + playback in the same queue, source badges, combined search view, library import, SoundCloud fallback for unmatched Spotify songs.
   Runs before Milestone 6 (decided 2026-11-29) so recommendations draw on every source.
9. **Spotify playback** *(Done; signed off in #197, on `main` via #292)* - Spotify tracks play in Spotify's web player in a hidden WebView2 window on a separate
   account, watched by the safety gate, plus live Spotify search (#207) and per-song source switcher (#205). Runs after 7 and before 6 ([ADR 0004](adr/0004-spotify-playback-web-player.md)).
6. **Recommendations** *(Done; signed off by `scripts/milestone-check.ps1 -Milestone 6` (#290), on `main` via #292)* - radio from any track, paced autoplay refills, Home screen rows, skip/like signals. The script runs six real-app checks on a `--list` library: Start radio, the kept answer after a restart, autoplay past a short list, the three Home rows, an empty library, and skips in the history. Budget: one YouTube Music search and at most one radio request, muted.
8. **Polish** *(In progress)* -
   - Done on `dev`: dark theme/palette polish, dialog focus trap + shortcut pausing (#214), persistent volume (#213), queue jump (#216), scroll preservation (#210), page load retries (#211), closable error banner (#212), disconnect confirm + queue toast (#217), search hit pages for YTM albums/artists/playlists (#215), history-jump autoplay fix (#226), daily yt-dlp auto-update with a Settings switch (#270), artwork-color gradients, Settings page, mini-player (#433), and Windows SMTC identity (#123).
   - Remaining: follow-ups (#221, #230, #196, #194, #186, #136, #122), Discord status.

Each milestone ends with: it builds, it works in the real app, and RAM is within budget (3-launch `scripts/ram-run.ps1`).

## 8. Setup / requirements

- Rust (stable) with the MSVC toolchain, Node 20+, pnpm, Tauri CLI, Tauri 2 prerequisites for Windows
  (WebView2 is built into Windows 11).
- `libmpv` DLL (`libmpv-2.dll`) bundled next to the exe, with the Vulkan loader (`vulkan-1.dll`) it imports, since not every Windows machine has one (#317).
- yt-dlp as its official unpacked build (`yt-dlp_win.zip`: a `yt-dlp/` folder with `yt-dlp.exe` and `_internal/`, which starts in about 0.2 s, while the single-file exe first unpacks itself for seconds on every run) as a Tauri resource, and `deno.exe` as a Tauri sidecar (`scripts/fetch-pinned-binaries.ps1`). Once a day Lumen fetches a newer yt-dlp zip from GitHub, checks its SHA-256, unpacks it and checks that it runs, and uses it in place of the bundled copy, which stays as the fallback (switch in Settings, #270).
- Windows installer (#294): `pnpm tauri build` runs the release build and makes the NSIS setup exe,
  `src-tauri/target/release/bundle/nsis/Lumen_<version>_x64-setup.exe` (about 86 MB, no code signing, so SmartScreen warns).
  `pnpm tauri build --no-bundle` still builds just `lumen.exe`, which `scripts/milestone-check.ps1` and `scripts/ram-run.ps1` use.
  The first bundle downloads NSIS and its helper DLL into the Tauri cache; it needs the binaries from `scripts/fetch-pinned-binaries.ps1`.
  - Installs for the current user only (no admin prompt) into `%LOCALAPPDATA%\Lumen`: `lumen.exe`, `libmpv-2.dll`, `vulkan-1.dll`, `deno.exe` side by side and `yt-dlp\`, which is where the app looks for them, plus `licenses\` (libmpv LGPL texts and source pointer, Vulkan loader, yt-dlp, Deno; the files in `src-tauri/licenses/`) and `uninstall.exe`.
  - WebView2 is fetched with Microsoft's bootstrapper when it is missing.
  - The Start menu shortcut carries the AppUserModelID `dev.lumen.player`, the bundle `identifier`, which is the same string the app sets at startup (`ipc::media::identify`). That is what names the app "Lumen" in the Windows media overlay and on the lock screen (#123). Keep the two the same: the app reads the `identifier` from `tauri.conf.json`.
  - The daily yt-dlp update writes only under `%LOCALAPPDATA%\dev.lumen.player\yt-dlp-update` (each version in its own `versions\<version>` folder), never into the install folder. The installer removes the single-file `yt-dlp.exe` that older versions installed.
  - The log is `%LOCALAPPDATA%\dev.lumen.player\logs\lumen.log`, with up to three older files beside it (`lumen.1.log` to `lumen.3.log`, 512 KiB each, the oldest removed). Written by a thread of its own through `tracing`; every line passes a scrubber that cuts web addresses to their host and hides cookies, tokens and signatures. Settings > About has "Open logs folder".
  - Uninstall removes the program folder and shortcut and keeps the library and settings in `%LOCALAPPDATA%\dev.lumen.player`; ticking "Delete the application data" removes that folder too. Credential Manager entries are not removed by either choice (Disconnect in Settings clears them).
- Releases (#321): pushing a `v<version>` tag runs `.github/workflows/release.yml`, which checks that the tag
  matches the version in `Cargo.toml`, `tauri.conf.json` and `package.json`, builds the installer with the pinned
  binaries and puts it, with `SHA256SUMS.txt`, on a **draft** GitHub release. It never publishes; the draft is
  published by hand. Tagging needs the owner's OK.
  - The app tells of a newer release and installs nothing. About 45 s after start, at most once a day (the time is
    kept in the library's settings), Rust sends one anonymous request for the latest published release. Drafts and
    pre-releases are not in the answer. A failure waits longer each time (a day doubling to a week, plus jitter),
    and a `429` or rate limit waits at least as long as GitHub asks. A newer version shows a dismissible notice
    whose button has Rust open the release page. A `--list` run asks nothing.
- Accounts for the services I want to use (YouTube Music, SoundCloud, Spotify). No API keys, no developer apps:
  each service is connected by logging in inside Lumen (see section 3b).
- Session data is stored with `keyring-core` (Windows Credential Manager), never committed.

### Spotify notes
- Spotify's library is read through the web player token (liked songs, playlists, followed artists). Playback
  goes through the web player itself on a separate account (Milestone 9, [ADR 0004](adr/0004-spotify-playback-web-player.md)).
  The token flow is unofficial and has changed before (TOTP, 2025).
- List the library through Pathfinder `fetchLibraryTracks`, not REST `/v1/me/tracks` (HTTP 429 with a web
  player token).
- ISRC is not in the Pathfinder response. `spclient` track metadata has it (10 of 10 sampled); fetch it lazily,
  cache it in SQLite and pause on 429.
- Read `clientVersion` at run time; it changed within 30 minutes during the spike.
- The official developer-mode limits (Premium owner, 5 users, `/items`) do not apply: there is no developer app.

## 9. Risks

| Risk | Mitigation |
|---|---|
| YouTube changes break stream extraction, or needs PO tokens / SABR | yt-dlp as primary with pinned version (auto-update in M8), bundled Deno + yt-dlp-ejs, swappable resolver backends |
| Stream URLs expire mid-play | Store expiry, pre-resolve next 1-2 tracks, re-resolve on 403 or stall |
| RAM budget exceeded (WebView2, sidecars) | Hard cap 200 MB idle and playing since 2026-11-28, with 100 / 150 MB soft targets ([ram-baseline.md](ram-baseline.md)). Accepted transient exception: serialized yt-dlp / Deno resolve peaks (~355-380 MB after #78). Virtual lists, thumbnails only, lean mpv settings |
| SoundCloud `client_id` rotates, new official API credentials need a paid plan | Scrape and re-scrape automatically on 401/403 (once, then retry once), retry on stream-URL step |
| SoundCloud Google sign-in popup does not open in WebView2 | Email/password sign-in works; the login window opens the provider popup on the login's InPrivate session (#295) |
| Spotify web token flow changes again (TOTP, `client-token`, Pathfinder query hash) | Worked on 2026-11-26 (TOTP v61). Import does not depend on playback; isolate in one module; manual re-login |
| Spotify web player playback (Milestone 9): page changes, skipped ads raising the ban risk, account warnings, ~281 MB playing / ~548 MB start peak | Separate account, matched songs stay on their match unless the user picks Spotify, stop at the first 429; window destroyed when no Spotify track is playing or next; matching as the fallback ([ADR 0004](adr/0004-spotify-playback-web-player.md)); cold start peak > 550 MB tracked in #197 |
| Spotify rate limits (REST `/v1/me/tracks` answered 429) | Use Pathfinder, fetch ISRCs lazily and paced, honor 429 with a cool-down |
| Account flagged or banned for unofficial access | Section 3c: one session per service (except ADR 0004 separate playback account), low rates, backoff, caching, resolve only current + next 1-2, pause on 429/captcha. Not a guarantee |
| Session cookies leaked or expired | Credential Manager only (`keyring-core`), re-login on 401/403, never log tokens (the log scrubs them, section 8) |
| Google blocks login in embedded webviews | Not blocked in live checks; fallback is importing cookies from a logged-in browser |
| Wrong Spotify -> YouTube matches | spotDL-style scoring, review list for > 3 s off or score < 80, manual "fix match" or "keep Spotify", cached corrections |
| GPL-3 if `rustypipe` is linked | Not linked; keep optional and decide license before publishing |
| Unofficial APIs and terms of service (YouTube, SoundCloud and Spotify forbid this) | Personal use only, no redistribution of audio. This is a real risk, not a formality |

## 10. Conventions for working with agents

- One milestone at a time; small, reviewable vertical-slice tickets.
- Rust: `cargo clippy --all-targets -- -D warnings` clean, `thiserror` for errors in modules, `anyhow` at the top level.
- Frontend never calls external services directly - always through Rust commands.
- All player state lives in Rust; the UI is a mirror updated by events.
- Measure RAM with the 3-launch `scripts/ram-run.ps1` only at the end of a milestone (never per ticket).

## 11. Research and decisions

The decisions above started from a plan review, a survey of how other well-starred projects resolve songs, and
the spotDL matching code (`spotdl/providers/audio/base.py`, `utils/matching.py`).

### Milestone 0 Verdict (2026-11-26)

| Question | Verdict | Record |
|---|---|---|
| RAM budget | Hard cap 200 MB idle and playing (soft targets 100 / 150 MB); transient resolve and login-window peaks documented (section 2) | [ram-baseline.md](ram-baseline.md) |
| Playback and resolver | yt-dlp + Deno resolves and libmpv plays; yt-dlp behind the `Resolver` trait | [ADR 0001](adr/0001-ytdlp-primary-resolver.md) |
| yt-dlp client set, signed in | Defaults (Opus 251); `web_music,web` needs a PO token for audio on a free account | [ADR 0003](adr/0003-ytdlp-client-set.md) |
| YouTube Music login | Works in WebView2; authenticated library call and resolve passed | [ADR 0002](adr/0002-in-app-login-no-api-keys.md) |
| SoundCloud login | Works with email/password; Google popup did not open in the spike (allowed since #295); likes call passed | [ADR 0002](adr/0002-in-app-login-no-api-keys.md) |
| Spotify login | Works; Pathfinder for liked songs, `spclient` metadata for ISRC, REST answers 429 | [ADR 0002](adr/0002-in-app-login-no-api-keys.md) |
| Domain model | Terms and boundaries for Milestone 1 onwards | [CONTEXT.md](CONTEXT.md) |

### Still unverified

- Cold start latency (target <= 1.5 s to usable UI).
- RAM returning to budget after closing the Spotify login window.
- SABR streaming status / YouTube extraction changes over time.
- Cold Spotify playback window start peak consistently below 550 MB (#197) and reused-window second-song start peak.
