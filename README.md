<h1 align="center">
  <img src="docs/assets/lumen-logo.svg" alt="Lumen" width="320">
</h1>

<p align="center">
  <strong>All your music. One player.</strong><br>
  YouTube Music, SoundCloud and Spotify in one library, one queue and one set of recommendations,<br>
  in a native Windows app that idles at around 110 MB of RAM.
</p>

<p align="center">
  <a href="https://github.com/Amingamerk/Lumen/releases/latest"><img src="https://img.shields.io/github/v/release/Amingamerk/Lumen?style=flat-square&label=download&color=ff4fa3" alt="Latest release"></a>
  <a href="https://github.com/Amingamerk/Lumen/actions/workflows/ci.yml"><img src="https://img.shields.io/github/actions/workflow/status/Amingamerk/Lumen/ci.yml?branch=main&style=flat-square&label=CI" alt="CI status"></a>
  <img src="https://img.shields.io/badge/Windows-10%20%7C%2011-0078D6?style=flat-square&logo=windows" alt="Windows 10 and 11">
  <img src="https://img.shields.io/badge/Rust-Tauri%202-orange?style=flat-square&logo=rust" alt="Rust and Tauri 2">
  <img src="https://img.shields.io/badge/Svelte-5-FF3E00?style=flat-square&logo=svelte&logoColor=white" alt="Svelte 5">
</p>

<p align="center">
  <a href="https://github.com/Amingamerk/Lumen/releases/latest"><b>Download for Windows</b></a>
  &nbsp;·&nbsp;
  <a href="docs/USER-GUIDE.md">User guide</a>
  &nbsp;·&nbsp;
  <a href="#build-from-source">Build from source</a>
</p>

<p align="center">
  <img src="docs/assets/screenshots/home.png" alt="Lumen home screen with shelves from every connected service" width="900">
</p>

<p align="center"><sub>Screenshots use Lumen's built-in sample data. Every song and artist shown is made up.</sub></p>

---

## Why Lumen

Your music is split across three apps. Your liked songs are on YouTube Music, the remixes are on SoundCloud, and years of playlists are on Spotify. Lumen brings them together:

- **One library.** Liked songs and playlists from every service sit side by side, and one search covers YouTube Music, SoundCloud and, with a playback account connected, Spotify.
- **One queue.** A YouTube Music track, a SoundCloud remix and a Spotify song play back to back, with shuffle and repeat.
- **One set of recommendations.** Home, Discover and radio mix YouTube Music radio, SoundCloud related tracks and your own plays, skips and likes.
- **No ads, no API keys, no browser tabs.** Sign in once inside Lumen. YouTube Music and SoundCloud play natively through `libmpv`, and the app idles at around 110 MB.

## Features

<table>
<tr>
<td width="50%" valign="top">

### Listen
- Mixed queue across all three services, with drag to reorder, shuffle, repeat and autoplay
- **6-band equalizer** with 10 presets and a live curve (not in Spotify's web player)
- **Crossfade** from 0 to 12 seconds between songs (not in Spotify's web player)
- Loudness normalization and a choice of audio output device for YouTube Music and SoundCloud
- Sleep timer and a private session mode that records no history
- Upcoming songs resolve in advance, so the next track starts right away

</td>
<td width="50%" valign="top">

### Discover
- Home shelves: Listen again, Liked songs and *Because you played...*
- Discover: start a mix from a song you played recently
- Radio from any song, and autoplay that keeps the queue going
- Related songs and synced lyrics (from LRCLIB) beside Now Playing
- Listening stats: top songs and artists over time
- Filter Home, Discover, Search and Library by service: YouTube Music, SoundCloud or Spotify

</td>
</tr>
<tr>
<td width="50%" valign="top">

### Bring your Spotify library
- Import Spotify playlists and liked songs
- Each song is matched to YouTube Music (ISRC first, then title, artist and length) and then SoundCloud
- Uncertain matches go to a review list, and you can choose the source of a song that has more than one
- Optional: play songs with no match through Spotify's own web player on a separate free account ([ADR 0004](docs/adr/0004-spotify-playback-web-player.md))

</td>
<td width="50%" valign="top">

### Feel at home on Windows
- Now Playing with a blurred-artwork backdrop, plus an **F11 fullscreen mode**
- Mini-player and system tray, so music keeps playing with the window closed
- Global media keys and the Windows media overlay
- Background library updates every few hours, plus a "Pull new songs" button per playlist
- Daily library backups (the last 7 are kept) and daily `yt-dlp` updates that roll back if one fails
- A notice in the app when a new Lumen release is out

</td>
</tr>
</table>

<p align="center">
  <img src="docs/assets/screenshots/nowplaying.png" alt="Now Playing view with the Up next, Related and Lyrics panel" width="49%">
  <img src="docs/assets/screenshots/settings.png" alt="Playback settings with the equalizer and crossfade" width="49%">
</p>
<p align="center">
  <img src="docs/assets/screenshots/discover.png" alt="Discover page with mixes and Because you played shelves" width="900">
</p>

## Get started

1. Download `Lumen_<version>_x64-setup.exe` from the **[latest release](https://github.com/Amingamerk/Lumen/releases/latest)** and run it. It installs for your user only, to `%LOCALAPPDATA%\Lumen`, and needs no admin rights.
2. Open **Settings** and sign in to YouTube Music, SoundCloud and/or Spotify. Each sign-in happens in a normal login window inside Lumen.
3. Import your library and start playing.

> [!NOTE]
> The installer is not code-signed, so Windows SmartScreen may warn you on first run. Every release ships a `SHA256SUMS.txt`, so you can check your download first:
> ```powershell
> Get-FileHash .\Lumen_1.6.0_x64-setup.exe -Algorithm SHA256
> ```

The **[user guide](docs/USER-GUIDE.md)** covers connecting services, the separate Spotify playback account, backups, logs and uninstalling.

## Light by design

Lumen keeps a hard memory budget, measured as the summed private working set of every process it runs (the app, WebView2 and the sidecars). Each milestone ends with a three-launch measurement ([docs/ram-baseline.md](docs/ram-baseline.md)). Latest run: 2026-12-08.

| Scenario | Median | Cap |
|---|---:|---:|
| Idle on Home | 110.6 MB | 200 MB |
| 5,000-song playlist open | 113.1 MB | 200 MB |
| Playing, 5,000-song playlist open (0.2% CPU when minimized) | 138.4 MB | 200 MB |
| Spotify web player active | 297.7 MB | 550 MB |
| After the Spotify window closes | 114.6 MB | 200 MB |

Looking up a new stream runs `yt-dlp` and Deno for a moment, which briefly peaks at around 400 MB.

Memory use stays low because all of the heavy work runs in Rust: networking, stream resolving, audio, the database, recommendations and image resizing. The interface is a thin Svelte layer that only draws what Rust tells it. Long lists are virtualized, and artwork loads as small thumbnails.

## How it works

```
 Svelte 5 UI (WebView2)            renders state, sends commands, never calls the internet
        │ Tauri events / commands
 Rust core (lumen-core)            library · queue · matching · recommendations · artwork
        ├─ sources                 YouTube Music, SoundCloud, Spotify web clients (your session)
        ├─ resolver                yt-dlp + Deno sidecar, SoundCloud streams, URL cache with expiry
        ├─ SQLite                  library, history, matches, stream cache
        └─ audio                   libmpv (EQ, crossfade, normalization) · Spotify web player window
```

| Layer | Choice |
|---|---|
| App shell | Rust, Tauri 2, WebView2 |
| Interface | Svelte 5, TypeScript, Vite, Tailwind CSS |
| Audio | `libmpv` through `libmpv2` |
| Stream resolving | `yt-dlp` with Deno behind a swappable resolver trait; a native resolver for SoundCloud |
| Storage | SQLite through `rusqlite`; sessions in Windows Credential Manager (`keyring-core`) |
| Media keys | `souvlaki` (SMTC) |

The code is a Cargo workspace with three crates:

| Crate | What it is |
|---|---|
| [`crates/lumen-core`](crates/lumen-core) | Platform-neutral core, tested on Windows and Linux |
| [`src-tauri`](src-tauri) | The Windows desktop app |
| [`crates/lumen-server`](crates/lumen-server) | *Preview:* a headless server for a home Linux box. It exposes your library over the OpenSubsonic API, so iPhone apps such as Amperfy can browse it over Tailscale. Streaming to the phone is not built yet ([setup guide](docs/homelab-setup.md), parts of which describe planned features; [design](docs/design/homelab-mobile.md)). |

The full specification is in [docs/PROJECT.md](docs/PROJECT.md), and the architecture decisions are in [docs/adr/](docs/adr/README.md).

## Build from source

**You need:** Windows 10 or 11, Rust stable with the MSVC toolchain, Node.js 20.19+ with pnpm, and the [Tauri 2 prerequisites](https://tauri.app/start/prerequisites/).

```powershell
git clone https://github.com/Amingamerk/Lumen.git
cd Lumen
pnpm install
./scripts/fetch-pinned-binaries.ps1   # libmpv, yt-dlp and Deno, each checked against a pinned SHA-256
pnpm tauri dev                        # run in development
pnpm tauri build                      # build the NSIS installer
```

To work on the interface without the Rust backend or any accounts, run `pnpm preview:ui`. It opens the whole app in a normal browser on sample data; that is where the screenshots above come from.

<details>
<summary><b>Checks (the same as CI)</b></summary>

```powershell
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
pnpm run lint
pnpm run check
pnpm run test
pnpm run build
```

To play a local file for testing: `./target/release/lumen.exe --play-file "C:\path\to\song.flac"`. URLs and network shares are refused.

To update a pinned binary, pick a permanent URL, check its SHA-256 yourself, update `scripts/pinned-binaries.json` and [THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md), run `./scripts/fetch-pinned-binaries.ps1` twice from an empty `src-tauri/binaries/`, then run `./scripts/fetch-pinned-binaries.test.ps1`.

</details>

## Account safety

Lumen tries to behave like one ordinary person using the web apps. That means:
- one session per service
- conservative rate limits with backoff
- cached metadata and stream URLs
- only the current song and the next one or two are resolved
- no bulk scraping and no downloading

When a service answers `429` or shows a captcha, Lumen backs off from that service. This lowers the risk of trouble with your accounts, but it cannot remove it. Details are in section 3c of [docs/PROJECT.md](docs/PROJECT.md).

## Disclaimer

Lumen is a personal project for personal use. It talks to YouTube, SoundCloud and Spotify through unofficial means: your logged-in web session, `yt-dlp`, and a scraped SoundCloud `client_id`. Their terms of service do not allow this, so using Lumen can lead to warnings, blocks or bans. Use accounts you can afford to lose.

Lumen is not a downloader, and it does not record or redistribute audio. Spotify import reads metadata only. Optional Spotify playback runs inside Spotify's own web player.

Lumen is not affiliated with Spotify, YouTube or SoundCloud. The layout is inspired by modern streaming apps; the name, colours and logo are Lumen's own.
