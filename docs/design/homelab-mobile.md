# Homelab Server & iOS Mobile Listening Architecture

Status: Proposed (design doc)
Scope: Extends Lumen with a headless Linux homelab server for private iPhone (iOS) background audio over Tailscale, while keeping the existing Windows desktop app intact and honoring all account-safety rules in [docs/PROJECT.md](../PROJECT.md) section 3c.

---

## 1. Target Use Case

Listen to Lumen's unified library (YouTube Music, SoundCloud, and imported Spotify playlists/likes) on an iPhone while training, with the screen locked, over cellular data or Wi-Fi:

- **Client device:** iPhone running iOS (primary browser: Firefox on iOS).
- **Network transport:** Private Tailscale tailnet, exposed to the user's devices via `tailscale serve` over automatic Tailscale HTTPS (`https://<host>.<tailnet>.ts.net`). No public port forwarding, no public domain exposure, no third-party relay.
- **Host:** Always-on Linux homelab server (x86_64 or arm64, systemd service or container) running `lumen-server` alongside `yt-dlp`, `deno`, and optional `ffmpeg`.
- **Scope boundary:** Still strictly personal, single-user, non-commercial, and no API keys. The Windows desktop app remains unchanged in its RAM budget and hard rules ([docs/PROJECT.md](../PROJECT.md) section 1 and section 2); this design adds a headless Linux backend target rather than turning Lumen into a multi-user web service.

---

## 2. Why iOS Browsers Fail & The Hybrid Winner

### iOS WebKit constraints

Running a pure web app or PWA in Safari or Firefox on iOS fails the daily training use case for two structural reasons:

1. **WebKit engine lock-in and background suspension.** On iOS, Firefox (and every other third-party browser) is required to use Apple's WebKit engine (`WKWebView`), not Gecko. iOS aggressively suspends JavaScript execution, timers, and SSE/WebSocket connections shortly after the screen locks or the user switches apps. While a single `<audio>` element can continue playing its current buffer, transitioning to the next track in a queue frequently stalls or stops when JavaScript must wake up to request or resolve the next stream URL.
2. **No native WebM/Opus `<audio>` support.** YouTube Music's default `bestaudio` selection (`yt-dlp -f bestaudio`) commonly returns Opus in a WebM container (`itag 251`). iOS WebKit `<audio>` does not natively play WebM/Opus; it expects MP4/M4A (AAC or compatible tracks) or HLS.

### The hybrid architecture

Instead of fighting WebKit background limits, split daily audio playback from Lumen-specific management on the same Tailscale HTTPS server:

```
                      iPhone (over Tailscale HTTPS)
     +-------------------------------------------------------------+
     |  Native iOS OpenSubsonic Client   |  Thin Mobile Web UI     |
     |  (Amperfy / Substreamer)          |  (Firefox / Safari)     |
     |  - AVPlayer background audio      |  - Cookie import/refresh|
     |  - Lockscreen & AirPods controls  |  - Start Radio & Home   |
     |  - Optional offline cache         |  - Spotify match review |
     |  - Browse, search, playlists      |  - Library updates      |
     +-----------------+-----------------+------------+------------+
                       | /rest/*                      | /api/* & /
                       v                              v
     +-------------------------------------------------------------+
     |           tailscale serve (TLS termination, tailnet ACL)    |
     +-----------------------------+-------------------------------+
                                   | 127.0.0.1:<port>
                                   v
     +-------------------------------------------------------------+
     |                 lumen-server (Rust + Axum)                  |
     |  - OpenSubsonic adapter (/rest/*)                           |
     |  - HTTP Range audio proxy + iOS format/ffmpeg fallback      |
     |  - Mobile web API (/api/*) + static Svelte 5 bundle         |
     +-----------------------------+-------------------------------+
                                   |
                                   v
     +-------------------------------------------------------------+
     |                    lumen-core (Rust crate)                  |
     |  catalog, library (SQLite), sources, resolver (yt-dlp/Deno),|
     |  matching, recs, art, queue, logging scrubber               |
     +-------------------------------------------------------------+
```

Why this hybrid wins:

- **Native iOS audio reliability without writing a Swift app.** Native OpenSubsonic clients such as Amperfy and Substreamer use `AVPlayer` and `AVAudioSession`, giving reliable background playback across track boundaries, lockscreen and AirPods controls, CarPlay support, and optional offline caching for gym/running dead zones.
- **Full Lumen feature set without cramming into OpenSubsonic.** OpenSubsonic has no native concept of browser cookie import, YouTube Music + SoundCloud hybrid Radio seeds, Home recommendation rows, Spotify-to-YouTube match review, or on-demand service library updates. A thin responsive Svelte 5 web UI hosted at `/` on the same `lumen-server` covers those workflows cleanly.
- **Zero duplicated business logic.** Both the OpenSubsonic endpoints and the web UI call into the same extracted `lumen-core` crate and single SQLite database.

---

## 3. Rust Portability Inventory

The existing backend lives in `src-tauri/src/` and targets Windows (Tauri 2, WebView2, `libmpv2`, Windows Credential Manager, WinRT SMTC). Converting the repo to a Cargo workspace lets both `src-tauri` (Windows desktop) and `crates/lumen-server` (Linux homelab) share `crates/lumen-core`.

```
lumen/
├─ Cargo.toml              (workspace root)
├─ crates/
│  ├─ lumen-core/          platform-neutral domain, SQLite, sources, resolver, recs, art
│  └─ lumen-server/        headless Axum server, OpenSubsonic API, Range proxy, Linux impls
└─ src-tauri/              Windows desktop Tauri 2 shell, libmpv, WebView2 login/Spotify, SMTC
```

### 3.1 Modules moving directly into `lumen-core`

These modules are pure Rust (or need only minor decoupling from `tauri` types):

| Module in `src-tauri/src/` | Notes for `lumen-core` extraction |
|---|---|
| `catalog/` | Domain types (`Track`, `SourceRef`, `SourceKind`), views, search slices. Already platform-neutral. |
| `library/` | SQLite via `rusqlite` (`bundled`, `backup`, `hooks`), migrations, likes, playlists, `streams`, `matches`, radio/home caches. Needs injected `AppPaths` instead of Windows path assumptions. |
| `matching/` | Spotify -> YouTube Music / SoundCloud scoring and paced background matching queue. Pure Rust. |
| `recs/` | Taste scoring, Autoplay, Radio mixing, Home rows, Refill. Pure Rust. |
| `queue/` | Queue, shuffle, repeat, pre-resolve coordination. Pure Rust. |
| `art/` | Thumbnail download, `image` resize (JPEG/PNG/WebP), dominant color, disk cache. Pure Rust; desktop keeps `lumen://art/...` wrapper while server serves `/rest/getCoverArt` and `/api/art/...`. |
| `sources/soundcloud/` | OAuth token refresh, scraped `client_id`, web API client, import, radio, gate. Pure Rust. |
| `sources/youtube/` | Web client, gate, search, import, radio, cookie model. Move the `From<tauri::webview::Cookie>` adapter out of `sources/youtube/cookies.rs` into `src-tauri`. |
| `sources/spotify/` (partial) | Keep token/TOTP flow, Pathfinder library import, `spclient` ISRC metadata, and search in `lumen-core`. Exclude `playback.rs` and `web_player/` (WebView2-only). |
| `resolver/` (core) | `Resolver` trait, `args.rs`, `jar.rs`, `kept.rs`, `stream.rs`, `soundcloud.rs`, and `update/` logic. Platform process execution and binary naming move behind traits / `#[cfg]`. |
| `state/`, `guard.rs`, `sync.rs`, `release/` | Core state, panic guards, poison-tolerant mutexes, release checker. Pure Rust. |
| `logging/` (core) | Rotating `tracing` file appender and secret scrubber move to `lumen-core`; `LOCALAPPDATA`, `explorer.exe`, and `#[tauri::command]` stay in `src-tauri`. |

### 3.2 Linux / POSIX traits and seams required

1. **`SecretStore` (`src-tauri/src/secrets.rs`).**
   `secrets.rs` already defines `pub trait SecretStore: Send + Sync + 'static` with atomic two-slot `ChunkedSecret<S>` built on top. `WindowsStore` (`windows-native-keyring-store`) stays behind `#[cfg(windows)]` (or inside `src-tauri`).
   On headless Linux, D-Bus `secret-service` is typically unavailable in systemd services. Implement `EncryptedFileStore: SecretStore` for Linux:
   - Stores secrets in an AEAD-encrypted file (`0600` permissions) under the server's data directory (e.g. `/var/lib/lumen/secrets.enc`).
   - Master key is supplied via systemd `LoadCredential=lumen-master-key:/etc/lumen/master.key` (readable only by root and handed to the service in `$CREDENTIALS_DIRECTORY`) or an explicit `0600` key file path.
   - Never logs decrypted bytes; preserves `SecretError` scrubbing.

2. **Process groups for `yt-dlp` + Deno (`src-tauri/src/resolver/process.rs`).**
   Today `Sidecars` uses `std::os::windows::process::CommandExt` (`CREATE_NO_WINDOW`), `taskkill.exe /T /F /PID` for process-tree teardown, and `.exe` / `-x86_64-pc-windows-msvc.exe` suffixes.
   On Linux (`#[cfg(unix)]`):
   - Spawn `yt-dlp` in its own process group using `std::os::unix::process::CommandExt::process_group(0)`.
   - On timeout, future cancellation (drop), or server shutdown, send `SIGKILL` to the entire process group (`killpg` / negative PID) so child Deno processes are never orphaned.
   - Discover `yt-dlp` and `deno` from a configured sidecar directory first, falling back to `PATH` (no `.exe` suffix).
   - Extend `resolver/update/` to fetch the matching Linux release binary (`yt-dlp_linux` on `x86_64`, `yt-dlp_linux_aarch64` on `aarch64`), verify it, and set executable mode (`0755`).
   - Keep `DENO_V8_FLAGS=--optimize-for-size,--single-threaded-gc` so homelab RAM spikes stay modest.

3. **TLS stack (`reqwest` in `Cargo.toml`).**
   `src-tauri/Cargo.toml` currently enables `reqwest` with `native-tls` and `system-proxy` (Windows SChannel). On Linux, `native-tls` links against system OpenSSL, which varies across distros and complicates static or container builds.
   - Switch `lumen-core` to `rustls` (with native root certificates), or feature-gate `native-tls` + `system-proxy` for Windows desktop and `rustls` for Linux/server builds.

4. **Platform paths (`AppPaths`).**
   Replace `LOCALAPPDATA` lookups with an injected `AppPaths { data_dir, cache_dir, backup_dir, bin_dir }` struct. Windows Tauri populates it from `%LOCALAPPDATA%\dev.lumen.player`; `lumen-server` populates it from CLI flags, `LUMEN_DATA_DIR`, or XDG defaults (`~/.local/share/lumen`, `~/.cache/lumen`).

### 3.3 Modules staying Windows desktop-only (`src-tauri`)

These stay exclusively in `src-tauri` and are never compiled on Linux:

- `main.rs`, `lib.rs`, `ipc/` (Tauri commands, event emitters, `lumen://art/...` custom protocol, window state, tray menu).
- `audio/mpv.rs`, `audio/mpv_events.rs` (`libmpv2` local desktop audio engine).
- `audio/player/web.rs`, `sources/spotify/playback.rs`, `sources/spotify/web_player/` (`webview2-com` hidden Spotify web player, ADR 0004).
- `media/` (`souvlaki`, WinRT SMTC overlay).
- `shell.rs` (safe Windows `SystemRoot` / `explorer.exe` path helpers).
- `startup.rs` (Win32 message box on startup failure).
- In-app WebView2 login windows (ADR 0002).

---

## 4. Audio Streaming Mechanics

### 4.1 Server-side HTTP Range proxy (avoiding IP-bound 403s)

YouTube (`googlevideo.com`) stream URLs are frequently bound to the IP address (and User-Agent) that resolved them and expire after a few hours. Returning an HTTP `302` redirect from `lumen-server` to an iPhone on cellular data fails with `403 Forbidden` because the iPhone's egress IP differs from the homelab's IP.

`lumen-server` therefore acts as an authenticated, streaming HTTP Range proxy on `/rest/stream` (and `/api/stream/{track_id}`):

1. Client requests `/rest/stream?id=<track_id>` with optional `Range: bytes=<start>-<end>` header.
2. Server looks up the playable `SourceRef` (YouTube Music direct, SoundCloud direct, or cached Spotify -> YTM/SC match).
3. Server resolves the upstream URL through `lumen-core`'s `Resolver` and stream cache (reusing cached YouTube URLs with >= 10 minutes left and SoundCloud URLs with >= 1 minute left, honoring `available_at`).
4. Server opens a streaming `reqwest` GET to the upstream URL with the resolver's headers and the client's `Range` header, and pipes chunks directly to the Axum response body with zero full-file buffering.
5. Server forwards `206 Partial Content`, `Accept-Ranges: bytes`, `Content-Range`, `Content-Length`, and `Content-Type` so iOS `AVPlayer` can scrub, resume after lock/unlock, and handle brief cellular drops cleanly.
6. **403 / expiry recovery:** If the upstream returns `403` before headers are committed to the client, the server drops the cached stream (`Resolver::forget`), re-resolves once through the service gate, and retries the range request transparently.

### 4.2 iOS format selection and lightweight `ffmpeg` fallback

- **Primary path (direct proxy, zero transcoding):** Configure `lumen-server`'s `yt-dlp` format selector to prefer iOS-native containers/codecs:
  `bestaudio[ext=m4a]/bestaudio[acodec^=mp4a]/bestaudio`
  YouTube Music routinely serves M4A/AAC (`itag 140` / `141`), which `AVPlayer` decodes natively with hardware efficiency and full byte-range seeking. SoundCloud progressive MP3/AAC streams also proxy directly.
- **Fallback path (lightweight `ffmpeg` remux/transcode):** When a track only provides WebM/Opus (or SoundCloud HLS-only when the OpenSubsonic client requests a progressive stream), `lumen-server` spawns a bounded `ffmpeg` subprocess piped to the HTTP response:
  - Remux or transcode to AAC in fragmented MP4 (`-c:a aac -b:a 192k -f mp4 -movflags frag_keyframe+empty_moov`) or ADTS/MP3 when requested via OpenSubsonic `format` / `maxBitRate` parameters.
  - Attach `kill_on_drop(true)` and process-group cleanup so disconnecting the iPhone terminates `ffmpeg` immediately.
  - Limit concurrent transcodes (e.g., max 2) to keep homelab CPU and RAM predictable.

### 4.3 Spotify-only track handling without WebView2

ADR 0004 relies on a hidden WebView2 window on Windows to play unmatched Spotify tracks inside Spotify's own web player. Headless Linux has no WebView2, and `librespot` remains a hard non-goal ([docs/PROJECT.md](../PROJECT.md) section 1):

- **Matched Spotify tracks** (the vast majority of imported playlists and likes) resolve via their cached YouTube Music or SoundCloud `SourceRef` in the `matches` table and stream normally through `/rest/stream`.
- **Unmatched / Spotify-only tracks** cannot stream from `lumen-server`:
  - In OpenSubsonic listings (`getPlaylist`, `getStarred2`, `search3`), unmatched tracks are omitted from playable queues by default (or optionally shown only in the mobile web UI with an "Unmatched" badge) so native iOS clients never hit dead playback errors mid-workout.
  - The thin mobile web UI exposes the **Review Matches** workflow so the user can manually pick a YouTube Music or SoundCloud match from their phone, immediately making the track playable in OpenSubsonic on the next refresh.

---

## 5. Account Safety & Session Model

Every rule in [docs/PROJECT.md](../PROJECT.md) section 3c carries over unchanged to `lumen-server`:

- **One session per service (strict).** Never run the Windows desktop app and the Linux homelab independently logged into the same YouTube Music, SoundCloud, or Spotify accounts. Running both independently creates two concurrent sessions from different clients and IP addresses, violating the single-session invariant.
- **Homelab as single source of truth.** When homelab hosting is active, the Linux server owns the single `library.db`, the single encrypted `SecretStore`, and the single set of persistent service gates, rate limits, and cool-down timers. All upstream requests originate from one machine with one consistent set of desktop web-client headers.
- **Session onboarding without WebView2.** Because a headless server cannot open a login window, sessions are imported through the thin web UI over Tailscale HTTPS:
  - User signs in once in a normal desktop browser (or exports cookies from an existing browser session) and pastes/uploads the YouTube Music cookies, SoundCloud OAuth + refresh tokens, or Spotify `sp_dc` cookie into `Settings -> Accounts` in the web UI.
  - `lumen-server` validates the session with one lightweight check, writes it immediately to `EncryptedFileStore`, and never logs cookie or token bytes.
  - On `401` / `403`, the server marks the session expired, pauses that service's gate, and shows a re-import banner in the web UI. No silent retry loops.
- **Play-like-a-listener streaming & caching.**
  - Pre-resolve at most the next 1-2 tracks; never bulk-resolve playlists when an OpenSubsonic client opens a playlist (`getPlaylist` returns metadata from SQLite only, never calls `yt-dlp`).
  - OpenSubsonic `download` endpoint is disabled by default (or strictly rate-limited to single-track user-triggered offline caching for training playlists) so a misbehaving client cannot trigger a bulk scrape.
  - Radio, Refill, and Library Update remain strictly on-demand or paced through `lumen-core`'s existing gates (`429` / `Retry-After` cool-downs, fail closed on captcha/challenge).
- **Optional future desktop-client mode.** To use the Windows Lumen UI alongside the homelab without creating a second session per service, a future milestone can add a "Remote Server" mode to `src-tauri` where the Windows app connects to `lumen-server` over Tailscale (for library, search, radio, and stream URLs) while still playing audio locally via `libmpv`. Until that mode exists, run either Windows standalone or the Linux homelab as the active session owner, not both simultaneously.

---

## 6. Concrete Phased Build Plan

### Phase 1: `lumen-core` extraction + Linux traits

Goal: compile and test all core business logic on both Windows and Linux with zero behavior regressions in the desktop app.

1. Convert the repository to a Cargo workspace (`Cargo.toml` at root, `crates/lumen-core`, `src-tauri`).
2. Move platform-neutral modules into `lumen-core`: `catalog`, `library`, `matching`, `recs`, `queue`, `art`, `state`, `guard`, `sync`, `release`, `logging` (core), `sources` (excluding `spotify/playback.rs`, `spotify/web_player/`, and Tauri cookie adapters), and `resolver` (core).
3. Introduce `AppPaths` and move `WindowsStore` out of `lumen-core`; implement Linux `EncryptedFileStore: SecretStore`.
4. Add `#[cfg(unix)]` process-group runner (`process_group(0)` + `killpg`) in `resolver/process.rs` and Linux binary asset selection in `resolver/update/`.
5. Enable `rustls` for `reqwest` on Linux (keeping `native-tls` + `system-proxy` on Windows desktop).
6. Add a Linux `cargo check` and `cargo test` job for `lumen-core` in `.github/workflows/` while keeping all existing Windows CI checks green.

### Phase 2: Axum `lumen-server` + OpenSubsonic API + Tailscale deployment

Goal: reliable iPhone background audio while training using Amperfy or Substreamer over Tailscale HTTPS.

1. Create `crates/lumen-server` with Axum, bound to `127.0.0.1` by default (never `0.0.0.0` unless explicitly configured), fronted by `tailscale serve`.
2. Implement OpenSubsonic authentication (single local user password/token stored in `EncryptedFileStore`, standard `u`/`t`/`s` salted MD5 and `u`/`p` params) and the core endpoints required by Amperfy and Substreamer:
   - System: `ping`, `getLicense`, `getOpenSubsonicExtensions`
   - Browsing & library: `getMusicFolders`, `getIndexes`, `getArtists`, `getArtist`, `getAlbumList2`, `getAlbum`, `getSong`, `getPlaylists`, `getPlaylist`, `createPlaylist`, `updatePlaylist`, `deletePlaylist`, `getStarred2`, `star`, `unstar`
   - Search & discovery: `search3`, `getSimilarSongs2` (backed by `lumen-core` Radio/related cache), `getRandomSongs`
   - Media & history: `getCoverArt` (backed by `art/` disk cache), `stream` (HTTP Range proxy with M4A selector and `ffmpeg` fallback), `scrobble` (records plays into `library.db` so Home/Autoplay stay accurate)
3. Implement `/api/health` and minimal CLI/bootstrap command to import initial cookies and create the OpenSubsonic local credential before Phase 3 UI exists.
4. Add deployment artifacts: systemd unit file with `LoadCredential=`, `tailscale serve` setup guide, and automated daily SQLite backups (reusing `library/` online backup API).
5. Verify on a real iPhone over cellular + Tailscale: lock screen, AirPods next/prev/pause, track-to-track transitions, seeking, and 403 recovery.

### Phase 3: Thin Mobile Web UI (Svelte 5)

Goal: manage Lumen-only features from Firefox/Safari on iPhone over the same Tailscale origin.

1. Build a lightweight responsive Svelte 5 app (reusing Lumen's design tokens from `src/styles/tokens.css`) served as static assets by `lumen-server` at `/`, talking to `/api/*` JSON/SSE endpoints.
2. Implement Lumen-only management screens:
   - **Accounts & Session Health:** import/refresh YouTube Music cookies, SoundCloud tokens, and Spotify `sp_dc`; show gate status (active, cooling down, paused, expired).
   - **Radio & Home:** view Home recommendation rows ("Because you played X", "More from artists you like", "Rediscover") and trigger **Start Radio** from any track, saving the generated radio as a named OpenSubsonic playlist (e.g. `Lumen Radio`) for immediate playback in Amperfy/Substreamer.
   - **Spotify Match Review:** browse low-confidence and unmatched Spotify tracks, search YouTube Music / SoundCloud replacements, and save manual matches.
   - **Library & Maintenance:** trigger on-demand Library Updates (YTM, SoundCloud, Spotify), view matching queue progress, and trigger manual SQLite backups.
3. Keep playback out of the web UI (no `<audio>` player) so the web UI stays tiny and does not compete with native iOS playback.

### Future (Deferred): Desktop Remote-Client Mode

Once Phases 1-3 are stable in daily use, optionally add a remote backend mode to `src-tauri` so the Windows desktop app can talk to `lumen-server` over Tailscale instead of maintaining a second local SQLite database and second set of service sessions.
