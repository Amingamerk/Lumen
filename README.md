<h1 align="center">
  <img src="docs/assets/lumen-logo.svg" alt="Lumen" width="360">
</h1>

<p align="center">
  A lightweight Windows desktop music player uniting YouTube Music, SoundCloud, and Spotify in one library, one queue, and one recommendation engine.
</p>

<p align="center">
  <a href="https://github.com/Amingamerk/Lumen/releases/latest">
    <img src="https://img.shields.io/github/v/release/Amingamerk/Lumen?style=flat-square&label=release" alt="Latest Release">
  </a>
  <a href="https://github.com/Amingamerk/Lumen/actions/workflows/ci.yml">
    <img src="https://img.shields.io/github/actions/workflow/status/Amingamerk/Lumen/ci.yml?branch=main&style=flat-square&label=CI" alt="CI Status">
  </a>
  <img src="https://img.shields.io/badge/platform-Windows%2010%20%2F%2011-0078D6?style=flat-square" alt="Platform: Windows 10 / 11">
  <img src="https://img.shields.io/badge/stack-Rust%20%7C%20Tauri%202%20%7C%20Svelte%205-orange?style=flat-square" alt="Stack: Rust, Tauri 2, Svelte 5">
</p>

Lumen delivers a fast, dark desktop listening experience at a fraction of the memory footprint of a browser tab or an Electron app. All heavy work runs in Rust with native audio playback via `libmpv`, while the UI stays lean in WebView2.

## Download

Get the latest Windows installer (`Lumen_<version>_x64-setup.exe`) from **[GitHub Releases](https://github.com/Amingamerk/Lumen/releases/latest)**.

- **Per-user NSIS installer:** installs to `%LOCALAPPDATA%\Lumen` with no administrator privileges required.
- **Verify your download:** each release ships with `SHA256SUMS.txt`. Check the installer hash in PowerShell before running:
  ```powershell
  Get-FileHash .\Lumen_1.5.0_x64-setup.exe -Algorithm SHA256
  ```
- **SmartScreen note:** installers are not code-signed, so Windows SmartScreen may prompt before running.

New to Lumen? Read the **[User Guide](docs/USER-GUIDE.md)** for installation details, connecting services, backups, logs, and uninstalling.

## Features

- **Unified library and search:** search and browse YouTube Music, SoundCloud, and Spotify (when a separate playback account is connected) from one interface, with dedicated album, artist, and playlist pages.
- **Mixed queue with pre-resolving:** play tracks from any source back to back with shuffle, repeat, drag-to-reorder, jump-to-song, and gapless-style pre-resolving of upcoming tracks.
- **In-app login, no API keys:** sign in to each service inside Lumen with no developer apps or API keys to configure. Sessions are stored in Windows Credential Manager.
- **Spotify import, matching, and optional playback:** import Spotify playlists and liked songs, automatically match them to YouTube Music and SoundCloud, review low-confidence matches, switch sources per song, and optionally play unmatched tracks through Spotify's web player on a separate account ([ADR 0004](docs/adr/0004-spotify-playback-web-player.md)).
- **Now Playing view:** full-screen view with synced lyrics from LRCLIB and related tracks.
- **Recommendations and radio:** blends YouTube Music radio, SoundCloud related tracks, and local play, skip, and like history into Home shelves, radio stations, and paced autoplay refills.
- **Mini-player and system tray:** compact floating mini-player plus tray controls that keep music playing when you close the main window.
- **Native Windows integration:** global media keys, keyboard shortcuts, and Windows SMTC media overlay.
- **Listening utilities:** loudness normalization, sleep timer, listening stats, and Discord Rich Presence.
- **Resilient local data:** SQLite library with automatic daily backups (7 copies retained) and auto-updating `yt-dlp` with automatic rollback on failure.

## Architecture and Performance

### Stack

| Layer | Choice |
|---|---|
| App shell | Rust + Tauri 2 (WebView2) |
| Frontend | Svelte 5, TypeScript, Vite, Tailwind CSS |
| Audio | `libmpv` via `libmpv2` (plus hidden WebView2 Spotify web player per [ADR 0004](docs/adr/0004-spotify-playback-web-player.md)) |
| Stream resolving | `yt-dlp` sidecar (bundled with Deno) for YouTube and web-API resolver for SoundCloud, behind a swappable resolver trait |
| Database | SQLite via `rusqlite` |
| Media keys & SMTC | `souvlaki` |
| Login & secrets | In-app login windows; sessions stored in Windows Credential Manager via `keyring-core` |

All heavy work (networking, stream resolving, audio playback, SQLite, recommendations, and thumbnail resizing) runs in Rust. The webview renders state mirrored from Rust events and never calls external services directly. See the full specification in [docs/PROJECT.md](docs/PROJECT.md) and architecture decisions in [docs/adr/](docs/adr/README.md).

### Cargo Workspace

| Crate | Role |
|---|---|
| `crates/lumen-core` | Platform-neutral Rust core (library, queue, sources, resolver, matching, recommendations, artwork cache, secrets), tested on Windows and Linux |
| `src-tauri` | Windows desktop shell (Tauri 2 commands and events, `libmpv` audio, media keys, lyrics, Spotify web player) |
| `crates/lumen-server` | Headless Axum server with OpenSubsonic API support (work in progress) |

### Memory Footprint

Lumen enforces a strict RAM budget measured as the summed private working set across all processes (`lumen.exe`, WebView2, and sidecars): a **200 MB** hard cap idle and while playing a 5,000-track playlist, and a **550 MB** cap while the hidden Spotify playback window is active ([ADR 0004](docs/adr/0004-spotify-playback-web-player.md)).

Latest 3-launch release medians ([docs/ram-baseline.md](docs/ram-baseline.md)):

| Scenario | Median | Cap |
|---|---|---|
| Idle (Home) | 110.6 MB | 200 MB |
| 5,000-row playlist open | 113.1 MB | 200 MB |
| Playing (5,000-row playlist, 0.2% CPU minimized) | 138.4 MB | 200 MB |
| Spotify web player active | 297.7 MB | 550 MB |
| After Spotify window closes | 114.6 MB | 200 MB |

## Building from Source

### Prerequisites

Windows 10 or 11:

- Rust (stable) with the MSVC toolchain (Visual Studio Build Tools, "Desktop development with C++")
- Node.js 20.19+ and pnpm (version pinned in `package.json`)
- [Tauri 2 prerequisites for Windows](https://tauri.app/start/prerequisites/) (WebView2 is included in Windows 11)
- Pinned sidecar binaries (`libmpv-2.dll`, `mpv.lib`, `vulkan-1.dll`, `yt-dlp`, and `deno.exe`), fetched and SHA-256 verified by `./scripts/fetch-pinned-binaries.ps1`
- Accounts for the services you want to use (YouTube Music, SoundCloud, Spotify) - no API keys or developer apps required

### Build

Fetch the pinned binaries first. The script verifies every cached file, so it is safe to re-run:

```powershell
git clone https://github.com/Amingamerk/Lumen.git
cd Lumen
pnpm install
./scripts/fetch-pinned-binaries.ps1
pnpm tauri dev                  # run in development
pnpm tauri build --no-bundle    # release binary at target/release/lumen.exe
pnpm tauri build                # Windows NSIS installer
```

To test playback with a local audio file (URLs and network shares are refused):

```powershell
./target/release/lumen.exe --play-file "C:\path\to\song.flac"
```

### Checks

Run from the repository root (matching [`.github/workflows/ci.yml`](.github/workflows/ci.yml)):

```powershell
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
pnpm run lint
pnpm run check
pnpm run test
pnpm run build
```

To update a pinned binary dependency, select a permanent URL, verify its SHA-256 independently, update `scripts/pinned-binaries.json` and [THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md), run `./scripts/fetch-pinned-binaries.ps1` twice from an empty `src-tauri/binaries/`, and run `./scripts/fetch-pinned-binaries.test.ps1`.

## Account Safety

Lumen is designed to behave like one ordinary user's client: one session per service, conservative rate limits with backoff and jitter, caching of metadata and stream URLs, and resolving only the current and next one or two tracks. It performs no bulk scraping or downloading and pauses a service when it receives a `429` or captcha. This reduces risk but cannot eliminate it. See section 3c of [docs/PROJECT.md](docs/PROJECT.md).

## Personal Use and Terms of Service

Lumen is a personal project for personal use only. It interacts with YouTube, SoundCloud, and Spotify through unofficial means (your logged-in web session, `yt-dlp`, and a scraped SoundCloud `client_id`), which their terms of service do not permit. Using Lumen puts your accounts at risk of warnings, temporary blocks, or bans - use accounts you can afford to lose. Do not use Lumen commercially and do not redistribute audio. Lumen is not a downloader; any caching exists solely for smooth playback.

Spotify library import is metadata only. Optional Spotify playback runs inside Spotify's own web player in a hidden WebView2 window on a separate account ([ADR 0004](docs/adr/0004-spotify-playback-web-player.md)); Lumen never adds its own audio element for Spotify and never downloads or records audio.

Lumen is not affiliated with Spotify, YouTube, or SoundCloud. The layout takes inspiration from modern desktop streaming apps, while the name, palette, and logo are Lumen's own.
