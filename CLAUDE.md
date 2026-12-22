# Lumen

Lightweight Windows desktop music player. Combines YouTube Music, SoundCloud and Spotify into one library, one queue and one recommendation engine. Full spec: [docs/PROJECT.md](docs/PROJECT.md). Read it before starting work.

## Stack

Rust + Tauri 2 (WebView2) backend, Svelte 5 + TypeScript + Vite + Tailwind frontend. Audio via libmpv (`libmpv2`), SQLite via `rusqlite`, `yt-dlp` sidecar (bundled with Deno) as the primary stream resolver behind a resolver trait, `souvlaki` for media keys, `keyring-core` (`windows-native-keyring-store`) for Windows Credential Manager. Target platform: Windows.

## Hard rules

- **RAM budget:** hard cap 200 MB, idle and while playing a large playlist (raised from 100 / 150 MB on 2026-11-28). Soft targets: ~100 MB idle and ~150 MB playing; spend more only when a feature clearly gains from it. Measured as the summed private working set of all processes (app, WebView2, sidecars; `scripts/measure-ram.ps1` or Task Manager Details tab, never the grouped row). Milestone 0 baseline: 72.2 MB idle, 74.2 MB with 5,000-row list (login spikes 72.9-76.6 MB, one reading 80.5 MB); full per-milestone history in [docs/ram-baseline.md](docs/ram-baseline.md). Transient `yt-dlp` + Deno resolve (~355 MB median in M9, accepted exception #78) and login-window peaks exceed the cap; serialize resolves and destroy login windows on capture. Measure with the full 3-launch `scripts/ram-run.ps1` at the end of every milestone; tickets get no RAM runs of their own (owner rule, 2026-11-29). If a feature breaks the budget, fix it before moving on. One exception ([ADR 0004](docs/adr/0004-spotify-playback-web-player.md)): while the Spotify playback window is open the cap is 550 MB; the window is destroyed as soon as no Spotify track is playing or next.
- **Heavy work lives in Rust:** network, stream resolving, audio, SQLite, recommendations, thumbnail resizing. The webview only renders.
- **All player state lives in Rust.** The UI mirrors it through Tauri events. No polling from the UI.
- **The frontend never calls external services.** Everything goes through Rust commands.
- **No HTML `<audio>`.** Playback is libmpv only, except Spotify tracks, which play inside Spotify's own web player in a hidden WebView2 window ([ADR 0004](docs/adr/0004-spotify-playback-web-player.md)). Lumen never adds an audio element of its own.
- **Lumen never plays ads.** Spotify ads in the web player are muted at once and skipped. This is why Spotify playback uses a separate account that may get banned (ADR 0004).
- **Virtualize long lists.** Load thumbnails (not full images) lazily through the `lumen://art/...` protocol.
- **No API keys.** Each service is connected by logging in inside a Tauri login window; Lumen stores the session in Credential Manager (`keyring-core`) and uses the web clients' internal APIs (YTM ytmusicapi-style cookies; SoundCloud web token plus scraped `client_id`, likes via `/users/{id}/track_likes`; Spotify web player token from `sp_dc` (TOTP) plus `client-token`).
- **Account safety:** one session per service (except the separate Spotify playback account in ADR 0004), consistent web-client headers, conservative rate limits with backoff + jitter, honor 429, cache metadata and stream URLs, resolve only the current and next 1-2 tracks, no bulk scraping or downloading. See `docs/PROJECT.md` section 3c.
- **Spotify:** import playlists and liked songs; from Milestone 9, tracks may also play through Spotify's web player on a separate playback account ([ADR 0004](docs/adr/0004-spotify-playback-web-player.md)): a matched track plays from its YouTube Music match by default, the web player plays tracks with no match or tracks the user switches to Spotify (Source choice in `docs/CONTEXT.md`). List the library through Pathfinder (`fetchLibraryTracks` for liked songs), not REST (`/v1/me/tracks` answers 429), and fetch ISRCs lazily from `spclient` track metadata. Matches come from YouTube Music (spotDL order: ISRC, then title/artist/duration scoring), then SoundCloud; unmatched tracks without a playback account are greyed out and skipped with a toast. More than 3 s off or score < 80 goes to the review list.
- **Stream URLs expire.** Store the expiry, pre-resolve the next 1-2 tracks, wait for `available_at`, re-resolve on 403 or stall.
- **Recommendations** combine YouTube Music radio, SoundCloud related tracks, and own play/skip/like history (no Last.fm key).
- **Secrets** (session cookies, tokens) go in Windows Credential Manager via `keyring-core`. Never commit or log them. Only exceptions: the temporary `yt-dlp` cookie jar ([ADR 0001](docs/adr/0001-ytdlp-primary-resolver.md)) and the Spotify playback window's WebView2 profile cookies on disk ([ADR 0004](docs/adr/0004-spotify-playback-web-player.md)).
- Spotify-inspired layout, but own name, colors and logo. Do not copy their branding.

## Milestones

Work one at a time, in this order (7, then 9, before 6, decided 2026-11-29), in small reviewable steps:

0. Spikes (yt-dlp + libmpv playback; Tauri RAM measurement; in-app login per service)
1. Skeleton UI
2. YouTube Music playback
3. SQLite library + resolver trait
4. Queue + media keys
5. Spotify import
7. SoundCloud (before recommendations, so they draw on every source)
9. Spotify playback (through Spotify's web player, so every source plays before recommendations)
6. Recommendations
8. Polish

A milestone is done when it builds, works in the real app, and RAM is within budget.

## Code conventions

- Rust: `cargo clippy --all-targets -- -D warnings` clean, `thiserror` for module errors, `anyhow` at the top level.
- Backend changes start with a failing test.
- Run typecheck and both test suites (Rust and frontend) before reporting a step done, each under a time limit with trimmed output (`set -o pipefail; timeout 20m cargo test -q 2>&1 | tail -n 40`; full list in [docs/agents/workflow.md](docs/agents/workflow.md)).
- After real-app checks, close `lumen.exe` afterwards; a running `lumen.exe` locks the binary and blocks the next build. RAM is measured only at milestone end, not per ticket.

## Workflow

- Feature-branch commits, pushes and ticket PRs into `dev` need no approval; show the diff in the PR.
- Ticket PRs into `dev` and `dev` -> `main` promotions merge without asking once CI is green and a review names the head SHA with no open findings. Only releases need Amin's explicit OK.
- Ticket work happens in a worktree that starts with `git fetch origin && git checkout -B <type>/<issue#>-short-name origin/dev`. Setup, command time limits, context hygiene and teardown: [docs/agents/workflow.md](docs/agents/workflow.md).
- No AI credit anywhere: no co-author trailers, no "generated with" lines in commits, PRs or releases.

## Repo layout

A Cargo workspace (`Cargo.toml` at the root) with two crates. `lumen-core` holds everything platform-neutral and builds on Windows and Linux; `src-tauri` is the Windows desktop shell. `src-tauri` re-exports the `lumen-core` modules in `lib.rs`, so `crate::library`, `crate::sources` and the rest still resolve there.

```
lumen/
├─ Cargo.toml            workspace: crates/lumen-core, src-tauri
├─ crates/
│  └─ lumen-core/src/    platform-neutral Rust, tested on Windows and Linux CI
│     ├─ lib.rs          module list
│     ├─ paths.rs        app folder locations (data, cache, backups, bin)
│     ├─ guard.rs        keeps long-running loops and ticketed tasks safe across panics
│     ├─ sync.rs         poison-tolerant mutex helper
│     ├─ rate_limit.rs   `Retry-After` parsing and the wait after a 429 (lyrics, cover art)
│     ├─ secrets.rs      atomic two-slot secret storage (Credential Manager via keyring-core on Windows; secrets_unix.rs encrypted file store on Linux)
│     ├─ state/          navigation, pages, search and catalog state
│     ├─ catalog/        domain shapes, static fixtures (tests and `--list` seeding), views
│     ├─ audio/          engine trait, playback state, fake engine (libmpv stays in src-tauri)
│     ├─ queue/          queue, shuffle, repeat, pre-resolve
│     ├─ sources/        Source trait, shared headers; youtube (session, gate, web client, search, radio), spotify (shared token flow, import, search), soundcloud (session, client id, web client, import, radio)
│     ├─ resolver/       Resolver trait, yt-dlp + Deno runs (Windows tree kill, Unix process group), SoundCloud resolver, cookie jar, stream cache, update/ (daily yt-dlp update)
│     ├─ library/        SQLite (rusqlite), migrations, likes, playlists, streams, matches, radio, home, spotify gate
│     ├─ matching/       Spotify -> YouTube Music / SoundCloud scoring and background matching queue
│     ├─ recs/           recommendation engine (taste, radio, home rows)
│     ├─ release/        daily check for a newer Lumen release on GitHub
│     ├─ art/            thumbnail download, resize, disk cache
│     └─ logging/        rotating log file (tracing), scrubber for secrets
├─ src-tauri/            Windows desktop app (Tauri 2)
│  ├─ src/
│  │  ├─ main.rs         binary entrypoint
│  │  ├─ lib.rs          app setup, commands, plugin/protocol wiring, `lumen-core` re-exports
│  │  ├─ shell.rs        safe Windows shell executable paths
│  │  ├─ ipc/            Tauri commands and event emitters
│  │  ├─ startup.rs      message box text for a start failure (libmpv missing, player, folders, window)
│  │  ├─ logging.rs      re-exports the core log; opens the log folder in explorer.exe
│  │  ├─ sources/spotify/ Spotify playback account and web player (WebView2)
│  │  ├─ audio/          libmpv wrapper, engine routing, player recovery/source switching
│  │  ├─ media/          souvlaki media keys, SMTC identity
│  │  └─ lyrics/         lyrics lookup
│  └─ binaries/          libmpv, yt-dlp and Deno sidecars (not committed; fetched via scripts/fetch-pinned-binaries.ps1)
├─ src/                  Svelte 5 app
│  ├─ styles/            modular stylesheets (`tokens`, `base`, `primitives`, `layout`, `media`, `tracks`, `motion`) imported by `app.css`
│  ├─ lib/components/    AppShell, TopBar, MainFrame, Sidebar, PlayerBar, NowPlayingView, MiniPlayer, TrackList, TrackTable, PlaylistCard, TrackCard, QueuePanel, ReviewMatches, SearchResults, ServiceImport, ItemGrid, VirtualRows, LibraryUpdates, WindowControls, dialogs
│  ├─ lib/components/ui/ shared primitives: Button, IconButton, Chip, Card, Dialog, PageHero, Shelf, SongShelf, track row blocks, ContextMenu, Tooltip
│  ├─ lib/icons/         Phosphor icons with only the weights in use, made by scripts/generate-icons.mjs
│  ├─ lib/ipc/           domain-split Tauri IPC interfaces and bindings (`navigation`, `catalog`, `player`, `library`, `accounts`, `imports`, `system`)
│  ├─ lib/stores/        state mirrored from Rust events (`base`, `registry`, and domain stores)
│  ├─ routes/            Home, Discover, Search, Library, Playlist, HitPage, Settings
│  └─ preview/           UI preview in a normal browser on sample data (`pnpm preview:ui`, dev only)
├─ docs/spikes/          Milestone 0 and #79 spike records (prototype code removed)
├─ scripts/              binary fetcher, RAM measurement (ram-run, measure-ram), milestone checks
├─ docs/                 PROJECT.md (spec), CONTEXT.md (glossary), ram-baseline.md, design/, adr/, agents/
└─ .github/              CI, release workflow, PR and issue templates
```

Keep `docs/PROJECT.md` section 6 in step with this layout.

## Git workflow

- One branch per ticket, named `<type>/<issue#>-short-name`, e.g. `feat/12-queue-panel`. Allowed types: `feat`, `fix`, `chore`, `docs`, `spike`, `test`, `refactor`, `ci`. Never use a `claude/` or other tool-name prefix, even if a tool defaults to one. Branch from an up-to-date `dev`.
- Conventional commits: `feat:`, `fix:`, `chore:`, `docs:`, `test:`, `refactor:`, `ci:`. Imperative, lowercase subject, no trailing period.
- Never push directly to `main`. Open a ticket PR into `dev` whose description says `Closes #<issue>`. Keep PRs small, one ticket each.
- CI must be green before merge: cargo fmt, clippy (`-D warnings`), cargo test, frontend lint, typecheck and tests.
- Ticket PRs squash-merge into `dev`, then the ticket branch is deleted.
- Stable builds promote `dev` into `main` via a promotion PR (`dev` -> `main`), merged with a merge commit so `dev` stays an ancestor of `main` and preserves individual squash commits (closing linked issues on `main`).
- Tickets follow the issue template: What to build, Acceptance, Blocked by. Do not start a ticket whose blockers are open.

### The `homelab` branch

`dev`, `main` and releases hold the Windows desktop app only. The headless server (`crates/lumen-server`), the mobile page (`mobile/`), their deployment (`deploy/`) and their docs live on the long-lived `homelab` branch, and never go into `dev` or `main`.

- Homelab tickets branch from `origin/homelab`, and their PRs go into `homelab`.
- Changes to the desktop app or `lumen-core` go into `dev` first. Merge `dev` into `homelab` to bring them over; never merge `homelab` into `dev`.
- After such a merge, check that `crates/lumen-server`, `mobile/` and `deploy/` are still there.

## Agent docs

- **Workflow** (worktrees, approvals, time limits, context hygiene, teardown): [docs/agents/workflow.md](docs/agents/workflow.md). The agents in `.claude/agents/` follow it.
- **Issue tracker** (GitHub Issues via `gh`): [docs/agents/issue-tracker.md](docs/agents/issue-tracker.md).
- **Domain glossary & ADRs**: [docs/CONTEXT.md](docs/CONTEXT.md), [docs/adr/](docs/adr/README.md), and [docs/agents/domain.md](docs/agents/domain.md).
